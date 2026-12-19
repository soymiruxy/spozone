use crate::app::{AppCommand, SharedUiState};
use crate::cache::images::ImageCache;
use crate::models::{
    AlbumDetail, Artist, ArtistDetail, HomeData, PlaylistDetail, SearchMode, SearchResult, Track,
};
use crate::ui::cover::CoverImage;
use crate::ui::media_grid::{MediaCard, MediaGrid};
use crate::ui::track_list::TrackList;
use async_channel::Sender;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub struct HomeView {
    pub root: gtk4::Box,
    tracks_list: TrackList,
    albums_grid: MediaGrid,
    artists_grid: MediaGrid,
    status_lbl: gtk4::Label,
}

impl HomeView {
    pub fn new(images: ImageCache, shared: SharedUiState, cmd_tx: Sender<AppCommand>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        root.set_margin_top(12);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.set_margin_bottom(8);
        root.set_vexpand(true);

        let header = gtk4::FlowBox::new();
        header.set_selection_mode(gtk4::SelectionMode::None);
        header.set_min_children_per_line(1);
        header.set_max_children_per_line(2);
        header.set_column_spacing(10);
        header.set_row_spacing(6);
        header.add_css_class("home-tabs");
        let title = gtk4::Label::new(Some("Tendencias"));
        title.add_css_class("spozone-hero-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);

        let tracks_tab = pill_btn("Canciones", true);
        let albums_tab = pill_btn("Álbumes", false);
        let artists_tab = pill_btn("Artistas", false);

        header.append(&title);
        let filters = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        filters.append(&tracks_tab);
        filters.append(&albums_tab);
        filters.append(&artists_tab);
        header.append(&filters);
        for n in 0..2 {
            if let Some(child) = header.child_at_index(n) {
                child.set_focusable(false);
            }
        }

        let status_lbl = gtk4::Label::new(Some("Cargando catálogo..."));
        status_lbl.add_css_class("spozone-muted");
        status_lbl.set_xalign(0.0);
        status_lbl.set_wrap(true);
        status_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        status_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        status_lbl.set_lines(2);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);

        let tracks_list = TrackList::new(images.clone(), shared, cmd_tx.clone());
        stack.add_named(&scrolled(&tracks_list.widget), Some("tracks"));

        let albums_grid = MediaGrid::new(images.clone(), false, cmd_tx.clone());
        stack.add_named(&scrolled(&albums_grid.widget), Some("albums"));

        let artists_grid = MediaGrid::new(images, true, cmd_tx);
        stack.add_named(&scrolled(&artists_grid.widget), Some("artists"));

        let tabs = [tracks_tab.clone(), albums_tab.clone(), artists_tab.clone()];
        wire_tab(&tracks_tab, "tracks", &stack, &tabs);
        wire_tab(&albums_tab, "albums", &stack, &tabs);
        wire_tab(&artists_tab, "artists", &stack, &tabs);

        root.append(&header);
        root.append(&status_lbl);
        root.append(&stack);

        Self {
            root,
            tracks_list,
            albums_grid,
            artists_grid,
            status_lbl,
        }
    }

    pub fn set_data(&self, data: HomeData) {
        self.status_lbl.set_visible(false);
        self.tracks_list.set_tracks(data.tracks, None);
        self.albums_grid
            .set_cards(data.albums.into_iter().map(MediaCard::Album).collect());
        self.artists_grid
            .set_cards(data.artists.into_iter().map(MediaCard::Artist).collect());
    }

    pub fn set_error(&self, msg: &str) {
        self.status_lbl.set_visible(true);
        self.status_lbl.set_text(msg);
    }

    pub fn refresh_tracks(&self) {
        self.tracks_list.refresh();
    }
}

#[derive(Clone)]
pub struct SearchView {
    pub root: gtk4::Box,
    mode: Rc<Cell<SearchMode>>,
    last_query: Rc<RefCell<String>>,
    status_lbl: gtk4::Label,
    top_artist_btn: gtk4::Button,
    album_strip: gtk4::Box,
    album_scroll: gtk4::ScrolledWindow,
    spotify: gtk4::LinkButton,
    tx: Sender<AppCommand>,
    top_artist_cover: CoverImage,
    top_artist_name: gtk4::Label,
    top_artist_sub: gtk4::Label,
    top_artist_id: Rc<RefCell<Option<String>>>,
    stack: gtk4::Stack,
    tracks_list: TrackList,
    albums_grid: MediaGrid,
    artists_grid: MediaGrid,
    playlists_grid: MediaGrid,
    tabs: Vec<(SearchMode, gtk4::Button)>,
}

impl SearchView {
    pub fn new(images: ImageCache, shared: SharedUiState, cmd_tx: Sender<AppCommand>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        root.set_margin_top(12);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.set_margin_bottom(8);
        root.set_vexpand(true);

        let mode = Rc::new(Cell::new(SearchMode::All));
        let last_query = Rc::new(RefCell::new(String::new()));
        let top_artist_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let defs = [
            (SearchMode::All, "Todo"),
            (SearchMode::Tracks, "Canciones"),
            (SearchMode::Albums, "Álbumes"),
            (SearchMode::Artists, "Artistas"),
            (SearchMode::Playlists, "Playlists"),
            (SearchMode::Lyrics, "Por letra"),
            (SearchMode::Apple, "Apple Music"),
            (SearchMode::YouTube, "YouTube"),
            (SearchMode::SoundCloud, "SoundCloud"),
            (SearchMode::Spotify, "Spotify"),
        ];

        let sources = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut tabs = Vec::new();
        for (m, label) in defs {
            let btn = pill_btn(label, m == SearchMode::All);
            if matches!(
                m,
                SearchMode::Apple
                    | SearchMode::YouTube
                    | SearchMode::Spotify
                    | SearchMode::SoundCloud
            ) {
                sources.append(&btn);
            } else {
                bar.append(&btn);
            }
            tabs.push((m, btn));
        }

        let status_lbl = gtk4::Label::new(Some(
            "Busca por título, artista o álbum. También puedes pegar un enlace de música.",
        ));
        status_lbl.add_css_class("spozone-muted");
        status_lbl.set_xalign(0.0);
        status_lbl.set_wrap(true);
        status_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        status_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        status_lbl.set_lines(2);

        let top_artist_btn = gtk4::Button::new();
        top_artist_btn.add_css_class("spozone-top-artist");
        top_artist_btn.set_visible(false);

        let ta_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        let top_artist_cover = CoverImage::new(56, 112, true);
        let ta_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        ta_col.set_valign(gtk4::Align::Center);
        ta_col.set_hexpand(true);

        let ta_badge = gtk4::Label::new(Some("ARTISTA DESTACADO"));
        ta_badge.add_css_class("spozone-section-title");
        ta_badge.set_xalign(0.0);

        let top_artist_name = gtk4::Label::new(None);
        top_artist_name.add_css_class("spozone-heading");
        top_artist_name.set_xalign(0.0);
        top_artist_name.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let top_artist_sub = gtk4::Label::new(None);
        top_artist_sub.add_css_class("spozone-muted");
        top_artist_sub.set_xalign(0.0);
        top_artist_sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        ta_col.append(&ta_badge);
        ta_col.append(&top_artist_name);
        ta_col.append(&top_artist_sub);
        ta_row.append(&top_artist_cover.widget);
        ta_row.append(&ta_col);
        top_artist_btn.set_child(Some(&ta_row));

        let ta_id = top_artist_id.clone();
        let tx_ta = cmd_tx.clone();
        top_artist_btn.connect_clicked(move |_| {
            if let Some(id) = ta_id.borrow().clone() {
                let _ = tx_ta.send_blocking(AppCommand::OpenArtist(id));
            }
        });

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);

        let tracks_list = TrackList::new(images.clone(), shared, cmd_tx.clone());
        stack.add_named(&scrolled(&tracks_list.widget), Some("tracks"));

        let albums_grid = MediaGrid::new(images.clone(), false, cmd_tx.clone());
        stack.add_named(&scrolled(&albums_grid.widget), Some("albums"));

        let artists_grid = MediaGrid::new(images.clone(), true, cmd_tx.clone());
        stack.add_named(&scrolled(&artists_grid.widget), Some("artists"));

        let playlists_grid = MediaGrid::new(images, false, cmd_tx.clone());
        stack.add_named(&scrolled(&playlists_grid.widget), Some("playlists"));

        for (m, btn) in &tabs {
            let m = *m;
            let mode_c = mode.clone();
            let q_c = last_query.clone();
            let tx_c = cmd_tx.clone();
            let tabs_c: Vec<_> = tabs.iter().map(|(m, b)| (*m, b.downgrade())).collect();
            let st_c = status_lbl.clone();
            let ta_b = top_artist_btn.clone();
            btn.connect_clicked(move |_| {
                mode_c.set(m);
                for (tm, b) in &tabs_c {let Some(b)=b.upgrade() else{continue};
                    if *tm == m {
                        b.add_css_class("active");
                    } else {
                        b.remove_css_class("active");
                    }
                }
                let q = q_c.borrow().clone();
                if q.trim().is_empty() {
                    ta_b.set_visible(false);
                    st_c.set_visible(true);
                    st_c.set_text(if m == SearchMode::Lyrics {
                        "Escribe un fragmento de la letra de una canción en la barra superior y pulsa Enter."
                    } else {
                        "Escribe en la barra superior y pulsa Enter para buscar."
                    });
                } else {
                    let _ = tx_c.send_blocking(AppCommand::Search { query: q, mode: m });
                }
            });
        }

        for row in [&bar, &sources] {
            let sc = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Automatic)
                .vscrollbar_policy(gtk4::PolicyType::Never)
                .child(row)
                .build();
            root.append(&sc);
        }
        let spotify =
            gtk4::LinkButton::with_label("https://open.spotify.com", "Buscar en Spotify ↗");
        spotify.set_halign(gtk4::Align::Start);
        spotify.set_visible(false);
        root.append(&spotify);
        root.append(&status_lbl);
        root.append(&top_artist_btn);
        let album_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let album_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .child(&album_strip)
            .visible(false)
            .build();
        root.append(&album_scroll);
        root.append(&stack);

        Self {
            root,
            mode,
            last_query,
            status_lbl,
            top_artist_btn,
            album_strip,
            album_scroll,
            spotify,
            tx: cmd_tx,
            top_artist_cover,
            top_artist_name,
            top_artist_sub,
            top_artist_id,
            stack,
            tracks_list,
            albums_grid,
            artists_grid,
            playlists_grid,
            tabs,
        }
    }

    pub fn current_mode(&self) -> SearchMode {
        self.mode.get()
    }

    pub fn set_loading(&self, query: &str, mode: SearchMode) {
        self.album_scroll.set_visible(false);
        self.spotify.set_visible(mode == SearchMode::Spotify);
        let enc: String = reqwest::Url::parse("https://open.spotify.com/search/")
            .map(|mut u| {
                u.path_segments_mut().unwrap().pop_if_empty().push(query);
                u.to_string()
            })
            .unwrap_or_default();
        self.spotify.set_uri(&enc);
        self.stack.set_visible(false);
        *self.last_query.borrow_mut() = query.to_string();
        self.mode.set(mode);
        for (tm, b) in &self.tabs {
            if *tm == mode {
                b.add_css_class("active");
            } else {
                b.remove_css_class("active");
            }
        }
        self.top_artist_btn.set_visible(false);
        self.status_lbl.set_visible(true);
        self.status_lbl.set_text(if mode == SearchMode::Lyrics {
            "Buscando por letra…"
        } else {
            "Buscando…"
        });
    }

    pub fn set_results(&self, images: &ImageCache, res: SearchResult) {
        self.top_artist_btn.set_visible(false);
        self.albums_grid.set_cards(Vec::new());
        self.artists_grid.set_cards(Vec::new());
        self.playlists_grid.set_cards(Vec::new());
        self.stack.set_visible(true);
        while let Some(child) = self.album_strip.first_child() {
            self.album_strip.remove(&child);
        }
        let res = if let SearchResult::All {
            top_artist,
            tracks,
            albums,
        } = res
        {
            self.album_scroll.set_visible(!albums.is_empty());
            self.album_scroll.hadjustment().set_value(0.);
            for album in albums {
                let card = gtk4::Button::new();
                card.add_css_class("spozone-card");
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                let img = CoverImage::new(46, 92, false);
                img.set_url(images, &album.cover);
                row.append(&img.widget);
                let meta = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                for (text, muted) in [
                    (album.title, false),
                    (format!("Álbum · {}", album.artist), true),
                ] {
                    let label = gtk4::Label::new(Some(&text));
                    label.set_max_width_chars(18);
                    label.set_xalign(0.);
                    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    if muted {
                        label.add_css_class("spozone-muted");
                    }
                    meta.append(&label);
                }
                row.append(&meta);
                card.set_child(Some(&row));
                let tx = self.tx.clone();
                card.connect_clicked(move |_| {
                    let _ = tx.try_send(AppCommand::OpenAlbum(album.id.clone()));
                });
                self.album_strip.append(&card);
            }
            SearchResult::Tracks { top_artist, tracks }
        } else {
            res
        };
        match res {
            SearchResult::All { .. } => unreachable!(),
            SearchResult::Tracks { top_artist, tracks } => {
                self.show_top_artist(images, top_artist);
                self.status_lbl.set_visible(tracks.is_empty());
                if tracks.is_empty() {
                    self.status_lbl.set_text("No se encontraron canciones.");
                }
                self.tracks_list.set_tracks(tracks, None);
                self.stack.set_visible_child_name("tracks");
            }
            SearchResult::Lyrics(items) => {
                self.status_lbl.set_visible(true);
                if items.is_empty() {
                    self.status_lbl
                        .set_text("No se encontraron canciones con esa letra.");
                } else {
                    self.status_lbl.set_text(&format!(
                        "{} coincidencias encontradas por letra",
                        items.len()
                    ));
                }
                self.tracks_list.set_tracks(items, None);
                self.stack.set_visible_child_name("tracks");
            }
            SearchResult::Albums(items) => {
                self.tracks_list.set_tracks(Vec::new(), None);
                self.status_lbl.set_visible(items.is_empty());
                if items.is_empty() {
                    self.status_lbl.set_text("No se encontraron álbumes.");
                }
                self.albums_grid
                    .set_cards(items.into_iter().map(MediaCard::Album).collect());
                self.stack.set_visible_child_name("albums");
            }
            SearchResult::Artists(items) => {
                self.tracks_list.set_tracks(Vec::new(), None);
                self.status_lbl.set_visible(items.is_empty());
                if items.is_empty() {
                    self.status_lbl.set_text("No se encontraron artistas.");
                }
                self.artists_grid
                    .set_cards(items.into_iter().map(MediaCard::Artist).collect());
                self.stack.set_visible_child_name("artists");
            }
            SearchResult::Playlists(items) => {
                self.tracks_list.set_tracks(Vec::new(), None);
                self.status_lbl.set_visible(items.is_empty());
                if items.is_empty() {
                    self.status_lbl.set_text("No se encontraron playlists.");
                }
                self.playlists_grid
                    .set_cards(items.into_iter().map(MediaCard::Playlist).collect());
                self.stack.set_visible_child_name("playlists");
            }
        }
        crate::trim_heap();
    }

    pub fn set_error(&self, err: &str) {
        self.top_artist_btn.set_visible(false);
        self.status_lbl.set_visible(true);
        self.status_lbl.set_text(err);
    }

    pub fn refresh_tracks(&self) {
        self.tracks_list.refresh();
    }

    fn show_top_artist(&self, images: &ImageCache, artist: Option<Artist>) {
        if let Some(a) = artist {
            *self.top_artist_id.borrow_mut() = Some(a.id);
            self.top_artist_cover.set_url(images, &a.picture);
            self.top_artist_name.set_text(&a.name);
            self.top_artist_sub
                .set_text(&format!("{} fans · Ver discografía", a.fans));
            self.top_artist_btn.set_visible(true);
        } else {
            *self.top_artist_id.borrow_mut() = None;
            self.top_artist_btn.set_visible(false);
        }
    }
}

#[derive(Clone)]
pub struct DetailView {
    pub root: gtk4::Box,
    cover_square: CoverImage,
    cover_circle: CoverImage,
    kind_lbl: gtk4::Label,
    title_lbl: gtk4::Label,
    subtitle_lbl: gtk4::Label,
    more_btn: gtk4::MenuButton,
    dl_btn: gtk4::MenuButton,
    artist_tabs: gtk4::Box,
    top_tab: gtk4::Button,
    disco_tab: gtk4::Button,
    stack: gtk4::Stack,
    tracks_list: TrackList,
    albums_grid: MediaGrid,
    local_playlist_id: Rc<RefCell<Option<String>>>,
    public_playlist_name: Rc<RefCell<Option<String>>>,
}

impl DetailView {
    pub fn new(images: ImageCache, shared: SharedUiState, cmd_tx: Sender<AppCommand>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        root.set_margin_top(12);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.set_margin_bottom(8);
        root.set_vexpand(true);

        let local_playlist_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let public_playlist_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

        let hero = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        hero.set_valign(gtk4::Align::Center);

        let cover_square = CoverImage::new(132, 192, false);
        let cover_circle = CoverImage::new(132, 192, true);
        cover_circle.widget.set_visible(false);

        let info = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        info.set_valign(gtk4::Align::Center);
        info.set_hexpand(true);

        let kind_lbl = gtk4::Label::new(None);
        kind_lbl.add_css_class("spozone-section-title");
        kind_lbl.set_xalign(0.0);

        let title_lbl = gtk4::Label::new(None);
        title_lbl.add_css_class("spozone-hero-title");
        title_lbl.set_xalign(0.0);
        title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let subtitle_lbl = gtk4::Label::new(None);
        subtitle_lbl.add_css_class("spozone-muted");
        subtitle_lbl.set_xalign(0.0);
        subtitle_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        actions.set_margin_top(6);

        let play_all_btn = gtk4::Button::with_label("Reproducir");
        play_all_btn.add_css_class("spozone-accent-btn");

        let dl_btn = gtk4::MenuButton::new();
        dl_btn.set_icon_name("folder-download-symbolic");
        dl_btn.add_css_class("spozone-icon-btn");
        dl_btn.set_tooltip_text(Some("Descargar lista"));

        let more_btn = gtk4::MenuButton::new();
        more_btn.set_icon_name("view-more-symbolic");
        more_btn.add_css_class("spozone-icon-btn");
        more_btn.set_tooltip_text(Some("Más opciones"));

        actions.append(&play_all_btn);
        actions.append(&dl_btn);
        actions.append(&more_btn);

        info.append(&kind_lbl);
        info.append(&title_lbl);
        info.append(&subtitle_lbl);
        info.append(&actions);

        hero.append(&cover_square.widget);
        hero.append(&cover_circle.widget);
        hero.append(&info);

        let artist_tabs = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        artist_tabs.set_visible(false);
        let top_tab = pill_btn("Top canciones", true);
        let disco_tab = pill_btn("Discografía", false);
        artist_tabs.append(&top_tab);
        artist_tabs.append(&disco_tab);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);

        let tracks_list = TrackList::new(images.clone(), shared.clone(), cmd_tx.clone());
        stack.add_named(&scrolled(&tracks_list.widget), Some("tracks"));

        let albums_grid = MediaGrid::new(images, false, cmd_tx.clone());
        stack.add_named(&scrolled(&albums_grid.widget), Some("albums"));

        let tab_arr = [top_tab.clone(), disco_tab.clone()];
        wire_tab(&top_tab, "tracks", &stack, &tab_arr);
        wire_tab(&disco_tab, "albums", &stack, &tab_arr);

        let tl_dl = tracks_list.clone();
        let title_dl = title_lbl.clone();
        let sh_dl = shared.clone();
        let tx_dl = cmd_tx.clone();
        dl_btn.set_create_popup_func(move |mb| {
            let pop = gtk4::Popover::new();
            pop.add_css_class("spozone-popover");
            let box_w = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
            box_w.set_width_request(236);
            let name = tl_dl.download_folder().unwrap_or_else(||title_dl.text().to_string());
            let list = tl_dl.clone();
            let exclude = gtk4::CheckButton::with_label("Excluir canciones ya descargadas");
            exclude.set_active(true);
            exclude.set_tooltip_text(Some("Copia el archivo si coincide el formato y la calidad. Desmarca para descargar otra copia."));
            box_w.append(&exclude);
            let pop_w = pop.downgrade();
            let tx_go = tx_dl.clone();
            let picker = crate::ui::track_list::build_download_picker(
                &sh_dl,
                "Descargar todo",
                tx_dl.clone(),
                move |format, quality| {
                    let list = list.current_tracks();
                    if !list.is_empty() {
                        let _ = tx_go.send_blocking(AppCommand::DownloadPlaylist {
                            reuse: exclude.is_active(),
                            tracks: list,
                            playlist_name: name.clone(),
                            format,
                            quality,
                        });
                    }
                    if let Some(p) = pop_w.upgrade() {
                        p.popdown();
                    }
                },
            );
            box_w.append(&picker);
            pop.set_child(Some(&box_w));
            crate::ui::track_list::attach_menu(mb, &pop);
        });

        let tl_c = tracks_list.clone();
        let tx_play = cmd_tx.clone();
        play_all_btn.connect_clicked(move |_| {
            let list = tl_c.current_tracks();
            if !list.is_empty() {
                let _ = tx_play.send_blocking(AppCommand::PlayList {
                    tracks: list,
                    start_index: 0,
                });
            }
        });

        let tl_m = tracks_list.clone();
        let pid_m = local_playlist_id.clone();
        let pname_m = public_playlist_name.clone();
        let tx_m = cmd_tx;
        more_btn.set_create_popup_func(move |mb| {
            let pop = gtk4::Popover::new();
            pop.add_css_class("spozone-popover");
            let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            menu.set_width_request(220);

            let add_q = detail_menu_btn("Agregar todo a la cola");
            let p1 = pop.downgrade();
            let tl1 = tl_m.clone();
            let tx1 = tx_m.clone();
            add_q.connect_clicked(move |_| {
                let list = tl1.current_tracks();
                if !list.is_empty() {
                    let _ = tx1.send_blocking(AppCommand::EnqueueMany(list));
                }
                if let Some(p) = p1.upgrade() {
                    p.popdown();
                }
            });
            if let Some(id) = pid_m.borrow().clone() {
                let edit = detail_menu_btn("Editar playlist");
                let tx = tx_m.clone();
                let popup = pop.downgrade();
                edit.connect_clicked(move |_| {
                    if let Some(p) = popup.upgrade() {
                        p.popdown();
                    }
                    let _ = tx.try_send(AppCommand::EditPlaylist(id.clone()));
                });
                menu.append(&edit);
            }
            menu.append(&add_q);

            let lists = shared
                .playlists
                .borrow()
                .iter()
                .filter(|pl| pid_m.borrow().as_ref() != Some(&pl.id))
                .map(|pl| (pl.id.clone(), pl.name.clone()))
                .collect();
            let tl = tl_m.clone();
            let tx = tx_m.clone();
            let picker = crate::ui::track_list::playlist_picker(
                "Añadir toda la playlist a otra playlist",
                lists,
                &pop,
                move |dest| {
                    let _ = tx.try_send(AppCommand::CopyPlaylist {
                        source: None,
                        tracks: tl.current_tracks(),
                        dest,
                    });
                },
            );

            if let Some(name) = pname_m.borrow().clone() {
                menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                let save_btn = detail_menu_btn("+ Guardar en tus playlists");
                let p3 = pop.downgrade();
                let tl3 = tl_m.clone();
                let tx3 = tx_m.clone();
                save_btn.connect_clicked(move |_| {
                    let _ = tx3.send_blocking(AppCommand::SavePublicPlaylist {
                        name: name.clone(),
                        tracks: tl3.current_tracks(),
                    });
                    if let Some(p) = p3.upgrade() {
                        p.popdown();
                    }
                });
                menu.append(&save_btn);
            }

            if let Some(pid) = pid_m.borrow().clone() {
                menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                let del_btn = detail_menu_btn("Eliminar playlist");
                del_btn.add_css_class("spozone-danger-btn");
                let p4 = pop.downgrade();
                let tx4 = tx_m.clone();
                del_btn.connect_clicked(move |_| {
                    let _ = tx4.send_blocking(AppCommand::DeletePlaylist(pid.clone()));
                    if let Some(p) = p4.upgrade() {
                        p.popdown();
                    }
                });
                menu.append(&del_btn);
            }

            menu.append(&picker);
            pop.set_child(Some(&menu));
            crate::ui::track_list::attach_menu(mb, &pop);
        });

        root.append(&hero);
        root.append(&artist_tabs);
        root.append(&stack);

        Self {
            root,
            cover_square,
            cover_circle,
            kind_lbl,
            title_lbl,
            subtitle_lbl,
            more_btn,
            dl_btn,
            artist_tabs,
            top_tab,
            disco_tab,
            stack,
            tracks_list,
            albums_grid,
            local_playlist_id,
            public_playlist_name,
        }
    }

    pub fn show_liked(&self, images: &ImageCache, tracks: Vec<Track>) {
        *self.local_playlist_id.borrow_mut() = None;
        *self.public_playlist_name.borrow_mut() = None;
        self.set_avatar_mode(false);
        let cover = tracks.first().map(|t| t.cover_large.as_str()).unwrap_or("");
        self.cover_square.set_url(images, cover);
        self.kind_lbl.set_text("BIBLIOTECA");
        self.title_lbl.set_text("Tus me gusta");
        self.subtitle_lbl
            .set_text(&format!("{} canciones guardadas", tracks.len()));
        self.more_btn.set_visible(true);
        self.artist_tabs.set_visible(false);
        self.albums_grid.set_cards(Vec::new());
        self.stack.set_visible_child_name("tracks");
        self.tracks_list.set_tracks(tracks, None);
    }

    pub fn show_album(&self, images: &ImageCache, detail: AlbumDetail) {
        *self.local_playlist_id.borrow_mut() = None;
        *self.public_playlist_name.borrow_mut() = None;
        self.set_avatar_mode(false);
        self.cover_square.set_url(images, &detail.album.cover);
        self.kind_lbl.set_text("ÁLBUM");
        self.title_lbl.set_text(&detail.album.title);
        let year = detail.album.release_date.split('-').next().unwrap_or("");
        let sub = if year.is_empty() {
            format!(
                "{} • {} canciones",
                detail.album.artist,
                detail.tracks.len()
            )
        } else {
            format!(
                "{} • {} • {} canciones",
                detail.album.artist,
                year,
                detail.tracks.len()
            )
        };
        self.subtitle_lbl.set_text(&sub);
        self.more_btn.set_visible(true);
        self.artist_tabs.set_visible(false);
        self.albums_grid.set_cards(Vec::new());
        self.stack.set_visible_child_name("tracks");
        self.tracks_list.set_tracks(detail.tracks, None);
    }

    pub fn show_artist(&self, images: &ImageCache, detail: ArtistDetail) {
        *self.local_playlist_id.borrow_mut() = None;
        *self.public_playlist_name.borrow_mut() = None;
        self.set_avatar_mode(true);
        self.cover_circle.set_url(images, &detail.artist.picture);
        self.kind_lbl.set_text("ARTISTA");
        self.title_lbl.set_text(&detail.artist.name);
        self.subtitle_lbl.set_text(&format!(
            "{} fans • {} lanzamientos",
            detail.artist.fans,
            detail.albums.len()
        ));
        self.more_btn.set_visible(true);
        self.artist_tabs.set_visible(true);
        self.top_tab.add_css_class("active");
        self.disco_tab.remove_css_class("active");
        self.stack.set_visible_child_name("tracks");
        self.tracks_list.set_tracks(detail.top_tracks, None);
        self.albums_grid
            .set_cards(detail.albums.into_iter().map(MediaCard::Album).collect());
    }

    pub fn update_playlist_header(&self, images: &ImageCache, pl: &crate::models::Playlist) {
        if self.local_playlist_id.borrow().as_deref() == Some(&pl.id) {
            self.title_lbl.set_text(&pl.name);
            self.cover_square.set_url(images, &pl.cover);
        }
    }

    pub fn show_playlist(&self, images: &ImageCache, detail: PlaylistDetail) {
        self.set_avatar_mode(false);
        self.cover_square.set_url(images, &detail.playlist.cover);
        self.kind_lbl.set_text(if detail.playlist.is_local {
            "TU PLAYLIST"
        } else {
            "PLAYLIST"
        });
        self.title_lbl.set_text(&detail.playlist.name);
        self.subtitle_lbl
            .set_text(&format!("{} canciones", detail.tracks.len()));
        self.more_btn.set_visible(true);
        self.artist_tabs.set_visible(false);
        self.albums_grid.set_cards(Vec::new());
        self.stack.set_visible_child_name("tracks");

        if detail.playlist.is_local {
            let pid = detail.playlist.id.clone();
            *self.local_playlist_id.borrow_mut() = Some(pid.clone());
            *self.public_playlist_name.borrow_mut() = None;
            self.tracks_list.set_tracks(detail.tracks, Some(pid));
            self.tracks_list
                .set_playlist_name(Some(detail.download_folder.unwrap_or(detail.playlist.name)));
        } else {
            *self.local_playlist_id.borrow_mut() = None;
            *self.public_playlist_name.borrow_mut() = Some(detail.playlist.name.clone());
            self.tracks_list.set_tracks(detail.tracks, None);
            self.tracks_list
                .set_playlist_name(Some(detail.playlist.name));
        }
        self.dl_btn.set_visible(true);
    }

    pub fn show_loading(&self, label: &str) {
        self.kind_lbl.set_text("CARGANDO");
        self.title_lbl.set_text(label);
        self.subtitle_lbl.set_text("");
        self.more_btn.set_visible(false);
        self.dl_btn.set_visible(false);
        self.artist_tabs.set_visible(false);
        self.albums_grid.set_cards(Vec::new());
        self.tracks_list.set_tracks(Vec::new(), None);
        crate::trim_heap();
    }

    pub fn refresh_tracks(&self) {
        self.tracks_list.refresh();
    }

    fn set_avatar_mode(&self, circular: bool) {
        self.cover_square.widget.set_visible(!circular);
        self.cover_circle.widget.set_visible(circular);
    }
}

fn detail_menu_btn(label: &str) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("spozone-nav-btn");
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_xalign(0.0);
    btn.set_child(Some(&lbl));
    btn
}

fn scrolled(child: &impl IsA<gtk4::Widget>) -> gtk4::ScrolledWindow {
    let sc = gtk4::ScrolledWindow::new();
    sc.set_vexpand(true);
    sc.set_hexpand(true);
    sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
    sc.set_child(Some(child));
    sc
}

fn pill_btn(label: &str, active: bool) -> gtk4::Button {
    let btn = gtk4::Button::with_label(label);
    btn.add_css_class("spozone-pill-btn");
    if active {
        btn.add_css_class("active");
    }
    btn
}

fn wire_tab(btn: &gtk4::Button, page: &'static str, stack: &gtk4::Stack, all: &[gtk4::Button]) {
    let stack_c = stack.clone();
    let all_c: Vec<_> = all.iter().map(|b| b.downgrade()).collect();
    btn.connect_clicked(move |self_btn| {
        for b in all_c.iter().filter_map(|b| b.upgrade()) {
            b.remove_css_class("active");
        }
        self_btn.add_css_class("active");
        stack_c.set_visible_child_name(page);
    });
}
