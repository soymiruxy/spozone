#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod audio;
mod cache;
mod catalog;
mod config;
mod desktop;
mod lyrics;
mod models;
mod theme;
mod tools;
mod ui;

use crate::config::APP_ID;
use gtk4::prelude::*;
use libadwaita as adw;

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn mallopt(param: i32, value: i32) -> i32;
    fn malloc_trim(pad: usize) -> i32;
    fn prctl(option: i32, arg2: usize, arg3: usize, arg4: usize, arg5: usize) -> i32;
}

#[cfg(target_os = "linux")]
const M_TRIM_THRESHOLD: i32 = -1;
#[cfg(target_os = "linux")]
const M_ARENA_MAX: i32 = -8;
#[cfg(target_os = "linux")]
const PR_SET_THP_DISABLE: i32 = 41;

pub fn trim_heap() {
    #[cfg(target_os = "linux")]
    unsafe {
        malloc_trim(0);
    }
}

pub static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main() -> gtk4::glib::ExitCode {
    #[cfg(target_os = "linux")]
    unsafe {
        prctl(PR_SET_THP_DISABLE, 1, 0, 0, 0);
        mallopt(M_ARENA_MAX, 2);
        mallopt(M_TRIM_THRESHOLD, 64 * 1024);
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
        if std::env::var_os("GDK_DISABLE").is_none() {
            std::env::set_var("GDK_DISABLE", "vulkan,gl");
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let share = dir.join("share");
        if share.is_dir() && std::env::var_os("XDG_DATA_DIRS").is_none() {
            unsafe { std::env::set_var("XDG_DATA_DIRS", &share) };
        }
        let schemas = share.join("glib-2.0").join("schemas");
        if schemas.is_dir() && std::env::var_os("GSETTINGS_SCHEMA_DIR").is_none() {
            unsafe { std::env::set_var("GSETTINGS_SCHEMA_DIR", &schemas) };
        }
        let pixbuf_root = dir.join("lib").join("gdk-pixbuf-2.0");
        if let Ok(entries) = std::fs::read_dir(pixbuf_root) {
            for entry in entries.flatten() {
                let ver_dir = entry.path();
                let loaders = ver_dir.join("loaders");
                let cache = ver_dir.join("loaders.cache");
                if loaders.is_dir() && std::env::var_os("GDK_PIXBUF_MODULEDIR").is_none() {
                    unsafe { std::env::set_var("GDK_PIXBUF_MODULEDIR", &loaders) };
                }
                if cache.is_file() && std::env::var_os("GDK_PIXBUF_MODULE_FILE").is_none() {
                    unsafe { std::env::set_var("GDK_PIXBUF_MODULE_FILE", &cache) };
                }
            }
        }
    }

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        gtk4::Window::set_default_icon_name(APP_ID);
        if let Some(win) = app.windows().into_iter().next() {
            win.present();
        } else {
            app::build_ui(app);
        }
    });
    let exit = app.run();
    if RESTART.load(std::sync::atomic::Ordering::SeqCst)
        && let Ok(path) = std::env::current_exe()
    {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let err = std::process::Command::new(path).exec();
            eprintln!("No se pudo volver a abrir Spozone. {err}");
        }
        #[cfg(not(unix))]
        {
            if let Err(err) = std::process::Command::new(path).spawn() {
                eprintln!("No se pudo volver a abrir Spozone. {err}");
            }
        }
    }
    exit
}
