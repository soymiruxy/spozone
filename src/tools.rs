use gtk4::gdk;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::gio;
use std::path::PathBuf;
use tokio::process::Command;

const LOGO_SVG: &[u8] = include_bytes!("../assets/dev.spozone.app.svg");

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn should_show_titlebar() -> bool {
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        if [
            "NIRI_SOCKET",
            "HYPRLAND_INSTANCE_SIGNATURE",
            "SWAYSOCK",
            "I3SOCK",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some())
        {
            return false;
        }
        let tiling = [
            "niri",
            "hyprland",
            "sway",
            "i3",
            "bspwm",
            "dwm",
            "river",
            "qtile",
            "awesome",
            "xmonad",
            "herbstluftwm",
            "leftwm",
            "spectrwm",
            "mangowc",
        ];
        for key in [
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_DESKTOP",
            "DESKTOP_SESSION",
        ] {
            if let Ok(val) = std::env::var(key) {
                let lower = val.to_lowercase();
                if lower
                    .split([':', ';', '-', '_', ' ', '/'])
                    .any(|tok| tiling.contains(&tok))
                {
                    return false;
                }
            }
        }
        true
    }
}

pub fn load_logo_texture(size: i32) -> Option<gdk::Texture> {
    let bytes = gtk4::glib::Bytes::from_static(LOGO_SVG);
    let stream = gio::MemoryInputStream::from_bytes(&bytes);
    let pixbuf =
        Pixbuf::from_stream_at_scale(&stream, size, size, true, gio::Cancellable::NONE).ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

pub fn command(tool: &str) -> Command {
    let resolved = resolve_tool(tool);
    #[cfg(windows)]
    {
        let mut cmd = Command::new(resolved);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new(resolved)
    }
}

fn resolve_tool(tool: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let candidates: &[&str] = match tool {
            "python3" => &["python3.exe", "python.exe"],
            "yt-dlp" => &["yt-dlp.exe"],
            "ffmpeg" => &["ffmpeg.exe"],
            "mpv" => &["mpv.exe"],
            other => {
                return PathBuf::from(other);
            }
        };
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let tools = dir.join("tools");
            if tool == "python3" {
                let bundled_py = tools.join("python").join("python.exe");
                if is_usable_file(&bundled_py) {
                    return bundled_py;
                }
            }
            for name in candidates {
                let p = tools.join(name);
                if is_usable_file(&p) {
                    return p;
                }
            }
        }
        // Check standard system and per-user install directories (e.g. WinGet shinchiro.mpv installs to Program Files\MPV Player).
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(env_key) {
                let root = PathBuf::from(base);
                if let Some(found) = find_in_known_dirs(&root, tool, candidates) {
                    return found;
                }
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local_path = PathBuf::from(local);
            let programs = local_path.join("Programs");
            if let Some(found) = find_in_known_dirs(&programs, tool, candidates) {
                return found;
            }
            let links = local_path.join("Microsoft").join("WinGet").join("Links");
            for name in candidates {
                let p = links.join(name);
                if is_usable_file(&p) {
                    return p;
                }
            }
            let pkgs = local_path.join("Microsoft").join("WinGet").join("Packages");
            if let Some(found) = find_in_subdirs(&pkgs, candidates, 4) {
                return found;
            }
        }
        if let Some(drive) = std::env::var_os("SystemDrive") {
            let root = PathBuf::from(format!("{}\\", drive.to_string_lossy().trim_end_matches('\\')));
            if let Some(found) = find_in_known_dirs(&root, tool, candidates) {
                return found;
            }
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in candidates {
                    let p = dir.join(name);
                    if is_usable_file(&p) {
                        return p;
                    }
                }
            }
        }
        PathBuf::from(candidates[0])
    }
    #[cfg(not(windows))]
    {
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let p = dir.join("tools").join(tool);
            if p.is_file() {
                return p;
            }
        }
        if let Some(home) = dirs::home_dir() {
            let p = home.join(".local").join("bin").join(tool);
            if p.is_file() {
                return p;
            }
        }
        let sys_tools = Path::new("/usr/lib/spozone/tools").join(tool);
        if sys_tools.is_file() {
            return sys_tools;
        }
        PathBuf::from(tool)
    }
}

use std::path::Path;

#[cfg(windows)]
fn find_in_known_dirs(root: &Path, tool: &str, candidates: &[&str]) -> Option<PathBuf> {
    let subdirs: &[&str] = match tool {
        "mpv" => &["MPV Player", "mpv", r"mpv\bin"],
        "ffmpeg" => &[r"ffmpeg\bin", "ffmpeg", r"Gyan\FFmpeg\bin"],
        "yt-dlp" => &["yt-dlp"],
        "python3" => &["Python"],
        _ => &[],
    };
    for sub in subdirs {
        let dir = root.join(sub);
        if !dir.is_dir() {
            continue;
        }
        for name in candidates {
            let p = dir.join(name);
            if is_usable_file(&p) {
                return Some(p);
            }
        }
        if tool == "python3"
            && let Some(found) = find_in_subdirs(&dir, candidates, 2)
        {
            return Some(found);
        }
    }
    None
}

#[cfg(windows)]
fn is_usable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let lower = path.to_string_lossy().to_lowercase();
    if lower.contains("windowsapps") && lower.contains("python") {
        return false;
    }
    true
}

#[cfg(windows)]
fn find_in_subdirs(root: &Path, names: &[&str], depth: u8) -> Option<PathBuf> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(root).ok()?;
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(fname) = path.file_name().and_then(|n| n.to_str())
                && names.iter().any(|c| c.eq_ignore_ascii_case(fname))
                && is_usable_file(&path)
            {
                return Some(path);
            }
        } else if path.is_dir() {
            dirs.push(path);
        }
    }
    for dir in dirs {
        if let Some(found) = find_in_subdirs(&dir, names, depth - 1) {
            return Some(found);
        }
    }
    None
}
