use async_channel::Sender;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex;

#[cfg(unix)]
fn ipc_endpoint(seq: u64) -> String {
    format!("/tmp/spozone-{}-{seq}.sock", std::process::id())
}

#[cfg(windows)]
fn ipc_endpoint(seq: u64) -> String {
    format!(r"\\.\pipe\spozone-{}-{seq}", std::process::id())
}

#[cfg(unix)]
async fn connect_ipc(
    endpoint: &str,
) -> Option<(
    Box<dyn AsyncRead + Unpin + Send>,
    Box<dyn AsyncWrite + Unpin + Send>,
)> {
    let s = tokio::net::UnixStream::connect(endpoint).await.ok()?;
    let (r, w) = s.into_split();
    Some((Box::new(r), Box::new(w)))
}

#[cfg(windows)]
async fn connect_ipc(
    endpoint: &str,
) -> Option<(
    Box<dyn AsyncRead + Unpin + Send>,
    Box<dyn AsyncWrite + Unpin + Send>,
)> {
    let s = tokio::net::windows::named_pipe::ClientOptions::new()
        .open(endpoint)
        .ok()?;
    let (r, w) = tokio::io::split(s);
    Some((Box::new(r), Box::new(w)))
}

#[derive(Debug, Clone)]
pub enum MpvEvent {
    Position(f64),
    Duration(f64),
    Paused(bool),
    PlaybackStarted,
    TrackFinished,
    LoadFailed(String),
    Accepted,
    ProcessExited,
}

static SOCKET_SEQ: AtomicU64 = AtomicU64::new(0);

type IpcWriter = Box<dyn AsyncWrite + Unpin + Send>;

pub struct MpvEngine {
    socket_path: PathBuf,
    writer: Arc<Mutex<Option<IpcWriter>>>,
    child: Arc<Mutex<Option<Child>>>,
    alive: Arc<AtomicBool>,
}

impl MpvEngine {
    pub async fn start(
        initial_volume: f64,
        event_tx: Sender<(u64, MpvEvent)>,
    ) -> Result<Self, String> {
        let seq = SOCKET_SEQ.fetch_add(1, Ordering::Relaxed);
        let endpoint = ipc_endpoint(seq);
        let socket_path = PathBuf::from(&endpoint);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&socket_path);
        let vol = (initial_volume.clamp(0.0, 1.0) * 100.0).round() as u32;

        let child = crate::tools::command("mpv")
            .env("MALLOC_ARENA_MAX", "2")
            .env("MALLOC_TRIM_THRESHOLD_", "65536")
            .args([
                "--no-config",
                "--load-scripts=no",
                "--load-stats-overlay=no",
                "--load-console=no",
                "--load-auto-profiles=no",
                "--no-audio-file-auto",
                "--no-sub-auto",
                "--ytdl=no",
                "--no-video",
                "--vo=null",
                "--audio-display=no",
                "--no-sub",
                "--no-resume-playback",
                "--no-osc",
                "--no-osd-bar",
                "--no-input-default-bindings",
                "--no-input-terminal",
                "--idle=yes",
                "--gapless-audio=yes",
                "--prefetch-playlist=yes",
                "--really-quiet",
                "--ad-lavc-threads=1",
                "--vd-lavc-threads=1",
                "--demuxer-max-bytes=2MiB",
                "--demuxer-max-back-bytes=256KiB",
                "--demuxer-readahead-secs=6",
                "--network-timeout=15",
                "--stream-lavf-o=reconnect=1,reconnect_streamed=1,reconnect_delay_max=5",
                "--cache-secs=15",
                "--audio-buffer=0.2",
                &format!("--volume={vol}"),
                &format!("--input-ipc-server={}", socket_path.display()),
            ])
            .args(if cfg!(test) {
                vec!["--ao=null"]
            } else {
                vec![]
            })
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    "No se pudo iniciar mpv: no se encontró el programa. Reinstala Spozone o instala mpv.".to_string()
                } else {
                    format!("No se pudo iniciar mpv: {e}")
                }
            })?;

        let mut stream = None;
        for _ in 0..40 {
            if let Some(pair) = connect_ipc(&endpoint).await {
                stream = Some(pair);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
        }
        let (read_half, write_half) =
            stream.ok_or_else(|| "No se pudo conectar al socket IPC de mpv.".to_string())?;

        let writer = Arc::new(Mutex::new(Some(write_half)));
        let alive = Arc::new(AtomicBool::new(true));
        let alive_task = alive.clone();
        let engine = Self {
            socket_path,
            writer: writer.clone(),
            child: Arc::new(Mutex::new(Some(child))),
            alive,
        };

        engine
            .send_batch(&[
                json!({"command": ["observe_property", 1, "time-pos"]}),
                json!({"command": ["observe_property", 2, "duration"]}),
                json!({"command": ["observe_property", 3, "pause"]}),
            ])
            .await;

        tokio::spawn(async move {
            let mut lines = BufReader::new(read_half).lines();
            let mut last_pos = -1.0_f64;
            // mpv assigns playlist IDs. Associate them with our load requests
            // so late events from a skipped file cannot advance the new queue.
            let mut entries = std::collections::HashMap::new();
            let mut token = 0;
            let mut latest = 0;
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(request) = v["request_id"].as_u64().filter(|&id| id != 0) {
                    if v["error"] == "success" {
                        latest = request;
                        if let Some(id) = v["data"]["playlist_entry_id"].as_u64() {
                            entries.insert(id, request);
                            entries.retain(|_, t| *t >= request.saturating_sub(8));
                            let _ = event_tx.send((request, MpvEvent::Accepted)).await;
                        }
                    } else {
                        let _ = event_tx
                            .send((
                                request,
                                MpvEvent::LoadFailed("MPV rechazó el enlace.".into()),
                            ))
                            .await;
                    }
                    continue;
                }
                match v.get("event").and_then(|e| e.as_str()) {
                    Some("start-file") => {
                        token = v["playlist_entry_id"]
                            .as_u64()
                            .and_then(|id| entries.remove(&id))
                            .unwrap_or(latest);
                        last_pos = -1.0;
                    }
                    Some("property-change") => match v.get("name").and_then(|n| n.as_str()) {
                        Some("time-pos") => {
                            if let Some(pos) = v.get("data").and_then(|d| d.as_f64())
                                && (pos - last_pos).abs() >= 0.25
                            {
                                last_pos = pos;
                                let _ = event_tx.send((token, MpvEvent::Position(pos))).await;
                            }
                        }
                        Some("duration") => {
                            if let Some(dur) = v.get("data").and_then(|d| d.as_f64()) {
                                let _ = event_tx.send((token, MpvEvent::Duration(dur))).await;
                            }
                        }
                        Some("pause") => {
                            if let Some(paused) = v.get("data").and_then(|d| d.as_bool()) {
                                let _ = event_tx.send((token, MpvEvent::Paused(paused))).await;
                            }
                        }
                        _ => {}
                    },
                    Some("playback-restart") => {
                        last_pos = -1.0;
                        let _ = event_tx.send((token, MpvEvent::PlaybackStarted)).await;
                    }
                    Some("end-file") => {
                        last_pos = -1.0;
                        match v.get("reason").and_then(|r| r.as_str()) {
                            Some("eof") => {
                                let _ = event_tx.send((token, MpvEvent::TrackFinished)).await;
                            }
                            Some("error") => {
                                let _ = event_tx
                                    .send((
                                        token,
                                        MpvEvent::LoadFailed(
                                            v["file_error"]
                                                .as_str()
                                                .unwrap_or("Error de audio")
                                                .to_owned(),
                                        ),
                                    ))
                                    .await;
                            }
                            _ => {}
                        }
                        token = 0;
                    }
                    _ => {}
                }
            }
            alive_task.store(false, Ordering::Release);
            let _ = event_tx.send((token, MpvEvent::ProcessExited)).await;
        });

        Ok(engine)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    async fn send_raw(&self, payload: Value) {
        let mut guard = self.writer.lock().await;
        if let Some(w) = guard.as_mut() {
            let line = format!("{payload}\n");
            if w.write_all(line.as_bytes()).await.is_err() {
                self.alive.store(false, Ordering::Release);
            }
        }
    }

    async fn send_batch(&self, payloads: &[Value]) -> bool {
        let mut buf = String::new();
        for p in payloads {
            buf.push_str(&p.to_string());
            buf.push('\n');
        }
        let mut guard = self.writer.lock().await;
        if let Some(w) = guard.as_mut() {
            w.write_all(buf.as_bytes()).await.is_ok()
        } else {
            false
        }
    }

    pub async fn append(&self, url: &str, token: u64) -> bool {
        self.send_batch(&[json!({"command":["loadfile",url,"append"],"request_id":token})])
            .await
    }

    pub async fn clear_upcoming(&self) {
        self.send_raw(json!({"command":["playlist-clear"]})).await;
    }

    pub async fn load_url(&self, url: &str, volume: f64, token: u64) -> bool {
        let v = (volume.clamp(0.0, 1.0) * 100.0).round();
        self.send_batch(&[
            json!({"command": ["set_property", "mute", false]}),
            json!({"command": ["set_property", "volume", v]}),
            json!({"command": ["loadfile", url, "replace"],"request_id":token}),
            json!({"command": ["set_property", "pause", false]}),
        ])
        .await
    }

    pub async fn set_paused(&self, paused: bool) {
        self.send_raw(json!({"command": ["set_property", "pause", paused]}))
            .await;
    }

    pub async fn toggle_pause(&self) {
        self.send_raw(json!({"command": ["cycle", "pause"]})).await;
    }

    pub async fn seek_absolute(&self, secs: f64) {
        self.send_raw(json!({"command": ["seek", secs.max(0.0), "absolute"]}))
            .await;
    }

    pub async fn set_volume(&self, vol: f64) {
        let v = (vol.clamp(0.0, 1.0) * 100.0).round();
        self.send_raw(json!({"command": ["set_property", "volume", v]}))
            .await;
    }

    pub async fn stop(&self) {
        self.send_batch(&[
            json!({"command": ["stop"]}),
            json!({"command": ["set_property", "pause", true]}),
        ])
        .await;
    }

    pub async fn shutdown(&self) {
        self.send_raw(json!({"command": ["quit"]})).await;
        if let Some(mut c) = self.child.lock().await.take() {
            let _ = c.kill().await;
        }
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires mpv with lavfi"]
    async fn consecutive_tracks_keep_their_own_events() {
        let (tx, rx) = async_channel::unbounded();
        let engine = MpvEngine::start(0., tx).await.unwrap();
        let source = "av://lavfi:sine=duration=0.45";
        assert!(engine.load_url(source, 0., 10).await);
        assert!(engine.append(source, 11).await);
        let mut order = vec![];
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while order.len() < 4 {
                let (id, event) = rx.recv().await.unwrap();
                match event {
                    MpvEvent::PlaybackStarted => order.push((id, true)),
                    MpvEvent::TrackFinished => order.push((id, false)),
                    MpvEvent::LoadFailed(msg) => panic!("{msg}"),
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        engine.shutdown().await;
        assert_eq!(order, [(10, true), (10, false), (11, true), (11, false)]);
    }
}
