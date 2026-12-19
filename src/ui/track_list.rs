use crate::app::{AppCommand, ShareTarget, SharedUiState};
use crate::cache::images::ImageCache;
use crate::models::{DownloadFormat, DownloadQuality, Track, format_duration};
use crate::ui::cover::CoverImage;
use async_channel::Sender;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub enum TrackRemoveAction {
    Playlist { playlist_id: String, index: usize },
    Queue(usize),
}

#[derive(Clone)]
struct RowWidgets {
    index_lbl: gtk4::Label,
    cover: CoverImage,
    title_lbl: gtk4::Label,
    artist_btn: gtk4::Button,
    album_btn: gtk4::Button,
    dl_badge: gtk4::Image,
    like_btn: gtk4::Button,
    more_btn: gtk4::MenuButton,
    dur_lbl: gtk4::Label,
    bound_track: Rc<RefCell<Option<Track>>>,
    bound_index: Rc<Cell<usize>>,
}

#[derive(Clone)]
pub struct TrackList {
    pub widget: gtk4::ListView,
    store: gio::ListStore,
    tracks: Rc<RefCell<Vec<Track>>>,
    removable_playlist_id: Rc<RefCell<Option<String>>>,
    playlist_name: Rc<RefCell<Option<String>>>,
    bound_rows: Rc<RefCell<Vec<glib::WeakRef<gtk4::Widget>>>>,
    shared: SharedUiState,
}

impl TrackList {
    pub fn new(images: ImageCache, shared: SharedUiState, cmd_tx: Sender<AppCommand>) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk4::NoSelection::new(Some(store.clone()));
        let tracks: Rc<RefCell<Vec<Track>>> = Rc::new(RefCell::new(Vec::new()));
        let removable_playlist_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let playlist_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let bound_rows: Rc<RefCell<Vec<glib::WeakRef<gtk4::Widget>>>> =
            Rc::new(RefCell::new(Vec::new()));

        let factory = gtk4::SignalListItemFactory::new();

        let shared_s = shared.clone();
        let cmd_s = cmd_tx.clone();
        let rem_s = removable_playlist_id.clone();
        let pname_s = playlist_name.clone();

        factory.connect_setup(move |_, item| {
            let Some(list_item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            row.set_valign(gtk4::Align::Center);
            row.set_margin_top(2);
            row.set_margin_bottom(2);

            let index_lbl = gtk4::Label::new(None);
            index_lbl.add_css_class("spozone-muted");
            index_lbl.set_width_chars(3);
            index_lbl.set_xalign(1.0);

            let cover = CoverImage::new(40, 80, false);

            let text_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            text_col.set_hexpand(true);
            text_col.set_valign(gtk4::Align::Center);

            let title_lbl = gtk4::Label::new(None);
            title_lbl.set_xalign(0.0);
            title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let sub_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let artist_btn = gtk4::Button::new();
            artist_btn.add_css_class("spozone-link-btn");
            let artist_lbl = gtk4::Label::new(None);
            artist_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            artist_btn.set_child(Some(&artist_lbl));

            let dot = gtk4::Label::new(Some("•"));
            dot.add_css_class("spozone-muted");

            let album_btn = gtk4::Button::new();
            album_btn.add_css_class("spozone-link-btn");
            let album_lbl = gtk4::Label::new(None);
            album_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            album_btn.set_child(Some(&album_lbl));

            sub_row.append(&artist_btn);
            sub_row.append(&dot);
            sub_row.append(&album_btn);

            text_col.append(&title_lbl);
            text_col.append(&sub_row);

            let dl_badge = gtk4::Image::from_icon_name("object-select-symbolic");
            dl_badge.add_css_class("spozone-dl-badge");
            dl_badge.set_tooltip_text(Some("Descargada"));
            dl_badge.set_visible(false);

            let like_btn = gtk4::Button::with_label("♡");
            like_btn.add_css_class("spozone-heart-btn");
            like_btn.set_tooltip_text(Some("Me gusta"));

            let more_btn = gtk4::MenuButton::new();
            more_btn.set_child(Some(&gtk4::Image::from_icon_name("view-more-symbolic")));
            more_btn.add_css_class("spozone-icon-btn");
            more_btn.set_tooltip_text(Some("Más opciones"));

            let dur_lbl = gtk4::Label::new(None);
            dur_lbl.add_css_class("spozone-muted");
            dur_lbl.set_width_chars(5);
            dur_lbl.set_xalign(1.0);

            row.append(&index_lbl);
            row.append(&cover.widget);
            row.append(&text_col);
            row.append(&dl_badge);
            row.append(&like_btn);
            row.append(&more_btn);
            row.append(&dur_lbl);

            let bound_track: Rc<RefCell<Option<Track>>> = Rc::new(RefCell::new(None));
            let bound_index = Rc::new(Cell::new(0usize));

            let drag_src = gtk4::DragSource::new();
            drag_src.set_actions(gdk::DragAction::MOVE);
            let bi_drag = bound_index.clone();
            let rem_drag = rem_s.clone();
            drag_src.connect_prepare(move |_, _, _| {
                if rem_drag.borrow().is_none() {
                    return None;
                }
                let idx = bi_drag.get() as u32;
                Some(gdk::ContentProvider::for_value(&idx.to_value()))
            });
            row.add_controller(drag_src);

            let drop_target = gtk4::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
            let row_enter = row.downgrade();
            let rem_enter = rem_s.clone();
            drop_target.connect_enter(move |_, _, _| {
                if rem_enter.borrow().is_some() {
                    if let Some(r) = row_enter.upgrade() {
                        r.add_css_class("spozone-drop-target");
                    }
                    gdk::DragAction::MOVE
                } else {
                    gdk::DragAction::empty()
                }
            });
            let row_leave = row.downgrade();
            drop_target.connect_leave(move |_| {
                if let Some(r) = row_leave.upgrade() {
                    r.remove_css_class("spozone-drop-target");
                }
            });
            let row_drop = row.downgrade();
            let bi_drop = bound_index.clone();
            let rem_drop = rem_s.clone();
            let tx_drop = cmd_s.clone();
            drop_target.connect_drop(move |_, val, _, _| {
                if let Some(r) = row_drop.upgrade() {
                    r.remove_css_class("spozone-drop-target");
                }
                let Some(pid) = rem_drop.borrow().clone() else {
                    return false;
                };
                let Ok(from) = val.get::<u32>() else {
                    return false;
                };
                let to = bi_drop.get();
                if from as usize != to {
                    let _ = tx_drop.send_blocking(AppCommand::ReorderPlaylist {
                        playlist_id: pid,
                        from: from as usize,
                        to,
                    });
                }
                true
            });
            row.add_controller(drop_target);

            let bt = bound_track.clone();
            let tx = cmd_s.clone();
            artist_btn.connect_clicked(move |_| {
                if let Some(t) = bt.borrow().as_ref()
                    && !t.artist_id.is_empty()
                {
                    let _ = tx.send_blocking(AppCommand::OpenArtist(t.artist_id.clone()));
                }
            });

            let bt = bound_track.clone();
            let tx = cmd_s.clone();
            album_btn.connect_clicked(move |_| {
                if let Some(t) = bt.borrow().as_ref()
                    && !t.album_id.is_empty()
                {
                    let _ = tx.send_blocking(AppCommand::OpenAlbum(t.album_id.clone()));
                }
            });

            let bt = bound_track.clone();
            let tx = cmd_s.clone();
            like_btn.connect_clicked(move |btn| {
                if let Some(t) = bt.borrow().clone() {
                    if btn.has_css_class("active") {
                        btn.remove_css_class("active");
                        btn.set_label("♡");
                    } else {
                        btn.add_css_class("active");
                        btn.set_label("♥");
                    }
                    let _ = tx.send_blocking(AppCommand::ToggleLike(t));
                }
            });

            let bt = bound_track.clone();
            let bi = bound_index.clone();
            let sh = shared_s.clone();
            let tx = cmd_s.clone();
            let rem = rem_s.clone();
            let pn = pname_s.clone();
            more_btn.set_create_popup_func(move |mb| {
                let Some(track) = bt.borrow().clone() else {
                    return;
                };
                let rem_action = rem.borrow().clone().map(|pid| TrackRemoveAction::Playlist {
                    playlist_id: pid,
                    index: bi.get(),
                });
                attach_track_popover(mb, track, &sh, rem_action, pn.borrow().clone(), tx.clone());
            });

            let widgets = RowWidgets {
                index_lbl,
                cover,
                title_lbl,
                artist_btn,
                album_btn,
                dl_badge,
                like_btn,
                more_btn,
                dur_lbl,
                bound_track,
                bound_index,
            };

            unsafe {
                row.set_data("spozone-row", widgets);
            }
            list_item.set_child(Some(&row));
        });

        let images_b = images;
        let shared_b = shared.clone();
        let rows_b = bound_rows.clone();
        let tracks_b = tracks.clone();
        factory.connect_bind(move |_, item| {
            let Some(list_item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let Some(obj) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let index = *obj.borrow::<usize>();
            let Some(row) = list_item.child() else {
                return;
            };
            let Some(w) = (unsafe { row.data::<RowWidgets>("spozone-row") }) else {
                return;
            };
            let w = unsafe { w.as_ref() };

            let tracks = tracks_b.borrow();
            let Some(track) = tracks.get(index) else {
                return;
            };
            *w.bound_track.borrow_mut() = Some(track.clone());
            w.bound_index.set(index);
            w.index_lbl.set_text(&(index + 1).to_string());
            w.title_lbl.set_text(&track.title);
            w.dur_lbl.set_text(&format_duration(track.duration_secs));

            apply_row_state(w, track, &shared_b);

            if let Some(lbl) = w.artist_btn.child().and_downcast::<gtk4::Label>() {
                lbl.set_text(&track.artist);
            }
            if let Some(lbl) = w.album_btn.child().and_downcast::<gtk4::Label>() {
                lbl.set_text(&track.album);
            }

            w.cover.set_url(&images_b, &track.cover_small);
            w.more_btn.set_popover(gtk4::Popover::NONE);

            let mut br = rows_b.borrow_mut();
            br.retain(|wr| wr.upgrade().is_some_and(|existing| existing != row));
            br.push(row.downgrade());
        });

        let rows_u = bound_rows.clone();
        factory.connect_unbind(move |_, item| {
            if let Some(list_item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(row) = list_item.child()
                && let Some(w) = (unsafe { row.data::<RowWidgets>("spozone-row") })
            {
                let w = unsafe { w.as_ref() };
                w.cover.clear();
                w.more_btn.set_popover(gtk4::Popover::NONE);
                *w.bound_track.borrow_mut() = None;
                rows_u
                    .borrow_mut()
                    .retain(|wr| wr.upgrade().is_some_and(|existing| existing != row));
            }
        });

        factory.connect_teardown(|_, item| {
            if let Some(list_item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(row) = list_item.child()
            {
                let _ = unsafe { row.steal_data::<RowWidgets>("spozone-row") };
            }
        });

        let widget = gtk4::ListView::new(Some(selection), Some(factory));
        widget.add_css_class("spozone-tracks");
        widget.set_single_click_activate(true);

        let tracks_a = tracks.clone();
        let tx_a = cmd_tx;
        widget.connect_activate(move |_, pos| {
            let list = tracks_a.borrow().clone();
            if (pos as usize) < list.len() {
                let _ = tx_a.send_blocking(AppCommand::PlayList {
                    tracks: list,
                    start_index: pos as usize,
                });
            }
        });

        Self {
            widget,
            store,
            tracks,
            removable_playlist_id,
            playlist_name,
            bound_rows,
            shared,
        }
    }

    pub fn set_tracks(&self, items: Vec<Track>, removable_playlist_id: Option<String>) {
        *self.removable_playlist_id.borrow_mut() = removable_playlist_id;
        *self.playlist_name.borrow_mut() = None;
        self.store.remove_all();
        let objs: Vec<_> = (0..items.len()).map(glib::BoxedAnyObject::new).collect();
        *self.tracks.borrow_mut() = items;
        self.store.extend_from_slice(&objs);
    }

    pub fn download_folder(&self) -> Option<String> {
        self.playlist_name.borrow().clone()
    }

    pub fn set_playlist_name(&self, name: Option<String>) {
        *self.playlist_name.borrow_mut() = name;
    }

    pub fn refresh(&self) {
        let mut br = self.bound_rows.borrow_mut();
        br.retain(|wr| {
            let Some(row) = wr.upgrade() else {
                return false;
            };
            if let Some(w_ptr) = unsafe { row.data::<RowWidgets>("spozone-row") } {
                let w = unsafe { w_ptr.as_ref() };
                if let Some(track) = w.bound_track.borrow().as_ref() {
                    apply_row_state(w, track, &self.shared);
                }
            }
            true
        });
    }

    pub fn current_tracks(&self) -> Vec<Track> {
        self.tracks.borrow().clone()
    }
}

fn apply_row_state(w: &RowWidgets, track: &Track, shared: &SharedUiState) {
    let is_playing = shared.current_track_id.borrow().as_deref() == Some(track.id.as_str());
    if is_playing {
        w.title_lbl.add_css_class("spozone-playing-text");
    } else {
        w.title_lbl.remove_css_class("spozone-playing-text");
    }

    let is_downloaded = shared.downloaded_ids.borrow().contains(&track.id);
    w.dl_badge.set_visible(is_downloaded);

    if shared.liked_ids.borrow().contains(&track.id) {
        w.like_btn.add_css_class("active");
        w.like_btn.set_label("♥");
    } else {
        w.like_btn.remove_css_class("active");
        w.like_btn.set_label("♡");
    }
}

pub fn attach_track_popover(
    mb: &gtk4::MenuButton,
    track: Track,
    shared: &SharedUiState,
    remove_action: Option<TrackRemoveAction>,
    download_folder: Option<String>,
    cmd_tx: Sender<AppCommand>,
) {
    let pop = build_track_popover(track, shared, remove_action, download_folder, cmd_tx);
    attach_menu(mb, &pop);
}

pub fn attach_menu(mb: &gtk4::MenuButton, pop: &gtk4::Popover) {
    mb.set_popover(Some(pop));
    fit_menu(mb, pop);
    // La ventana puede cambiar de tamaño con el menú abierto.
    let layout = mb.native().and_then(|n| n.surface()).map(|surface| {
        let anchor = mb.downgrade();
        let popup = pop.downgrade();
        let last = Cell::new((surface.width(), surface.height()));
        let id = surface.connect_layout(move |_, w, h| {
            if last.replace((w, h)) == (w, h) {
                return;
            }
            let anchor = anchor.clone();
            let popup = popup.clone();
            glib::idle_add_local_once(move || {
                if let (Some(b), Some(p)) = (anchor.upgrade(), popup.upgrade())
                    && p.is_mapped()
                {
                    fit_menu(&b, &p);
                    p.present();
                }
            });
        });
        (surface, id)
    });
    let layout = RefCell::new(layout);
    let old = pop.downgrade();
    let mb_w = mb.downgrade();
    pop.connect_closed(move |_| {
        if let Some((surface, id)) = layout.take() {
            surface.disconnect(id);
        }
        let mb_c = mb_w.clone();
        let old = old.clone();
        glib::idle_add_local_once(move || {
            if let Some(b) = mb_c.upgrade()
                && b.popover() == old.upgrade()
                && !b.is_active()
            {
                b.set_popover(gtk4::Popover::NONE);
            }
        });
    });
}

// El área útil se mide desde el botón, no desde el borde de la pantalla.
fn fit_menu(anchor: &gtk4::MenuButton, pop: &gtk4::Popover) {
    let (Some(root), Some(menu)) = (anchor.root(), pop.child()) else {
        return;
    };
    let win: &gtk4::Widget = root.upcast_ref();
    let Some(bounds) = anchor.compute_bounds(win) else {
        return;
    };
    let (w, h) = (win.width(), win.height());
    if w <= 0 || h <= 0 {
        return;
    }
    let (x, y) = (bounds.x().round() as i32, bounds.y().round() as i32);
    let (bw, bh) = (bounds.width().ceil() as i32, bounds.height().ceil() as i32);
    let (above, below) = (y, h - y - bh);
    let (left, right) = (x, w - x - bw);
    // Incluye la flecha, los márgenes, la sombra y un espacio junto al borde.
    const FRAME: i32 = 96;
    let list = menu
        .last_child()
        .filter(|c| c.has_css_class("playlist-picker"))
        .and_then(|c| c.last_child())
        .and_downcast::<gtk4::ScrolledWindow>();
    if list.is_some() {
        menu.set_width_request((w - FRAME).clamp(210, 284));
        if h < 450 {
            menu.add_css_class("compact-picker");
        } else {
            menu.remove_css_class("compact-picker");
        }
    }
    let width = menu.measure(gtk4::Orientation::Horizontal, -1).1;
    let mut fixed = menu.measure(gtk4::Orientation::Vertical, width).1;
    let desired = if let Some(sc) = &list {
        fixed -= sc.measure(gtk4::Orientation::Vertical, width).1;
        sc.child()
            .map(|child| child.measure(gtk4::Orientation::Vertical, width).1)
            .unwrap_or(180)
            .clamp(48, 214)
    } else {
        0
    };
    let room = above.max(below);
    let lateral = room < fixed + FRAME + desired.min(142) && left.max(right) >= width + FRAME;
    let available = if lateral { h } else { room };
    if let Some(sc) = list {
        sc.set_height_request((available - fixed - FRAME).clamp(46, desired));
    }
    let height = menu.measure(gtk4::Orientation::Vertical, width).1;
    let (direction, position) = if lateral {
        if left >= right {
            (gtk4::ArrowType::Left, gtk4::PositionType::Left)
        } else {
            (gtk4::ArrowType::Right, gtk4::PositionType::Right)
        }
    } else if below < height + FRAME && above > below {
        (gtk4::ArrowType::Up, gtk4::PositionType::Top)
    } else {
        (gtk4::ArrowType::Down, gtk4::PositionType::Bottom)
    };
    anchor.set_direction(direction);
    pop.set_position(position);
    let offset = |center: i32, extent: i32, limit: i32| {
        let inset = ((extent + FRAME) / 2).min(limit / 2);
        center.clamp(inset, limit - inset) - center
    };
    if lateral {
        pop.set_offset(0, offset(y + bh / 2, height, h));
    } else {
        pop.set_offset(offset(x + bw / 2, width, w), 0);
    }
}

fn build_track_popover(
    track: Track,
    shared: &SharedUiState,
    remove_action: Option<TrackRemoveAction>,
    download_folder: Option<String>,
    cmd_tx: Sender<AppCommand>,
) -> gtk4::Popover {
    let pop = gtk4::Popover::new();
    pop.add_css_class("spozone-popover");

    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    menu.set_width_request(236);

    let next_btn = menu_action_btn("Reproducir siguiente");
    let pop_w = pop.downgrade();
    let tx_c = cmd_tx.clone();
    let t_c = track.clone();
    next_btn.connect_clicked(move |_| {
        let _ = tx_c.send_blocking(AppCommand::PlayNext(t_c.clone()));
        if let Some(p) = pop_w.upgrade() {
            p.popdown();
        }
    });
    menu.append(&next_btn);

    let queue_btn = menu_action_btn("Agregar a la cola");
    let pop_w = pop.downgrade();
    let tx_c = cmd_tx.clone();
    let t_c = track.clone();
    queue_btn.connect_clicked(move |_| {
        let _ = tx_c.send_blocking(AppCommand::Enqueue(t_c.clone()));
        if let Some(p) = pop_w.upgrade() {
            p.popdown();
        }
    });
    menu.append(&queue_btn);

    let share_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    share_box.add_css_class("spozone-share-box");

    for (label, target) in [
        ("Copiar enlace de Spotify", ShareTarget::Spotify),
        ("Copiar enlace de YouTube Music", ShareTarget::YouTubeMusic),
        ("Copiar enlace de YouTube", ShareTarget::YouTube),
    ] {
        let btn = menu_action_btn(label);
        let pop_w = pop.downgrade();
        let tx_c = cmd_tx.clone();
        let t_c = track.clone();
        btn.connect_clicked(move |_| {
            let _ = tx_c.send_blocking(AppCommand::CopyTrackLink {
                track: t_c.clone(),
                target,
            });
            if let Some(p) = pop_w.upgrade() {
                p.popdown();
            }
        });
        share_box.append(&btn);
    }

    menu.append(&side_menu("Compartir", &share_box));
    let is_dl = shared.downloaded_ids.borrow().contains(&track.id);
    let dl_title = if is_dl {
        "✓ Descargada (opciones)"
    } else {
        "Descargar"
    };
    let action_label = if is_dl {
        "Volver a descargar"
    } else {
        "Descargar canción"
    };
    let pop_dl = pop.downgrade();
    let tx_dl = cmd_tx.clone();
    let t_dl = track.clone();
    let folder_dl = download_folder;
    let picker = build_download_picker(shared, action_label, cmd_tx.clone(), move |fmt, qual| {
        let _ = tx_dl.send_blocking(AppCommand::DownloadTrack {
            track: t_dl.clone(),
            playlist_name: folder_dl.clone(),
            format: fmt,
            quality: qual,
        });
        if let Some(p) = pop_dl.upgrade() {
            p.popdown();
        }
    });
    menu.append(&side_menu(dl_title, &picker));
    if let Some(action) = remove_action {
        menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let (label, cmd) = match action {
            TrackRemoveAction::Playlist { playlist_id, index } => (
                "Quitar de esta playlist",
                AppCommand::RemoveFromPlaylist { playlist_id, index },
            ),
            TrackRemoveAction::Queue(idx) => {
                ("Quitar de la cola", AppCommand::RemoveQueueIndex(idx))
            }
        };
        let rem_btn = menu_action_btn(label);
        rem_btn.add_css_class("spozone-danger-btn");
        let pop_w = pop.downgrade();
        let tx_c = cmd_tx.clone();
        rem_btn.connect_clicked(move |_| {
            let _ = tx_c.send_blocking(match &cmd {
                AppCommand::RemoveFromPlaylist { playlist_id, index } => {
                    AppCommand::RemoveFromPlaylist {
                        playlist_id: playlist_id.clone(),
                        index: *index,
                    }
                }
                AppCommand::RemoveQueueIndex(idx) => AppCommand::RemoveQueueIndex(*idx),
                _ => return,
            });
            if let Some(p) = pop_w.upgrade() {
                p.popdown();
            }
        });
        menu.append(&rem_btn);
    }

    let tx = cmd_tx;
    let lists = shared
        .playlists
        .borrow()
        .iter()
        .map(|pl| (pl.id.clone(), pl.name.clone()))
        .collect();
    menu.append(&playlist_picker(
        "Añadir a playlist",
        lists,
        &pop,
        move |playlist_id| {
            let _ = tx.try_send(AppCommand::AddToPlaylist {
                playlist_id,
                track: track.clone(),
            });
        },
    ));
    pop.set_child(Some(&menu));
    pop
}

fn side_menu(title: &str, content: &gtk4::Box) -> gtk4::MenuButton {
    let mb = gtk4::MenuButton::new();
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let arrow = gtk4::Image::from_icon_name("go-next-symbolic");
    arrow.set_pixel_size(14);
    let label = gtk4::Label::new(Some(title));
    label.set_xalign(0.);
    label.set_hexpand(true);
    row.append(&arrow);
    row.append(&label);
    mb.set_child(Some(&row));
    mb.set_direction(gtk4::ArrowType::Right);
    mb.add_css_class("spozone-submenu");
    let pop = gtk4::Popover::new();
    pop.add_css_class("spozone-popover");
    pop.set_child(Some(content));
    mb.set_popover(Some(&pop));
    mb.connect_map(move |b| {
        if let Some(root) = b.root() {
            let w: &gtk4::Widget = root.upcast_ref();
            if let Some(bounds) = b.compute_bounds(w) {
                let left = bounds.x() + bounds.width() / 2. > w.width() as f32 / 2.;
                arrow.set_icon_name(Some(if left {
                    "go-previous-symbolic"
                } else {
                    "go-next-symbolic"
                }));
                b.set_direction(if left {
                    gtk4::ArrowType::Left
                } else {
                    gtk4::ArrowType::Right
                });
            }
        }
    });
    mb
}

pub fn playlist_picker(
    title: &str,
    playlists: Vec<(String, String)>,
    parent: &gtk4::Popover,
    select: impl Fn(String) + 'static,
) -> gtk4::Box {
    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let heading = gtk4::Label::new(Some(title));
    heading.add_css_class("spozone-section-title");
    heading.set_xalign(0.);
    heading.set_wrap(true);
    heading.set_max_width_chars(30);
    heading.set_margin_start(8);
    heading.set_margin_top(4);
    menu.append(&heading);
    menu.add_css_class("playlist-picker");
    let select = Rc::new(select);
    let search_entry = gtk4::SearchEntry::new();
    search_entry.set_placeholder_text(Some("Buscar playlist"));
    menu.append(&search_entry);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
    scroll.set_overlay_scrolling(true);
    scroll.set_propagate_natural_height(false);
    scroll.set_hexpand(true);
    scroll.set_height_request(180);
    let pl_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let mut pl_rows: Vec<(String, glib::WeakRef<gtk4::Button>)> =
        Vec::with_capacity(playlists.len());

    for (id, name) in &playlists {
        let btn = menu_action_btn(name);
        btn.set_tooltip_text(Some(name));
        let outer = parent.downgrade();
        let select = select.clone();
        let id = id.clone();
        btn.connect_clicked(move |_| {
            select(id.clone());
            if let Some(p) = outer.upgrade() {
                p.popdown();
            }
        });
        pl_rows.push((name.to_lowercase(), btn.downgrade()));
        pl_box.append(&btn);
    }

    let empty_lbl = gtk4::Label::new(Some("Sin coincidencias"));
    empty_lbl.add_css_class("spozone-muted");
    empty_lbl.set_xalign(0.0);
    empty_lbl.set_margin_start(10);
    empty_lbl.set_margin_top(4);
    empty_lbl.set_wrap(true);
    empty_lbl.set_visible(playlists.is_empty());
    if playlists.is_empty() {
        empty_lbl.set_text("Crea otra playlist para añadir canciones.");
    }
    pl_box.append(&empty_lbl);

    let empty_w = empty_lbl.downgrade();
    search_entry.connect_changed(move |entry| {
        let q = entry.text().trim().to_lowercase();
        let mut any = false;
        for (name_lc, btn_w) in &pl_rows {
            if let Some(btn) = btn_w.upgrade() {
                let vis = q.is_empty() || name_lc.contains(&q);
                btn.set_visible(vis);
                if vis {
                    any = true;
                }
            }
        }
        if let Some(lbl) = empty_w.upgrade() {
            lbl.set_visible(!any);
        }
    });

    scroll.set_child(Some(&pl_box));
    menu.append(&scroll);
    menu
}
fn menu_action_btn(label: &str) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("spozone-menu-item");
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_xalign(0.0);
    lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    btn.set_child(Some(&lbl));
    btn
}

pub fn build_download_picker<F>(
    shared: &SharedUiState,
    action_label: &str,
    cmd_tx: Sender<AppCommand>,
    on_start: F,
) -> gtk4::Box
where
    F: Fn(DownloadFormat, DownloadQuality) + 'static,
{
    let box_root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    box_root.add_css_class("spozone-share-box");

    let fmt_lbl = gtk4::Label::new(Some("FORMATO"));
    fmt_lbl.add_css_class("spozone-section-title");
    fmt_lbl.set_xalign(0.0);
    fmt_lbl.set_margin_start(4);
    box_root.append(&fmt_lbl);

    let fmt_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let fmt_list = [
        DownloadFormat::Mp3,
        DownloadFormat::M4a,
        DownloadFormat::Opus,
        DownloadFormat::Flac,
    ];
    let mut fmt_btns = Vec::new();
    for fmt in fmt_list {
        let b = gtk4::Button::with_label(fmt.label());
        b.add_css_class("spozone-mini-pill");
        if shared.download_format.get() == fmt {
            b.add_css_class("active");
        }
        b.set_hexpand(true);
        fmt_row.append(&b);
        fmt_btns.push((fmt, b));
    }
    let fmt_weak: Vec<(DownloadFormat, glib::WeakRef<gtk4::Button>)> =
        fmt_btns.iter().map(|(f, b)| (*f, b.downgrade())).collect();
    for (fmt, btn) in &fmt_btns {
        let fmt_c = *fmt;
        let sh_f = shared.clone();
        let tx_f = cmd_tx.clone();
        let fw = fmt_weak.clone();
        btn.connect_clicked(move |_| {
            sh_f.download_format.set(fmt_c);
            for (f, bw) in &fw {
                if let Some(b) = bw.upgrade() {
                    if *f == fmt_c {
                        b.add_css_class("active");
                    } else {
                        b.remove_css_class("active");
                    }
                }
            }
            let _ = tx_f.send_blocking(AppCommand::SetDownloadPrefs {
                format: fmt_c,
                quality: sh_f.download_quality.get(),
            });
        });
    }
    box_root.append(&fmt_row);

    let qual_lbl = gtk4::Label::new(Some("CALIDAD"));
    qual_lbl.add_css_class("spozone-section-title");
    qual_lbl.set_xalign(0.0);
    qual_lbl.set_margin_start(4);
    box_root.append(&qual_lbl);

    let qual_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let qual_list = [
        DownloadQuality::High,
        DownloadQuality::Medium,
        DownloadQuality::Low,
    ];
    let mut qual_btns = Vec::new();
    for qual in qual_list {
        let b = gtk4::Button::with_label(qual.label());
        b.add_css_class("spozone-mini-pill");
        if shared.download_quality.get() == qual {
            b.add_css_class("active");
        }
        b.set_hexpand(true);
        qual_row.append(&b);
        qual_btns.push((qual, b));
    }
    let qual_weak: Vec<(DownloadQuality, glib::WeakRef<gtk4::Button>)> =
        qual_btns.iter().map(|(q, b)| (*q, b.downgrade())).collect();
    for (qual, btn) in &qual_btns {
        let qual_c = *qual;
        let sh_q = shared.clone();
        let tx_q = cmd_tx.clone();
        let qw = qual_weak.clone();
        btn.connect_clicked(move |_| {
            sh_q.download_quality.set(qual_c);
            for (q, bw) in &qw {
                if let Some(b) = bw.upgrade() {
                    if *q == qual_c {
                        b.add_css_class("active");
                    } else {
                        b.remove_css_class("active");
                    }
                }
            }
            let _ = tx_q.send_blocking(AppCommand::SetDownloadPrefs {
                format: sh_q.download_format.get(),
                quality: qual_c,
            });
        });
    }
    box_root.append(&qual_row);

    let go_btn = gtk4::Button::with_label(action_label);
    go_btn.add_css_class("spozone-accent-btn");
    let sh_go = shared.clone();
    go_btn.connect_clicked(move |_| {
        on_start(sh_go.download_format.get(), sh_go.download_quality.get());
    });
    box_root.append(&go_btn);

    box_root
}
