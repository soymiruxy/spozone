#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audio;
mod cache;
mod catalog;
mod config;
mod desktop;
mod lyrics;
mod models;
mod theme;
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

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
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
