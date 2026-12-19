use super::resolver::AudioResolver;
use crate::cache::db::LibraryDb;
use crate::config::{ensure_playlist_folder, sanitize_folder_name};
use crate::models::{DownloadEntry, DownloadFormat, DownloadQuality, DownloadStatus, Track};
use async_channel::Sender;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, BufReader};

static NEXT_DL_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub enum DownloadMode {
    Reuse,
    Copy,
    Replace(PathBuf),
}

#[derive(Debug)]
pub struct PlaylistJob {
    pub name: String,
    pub tracks: Vec<Track>,
    pub format: DownloadFormat,
    pub quality: DownloadQuality,
    pub changes: std::collections::HashMap<String, PathBuf>,
    pub reuse: bool,
}
impl PlaylistJob {
    pub fn inspect(&mut self, db: &LibraryDb, dir: &Path) {
        if self.reuse {
            return;
        }
        for t in &self.tracks {
            if let Some((path, fmt, q)) = db.latest_in_folder(&t.id, dir)
                && (fmt != self.format.ext()
                    || (self.format != DownloadFormat::Flac && q != self.quality.label()))
            {
                self.changes.insert(t.id.clone(), path);
            }
        }
    }
}
pub struct Downloader {
    queue: Sender<(DownloadEntry, async_channel::Receiver<()>)>,
    updates: Sender<DownloadEntry>,
}

impl Downloader {
    pub fn new(
        db: Arc<LibraryDb>,
        resolver: AudioResolver,
        updates: Sender<DownloadEntry>,
    ) -> Self {
        let (queue, rx) =
            async_channel::unbounded::<(DownloadEntry, async_channel::Receiver<()>)>();
        let tx = updates.clone();
        tokio::spawn(async move {
            while let Ok((mut cur, cancel)) = rx.recv().await {
                cur.status = tokio::select! {
                    biased;
                    _ = cancel.recv() => DownloadStatus::Cancelled,
                    result = async {
                        cur.status = DownloadStatus::Downloading(0.);
                        let _ = tx.send(cur.clone()).await;
                        let dir = ensure_playlist_folder(&cur.folder);
                        tokio::time::timeout(
                            std::time::Duration::from_secs(300),
                            run_download(&dir, &db, &resolver, cur.mode.clone(), &mut cur, &tx),
                        ).await
                    } => match result {
                        _ if cur.cancel.as_ref().is_some_and(Sender::is_closed) && !matches!(result, Ok(Ok(()))) => DownloadStatus::Cancelled,
                        Ok(Ok(())) => DownloadStatus::Done,
                        Ok(Err(e)) => DownloadStatus::Failed(e),
                        Err(_) => DownloadStatus::Failed("La descarga tardó demasiado.".into()),
                    }
                };
                cur.cancel = None;
                if tx.send(cur).await.is_err() {
                    break;
                }
            }
        });
        Self { queue, updates }
    }

    pub fn enqueue(
        &self,
        track: Track,
        playlist_name: Option<String>,
        format: DownloadFormat,
        quality: DownloadQuality,
        reuse: DownloadMode,
    ) {
        let id = NEXT_DL_ID.fetch_add(1, Ordering::Relaxed);
        let folder_raw = playlist_name.as_deref().unwrap_or("Descargas");
        let folder_name = sanitize_folder_name(folder_raw);
        let entry = DownloadEntry {
            id,
            track: Arc::new(track),
            folder: folder_name.clone(),
            format,
            quality,
            status: DownloadStatus::Queued,
            mode: reuse,
            cancel: None,
            failed_sources: vec![],
        };
        self.submit(entry);
    }

    pub fn submit(&self, mut entry: DownloadEntry) {
        let (signal, cancel) = async_channel::bounded(1);
        entry.cancel = Some(signal);
        entry.status = DownloadStatus::Queued;
        let _ = self.updates.try_send(entry.clone());
        let _ = self.queue.try_send((entry, cancel));
    }
}

use std::path::{Path, PathBuf};

pub async fn valid_audio(path: &Path, expected: u64) -> bool {
    // Un MP3 cortado puede conservar la duración completa en su cabecera.
    // Medimos hasta el último paquete sin volver a codificar la canción.
    let mut cmd = crate::tools::command("ffmpeg");
    cmd.args(["-nostdin", "-loglevel", "error", "-xerror", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:a:0",
            "-c:a",
            "copy",
            "-progress",
            "pipe:1",
            "-f",
            "null",
            "-",
        ])
        .kill_on_drop(true);
    let Ok(Ok(out)) = tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output()).await
    else {
        return false;
    };
    let data = String::from_utf8_lossy(&out.stdout);
    let Some(us) = data
        .lines()
        .rev()
        .find_map(|s| s.strip_prefix("out_time_us=")?.parse::<f64>().ok())
    else {
        return false;
    };
    let duration = us / 1_000_000.;
    let tolerance = (expected as f64 * 0.05).clamp(1., 10.);
    out.status.success()
        && duration > 0.
        && (expected == 0 || (duration - expected as f64).abs() <= tolerance)
}

fn publish(tmp: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf, String> {
    for n in 0..100000 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = dir.join(format!("{stem}{suffix}.{ext}"));
        match std::fs::hard_link(tmp, &path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Hay demasiadas copias en esta carpeta.".into())
}

async fn run_download(
    dir: &Path,
    db: &LibraryDb,
    resolver: &AudioResolver,
    reuse: DownloadMode,
    cur: &mut DownloadEntry,
    tx: &Sender<DownloadEntry>,
) -> Result<(), String> {
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let track = cur.track.clone();
    let mut stem = sanitize_folder_name(&format!("{} - {}", track.artist, track.title));
    while stem.len() > 224 {
        stem.pop();
    }
    let ext = cur.format.ext();
    let quality = cur.quality.label();
    let work = tempfile::Builder::new()
        .prefix(".spozone-")
        .tempdir_in(&dir)
        .map_err(|e| e.to_string())?;
    let tmp = work.path().join(format!("audio.{ext}"));
    let mut copied = false;
    if matches!(reuse, DownloadMode::Reuse) {
        let mut paths = db.download_paths(&track.id, Some((ext, quality)));
        paths.sort_by_key(|p| Path::new(p).parent() != Some(&dir));
        for p in paths {
            let src = PathBuf::from(p);
            if !valid_audio(&src, track.duration_secs).await {
                continue;
            }
            if src.parent() == Some(&dir) {
                return Ok(());
            }
            let dest = tmp.clone();
            tokio::task::spawn_blocking(move || std::fs::copy(src, dest))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            copied = true;
            break;
        }
    }
    if !copied {
        fetch_audio(resolver, &tmp, cur, tx).await?;
    }
    let old = match reuse {
        DownloadMode::Replace(path)
            if path.parent() == Some(dir.as_path()) && path.is_file() && !path.is_symlink() =>
        {
            Some(path)
        }
        _ => None,
    };
    if cur.cancel.as_ref().is_some_and(Sender::is_closed) {
        return Err("Descarga cancelada".into());
    }
    install(&tmp, &dir, &stem, db, cur, old.as_deref())
}

// El archivo nuevo ya pasó la validación. No tocamos copias de otras carpetas.
fn install(
    tmp: &Path,
    dir: &Path,
    stem: &str,
    db: &LibraryDb,
    cur: &DownloadEntry,
    old: Option<&Path>,
) -> Result<(), String> {
    let ext = cur.format.ext();
    let save = |path: &Path| {
        db.save_download(
            &cur.track.id,
            &path.to_string_lossy(),
            ext,
            cur.quality.label(),
        )
    };
    if let Some(old) = old
        && old.extension().is_some_and(|e| e == ext)
    {
        let backup = tmp.with_extension("previous");
        std::fs::hard_link(old, &backup).map_err(|e| e.to_string())?;
        std::fs::rename(tmp, old).map_err(|e| e.to_string())?;
        if let Err(err) = save(old) {
            std::fs::rename(&backup, old).map_err(|e| e.to_string())?;
            return Err(err);
        }
        return Ok(());
    }
    let path = publish(tmp, dir, stem, ext)?;
    if let Err(err) = save(&path) {
        let _ = std::fs::remove_file(path);
        return Err(err);
    }
    if let Some(old) = old {
        use gtk4::gio::{self, prelude::FileExt};
        gio::File::for_path(old)
            .trash(gio::Cancellable::NONE)
            .map_err(|_| {
                "Se guardó el nuevo formato. No se pudo enviar el anterior a la papelera."
                    .to_string()
            })?;
        db.forget_copy(&cur.track.id, old);
    }
    Ok(())
}

// Si falla la URL directa, yt-dlp puede renovar las cabeceras y reanudar
// fragmentos. La entrada queda en el directorio temporal de esta descarga.
async fn fetch_local(video: &str, path: &Path) -> bool {
    if video.len() != 11
        || !video
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return false;
    }
    let mut cmd = crate::tools::command("yt-dlp");
    cmd.args([
        "--ignore-config",
        "-4",
        "--no-playlist",
        "--no-progress",
        "--socket-timeout",
        "8",
        "--retries",
        "2",
        "--fragment-retries",
        "2",
        "--abort-on-unavailable-fragments",
        "--extractor-args",
        "youtube:player_client=visionos;skip=hls,dash,translated_subs",
        "-f",
        "bestaudio[ext=webm]/bestaudio",
        "-o",
    ])
    .arg(path)
    .arg(format!("https://www.youtube.com/watch?v={video}"))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    matches!(tokio::time::timeout(std::time::Duration::from_secs(45),cmd.status()).await,Ok(Ok(status)) if status.success())
}

async fn fetch_audio(
    resolver: &AudioResolver,
    tmp: &Path,
    cur: &mut DownloadEntry,
    tx: &Sender<DownloadEntry>,
) -> Result<(), String> {
    let track = cur.track.clone();
    let mut last_error = "No se pudo descargar el audio completo.".to_string();
    for attempt in 0..2 {
        if attempt > 0 || !cur.failed_sources.is_empty() {
            cur.status = DownloadStatus::FindingAlternative;
            let _ = tx.send(cur.clone()).await;
        }
        let stream = match resolver
            .resolve_excluding(&track, &cur.failed_sources)
            .await
        {
            Ok(s) => s,
            Err(e) if attempt == 0 && !cur.failed_sources.is_empty() => {
                // Si solo existe una grabación, pide enlaces nuevos para ella.
                cur.failed_sources.clear();
                last_error = e;
                continue;
            }
            Err(e) if attempt == 0 => {
                last_error = e;
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                continue;
            }
            Err(_) => return Err(last_error),
        };
        if let Some(id) = &stream.video_id {
            cur.failed_sources.push(id.clone());
        }
        if convert(&stream.url, tmp, cur, tx).await? {
            return Ok(());
        }
        last_error = "El audio llegó incompleto o no se pudo convertir. Prueba otra fuente.".into();
        if let Some(id) = stream.video_id {
            cur.status = DownloadStatus::FindingAlternative;
            let _ = tx.send(cur.clone()).await;
            let local = tmp.with_extension(format!("source{attempt}"));
            if fetch_local(&id, &local).await
                && convert(&local.to_string_lossy(), tmp, cur, tx).await?
            {
                return Ok(());
            }
        }
    }
    Err(last_error)
}

async fn convert(
    url: &str,
    tmp: &Path,
    cur: &mut DownloadEntry,
    tx: &Sender<DownloadEntry>,
) -> Result<bool, String> {
    let mut cmd = crate::tools::command("ffmpeg");
    cmd.args([
        "-nostdin",
        "-loglevel",
        "error",
        "-xerror",
        "-y",
        "-rw_timeout",
        "12000000",
        "-i",
        url,
        "-map",
        "0:a:0",
        "-vn",
        "-threads",
        "1",
    ]);
    if cur.format != DownloadFormat::Flac {
        cmd.args(["-b:a", cur.quality.bitrate(cur.format)]);
    }
    let mut child = cmd
        .arg("-metadata")
        .arg(format!("artist={}", cur.track.artist))
        .arg("-metadata")
        .arg(format!("title={}", cur.track.title))
        .arg("-metadata")
        .arg(format!("album={}", cur.track.album))
        .args(["-progress", "pipe:1"])
        .arg(tmp)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("No se pudo abrir FFmpeg. {e}"))?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.parse::<f64>().ok())
            && cur.track.duration_secs > 0
        {
            cur.status = DownloadStatus::Downloading(
                (us / 10000. / cur.track.duration_secs as f64).clamp(0., 98.),
            );
            let _ = tx.send(cur.clone()).await;
        }
    }
    cur.status = DownloadStatus::Converting;
    let _ = tx.send(cur.clone()).await;
    Ok(child.wait().await.map_err(|e| e.to_string())?.success()
        && valid_audio(tmp, cur.track.duration_secs).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn rejects_truncated_mp3_and_checks_each_output_format() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("input.mp3");
        assert!(
            crate::tools::command("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=5"])
                .arg(&input)
                .status()
                .await
                .unwrap()
                .success()
        );
        let (tx, _rx) = async_channel::unbounded();
        let mut cur = DownloadEntry {
            id: 1,
            track: Arc::new(Track {
                id: "1".into(),
                title: "Prueba".into(),
                artist: "Local".into(),
                artist_id: String::new(),
                album: String::new(),
                album_id: String::new(),
                duration_secs: 5,
                cover_small: String::new(),
                cover_large: String::new(),
            }),
            folder: String::new(),
            format: DownloadFormat::Mp3,
            quality: DownloadQuality::High,
            status: DownloadStatus::Queued,
            mode: DownloadMode::Copy,
            cancel: None,
            failed_sources: vec![],
        };
        for fmt in [
            DownloadFormat::Mp3,
            DownloadFormat::M4a,
            DownloadFormat::Opus,
            DownloadFormat::Flac,
        ] {
            cur.format = fmt;
            let file = d.path().join(format!("out.{}", fmt.ext()));
            assert!(
                convert(input.to_str().unwrap(), &file, &mut cur, &tx)
                    .await
                    .unwrap(),
                "{fmt:?}"
            );
        }
        let db = Arc::new(LibraryDb::in_memory());
        let resolver = AudioResolver::new(
            db.clone(),
            crate::catalog::ytm::YtmClient::new(reqwest::Client::new()),
        );
        db.save_download("1", input.to_str().unwrap(), "mp3", "Alta")
            .unwrap();
        let other = d.path().join("Otra");
        std::fs::create_dir(&other).unwrap();
        cur.format = DownloadFormat::Mp3;
        for _ in 0..2 {
            tokio::time::timeout(
                std::time::Duration::from_secs(3),
                run_download(&other, &db, &resolver, DownloadMode::Reuse, &mut cur, &tx),
            )
            .await
            .unwrap()
            .unwrap();
        }
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1);
        assert_eq!(db.download_paths("1", None).len(), 2);
        assert!(db.download_paths("1", Some(("flac", "Alta"))).is_empty());
        let copy = other.join("Local - Prueba.mp3");
        assert_eq!(
            std::fs::read(&copy).unwrap(),
            std::fs::read(&input).unwrap()
        );
        std::fs::OpenOptions::new()
            .write(true)
            .open(&input)
            .unwrap()
            .set_len(4096)
            .unwrap();
        assert!(!valid_audio(&input, 5).await);
        assert!(valid_audio(&copy, 5).await);
        let mut job = PlaylistJob {
            name: "Otra".into(),
            tracks: vec![(*cur.track).clone()],
            format: cur.format,
            quality: cur.quality,
            reuse: false,
            changes: Default::default(),
        };
        job.inspect(&db, &other);
        assert!(job.changes.is_empty());
        job.quality = DownloadQuality::Low;
        job.reuse = true;
        job.inspect(&db, &other);
        assert!(job.changes.is_empty());
        job.reuse = false;
        job.inspect(&db, &other);
        assert_eq!(job.changes["1"], copy);
        let fresh = d.path().join("fresh.mp3");
        cur.quality = job.quality;
        assert!(
            convert(copy.to_str().unwrap(), &fresh, &mut cur, &tx)
                .await
                .unwrap()
        );
        install(&fresh, &other, "Local - Prueba", &db, &cur, Some(&copy)).unwrap();
        assert_eq!(db.latest_in_folder("1", &other).unwrap().2, "Baja");
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1);
        job.changes.clear();
        job.format = DownloadFormat::M4a;
        job.inspect(&db, &other);
        assert_eq!(job.changes["1"], copy);
        assert_eq!(std::fs::metadata(input).unwrap().len(), 4096);
    }
    #[test]
    fn copies_never_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let tmp = d.path().join("tmp");
        std::fs::write(&tmp, "new").unwrap();
        std::fs::write(d.path().join("A.mp3"), "old").unwrap();
        for n in 1..=2 {
            assert_eq!(
                publish(&tmp, d.path(), "A", "mp3").unwrap(),
                d.path().join(format!("A ({n}).mp3"))
            );
        }
        assert_eq!(std::fs::read(d.path().join("A.mp3")).unwrap(), b"old");
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn retry_uses_new_source_and_recovers_broken_stream() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        if std::env::var_os("SPOZONE_TEST_RETRY_CHILD").is_none() {
            // El proceso hijo aísla los dobles de prueba del resto de la suite.
            for (name, script) in [
                (
                    "python3",
                    r#"#!/bin/sh
while read -r request; do
    case "$request" in
        *freshSource*) echo '{"ok":true,"url":"http://127.0.0.1:0/unavailable"}' ;;
        *) exit 1 ;;
    esac
done
"#,
                ),
                (
                    "yt-dlp",
                    r#"#!/bin/sh
while [ "$1" != "-o" ]; do shift || exit 1; done
[ "$3" = 'https://www.youtube.com/watch?v=freshSource' ] || exit 1
exec ffmpeg -nostdin -v error -f lavfi -i sine=duration=5 -f webm "$2"
"#,
                ),
            ] {
                let path = d.path().join(name);
                std::fs::write(&path, script).unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            let status = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "audio::downloader::tests::retry_uses_new_source_and_recovers_broken_stream",
                ])
                .env("SPOZONE_TEST_RETRY_CHILD", "1")
                .env(
                    "PATH",
                    format!("{}:{}", d.path().display(), std::env::var("PATH").unwrap()),
                )
                .status()
                .await
                .unwrap();
            assert!(status.success());
            return;
        }
        let db = Arc::new(LibraryDb::in_memory());
        let resolver = AudioResolver::new(
            db.clone(),
            crate::catalog::ytm::YtmClient::new(reqwest::Client::new()),
        );
        let (tx, rx) = async_channel::unbounded();
        let mut cur = DownloadEntry {
            id: 1,
            track: Arc::new(Track {
                id: "yt_freshSource".into(),
                title: "Prueba".into(),
                artist: "Local".into(),
                artist_id: String::new(),
                album: String::new(),
                album_id: String::new(),
                duration_secs: 5,
                cover_small: String::new(),
                cover_large: String::new(),
            }),
            folder: "Prueba".into(),
            format: DownloadFormat::Mp3,
            quality: DownloadQuality::High,
            status: DownloadStatus::Queued,
            mode: DownloadMode::Copy,
            cancel: None,
            failed_sources: vec!["failedVideo".into()],
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            run_download(d.path(), &db, &resolver, DownloadMode::Copy, &mut cur, &tx),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(
            rx.try_recv().unwrap().status,
            DownloadStatus::FindingAlternative
        ));
        assert_eq!(cur.failed_sources, ["failedVideo", "freshSource"]);
        let saved = d.path().join("Local - Prueba.mp3");
        assert!(valid_audio(&saved, 5).await);
        let original = std::fs::read(&saved).unwrap();

        // Una cancelación tardía también debe respetar el archivo anterior.
        cur.failed_sources.clear();
        cur.quality = DownloadQuality::Low;
        let (signal, _cancel) = async_channel::bounded(1);
        cur.cancel = Some(signal.clone());
        let (updates, events) = async_channel::unbounded();
        let result = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let work = run_download(
                d.path(),
                &db,
                &resolver,
                DownloadMode::Replace(saved.clone()),
                &mut cur,
                &updates,
            );
            let cancel = async {
                while let Ok(entry) = events.recv().await {
                    if matches!(entry.status, DownloadStatus::Converting) {
                        signal.close();
                        break;
                    }
                }
            };
            tokio::join!(work, cancel).0
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap_err(), "Descarga cancelada");
        assert_eq!(std::fs::read(&saved).unwrap(), original);
        assert_eq!(
            db.latest_in_folder(&cur.track.id, d.path()).unwrap().2,
            "Alta"
        );

        let (updates, events) = async_channel::unbounded();
        let downloader = Downloader::new(db.clone(), resolver.clone(), updates);
        downloader.submit(cur);
        let queued = events.try_recv().unwrap();
        assert!(matches!(queued.status, DownloadStatus::Queued));
        assert!(queued.cancel.unwrap().close());
        let next = tokio::time::timeout(std::time::Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(next.status, DownloadStatus::Cancelled));
        resolver.shutdown().await;
    }
}
