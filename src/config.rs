use crate::models::{DownloadFormat, DownloadQuality, RepeatMode, Track};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const APP_ID: &str = "dev.spozone.app";
pub const DEFAULT_DISCORD_CLIENT_ID: &str = "677226551607033903";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub profile_name: String,
    pub window_opacity: f64,
    pub sidebar_opacity: f64,
    pub sidebar_width: i32,
    pub player_bar_height: i32,
    pub volume: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub autoplay: bool,
    pub discord_rpc: bool,
    pub discord_client_id: String,
    pub download_format: DownloadFormat,
    pub download_quality: DownloadQuality,
    pub last_track: Option<Track>,
    pub last_position: f64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            profile_name: String::new(),
            window_opacity: 0.82,
            sidebar_opacity: 0.72,
            sidebar_width: 236,
            player_bar_height: 82,
            volume: 0.8,
            shuffle: false,
            repeat: RepeatMode::Off,
            autoplay: true,
            discord_rpc: true,
            discord_client_id: DEFAULT_DISCORD_CLIENT_ID.to_string(),
            download_format: DownloadFormat::Mp3,
            download_quality: DownloadQuality::High,
            last_track: None,
            last_position: 0.0,
        }
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn app_root_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(profile_dir) = exe.parent()
    {
        if matches!(
            profile_dir.file_name().and_then(|n| n.to_str()),
            Some("release" | "debug")
        ) && let Some(target_dir) = profile_dir.parent()
            && target_dir.file_name().and_then(|n| n.to_str()) == Some("target")
            && let Some(root) = target_dir.parent()
        {
            return root.to_path_buf();
        }
        if profile_dir.join("datos").is_dir() {
            return profile_dir.to_path_buf();
        }
    }
    let dir = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("spozone");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn music_dir() -> PathBuf {
    let dir = profile_dir().join("musica");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn sanitize_folder_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_space = true;
    for ch in name.chars() {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            || ch.is_control()
            || ch.is_whitespace()
        {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    let trimmed = out.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "Playlist".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub fn ensure_playlist_folder(name: &str) -> PathBuf {
    let dir = music_dir().join(sanitize_folder_name(name));
    let _ = fs::create_dir_all(&dir);
    dir
}

fn datos_dir() -> PathBuf {
    profile_dir().join("datos")
}

pub fn config_dir() -> PathBuf {
    let dir = datos_dir().join("config");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn data_dir() -> PathBuf {
    let dir = datos_dir().join("data");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn cache_dir() -> PathBuf {
    let dir = datos_dir().join("cache");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn load_config() -> AppConfig {
    let path = config_dir().join("config.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_dir().join("config.json");
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = serde_json::to_vec_pretty(cfg)
        .map_err(std::io::Error::other)
        .and_then(|data| fs::write(&temp, data))
        .and_then(|_| fs::rename(&temp, &path));
    if let Err(e) = result {
        let _ = fs::remove_file(temp);
        eprintln!("No se pudo guardar la configuración de Spozone: {e}");
    }
}

fn selected_profile(root: &std::path::Path) -> Option<String> {
    let name = fs::read_to_string(root.join("perfil-activo")).ok()?;
    (safe_name(&name) && root.join("perfiles").join(&name).join("datos").is_dir()).then_some(name)
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 96
        && sanitize_folder_name(name) == name
}

pub fn current_profile() -> Option<&'static str> {
    static ACTIVE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ACTIVE
        .get_or_init(|| selected_profile(&app_root_dir()))
        .as_deref()
}

fn profile_dir() -> PathBuf {
    let root = app_root_dir();
    match current_profile() {
        Some(name) => root.join("perfiles").join(name),
        None => root,
    }
}

pub fn profiles() -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(app_root_dir().join("perfiles"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.path().join("datos").is_dir())
        .filter_map(|d| d.file_name().into_string().ok())
        .filter(|n| safe_name(n))
        .collect();
    names.sort();
    names
}

pub fn switch_profile(root: &std::path::Path, name: &str, create: bool) -> Result<(), String> {
    if !safe_name(name) {
        return Err("Elige un nombre corto sin barras ni símbolos especiales.".into());
    }
    let base = root.join("perfiles");
    let dest = base.join(name);
    let io = |e: std::io::Error| e.to_string();
    if create {
        fs::create_dir_all(&base).map_err(io)?;
        if dest.exists() {
            return Err("Ya hay un perfil con ese nombre.".into());
        }
        let tmp = tempfile::tempdir_in(&base).map_err(io)?;
        let first = !root.join("perfil-activo").exists();
        for sub in ["datos", "musica"] {
            let path = tmp.path().join(sub);
            if first {
                fs::create_dir_all(root.join(sub)).map_err(io)?;
                #[cfg(unix)]
                std::os::unix::fs::symlink(root.join(sub), path).map_err(io)?;
                #[cfg(windows)]
                std::os::windows::fs::symlink_dir(root.join(sub), path).map_err(io)?;
            } else {
                fs::create_dir(path).map_err(io)?;
            }
        }
        fs::rename(tmp.path(), &dest).map_err(io)?;
    } else if !dest.join("datos").is_dir() {
        return Err("No se encuentra ese perfil.".into());
    }
    use std::io::Write;
    let mut active = tempfile::NamedTempFile::new_in(root).map_err(io)?;
    active.write_all(name.as_bytes()).map_err(io)?;
    active
        .persist(root.join("perfil-activo"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_preserve_the_first_library() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("datos")).unwrap();
        fs::write(root.join("datos/test"), "miru").unwrap();
        switch_profile(root, "miru", true).unwrap();
        assert_eq!(
            fs::read(root.join("perfiles/miru/datos/test")).unwrap(),
            b"miru"
        );
        switch_profile(root, "otro", true).unwrap();
        assert!(!root.join("perfiles/otro/datos/test").exists());
        assert!(switch_profile(root, "../bad", true).is_err());
        assert!(switch_profile(root, "miru", true).is_err());
        switch_profile(root, "miru", false).unwrap();
        assert_eq!(selected_profile(root).as_deref(), Some("miru"));
    }
}
