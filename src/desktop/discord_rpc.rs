use crate::models::Track;
#[cfg(unix)]
use async_channel::Receiver;
use async_channel::Sender;
#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(unix)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(unix)]
use tokio::net::UnixStream;

#[derive(Debug, Clone)]
pub enum RpcUpdate {
    Playing {
        track: Track,
        position_secs: f64,
        duration_secs: f64,
    },
    Paused {
        track: Track,
    },
    Clear,
    Shutdown,
}

#[cfg(unix)]
pub fn spawn_discord_rpc(enabled: bool, client_id: String) -> Sender<RpcUpdate> {
    let (tx, rx) = async_channel::unbounded::<RpcUpdate>();
    if !enabled || client_id.trim().is_empty() {
        return tx;
    }
    tokio::spawn(run_rpc(client_id, rx));
    tx
}

#[cfg(not(unix))]
pub fn spawn_discord_rpc(_enabled: bool, _client_id: String) -> Sender<RpcUpdate> {
    let (tx, _rx) = async_channel::unbounded::<RpcUpdate>();
    tx
}

#[cfg(unix)]
async fn run_rpc(client_id: String, rx: Receiver<RpcUpdate>) {
    let mut stream: Option<UnixStream> = None;
    let mut nonce: u64 = 0;

    while let Ok(update) = rx.recv().await {
        if matches!(update, RpcUpdate::Shutdown) {
            if let Some(ref mut s) = stream {
                nonce += 1;
                let _ = send_activity(s, None, nonce).await;
            }
            break;
        }

        if stream.is_none() {
            stream = connect_and_handshake(&client_id).await;
        }
        let Some(ref mut s) = stream else {
            continue;
        };

        let activity = match update {
            RpcUpdate::Playing {
                track,
                position_secs,
                duration_secs,
            } => Some(build_activity(&track, Some((position_secs, duration_secs)))),
            RpcUpdate::Paused { track } => Some(build_activity(&track, None)),
            RpcUpdate::Clear => None,
            RpcUpdate::Shutdown => break,
        };

        nonce += 1;
        if send_activity(s, activity.clone(), nonce).await.is_err() {
            stream = connect_and_handshake(&client_id).await;
            if let Some(ref mut s2) = stream {
                nonce += 1;
                let _ = send_activity(s2, activity, nonce).await;
            }
        }
    }
}

#[cfg(unix)]
fn build_activity(track: &Track, timing: Option<(f64, f64)>) -> Value {
    let details = clamp_rpc_str(&track.title, "Spozone");
    let state = match timing {
        Some(_) => clamp_rpc_str(&track.artist, "Artista"),
        None => clamp_rpc_str(&format!("En pausa • {}", track.artist), "En pausa"),
    };

    let spotify_url = build_spotify_search_url(&track.artist, &track.title);
    let large_text = clamp_rpc_str(
        if track.album.trim().is_empty() {
            "Spozone"
        } else {
            &track.album
        },
        "Spozone",
    );

    let mut assets = serde_json::Map::new();
    if !track.cover_large.trim().is_empty() {
        assets.insert("large_image".to_string(), json!(track.cover_large));
    }
    assets.insert("large_text".to_string(), json!(large_text));

    let mut obj = serde_json::Map::new();
    obj.insert("type".to_string(), json!(2));
    obj.insert("status_display_type".to_string(), json!(1));
    obj.insert("details".to_string(), json!(details));
    obj.insert("state".to_string(), json!(state));
    obj.insert("assets".to_string(), Value::Object(assets));
    obj.insert(
        "buttons".to_string(),
        json!([
            {
                "label": "Escuchar en Spotify",
                "url": spotify_url
            }
        ]),
    );

    if let Some((pos, dur)) = timing {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let pos_ms = (pos.max(0.0) * 1000.0).round() as i64;
        let total_secs = if dur > 1.0 {
            dur
        } else {
            track.duration_secs.max(1) as f64
        };
        let dur_ms = (total_secs * 1000.0).round() as i64;
        let start = now_ms - pos_ms;
        let end = start + dur_ms;
        obj.insert(
            "timestamps".to_string(),
            json!({ "start": start, "end": end }),
        );
    }

    Value::Object(obj)
}

#[cfg(unix)]
fn clamp_rpc_str(s: &str, fallback: &str) -> String {
    let trimmed = s.trim();
    let base = if trimmed.chars().count() < 2 {
        fallback
    } else {
        trimmed
    };
    base.chars().take(120).collect()
}

#[cfg(unix)]
fn build_spotify_search_url(artist: &str, title: &str) -> String {
    let raw = format!("{} {}", artist.trim(), title.trim());
    let mut encoded = String::with_capacity(raw.len() * 2);
    for b in raw.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*b as char);
            }
            b' ' => encoded.push_str("%20"),
            _ => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://open.spotify.com/search/{encoded}")
}

#[cfg(unix)]
fn candidate_sockets() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Ok(v) = std::env::var(var)
            && !v.is_empty()
        {
            let p = PathBuf::from(v);
            bases.push(p.clone());
            bases.push(p.join("app").join("com.discordapp.Discord"));
        }
    }
    bases.push(PathBuf::from("/tmp"));

    let mut out = Vec::new();
    for base in bases {
        for i in 0..10 {
            out.push(base.join(format!("discord-ipc-{i}")));
        }
    }
    out
}

#[cfg(unix)]
async fn connect_and_handshake(client_id: &str) -> Option<UnixStream> {
    for path in candidate_sockets() {
        if !path.exists() {
            continue;
        }
        if let Ok(mut stream) = UnixStream::connect(&path).await {
            let payload = json!({ "v": 1, "client_id": client_id });
            if write_frame(&mut stream, 0, &payload).await.is_ok()
                && read_frame(&mut stream).await.is_ok()
            {
                return Some(stream);
            }
        }
    }
    None
}

#[cfg(unix)]
async fn send_activity(
    stream: &mut UnixStream,
    activity: Option<Value>,
    nonce: u64,
) -> Result<(), ()> {
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": activity
        },
        "nonce": nonce.to_string()
    });
    write_frame(stream, 1, &payload).await?;
    let _ = tokio::time::timeout(std::time::Duration::from_millis(500), read_frame(stream)).await;
    Ok(())
}

#[cfg(unix)]
async fn write_frame(stream: &mut UnixStream, opcode: u32, payload: &Value) -> Result<(), ()> {
    let data = payload.to_string();
    let bytes = data.as_bytes();
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    stream.write_all(&header).await.map_err(|_| ())?;
    stream.write_all(bytes).await.map_err(|_| ())?;
    Ok(())
}

#[cfg(unix)]
async fn read_frame(stream: &mut UnixStream) -> Result<Vec<u8>, ()> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).await.map_err(|_| ())?;
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 1024 * 1024 {
        return Err(());
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await.map_err(|_| ())?;
    Ok(buf)
}
