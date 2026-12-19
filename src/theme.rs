use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

pub struct ThemeManager {
    provider: gtk4::CssProvider,
    _monitor: Option<gio::FileMonitor>,
    window_opacity: Rc<Cell<f64>>,
    sidebar_opacity: Rc<Cell<f64>>,
}

impl ThemeManager {
    pub fn init(window_opacity: f64, sidebar_opacity: f64) -> Self {
        let provider = gtk4::CssProvider::new();
        let win_op = Rc::new(Cell::new(window_opacity.clamp(0.35, 1.0)));
        let side_op = Rc::new(Cell::new(sidebar_opacity.clamp(0.35, 1.0)));

        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
            );
        }

        apply_css(&provider, win_op.get(), side_op.get());
        let monitor = watch_gtk_dir(provider.clone(), win_op.clone(), side_op.clone());

        Self {
            provider,
            _monitor: monitor,
            window_opacity: win_op,
            sidebar_opacity: side_op,
        }
    }

    pub fn set_opacity(&self, window_opacity: f64, sidebar_opacity: f64) {
        self.window_opacity.set(window_opacity.clamp(0.35, 1.0));
        self.sidebar_opacity.set(sidebar_opacity.clamp(0.35, 1.0));
        apply_css(
            &self.provider,
            self.window_opacity.get(),
            self.sidebar_opacity.get(),
        );
    }
}

fn dank_colors_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("gtk-4.0")
        .join("dank-colors.css")
}

fn watch_gtk_dir(
    provider: gtk4::CssProvider,
    win_op: Rc<Cell<f64>>,
    side_op: Rc<Cell<f64>>,
) -> Option<gio::FileMonitor> {
    let dir_path = dank_colors_path().parent()?.to_path_buf();
    let dir = gio::File::for_path(dir_path);
    let monitor = dir
        .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .ok()?;
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

    monitor.connect_changed(move |_, file, other_file, _| {
        let touches_dank = [Some(file), other_file].into_iter().flatten().any(|f| {
            f.basename()
                .and_then(|n| n.into_string().ok())
                .is_some_and(|n| n == "dank-colors.css" || n == "gtk.css")
        });
        if !touches_dank {
            return;
        }
        if let Some(id) = pending.borrow_mut().take() {
            id.remove();
        }
        let provider_c = provider.clone();
        let win_c = win_op.clone();
        let side_c = side_op.clone();
        let pending_c = pending.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
            *pending_c.borrow_mut() = None;
            apply_css(&provider_c, win_c.get(), side_c.get());
        });
        *pending.borrow_mut() = Some(id);
    });

    Some(monitor)
}

fn apply_css(provider: &gtk4::CssProvider, window_opacity: f64, sidebar_opacity: f64) {
    let dank_css = fs::read_to_string(dank_colors_path()).unwrap_or_else(|_| {
        "@define-color window_bg_color #000000;
@define-color window_fg_color #e8e8e8;
@define-color sidebar_bg_color #0a0a0a;
@define-color card_bg_color #0a0a0a;
@define-color popover_bg_color #0a0a0a;
@define-color accent_color #b18cff;
@define-color accent_bg_color #b18cff;
@define-color accent_fg_color #000000;
@define-color destructive_bg_color #ff6b6b;"
            .to_string()
    });

    let app_css = format!(
        r#"
window.spozone-window,
window.spozone-window:backdrop {{
    background-color: alpha(@window_bg_color, {win:.2});
    color: @window_fg_color;
    font-family: "Google Sans Flex", "Segoe UI", system-ui, sans-serif;
}}

.spozone-titlebar,
.spozone-titlebar:backdrop {{
    background-color: alpha(@sidebar_bg_color, {bar:.2});
    min-height: 32px;
    padding: 2px 6px 2px 10px;
    border-bottom: 1px solid alpha(@window_fg_color, 0.06);
}}

.spozone-titlebar-title {{
    font-size: 12px;
    font-weight: 600;
    color: alpha(@window_fg_color, 0.88);
    letter-spacing: 0.2px;
}}

.spozone-titlebar windowcontrols {{
    border-spacing: 2px;
}}

.spozone-titlebar windowcontrols button {{
    min-width: 28px;
    min-height: 24px;
    padding: 0;
    margin: 0 1px;
    border-radius: 6px;
    background: transparent;
    color: alpha(@window_fg_color, 0.82);
    box-shadow: none;
}}

.spozone-titlebar windowcontrols button:hover {{
    background-color: alpha(@window_fg_color, 0.12);
    color: @window_fg_color;
}}

.spozone-titlebar windowcontrols button.close:hover {{
    background-color: alpha(@destructive_bg_color, 0.85);
    color: #ffffff;
}}

.spozone-root,
.spozone-root:backdrop,
.spozone-content,
.spozone-content:backdrop,
.spozone-topbar,
.spozone-topbar:backdrop,
scrolledwindow,
scrolledwindow > viewport,
viewport,
toastoverlay,
paned {{
    background-color: transparent;
    background-image: none;
    background: transparent;
}}

paned.spozone-paned > separator {{
    min-width: 5px;
    min-height: 5px;
    background-color: alpha(@window_fg_color, 0.06);
}}

paned.spozone-paned > separator:hover {{
    background-color: alpha(@accent_color, 0.55);
}}

.spozone-sidebar,
.spozone-sidebar:backdrop {{
    background-color: alpha(@sidebar_bg_color, {side:.2});
}}

.spozone-side-panel,
.spozone-side-panel:backdrop {{
    background-color: alpha(@sidebar_bg_color, {side:.2});
}}

.spozone-topbar {{
    padding: 10px 14px 6px 14px;
}}

.spozone-player-bar,
.spozone-player-bar:backdrop {{
    background-color: alpha(@sidebar_bg_color, {bar:.2});
    padding: 8px 14px;
}}

.spozone-card {{
    background-color: alpha(@card_bg_color, 0.72);
    border: 1px solid alpha(@window_fg_color, 0.07);
    border-radius: 12px;
    padding: 10px;
}}

.spozone-card:hover {{
    background-color: alpha(@window_fg_color, 0.08);
    border-color: alpha(@accent_color, 0.35);
}}

.spozone-top-artist {{
    background-color: alpha(@card_bg_color, 0.72);
    border: 1px solid alpha(@accent_color, 0.28);
    border-radius: 14px;
    padding: 10px 14px;
}}

.spozone-top-artist:hover {{
    background-color: alpha(@accent_color, 0.12);
    border-color: @accent_color;
}}

.playlist-editor {{
    background: @window_bg_color;
    color: @window_fg_color;
    font-family: "Adwaita Sans", sans-serif;
}}
.playlist-editor entry, .playlist-editor searchentry,
.playlist-editor button:not(.art-choice):not(.suggested-action) {{
    background: alpha(@window_fg_color,0.09);
    color: @window_fg_color;
    box-shadow: none;
}}
.playlist-editor button.flat:not(.suggested-action) {{ background: transparent; font-weight: 500; }}
.playlist-editor button:not(.art-choice):not(.suggested-action):hover {{
    background: alpha(@window_fg_color,0.16);
}}
.playlist-editor button.toggle:checked {{
    color: @accent_color;
    background: alpha(@accent_color,0.18);
    box-shadow: inset 0 0 0 1px alpha(@accent_color,0.48);
}}
.playlist-editor button.suggested-action {{ background: @accent_bg_color; color: @accent_fg_color; }}
.playlist-editor headerbar {{ background: @window_bg_color; color: @window_fg_color; }}
button.art-choice {{
    background: transparent;
    border-radius: 12px;
    border: 2px solid transparent;
    padding: 2px;
    box-shadow: none;
}}
button.art-choice:hover {{ background: alpha(@window_fg_color,0.14); }}
button.art-choice.chosen {{ border-color: @accent_bg_color; }}
.art-number {{
    border-radius: 12px;
    margin: 4px;
    min-width: 22px;
    min-height: 22px;
    color: @accent_fg_color;
    background: @accent_bg_color;
    font-weight: 700;
}}

.spozone-cover {{
    border-radius: 8px;
    background-color: alpha(@card_bg_color, 0.9);
}}

.spozone-cover-lg {{
    border-radius: 12px;
    background-color: alpha(@card_bg_color, 0.9);
}}

.spozone-avatar {{
    border-radius: 999px;
    background-color: alpha(@card_bg_color, 0.9);
}}

.spozone-brand {{
    font-size: 17px;
    font-weight: 700;
    letter-spacing: 0.4px;
    color: @accent_color;
}}

.spozone-section-title {{
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.8px;
    color: alpha(@window_fg_color, 0.52);
}}

.spozone-heading {{
    font-size: 18px;
    font-weight: 700;
    color: @window_fg_color;
}}

flowbox.home-tabs > flowboxchild {{ padding: 0; background: transparent; }}

.spozone-hero-title {{
    font-size: 26px;
    font-weight: 800;
    color: @window_fg_color;
}}

.spozone-nav-btn {{
    background: transparent;
    border: none;
    border-radius: 999px;
    padding: 7px 12px;
    color: alpha(@window_fg_color, 0.82);
    font-weight: 500;
}}

.spozone-nav-btn:hover {{
    background-color: alpha(@window_fg_color, 0.07);
    color: @window_fg_color;
}}

.spozone-nav-btn.active {{
    background-color: alpha(@accent_color, 0.18);
    color: @accent_color;
    font-weight: 600;
}}

.spozone-accent-btn {{
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    border-radius: 999px;
    font-weight: 700;
    padding: 8px 18px;
    border: none;
}}

.spozone-accent-btn:hover {{
    background-color: shade(@accent_bg_color, 1.08);
}}

.spozone-pill-btn {{
    background-color: alpha(@window_fg_color, 0.07);
    color: alpha(@window_fg_color, 0.85);
    border-radius: 999px;
    border: 1px solid alpha(@window_fg_color, 0.08);
    padding: 5px 13px;
    font-weight: 500;
}}

.spozone-pill-btn:hover {{
    background-color: alpha(@window_fg_color, 0.13);
    color: @window_fg_color;
}}

.spozone-pill-btn.active {{
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    border-color: transparent;
    font-weight: 700;
}}

.spozone-icon-btn {{
    background: transparent;
    border: none;
    border-radius: 999px;
    min-width: 30px;
    min-height: 30px;
    padding: 4px;
    color: alpha(@window_fg_color, 0.78);
}}

.spozone-icon-btn:hover {{
    background-color: alpha(@window_fg_color, 0.10);
    color: @window_fg_color;
}}

.spozone-icon-btn.active {{
    color: @accent_color;
    background-color: alpha(@accent_color, 0.16);
}}

.spozone-heart-btn {{
    background: transparent;
    border: none;
    border-radius: 999px;
    min-width: 30px;
    min-height: 30px;
    padding: 0;
    font-size: 16px;
    color: alpha(@window_fg_color, 0.45);
}}

.spozone-heart-btn:hover {{
    background-color: alpha(@window_fg_color, 0.08);
    color: @window_fg_color;
}}

.spozone-heart-btn.active {{
    color: @accent_color;
}}

.spozone-danger-btn {{
    background-color: alpha(@destructive_bg_color, 0.14);
    color: @destructive_bg_color;
    border-radius: 999px;
    border: none;
    padding: 6px 14px;
    font-weight: 600;
}}

.spozone-danger-btn:hover {{
    background-color: alpha(@destructive_bg_color, 0.25);
}}

.spozone-play-btn {{
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    border-radius: 999px;
    min-width: 38px;
    min-height: 38px;
    padding: 0;
    border: none;
}}

.spozone-play-btn:hover {{
    background-color: shade(@accent_bg_color, 1.08);
}}

.spozone-link-btn {{
    background: transparent;
    border: none;
    padding: 0;
    min-height: 0;
    color: alpha(@window_fg_color, 0.62);
    font-size: 12px;
}}

.spozone-link-btn:hover {{
    color: @accent_color;
}}

.spozone-search {{
    background-color: alpha(@card_bg_color, 0.72);
    border: 1px solid alpha(@window_fg_color, 0.10);
    border-radius: 999px;
    padding: 4px 12px;
    color: @window_fg_color;
    min-height: 32px;
}}

.spozone-search:focus-within {{
    border-color: @accent_color;
}}

textview.spozone-textview,
textview.spozone-textview text {{
    background-color: alpha(@card_bg_color, 0.85);
    color: @window_fg_color;
}}

.spozone-text-frame {{
    border: 1px solid alpha(@window_fg_color, 0.14);
    border-radius: 10px;
    padding: 4px;
    background-color: alpha(@card_bg_color, 0.85);
}}

.spozone-muted {{
    color: alpha(@window_fg_color, 0.56);
    font-size: 12px;
}}

.spozone-playing-text {{
    color: @accent_color;
    font-weight: 700;
}}

.spozone-lyric-line {{
    font-size: 15px;
    font-weight: 500;
    color: alpha(@window_fg_color, 0.44);
    padding: 5px 4px;
}}

.spozone-lyric-active {{
    font-size: 17px;
    font-weight: 700;
    color: @accent_color;
    padding: 6px 4px;
}}

.spozone-drop-target {{
    border-top: 2px solid @accent_color;
    background-color: alpha(@accent_color, 0.12);
}}

scale.spozone-scale trough {{
    min-height: 4px;
    border-radius: 999px;
    background-color: alpha(@window_fg_color, 0.16);
}}

scale.spozone-scale highlight {{
    border-radius: 999px;
    background-color: @accent_color;
}}

scale.spozone-scale slider {{
    min-width: 12px;
    min-height: 12px;
    margin: -4px;
    border-radius: 999px;
    background-color: @window_fg_color;
}}

listview.spozone-tracks,
listview.spozone-tracks:backdrop,
listview.spozone-tracks row,
gridview.spozone-grid,
gridview.spozone-grid:backdrop,
gridview.spozone-grid child,
listbox,
listbox:backdrop,
listbox.spozone-list,
listbox.spozone-list:backdrop,
listbox.spozone-list row,
listbox.spozone-list row:backdrop {{
    background-color: transparent;
    background-image: none;
    background: transparent;
}}

listview.spozone-tracks {{
    padding-top: 4px;
}}

listview.spozone-tracks row {{
    border-radius: 10px;
    padding: 4px 8px;
}}

listview.spozone-tracks row:hover {{
    background-color: alpha(@window_fg_color, 0.06);
}}

listview.spozone-tracks row:selected {{
    background-color: alpha(@accent_color, 0.14);
}}

listbox.spozone-list row {{
    border-radius: 10px;
    padding: 3px 6px;
}}

listbox.spozone-list row:hover {{
    background-color: alpha(@window_fg_color, 0.07);
}}

listbox.spozone-list row:selected {{
    background-color: alpha(@accent_color, 0.18);
    color: @accent_color;
}}

popover.spozone-popover contents {{
    background-color: alpha(@popover_bg_color, 0.96);
    border: 1px solid alpha(@window_fg_color, 0.12);
    border-radius: 12px;
    padding: 8px;
}}

menubutton.spozone-icon-btn {{
    min-width: 0; min-height: 0; padding: 0;
}}
menubutton.spozone-icon-btn > button {{
    background: transparent; border: none; box-shadow: none;
    min-width: 30px; min-height: 30px; padding: 4px;
    color: inherit; border-radius: 999px;
}}
menubutton.spozone-submenu > button,
.spozone-menu-item {{
    background: transparent;
    border: none;
    border-radius: 8px;
    padding: 5px 10px;
    min-height: 24px;
    font-size: 13px;
    font-weight: 500;
    color: alpha(@window_fg_color, 0.86);
}}

menubutton.spozone-submenu > button:hover,
menubutton.spozone-submenu > button:checked,
.spozone-menu-item:hover {{
    background-color: alpha(@window_fg_color, 0.08);
    color: @window_fg_color;
}}

.spozone-menu-item.spozone-danger-btn {{
    background-color: alpha(@destructive_bg_color, 0.14);
    color: @destructive_bg_color;
    border-radius: 8px;
    padding: 5px 10px;
    min-height: 24px;
    font-weight: 600;
}}

.spozone-menu-item.spozone-danger-btn:hover {{
    background-color: alpha(@destructive_bg_color, 0.25);
}}

.compact-picker > button.spozone-menu-item,
.compact-picker > menubutton.spozone-submenu > button {{
    min-height: 20px;
    padding: 2px 10px;
}}

entry.spozone-mini-search {{
    background-color: alpha(@card_bg_color, 0.72);
    border: 1px solid alpha(@window_fg_color, 0.12);
    border-radius: 8px;
    padding: 2px 8px;
    min-height: 26px;
    font-size: 12px;
    color: @window_fg_color;
}}

entry.spozone-mini-search:focus-within {{
    border-color: @accent_color;
}}

.spozone-share-box {{
    background-color: alpha(@window_fg_color, 0.04);
    border: 1px solid alpha(@window_fg_color, 0.08);
    border-radius: 8px;
    padding: 3px;
}}

.spozone-dl-badge {{
    color: @accent_color;
    opacity: 0.92;
}}

.spozone-dl-count {{
    font-size: 11px;
    font-weight: 700;
    color: @accent_color;
}}

.spozone-mini-pill {{
    background-color: alpha(@window_fg_color, 0.07);
    color: alpha(@window_fg_color, 0.85);
    border-radius: 999px;
    border: 1px solid alpha(@window_fg_color, 0.10);
    padding: 3px 6px;
    min-height: 22px;
    font-size: 11px;
    font-weight: 600;
}}

.spozone-mini-pill.active {{
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    border-color: transparent;
}}

.downloads-panel {{
    font-family: "Adwaita Sans", "Inter", sans-serif;
    font-size: 13px;
}}
.downloads-panel .download-title {{
    font-weight: 600;
    font-size: 14px;
}}
button.download-remove, button.download-clear {{
    background: transparent;
    color: alpha(@window_fg_color, 0.68);
    box-shadow: none;
    border: none;
    border-radius: 16px;
    min-height: 28px;
    min-width: 28px;
    padding: 0;
}}
button.download-clear {{ padding: 0 9px; font-size: 12px; font-weight: 500; }}
button.download-remove:hover, button.download-clear:hover {{
    background: alpha(@window_fg_color, 0.09);
    color: @window_fg_color;
}}
button.download-tab {{
    background: transparent;
    box-shadow: none;
    border: none;
    border-bottom: 2px solid alpha(currentColor, 0.16);
    border-radius: 8px 8px 0 0;
    padding: 6px 2px;
    font-size: 12px;
}}
button.download-tab:hover, button.download-tab:checked {{
    background: alpha(@window_fg_color, 0.07);
}}
button.download-tab.waiting {{ color: #ffa960; }}
button.download-tab.ready {{ color: #91baff; }}
button.download-tab.failed {{ color: #ff86b6; }}
button.download-tab:checked {{ border-bottom-color: currentColor; }}
button.download-tab .download-count {{ font-weight: 500; font-size: 13px; }}
listview.spozone-tracks.download-list row {{ padding: 9px 5px; border-radius: 0; }}

progressbar.spozone-dl-bar trough {{
    min-height: 4px;
    border-radius: 999px;
    background-color: alpha(@window_fg_color, 0.14);
}}

progressbar.spozone-dl-bar progress {{
    min-height: 4px;
    border-radius: 999px;
    background-color: @accent_color;
}}
"#,
        win = window_opacity,
        side = sidebar_opacity,
        bar = (sidebar_opacity + 0.08).min(0.95),
    );

    provider.load_from_string(&format!("{dank_css}\n{app_css}"));
}
