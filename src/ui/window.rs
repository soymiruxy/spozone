use crate::app::{AppCommand, SharedUiState};
use crate::cache::images::ImageCache;
use crate::config::AppConfig;
use crate::ui::player_bar::PlayerBar;
use crate::ui::side_panel::{SidePanel, SidePanelMode};
use crate::ui::sidebar::{Sidebar, SidebarSelection};
use crate::ui::views::{DetailView, HomeView, SearchView};
use async_channel::Sender;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub struct SpozoneWindow {
    pub window: adw::ApplicationWindow,
    toast_overlay: adw::ToastOverlay,
    pub sidebar: Sidebar,
    pub player_bar: PlayerBar,
    pub side_panel: SidePanel,
    pub home_view: HomeView,
    pub search_view: SearchView,
    pub detail_view: DetailView,
    main_stack: gtk4::Stack,
    back_btn: gtk4::Button,
    sidebar_toggle_btn: gtk4::Button,
    quit_allowed: Rc<Cell<bool>>,
    tray_active: Rc<Cell<bool>>,
}

// Agrupa los cambios de tamaño durante un arrastre en una sola escritura.
fn save_size(tx: Sender<AppCommand>) -> impl Fn(AppCommand) {
    let pending = Rc::new(Cell::new(None::<glib::SourceId>));
    move |command| {
        if let Some(id) = pending.take() {
            id.remove();
        }
        let finished = pending.clone();
        let sender = tx.clone();
        pending.set(Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(220),
            move || {
                finished.take();
                let _ = sender.try_send(command);
            },
        )));
    }
}

impl SpozoneWindow {
    pub fn new(
        app: &adw::Application,
        cfg: &AppConfig,
        images: ImageCache,
        shared: SharedUiState,
        cmd_tx: Sender<AppCommand>,
    ) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Spozone")
            .icon_name(crate::config::APP_ID)
            .default_width(1180)
            .default_height(760)
            .build();
        window.add_css_class("spozone-window");

        let quit_allowed = Rc::new(Cell::new(false));
        let tray_active = Rc::new(Cell::new(cfg!(target_os = "linux")));
        let qa = quit_allowed.clone();
        let ta = tray_active.clone();
        let tx_close = cmd_tx.clone();
        window.connect_close_request(move |win| {
            if qa.get() {
                glib::Propagation::Proceed
            } else if ta.get() {
                win.set_visible(false);
                glib::Propagation::Stop
            } else {
                let _ = tx_close.try_send(AppCommand::QuitApp);
                glib::Propagation::Stop
            }
        });

        let sidebar = Sidebar::new(&cfg.profile_name, images.clone(), cmd_tx.clone());

        let center_col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        center_col.add_css_class("spozone-content");
        center_col.set_hexpand(true);
        center_col.set_vexpand(true);

        let topbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        topbar.add_css_class("spozone-topbar");

        let sidebar_toggle_btn = gtk4::Button::from_icon_name("sidebar-show-symbolic");
        sidebar_toggle_btn.add_css_class("spozone-icon-btn");
        sidebar_toggle_btn.add_css_class("active");
        sidebar_toggle_btn.set_tooltip_text(Some("Mostrar / ocultar barra lateral"));
        let tx_sb = cmd_tx.clone();
        sidebar_toggle_btn.connect_clicked(move |_| {
            let _ = tx_sb.send_blocking(AppCommand::ToggleSidebar);
        });

        let back_btn = gtk4::Button::from_icon_name("go-previous-symbolic");
        back_btn.add_css_class("spozone-icon-btn");
        back_btn.set_tooltip_text(Some("Atrás"));
        back_btn.set_sensitive(false);
        let tx_back = cmd_tx.clone();
        back_btn.connect_clicked(move |_| {
            let _ = tx_back.send_blocking(AppCommand::GoBack);
        });

        let search_entry = gtk4::SearchEntry::new();
        search_entry.add_css_class("spozone-search");
        search_entry.set_placeholder_text(Some("Buscar o pegar enlace"));
        search_entry.set_hexpand(true);

        let opacity_btn = gtk4::Button::from_icon_name("weather-clear-night-symbolic");
        opacity_btn.add_css_class("spozone-icon-btn");
        opacity_btn.set_tooltip_text(Some("Alternar translucidez"));
        let tx_op = cmd_tx.clone();
        opacity_btn.connect_clicked(move |_| {
            let _ = tx_op.send_blocking(AppCommand::ToggleTransparency);
        });

        topbar.append(&sidebar_toggle_btn);
        topbar.append(&back_btn);
        topbar.append(&search_entry);
        topbar.append(&opacity_btn);

        let main_stack = gtk4::Stack::new();
        main_stack.set_vexpand(true);
        main_stack.set_hexpand(true);
        main_stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
        main_stack.set_transition_duration(120);

        let home_view = HomeView::new(images.clone(), shared.clone(), cmd_tx.clone());
        let search_view = SearchView::new(images.clone(), shared.clone(), cmd_tx.clone());
        let detail_view = DetailView::new(images.clone(), shared.clone(), cmd_tx.clone());

        main_stack.add_named(&home_view.root, Some("home"));
        main_stack.add_named(&search_view.root, Some("search"));
        main_stack.add_named(&detail_view.root, Some("detail"));
        main_stack.set_visible_child_name("home");

        let sv_c = search_view.clone();
        let tx_s = cmd_tx.clone();
        search_entry.set_search_delay(480);
        let live = sv_c.clone();
        let tx_live = tx_s.clone();
        let entered = Rc::new(RefCell::new(String::new()));
        let skip = entered.clone();
        search_entry.connect_search_changed(move |entry| {
            let text = entry.text();
            let q = text.trim();
            if q == skip.take()
                || q.chars().count() < 3
                || q.contains("://")
                || q.starts_with("spotify:")
            {
                return;
            }
            let mode = live.current_mode();
            if matches!(
                mode,
                crate::models::SearchMode::All
                    | crate::models::SearchMode::Albums
                    | crate::models::SearchMode::Artists
                    | crate::models::SearchMode::Tracks
                    | crate::models::SearchMode::Playlists
            ) {
                let _ = tx_live.try_send(AppCommand::Search {
                    query: q.into(),
                    mode,
                });
            }
        });
        search_entry.connect_activate(move |entry| {
            *entered.borrow_mut() = entry.text().trim().to_string();
            let query = entry.text().trim().to_string();
            if !query.is_empty() {
                let _ = tx_s.send_blocking(AppCommand::Search {
                    query,
                    mode: sv_c.current_mode(),
                });
            }
        });

        center_col.append(&topbar);
        center_col.append(&main_stack);

        let side_panel = SidePanel::new(images, shared, cmd_tx.clone());

        let right_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        right_paned.add_css_class("spozone-paned");
        right_paned.set_wide_handle(true);
        right_paned.set_start_child(Some(&center_col));
        right_paned.set_end_child(Some(&side_panel.root));
        right_paned.set_resize_start_child(true);
        right_paned.set_resize_end_child(false);
        right_paned.set_shrink_start_child(false);
        right_paned.set_shrink_end_child(false);

        let h_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        h_paned.add_css_class("spozone-paned");
        h_paned.set_wide_handle(true);
        h_paned.set_start_child(Some(&sidebar.root));
        h_paned.set_end_child(Some(&right_paned));
        h_paned.set_resize_start_child(false);
        h_paned.set_resize_end_child(true);
        h_paned.set_shrink_start_child(false);
        h_paned.set_shrink_end_child(false);
        h_paned.set_position(cfg.sidebar_width.clamp(185, 420));

        let save_width = save_size(cmd_tx.clone());
        let preferred = Rc::new(Cell::new(cfg.sidebar_width.clamp(185, 420)));
        let restore = preferred.clone();
        h_paned.connect_max_position_notify(move |p| {
            // El panel derecho puede limitar temporalmente el ancho de la biblioteca.
            if p.max_position() >= 185 && p.position() < restore.get() {
                p.set_position(restore.get().min(p.max_position()));
            }
        });
        let sb_vis = sidebar.root.clone();
        h_paned.connect_position_notify(move |p| {
            if !sb_vis.is_visible() {
                return;
            }
            let pos = p.position().clamp(185, 420);
            if pos != p.position() {
                p.set_position(pos);
            }
            if pos >= p.max_position() && pos < preferred.get() {
                return;
            }
            if preferred.replace(pos) != pos {
                save_width(AppCommand::SaveSidebarWidth(pos));
            }
        });

        let player_bar = PlayerBar::new(
            cfg.volume,
            cfg.shuffle,
            cfg.repeat,
            cfg.autoplay,
            cmd_tx.clone(),
        );
        let init_bar_h = cfg.player_bar_height.clamp(72, 180);
        player_bar.set_cover_size((init_bar_h - 28).clamp(46, 124));

        let v_paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
        v_paned.add_css_class("spozone-paned");
        v_paned.add_css_class("spozone-root");
        v_paned.set_wide_handle(true);
        v_paned.set_start_child(Some(&h_paned));
        v_paned.set_end_child(Some(&player_bar.root));
        v_paned.set_resize_start_child(true);
        v_paned.set_resize_end_child(false);
        v_paned.set_shrink_start_child(false);
        v_paned.set_shrink_end_child(false);

        v_paned.connect_map(move |pane| {
            let vp = pane.clone();
            glib::idle_add_local_once(move || {
                let total = vp.height();
                if total > 240 {
                    vp.set_position(total - init_bar_h);
                }
            });
        });

        let pb_c = player_bar.clone();
        let save_height = save_size(cmd_tx);
        let previous = Cell::new(init_bar_h);
        v_paned.connect_position_notify(move |p| {
            let total = p.height();
            if total <= 240 {
                return;
            }
            let bar_h = (total - p.position()).clamp(72, 180);
            let target_pos = total - bar_h;
            if (p.position() - target_pos).abs() > 1 {
                p.set_position(target_pos);
            }
            if previous.replace(bar_h) != bar_h {
                pb_c.set_cover_size((bar_h - 28).clamp(46, 124));
                save_height(AppCommand::SavePlayerBarHeight(bar_h));
            }
        });

        let toast_overlay = adw::ToastOverlay::new();
        if crate::tools::should_show_titlebar() {
            let title_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            title_bar.add_css_class("spozone-titlebar");
            let start_controls = gtk4::WindowControls::new(gtk4::PackType::Start);
            title_bar.append(&start_controls);
            if let Some(tex) = crate::tools::load_logo_texture(18) {
                let logo = gtk4::Image::from_paintable(Some(&tex));
                logo.set_pixel_size(18);
                title_bar.append(&logo);
            }
            let title_lbl = gtk4::Label::new(Some("Spozone"));
            title_lbl.add_css_class("spozone-titlebar-title");
            title_lbl.set_xalign(0.0);
            title_bar.append(&title_lbl);
            let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            title_bar.append(&spacer);
            let end_controls = gtk4::WindowControls::new(gtk4::PackType::End);
            title_bar.append(&end_controls);
            let handle = gtk4::WindowHandle::new();
            handle.set_child(Some(&title_bar));
            let root_col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            root_col.append(&handle);
            root_col.append(&v_paned);
            v_paned.set_vexpand(true);
            toast_overlay.set_child(Some(&root_col));
        } else {
            toast_overlay.set_child(Some(&v_paned));
        }
        window.set_content(Some(&toast_overlay));

        Self {
            window,
            toast_overlay,
            sidebar,
            player_bar,
            side_panel,
            home_view,
            search_view,
            detail_view,
            main_stack,
            back_btn,
            sidebar_toggle_btn,
            quit_allowed,
            tray_active,
        }
    }

    pub fn show_page(&self, name: &str, sel: SidebarSelection) {
        self.main_stack.set_visible_child_name(name);
        self.sidebar.set_active(sel);
    }

    pub fn set_can_go_back(&self, can: bool) {
        self.back_btn.set_sensitive(can);
    }

    pub fn toggle_sidebar(&self) {
        let next = !self.sidebar.root.is_visible();
        self.sidebar.root.set_visible(next);
        if next {
            self.sidebar_toggle_btn.add_css_class("active");
        } else {
            self.sidebar_toggle_btn.remove_css_class("active");
        }
    }

    pub fn set_side_panel(&self, mode: SidePanelMode) {
        self.side_panel.set_mode(mode);
        self.player_bar.set_panel_state(
            mode == SidePanelMode::NowPlaying,
            mode == SidePanelMode::Lyrics,
            mode == SidePanelMode::Queue,
            mode == SidePanelMode::Downloads,
        );
    }

    pub fn refresh_all_lists(&self) {
        self.home_view.refresh_tracks();
        self.search_view.refresh_tracks();
        self.detail_view.refresh_tracks();
    }

    pub fn set_tray_active(&self, active: bool) {
        self.tray_active.set(active);
    }

    pub fn allow_quit_and_close(&self) {
        self.quit_allowed.set(true);
        self.window.close();
    }

    pub fn show_toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(2);
        self.toast_overlay.add_toast(toast);
    }
}
