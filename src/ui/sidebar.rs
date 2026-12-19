use crate::app::AppCommand;
use crate::cache::images::ImageCache;
use crate::models::Playlist;
use crate::ui::cover::CoverImage;
use async_channel::Sender;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarSelection {
    Home,
    Search,
    Liked,
    Playlist,
    None,
}

struct PlaylistRow {
    cover: CoverImage,
    name: gtk4::Label,
    count: gtk4::Label,
}

type PlaylistSignature = Vec<(String, String, String, usize)>;

#[derive(Clone)]
pub struct Sidebar {
    pub root: gtk4::Box,
    images: ImageCache,
    cmd_tx: Sender<AppCommand>,
    home_btn: gtk4::Button,
    search_btn: gtk4::Button,
    liked_btn: gtk4::Button,
    playlists_list: gtk4::ListBox,
    playlist_rows: Rc<RefCell<Vec<PlaylistRow>>>,
    last_playlists_sig: Rc<RefCell<PlaylistSignature>>,

    import_status: gtk4::Label,
    import_btn: gtk4::Button,
    csv_btn: gtk4::Button,
}

impl Sidebar {
    pub fn new(initial_profile: &str, images: ImageCache, cmd_tx: Sender<AppCommand>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        root.add_css_class("spozone-sidebar");
        root.set_width_request(185);
        root.set_vexpand(true);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.set_margin_top(14);
        header.set_margin_start(16);
        header.set_margin_end(12);
        header.set_margin_bottom(4);

        if let Some(tex) = crate::tools::load_logo_texture(22) {
            let logo = gtk4::Image::from_paintable(Some(&tex));
            logo.set_pixel_size(22);
            header.append(&logo);
        }
        let brand = gtk4::Label::new(Some("spozone"));
        brand.add_css_class("spozone-brand");
        brand.set_xalign(0.0);
        header.append(&brand);

        let nav_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        nav_box.set_margin_start(10);
        nav_box.set_margin_end(10);

        let home_btn = nav_button_icon("go-home-symbolic", "Inicio");
        let search_btn = nav_button_icon("system-search-symbolic", "Buscar");
        let liked_btn = nav_button_glyph("♥", "Tus me gusta");

        nav_box.append(&home_btn);
        nav_box.append(&search_btn);
        nav_box.append(&liked_btn);

        let pl_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        pl_header.set_margin_top(10);
        pl_header.set_margin_start(16);
        pl_header.set_margin_end(10);

        let section = gtk4::Label::new(Some("Playlists"));
        section.add_css_class("spozone-section-title");
        section.set_hexpand(true);
        section.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        section.set_xalign(0.0);

        let new_pl_btn = gtk4::MenuButton::new();
        new_pl_btn.set_icon_name("list-add-symbolic");
        new_pl_btn.add_css_class("spozone-icon-btn");
        new_pl_btn.set_tooltip_text(Some("Crear playlist"));

        let pop = gtk4::Popover::new();
        pop.add_css_class("spozone-popover");
        let pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        pop_box.set_width_request(220);
        let name_entry = gtk4::Entry::new();
        name_entry.set_placeholder_text(Some("Nombre de la playlist"));
        name_entry.add_css_class("spozone-search");
        let create_btn = gtk4::Button::with_label("Crear playlist");
        create_btn.add_css_class("spozone-accent-btn");
        pop_box.append(&name_entry);
        pop_box.append(&create_btn);
        pop.set_child(Some(&pop_box));
        new_pl_btn.set_popover(Some(&pop));

        let tx_c = cmd_tx.clone();
        let entry_c = name_entry.clone();
        let pop_c = pop.downgrade();
        create_btn.connect_clicked(move |_| {
            let name = entry_c.text().trim().to_string();
            if !name.is_empty() {
                let _ = tx_c.send_blocking(AppCommand::CreatePlaylist(name));
                entry_c.set_text("");
                if let Some(p) = pop_c.upgrade() {
                    p.popdown();
                }
            }
        });

        let tx_c2 = cmd_tx.clone();
        let pop_c2 = pop.downgrade();
        name_entry.connect_activate(move |entry| {
            let name = entry.text().trim().to_string();
            if !name.is_empty() {
                let _ = tx_c2.send_blocking(AppCommand::CreatePlaylist(name));
                entry.set_text("");
                if let Some(p) = pop_c2.upgrade() {
                    p.popdown();
                }
            }
        });

        let import_menu_btn = gtk4::MenuButton::new();
        import_menu_btn.set_icon_name("insert-link-symbolic");
        import_menu_btn.add_css_class("spozone-icon-btn");
        import_menu_btn.set_tooltip_text(Some("Importar música, perfiles o CSV"));

        let imp_pop = gtk4::Popover::new();
        imp_pop.add_css_class("spozone-popover");
        let imp_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        imp_box.set_width_request(310);

        let imp_title = gtk4::Label::new(Some("IMPORTAR MÚSICA"));
        imp_title.add_css_class("spozone-section-title");
        imp_title.set_xalign(0.0);

        let imp_hint = gtk4::Label::new(Some(
            "Pega enlaces públicos de canciones, playlists o perfiles de Spotify, YouTube Music, YouTube, Apple Music, SoundCloud o Deezer.",
        ));
        imp_hint.add_css_class("spozone-muted");
        imp_hint.set_wrap(true);
        imp_hint.set_xalign(0.0);

        let tv = gtk4::TextView::new();
        tv.add_css_class("spozone-textview");
        tv.set_wrap_mode(gtk4::WrapMode::WordChar);
        let tv_scroll = gtk4::ScrolledWindow::new();
        tv_scroll.add_css_class("spozone-text-frame");
        tv_scroll.set_height_request(86);
        tv_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        tv_scroll.set_child(Some(&tv));

        let import_btn = gtk4::Button::with_label("Revisar enlaces");
        import_btn.add_css_class("spozone-accent-btn");

        let import_status = gtk4::Label::new(None);
        import_status.add_css_class("spozone-muted");
        import_status.set_wrap(true);
        import_status.set_xalign(0.0);

        imp_box.append(&imp_title);
        imp_box.append(&imp_hint);
        imp_box.append(&tv_scroll);
        imp_box.append(&import_btn);
        let csv_btn = gtk4::Button::with_label("Elegir archivos CSV…");
        csv_btn.set_tooltip_text(Some(
            "Usa columnas Playlist, Título y Artista, o una columna de enlaces.",
        ));
        let tx = cmd_tx.clone();
        csv_btn.connect_clicked(move |b| {
            let parent = b.root().and_downcast::<gtk4::Window>();
            let dialog = gtk4::FileDialog::builder()
                .title("Elige uno o varios CSV")
                .build();
            let filter = gtk4::FileFilter::new();
            filter.add_suffix("csv");
            filter.set_name(Some("Archivos CSV"));
            dialog.set_default_filter(Some(&filter));
            let tx = tx.clone();
            dialog.open_multiple(
                parent.as_ref(),
                gtk4::gio::Cancellable::NONE,
                move |result| {
                    let Ok(files) = result else { return };
                    let paths = files
                        .iter::<gtk4::gio::File>()
                        .flatten()
                        .filter_map(|f| f.path())
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    let _ = tx.try_send(AppCommand::ImportLinks(String::new(), paths));
                },
            );
        });
        imp_box.append(&csv_btn);
        imp_box.append(&import_status);
        imp_pop.set_child(Some(&imp_box));
        import_menu_btn.set_popover(Some(&imp_pop));

        let tx_imp = cmd_tx.clone();
        let tv_c = tv;
        import_btn.connect_clicked(move |_| {
            let buf = tv_c.buffer();
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            if !text.trim().is_empty() {
                let _ = tx_imp.send_blocking(AppCommand::ImportLinks(text, vec![]));
            }
        });

        pl_header.append(&section);
        pl_header.append(&import_menu_btn);
        pl_header.append(&new_pl_btn);

        let playlists_list = gtk4::ListBox::new();
        playlists_list.add_css_class("spozone-list");
        playlists_list.set_selection_mode(gtk4::SelectionMode::Single);

        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_vexpand(true);
        scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        scroll.set_margin_start(8);
        scroll.set_margin_end(8);
        scroll.set_child(Some(&playlists_list));

        let profile_btn = gtk4::MenuButton::new();
        profile_btn.add_css_class("spozone-nav-btn");
        profile_btn.set_margin_start(10);
        profile_btn.set_margin_end(10);
        profile_btn.set_margin_bottom(10);

        let profile_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let profile_icon = gtk4::Image::from_icon_name("avatar-default-symbolic");
        let current = crate::config::current_profile();
        let display = current
            .map(|n| format!("Perfiles · {n}"))
            .unwrap_or_else(|| "Perfiles".into());
        let profile_label = gtk4::Label::new(Some(&display));
        profile_label.set_xalign(0.0);
        profile_label.set_hexpand(true);
        profile_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        profile_row.append(&profile_icon);
        profile_row.append(&profile_label);
        profile_btn.set_child(Some(&profile_row));

        let prof_pop = gtk4::Popover::new();
        prof_pop.add_css_class("spozone-popover");
        let prof_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        prof_box.set_width_request(250);

        let prof_title = gtk4::Label::new(Some("Perfiles"));
        prof_title.add_css_class("spozone-heading");
        prof_title.set_xalign(0.);
        prof_box.append(&prof_title);
        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        for name in crate::config::profiles() {
            let active = current == Some(name.as_str());
            let btn = gtk4::Button::with_label(&name);
            btn.add_css_class(if active { "spozone-accent-btn" } else { "flat" });
            btn.set_sensitive(!active);
            let tx = cmd_tx.clone();
            let p = prof_pop.downgrade();
            btn.connect_clicked(move |_| {
                let _ = tx.try_send(AppCommand::SwitchProfile(name.clone(), false));
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            list.append(&btn);
        }
        let profiles_scroll = gtk4::ScrolledWindow::builder()
            .propagate_natural_height(true)
            .max_content_height(200)
            .child(&list)
            .build();
        prof_box.append(&profiles_scroll);
        let hint = gtk4::Label::new(Some(if current.is_none() {
            "Ponle un nombre a tu biblioteca actual. Conservarás tus playlists y descargas."
        } else {
            "Los perfiles nuevos empiezan vacíos. Al cambiar de perfil, Spozone se vuelve a abrir."
        }));
        hint.set_wrap(true);
        hint.set_max_width_chars(30);
        hint.set_xalign(0.);
        prof_box.append(&hint);
        let entry = gtk4::Entry::new();
        entry.set_placeholder_text(Some("Nombre del perfil"));
        entry.set_max_length(32);
        if current.is_none() {
            entry.set_text(initial_profile);
        }
        prof_box.append(&entry);
        let save = gtk4::Button::with_label("Crear perfil");
        save.add_css_class("spozone-accent-btn");
        prof_box.append(&save);
        let tx = cmd_tx.clone();
        let p = prof_pop.downgrade();
        let input = entry.downgrade();
        save.connect_clicked(move |_| {
            let Some(input) = input.upgrade() else { return };
            let name = input.text().trim().to_owned();
            if name.is_empty() {
                return;
            }
            let _ = tx.try_send(AppCommand::SwitchProfile(name, true));
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
        });
        entry.connect_activate(move |_| save.emit_clicked());
        prof_pop.set_child(Some(&prof_box));
        profile_btn.set_popover(Some(&prof_pop));

        root.append(&header);
        root.append(&nav_box);
        root.append(&pl_header);
        root.append(&scroll);
        root.append(&profile_btn);

        let signature = Rc::new(RefCell::new(PlaylistSignature::new()));

        let tx_h = cmd_tx.clone();
        home_btn.connect_clicked(move |_| {
            let _ = tx_h.send_blocking(AppCommand::OpenHome);
        });

        let tx_s = cmd_tx.clone();
        search_btn.connect_clicked(move |_| {
            let _ = tx_s.send_blocking(AppCommand::OpenSearch);
        });

        let tx_l = cmd_tx.clone();
        liked_btn.connect_clicked(move |_| {
            let _ = tx_l.send_blocking(AppCommand::OpenLiked);
        });

        let tx_p = cmd_tx.clone();
        let ids_c = signature.clone();
        playlists_list.connect_row_activated(move |_, row| {
            let idx = row.index() as usize;
            if let Some(id) = ids_c.borrow().get(idx).map(|p| p.0.clone()) {
                let _ = tx_p.send_blocking(AppCommand::OpenPlaylist { id, is_local: true });
            }
        });

        let sidebar = Self {
            root,
            images,
            cmd_tx,
            home_btn,
            search_btn,
            liked_btn,
            playlists_list,
            playlist_rows: Default::default(),
            last_playlists_sig: signature,

            import_status,
            import_btn,
            csv_btn,
        };
        sidebar.set_active(SidebarSelection::Home);
        sidebar
    }

    pub fn set_import_status(&self, msg: &str, busy: bool) {
        self.import_btn.set_sensitive(!busy);
        self.csv_btn.set_sensitive(!busy);
        self.import_status.set_text(msg);
    }

    pub fn set_playlists(&self, items: &[Playlist]) {
        let mut sig = self.last_playlists_sig.borrow_mut();
        let mut rows = self.playlist_rows.borrow_mut();
        if sig.len() == items.len() && sig.iter().zip(items).all(|(old, p)| old.0 == p.id) {
            for ((old, row), p) in sig.iter_mut().zip(rows.iter()).zip(items) {
                if old.1 != p.name {
                    row.name.set_text(&p.name);
                    old.1.clone_from(&p.name);
                }
                if old.2 != p.cover {
                    row.cover.set_url(&self.images, &p.cover);
                    old.2.clone_from(&p.cover);
                }
                if old.3 != p.track_count {
                    row.count.set_text(&format!("{} canciones", p.track_count));
                    old.3 = p.track_count;
                }
            }
            return;
        }
        rows.clear();
        sig.clear();
        while let Some(child) = self.playlists_list.first_child() {
            self.playlists_list.remove(&child);
        }

        for pl in items {
            let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row_box.set_valign(gtk4::Align::Center);
            row_box.set_margin_top(2);
            row_box.set_margin_bottom(2);

            let cover = CoverImage::new(32, 64, false);
            cover.set_url(&self.images, &pl.cover);

            let meta = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
            meta.set_hexpand(true);
            meta.set_valign(gtk4::Align::Center);

            let lbl = gtk4::Label::new(Some(&pl.name));
            lbl.set_xalign(0.0);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let count = gtk4::Label::new(Some(&format!("{} canciones", pl.track_count)));
            count.add_css_class("spozone-muted");
            count.set_xalign(0.0);
            count.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            meta.append(&lbl);
            meta.append(&count);

            let more_btn = gtk4::MenuButton::new();
            more_btn.set_icon_name("view-more-symbolic");
            more_btn.add_css_class("spozone-icon-btn");
            more_btn.set_tooltip_text(Some("Opciones de playlist"));

            let pid = pl.id.clone();
            let tx = self.cmd_tx.clone();
            let lists = self.last_playlists_sig.clone();
            more_btn.set_create_popup_func(move |mb| {
                let pop = build_playlist_popover(pid.clone(), tx.clone(), &lists.borrow());
                crate::ui::track_list::attach_menu(mb, &pop);
            });

            row_box.append(&cover.widget);
            row_box.append(&meta);
            row_box.append(&more_btn);
            self.playlists_list.append(&row_box);
            rows.push(PlaylistRow {
                cover,
                name: lbl,
                count,
            });
            sig.push((
                pl.id.clone(),
                pl.name.clone(),
                pl.cover.clone(),
                pl.track_count,
            ));
        }
    }

    pub fn set_active(&self, sel: SidebarSelection) {
        for btn in [&self.home_btn, &self.search_btn, &self.liked_btn] {
            btn.remove_css_class("active");
        }
        match sel {
            SidebarSelection::Home => {
                self.home_btn.add_css_class("active");
                self.playlists_list.unselect_all();
            }
            SidebarSelection::Search => {
                self.search_btn.add_css_class("active");
                self.playlists_list.unselect_all();
            }
            SidebarSelection::Liked => {
                self.liked_btn.add_css_class("active");
                self.playlists_list.unselect_all();
            }
            SidebarSelection::Playlist => {}
            SidebarSelection::None => {
                self.playlists_list.unselect_all();
            }
        }
    }
}

fn build_playlist_popover(
    playlist_id: String,
    cmd_tx: Sender<AppCommand>,
    lists: &PlaylistSignature,
) -> gtk4::Popover {
    let pop = gtk4::Popover::new();
    pop.add_css_class("spozone-popover");

    let box_menu = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    box_menu.set_width_request(210);

    let add_q = menu_btn("Agregar a la cola");
    let p1 = pop.downgrade();
    let tx1 = cmd_tx.clone();
    let id1 = playlist_id.clone();
    add_q.connect_clicked(move |_| {
        let _ = tx1.send_blocking(AppCommand::EnqueuePlaylist {
            id: id1.clone(),
            is_local: true,
        });
        if let Some(p) = p1.upgrade() {
            p.popdown();
        }
    });

    let tx = cmd_tx.clone();
    let id = playlist_id.clone();
    let lists = lists
        .iter()
        .filter(|p| p.0 != id)
        .map(|p| (p.0.clone(), p.1.clone()))
        .collect();
    let next_q = crate::ui::track_list::playlist_picker(
        "Añadir toda la playlist a otra playlist",
        lists,
        &pop,
        move |dest| {
            let _ = tx.try_send(AppCommand::CopyPlaylist {
                source: Some(id.clone()),
                tracks: vec![],
                dest,
            });
        },
    );

    let del_btn = menu_btn("Eliminar playlist");
    del_btn.add_css_class("spozone-danger-btn");
    let p3 = pop.downgrade();
    let cmd_delete = cmd_tx.clone();
    let delete_id = playlist_id.clone();
    del_btn.connect_clicked(move |_| {
        let _ = cmd_delete.send_blocking(AppCommand::DeletePlaylist(delete_id.clone()));
        if let Some(p) = p3.upgrade() {
            p.popdown();
        }
    });

    let edit = menu_btn("Editar playlist");
    let tx = cmd_tx.clone();
    let id = playlist_id.clone();
    let popup = pop.downgrade();
    edit.connect_clicked(move |_| {
        if let Some(p) = popup.upgrade() {
            p.popdown();
        }
        let _ = tx.try_send(AppCommand::EditPlaylist(id.clone()));
    });
    box_menu.append(&edit);
    box_menu.append(&add_q);

    box_menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    box_menu.append(&del_btn);
    box_menu.append(&next_q);

    pop.set_child(Some(&box_menu));
    pop
}

fn menu_btn(label: &str) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("spozone-nav-btn");
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_xalign(0.0);
    btn.set_child(Some(&lbl));
    btn
}

fn nav_button_icon(icon_name: &str, label: &str) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("spozone-nav-btn");
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let icon = gtk4::Image::from_icon_name(icon_name);
    let text = gtk4::Label::new(Some(label));
    text.set_xalign(0.0);
    row.append(&icon);
    row.append(&text);
    btn.set_child(Some(&row));
    btn
}

fn nav_button_glyph(glyph: &str, label: &str) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("spozone-nav-btn");
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let icon = gtk4::Label::new(Some(glyph));
    icon.set_width_chars(2);
    let text = gtk4::Label::new(Some(label));
    text.set_xalign(0.0);
    row.append(&icon);
    row.append(&text);
    btn.set_child(Some(&row));
    btn
}
