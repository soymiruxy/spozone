use crate::cache::db::LibraryDb;
use crate::catalog::ytm::YtmClient;
use crate::catalog::ytm::rank_soundcloud;
use crate::config::{cache_dir, now_secs};
use crate::models::Track;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

const STREAM_TTL_SECS: u64 = 5400;
const WORKER_IDLE_SECS: u64 = 25;

const INLINE_WORKER: &str = r#"
import sys, json, ctypes
try:
    ctypes.CDLL("libc.so.6").prctl(41, 1, 0, 0, 0)
except Exception:
    pass
from yt_dlp import YoutubeDL
from yt_dlp.extractor.youtube import YoutubeIE, YoutubeSearchIE
cache_dir = sys.argv[1] if len(sys.argv) > 1 else None
ydl_fast = YoutubeDL({
    "format": "bestaudio[ext=m4a]/bestaudio",
    "quiet": True,
    "no_warnings": True,
    "noplaylist": True,
    "cachedir": cache_dir,
    "source_address": "0.0.0.0",
    "socket_timeout": 7,
    "retries": 1,
    "extractor_args": {"youtube": {"player_client": ["visionos"], "skip": ["hls", "dash", "translated_subs"]}},
    "lazy_extractors": True,
}, auto_init=False)
ydl_fast.add_info_extractor(YoutubeIE())
ydl_fb = None

def get_fb():
    global ydl_fb
    if ydl_fb is None:
        ydl_fb = YoutubeDL({
            "format": "bestaudio[ext=m4a]/bestaudio",
            "quiet": True,
            "no_warnings": True,
            "noplaylist": True,
            "retries": 1,
            "cachedir": cache_dir,
            "source_address": "0.0.0.0",
            "socket_timeout": 10,
            "extractor_args": {"youtube": {"skip": ["hls", "dash", "translated_subs"]}},
            "lazy_extractors": True,
        }, auto_init=False)
        ydl_fb.add_info_extractor(YoutubeIE())
        ydl_fb.add_info_extractor(YoutubeSearchIE())
    return ydl_fb

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        url = None
        cmd = req.get("cmd")
        if cmd == "yt":
            vid = req.get("vid", "")
            ydl = ydl_fast if req.get("mode") == "visionos" else get_fb()
            info = ydl.extract_info(f"https://www.youtube.com/watch?v={vid}", download=False)
            url = info.get("url") if info else None
        if url and url.startswith("http") and "/preview/" not in url:
            out = {"ok": True, "url": url}
        else:
            out = {"ok": False, "err": "empty"}
    except Exception as e:
        out = {"ok": False, "err": str(e)}
    sys.stdout.write(json.dumps(out) + "\n")
    sys.stdout.flush()
"#;

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub video_id: Option<String>,
    pub from_cache: bool,
}

struct WorkerHandle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl WorkerHandle {
    async fn spawn(cache_dir: &Path, program: &str) -> Result<Self, String> {
        let _ = std::fs::create_dir_all(cache_dir);
        let mut child = crate::tools::command("python3")
            .env("MALLOC_ARENA_MAX", "2")
            .arg("-u")
            .arg("-c")
            .arg(program)
            .arg(cache_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("spawn python3: {e}"))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "worker stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "worker stdout".to_string())?;

        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    async fn call(&mut self, payload: Value) -> Result<Result<String, String>, String> {
        let line = format!("{payload}\n");
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("worker write: {e}"))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| format!("worker flush: {e}"))?;

        let mut resp = String::new();
        let read_res =
            tokio::time::timeout(Duration::from_secs(12), self.stdout.read_line(&mut resp))
                .await
                .map_err(|_| "worker timeout".to_string())?;

        match read_res {
            Ok(0) => Err("worker eof".to_string()),
            Ok(_) => {
                let v: Value =
                    serde_json::from_str(resp.trim()).map_err(|e| format!("worker json: {e}"))?;
                if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false)
                    && let Some(u) = v.get("url").and_then(|x| x.as_str())
                {
                    return Ok(Ok(u.to_string()));
                }
                let err = v
                    .get("err")
                    .and_then(|x| x.as_str())
                    .unwrap_or("empty")
                    .to_string();
                Ok(Err(err))
            }
            Err(e) => Err(format!("worker read: {e}")),
        }
    }

    async fn kill(mut self) {
        let _ = self.child.kill().await;
    }
}

#[derive(Clone)]
pub struct AudioResolver {
    db: Arc<LibraryDb>,
    ytm: YtmClient,
    worker: Arc<Mutex<Option<WorkerHandle>>>,
    last_used: Arc<AtomicU64>,
    cache_dir: PathBuf,
}

impl AudioResolver {
    pub fn new(db: Arc<LibraryDb>, ytm: YtmClient) -> Self {
        let worker: Arc<Mutex<Option<WorkerHandle>>> = Arc::new(Mutex::new(None));
        let last_used = Arc::new(AtomicU64::new(0));
        let ytdlp_cache = cache_dir().join("ytdlp");

        let w_reaper = worker.clone();
        let lu_reaper = last_used.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            loop {
                interval.tick().await;
                let lu = lu_reaper.load(Ordering::Relaxed);
                if lu == 0 || now_secs().saturating_sub(lu) < WORKER_IDLE_SECS {
                    continue;
                }
                if let Ok(mut guard) = w_reaper.try_lock()
                    && let Some(handle) = guard.take()
                {
                    handle.kill().await;
                }
            }
        });

        Self {
            db,
            ytm,
            worker,
            last_used,
            cache_dir: ytdlp_cache,
        }
    }

    pub async fn resolve(&self, track: &Track) -> Result<ResolvedStream, String> {
        for local_path in self.db.download_paths(&track.id, None) {
            if !super::downloader::valid_audio(Path::new(&local_path), track.duration_secs).await {
                continue;
            }
            return Ok(ResolvedStream {
                url: local_path,
                video_id: self.db.get_cached_video_id(&track.id),
                from_cache: true,
            });
        }
        if let Some(url) = self.db.get_cached_stream(&track.id) {
            return Ok(ResolvedStream {
                url,
                video_id: self.db.get_cached_video_id(&track.id),
                from_cache: true,
            });
        }
        self.resolve_excluding(track, &[]).await
    }

    // A rejected CDN link or broken audio format does not imply a bad match.
    pub async fn recover_stream(
        &self,
        track: &Track,
        video_id: Option<String>,
        failed: &[String],
    ) -> Result<ResolvedStream, String> {
        if let Some(vid) = video_id
            && !failed.contains(&vid)
            && let Ok(url) = self.run_ytdlp_cli(&vid, "webm").await
        {
            return Ok(self.finish_stream(track, url, Some(vid)));
        }
        self.resolve_excluding(track, failed).await
    }

    pub async fn resolve_excluding(
        &self,
        track: &Track,
        failed_video_ids: &[String],
    ) -> Result<ResolvedStream, String> {
        tokio::time::timeout(
            Duration::from_secs(35),
            self.resolve_fresh(track, failed_video_ids),
        )
        .await
        .map_err(|_| {
            "Tiempo de espera agotado. Revisa tu conexión e inténtalo de nuevo.".to_string()
        })?
        .map_err(|e| explain_error(&e))
    }

    pub async fn shutdown(&self) {
        let mut guard = self.worker.lock().await;
        if let Some(handle) = guard.take() {
            handle.kill().await;
        }
    }

    async fn resolve_fresh(
        &self,
        track: &Track,
        failed_video_ids: &[String],
    ) -> Result<ResolvedStream, String> {
        if let Some(link) = track.id.strip_prefix("sc_")
            && link.starts_with("https://")
            && reqwest::Url::parse(link).ok().is_some_and(|u| {
                matches!(
                    u.host_str(),
                    Some("soundcloud.com" | "api.soundcloud.com" | "api-v2.soundcloud.com")
                )
            })
        {
            let mut cmd = crate::tools::command("yt-dlp");
            cmd.args([
                "--ignore-config",
                "--no-playlist",
                "-f",
                "bestaudio/best",
                "-g",
                link,
            ])
            .kill_on_drop(true);
            let output = run_command(cmd).await?;
            if let Some(url) = String::from_utf8_lossy(&output.stdout)
                .lines()
                .find(|s| s.starts_with("https://") && !s.contains("/preview/"))
            {
                return Ok(self.finish_stream(track, url.into(), None));
            }
            return Err("SoundCloud no ofrece el audio completo de esta canción.".into());
        }
        let mut tried_vids: Vec<String> = Vec::new();
        let mut last_err = "No se encontró audio reproducible.".to_string();

        let preferred = self
            .db
            .get_cached_video_id(&track.id)
            .or_else(|| track.id.strip_prefix("yt_").map(str::to_owned));
        if let Some(vid) = preferred.filter(|v| !failed_video_ids.contains(v)) {
            tried_vids.push(vid.clone());
            // A temporary extraction failure should not discard the song identity.
            for mode in ["visionos", "default"] {
                match self.extract_yt(&vid, mode).await {
                    Ok(url) => return Ok(self.finish_stream(track, url, Some(vid))),
                    Err(e) => last_err = e,
                }
                if mode == "visionos" {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
            }
        }
        let search_vids = self.ytm.search_video_ids(track).await;

        let candidates: Vec<String> = search_vids
            .into_iter()
            .filter(|v| {
                !failed_video_ids.iter().any(|f| f == v) && !tried_vids.iter().any(|t| t == v)
            })
            .collect();

        for vid in candidates.iter().take(2) {
            tried_vids.push(vid.clone());
            match self.extract_yt(vid, "visionos").await {
                Ok(url) => return Ok(self.finish_stream(track, url, Some(vid.clone()))),
                Err(e) => last_err = e,
            }
        }

        let fallback_vid = candidates.first().cloned();

        if let Some(vid) = fallback_vid {
            match self.extract_yt(&vid, "default").await {
                Ok(url) => return Ok(self.finish_stream(track, url, Some(vid))),
                Err(e) => last_err = e,
            }
        }

        // The web client sometimes omits the recording available via yt-dlp.
        for vid in crate::catalog::ytm::search_alternatives(track)
            .await
            .into_iter()
            .filter(|v| !failed_video_ids.contains(v) && !tried_vids.contains(v))
            .take(2)
        {
            match self.extract_yt(&vid, "visionos").await {
                Ok(url) => return Ok(self.finish_stream(track, url, Some(vid))),
                Err(e) => last_err = e,
            }
        }

        let sc_query = if track.artist.trim().is_empty() {
            track.title.trim().to_string()
        } else {
            format!("{} {}", track.artist.trim(), track.title.trim())
        };
        if !sc_query.is_empty() {
            match self.extract_sc(&sc_query, track).await {
                Ok(url) => return Ok(self.finish_stream(track, url, None)),
                Err(e) if !e.is_empty() => last_err = e,
                Err(_) => {}
            }
        }

        if tried_vids.is_empty() && failed_video_ids.is_empty() {
            // Give intermittent empty catalog responses one more chance.
            tokio::time::sleep(Duration::from_millis(600)).await;
            if let Some(vid) = self.ytm.search_video_ids(track).await.into_iter().next() {
                match self.extract_yt(&vid, "default").await {
                    Ok(url) => return Ok(self.finish_stream(track, url, Some(vid))),
                    Err(e) => last_err = e,
                }
            }
        }
        Err(last_err)
    }

    fn finish_stream(
        &self,
        track: &Track,
        url: String,
        video_id: Option<String>,
    ) -> ResolvedStream {
        let ttl = parse_stream_ttl(&url);
        if ttl > 0 {
            self.db.save_cached_stream(&track.id, &url, ttl);
        } else {
            self.db.delete_cached_stream(&track.id);
        }
        if video_id.is_none() {
            self.db.delete_cached_video_id(&track.id);
        }
        if let Some(ref vid) = video_id {
            self.db.save_cached_video_id(&track.id, vid);
        }
        ResolvedStream {
            url,
            video_id,
            from_cache: false,
        }
    }

    async fn extract_yt(&self, video_id: &str, mode: &str) -> Result<String, String> {
        let payload = json!({
            "cmd": "yt",
            "vid": video_id,
            "mode": mode,
        });
        match self.call_worker(payload).await {
            Ok(inner) => inner,
            Err(e) if e == "worker timeout" => Err(e),
            Err(_) => self.run_ytdlp_cli(video_id, mode).await,
        }
    }

    async fn extract_sc(&self, query: &str, track: &Track) -> Result<String, String> {
        let mut cmd = crate::tools::command("yt-dlp");
        cmd.args([
            "--ignore-config",
            "--no-warnings",
            "--socket-timeout",
            "8",
            "--retries",
            "1",
            "--ignore-errors",
            "-f",
            "bestaudio",
            "--print",
            "%(.{url,title,artist,uploader,duration,album})j",
        ])
        .arg(format!("scsearch3:{query}"))
        .kill_on_drop(true);
        let output = run_command(cmd).await?;
        let entries = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect::<Vec<_>>();
        rank_soundcloud(&entries, track)
            .ok_or_else(|| String::from_utf8_lossy(&output.stderr).into_owned())
    }

    async fn call_worker(&self, payload: Value) -> Result<Result<String, String>, String> {
        let mut guard = self.worker.lock().await;
        // Own the child until its reply has been consumed. Cancelling the future
        // drops (and kills) the child, so its next line cannot leak into another request.
        let mut handle = match guard.take() {
            Some(h) => h,
            None => WorkerHandle::spawn(&self.cache_dir, INLINE_WORKER).await?,
        };
        let reply = handle.call(payload).await?;
        self.last_used.store(now_secs(), Ordering::Relaxed);
        *guard = Some(handle);
        Ok(reply)
    }

    async fn run_ytdlp_cli(&self, video_id: &str, mode: &str) -> Result<String, String> {
        let target = format!("https://www.youtube.com/watch?v={video_id}");
        run_cli_query(&target, &self.cache_dir, mode).await
    }
}

async fn run_cli_query(target: &str, cache_dir: &Path, mode: &str) -> Result<String, String> {
    let ext_arg = if matches!(mode, "visionos" | "webm") {
        "youtube:player_client=visionos;skip=hls,dash,translated_subs"
    } else {
        "youtube:skip=hls,dash,translated_subs"
    };
    let mut cmd = crate::tools::command("yt-dlp");
    cmd.args([
        "-4",
        "-f",
        if mode == "webm" {
            "bestaudio[ext=webm]/bestaudio"
        } else {
            "bestaudio[ext=m4a]/bestaudio"
        },
        "--extractor-args",
        ext_arg,
        "--no-playlist",
        "--no-warnings",
        "--no-config",
        "--cache-dir",
    ])
    .arg(cache_dir)
    .args(["--socket-timeout", "10"]);

    cmd.args(["-g", target]).kill_on_drop(true);
    let output = run_command(cmd).await?;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let s = line.trim();
        if s.starts_with("http") && !s.contains("/preview/") {
            return Ok(s.to_string());
        }
    }

    let err = String::from_utf8_lossy(&output.stderr);
    let trimmed = err.trim();
    if trimmed.is_empty() {
        Err("No se encontró audio reproducible.".to_string())
    } else {
        Err(format!("yt-dlp: {trimmed}"))
    }
}

async fn run_command(mut cmd: Command) -> Result<std::process::Output, String> {
    tokio::time::timeout(Duration::from_secs(14), cmd.output())
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|e| format!("Error ejecutando yt-dlp: {e}"))
}

fn explain_error(raw: &str) -> String {
    let e = raw.to_lowercase();
    if e.contains("error ejecutando yt-dlp") {
        "No se pudo iniciar yt-dlp. Comprueba su instalación."
    } else if [
        "timed out",
        "timeout",
        "network",
        "resolve",
        "connection",
        "name resolution",
    ]
    .iter()
    .any(|s| e.contains(s))
    {
        "No se pudo conectar al servicio de audio. Revisa la conexión."
    } else if e.contains("403") || e.contains("expired") {
        "El enlace caducó o fue rechazado. Vuelve a reproducir la canción."
    } else if e.contains("429") || e.contains("503") || e.contains("sign in") {
        "Servicio de audio temporalmente inaccesible. Inténtalo más tarde."
    } else {
        "No se encontró una versión completa de esta canción."
    }
    .into()
}

fn parse_stream_ttl(url: &str) -> u64 {
    if let Some((_, query)) = url.split_once('?') {
        for pair in query.split('&') {
            if let Some(val) = pair.strip_prefix("expire=")
                && let Ok(exp) = val.parse::<u64>()
            {
                return exp.saturating_sub(now_secs() + 300).min(STREAM_TTL_SECS);
            }
        }
    }
    STREAM_TTL_SECS
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_urls_never_outlive_expiration() {
        assert_eq!(parse_stream_ttl("https://x?expire=1"), 0);
        assert!(parse_stream_ttl(&format!("https://x?a=b&expire={}", now_secs() + 315)) <= 15);
        assert_eq!(parse_stream_ttl("https://x"), STREAM_TTL_SECS);
    }
    #[test]
    fn errors_are_actionable_and_hide_urls() {
        assert!(explain_error("HTTP Error 403: secret").contains("rechazado"));
        assert!(!explain_error("HTTP Error 403: secret").contains("secret"));
        assert!(explain_error("connection refused").contains("conexión"));
    }

    #[tokio::test]
    #[ignore = "requires python3"]
    async fn cancelled_request_discards_pending_worker_reply() {
        let dir = std::env::temp_dir();
        let slow =
            WorkerHandle::spawn(&dir, "import sys,time; sys.stdin.readline(); time.sleep(5)")
                .await
                .unwrap();
        let resolver = AudioResolver {
            db: Arc::new(LibraryDb::in_memory()),
            ytm: YtmClient::new(reqwest::Client::new()),
            worker: Arc::new(Mutex::new(Some(slow))),
            last_used: Arc::new(AtomicU64::new(0)),
            cache_dir: dir,
        };
        let pending = resolver.call_worker(json!({"cmd":"yt","vid":"old"}));
        assert!(
            tokio::time::timeout(Duration::from_millis(100), pending)
                .await
                .is_err()
        );
        assert!(resolver.worker.lock().await.is_none());
    }
}
