use crate::app::{AppCommand, SharedUiState};
use crate::cache::images::ImageCache;
use crate::models::{Artist, DownloadEntry, DownloadStatus, LyricLine, LyricsData, Track};
use crate::ui::cover::CoverImage;
use crate::ui::track_list::{TrackRemoveAction, attach_track_popover};
use async_channel::Sender;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};

use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanelMode {
    Closed,
    NowPlaying,
    Lyrics,
    Queue,
    Downloads,
}

#[derive(Clone)]
struct QueueEntry {
    index: usize,
    track: Track,
    is_current: bool,
}

#[derive(Clone)]
struct QueueRowWidgets {
    cover: CoverImage,
    title: gtk4::Label,
    artist: gtk4::Label,
    more_btn: gtk4::MenuButton,
    bound_track: Rc<RefCell<Option<Track>>>,
    bound_index: Rc<Cell<usize>>,
}

#[derive(Clone)]
pub struct SidePanel {
    pub root: gtk4::Box,
    mode: Rc<Cell<SidePanelMode>>,
    title_lbl: gtk4::Label,
    stack: gtk4::Stack,
    np_cover: CoverImage,
    np_title: gtk4::Label,
    np_album_btn: gtk4::Button,
    np_artist_card: gtk4::Button,
    np_artist_cover: CoverImage,
    np_artist_name: gtk4::Label,
    np_artist_fans: gtk4::Label,
    np_track: Rc<RefCell<Option<Track>>>,
    lyrics_box: gtk4::Box,
    lyrics_scroll: gtk4::ScrolledWindow,
    lyric_lines: Rc<RefCell<Vec<(f64, gtk4::Label)>>>,
    animation: Rc<Cell<u64>>,
    active_lyric: Rc<Cell<Option<usize>>>,
    pending_lyrics: Rc<RefCell<Option<LyricsData>>>,
    playback_position: Rc<Cell<f64>>,
    pending_queue: Rc<RefCell<Option<QueueSnapshot>>>,
    queue_store: gio::ListStore,
    queue_empty: gtk4::Label,
    downloads: [gio::ListStore; 3],
    images: ImageCache,
}

type QueueSnapshot = (Vec<Track>, Option<usize>);

fn cancel_download(obj: &glib::BoxedAnyObject) {
    if let Some(signal) = &obj.borrow::<DownloadEntry>().cancel {
        signal.close();
    }
}

fn download_tabs(parent: &gtk4::Box, tx: Sender<AppCommand>) -> [gio::ListStore; 3] {
    let tabs = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    tabs.set_homogeneous(true);
    let pages = gtk4::Stack::new();
    pages.set_vexpand(true);
    parent.append(&tabs);
    parent.append(&pages);
    let mut group = None;
    std::array::from_fn(|idx| {
        let (name, class, empty_text) = [
            ("Cola", "waiting", "No hay descargas en cola."),
            ("Listas", "ready", "Aún no hay descargas completadas."),
            ("Fallidas", "failed", "No hay descargas fallidas."),
        ][idx];
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let tab = gtk4::ToggleButton::new();
        tab.add_css_class("download-tab");
        tab.add_css_class(class);
        tab.set_group(group.as_ref());
        let heading = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        heading.append(&gtk4::Label::new(Some(name)));
        let count = gtk4::Label::new(Some("0"));
        count.add_css_class("download-count");
        heading.append(&count);
        tab.set_child(Some(&heading));
        tabs.append(&tab);
        let page = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        pages.add_named(&page, Some(class));
        let weak_pages = pages.downgrade();
        tab.connect_toggled(move |t| {
            if t.is_active()
                && let Some(stack) = weak_pages.upgrade()
            {
                stack.set_visible_child_name(class);
            }
        });
        if idx == 0 {
            tab.set_active(true);
            group = Some(tab);
        }
        let empty = gtk4::Label::new(Some(empty_text));
        empty.add_css_class("spozone-muted");
        empty.set_margin_top(18);
        empty.set_wrap(true);
        page.append(&empty);
        let clear = gtk4::Button::with_label(
            ["Cancelar todas", "Limpiar completadas", "Limpiar fallidas"][idx],
        );
        clear.set_halign(gtk4::Align::End);
        clear.add_css_class("download-clear");
        clear.set_tooltip_text(Some(if idx == 0 {
            "Detener la descarga actual y vaciar la cola"
        } else {
            "Quitar del historial sin borrar archivos"
        }));
        clear.set_visible(false);
        let weak = store.downgrade();
        clear.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                if idx == 0 {
                    // Detener primero las pendientes para que ninguna alcance a empezar.
                    for pos in (0..s.n_items()).rev() {
                        if let Some(obj) = s.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                            cancel_download(&obj);
                        }
                    }
                }
                s.remove_all();
            }
        });
        page.append(&clear);
        store.connect_items_changed(move |model, _, removed, added| {
            if removed == added {
                return;
            }
            let n = model.n_items();
            count.set_text(&n.to_string());
            empty.set_visible(n == 0);
            clear.set_visible(n > 0);
        });
        let factory = gtk4::SignalListItemFactory::new();
        let sender = tx.clone();
        let weak = store.downgrade();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk4::ListItem>().unwrap();
            let obj = item.item().and_downcast::<glib::BoxedAnyObject>().unwrap();
            let entry = obj.borrow::<DownloadEntry>();
            let row = download_row(&entry);
            if matches!(entry.status, DownloadStatus::Failed(_)) {
                let retry = gtk4::Button::with_label("Reintentar");
                retry.add_css_class("spozone-mini-pill");
                let tx = sender.clone();
                let weak = weak.clone();
                let failed = obj.clone();
                retry.connect_clicked(move |b| {
                    if let Some(store) = weak.upgrade()
                        && let Some(pos) = store.find(&failed)
                        && tx
                            .try_send(AppCommand::RetryDownload(
                                failed.borrow::<DownloadEntry>().clone(),
                            ))
                            .is_ok()
                    {
                        b.set_sensitive(false);
                        store.remove(pos);
                    }
                });
                row.append(&retry);
            }
            let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            row.set_hexpand(true);
            line.append(&row);
            let remove = gtk4::Button::from_icon_name("window-close-symbolic");
            remove.add_css_class("download-remove");
            remove.set_valign(gtk4::Align::Start);
            let action = if idx == 0 {
                "Cancelar descarga"
            } else {
                "Quitar del historial"
            };
            remove.set_tooltip_text(Some(&format!("{action} · {}", entry.track.title)));
            let weak_store = weak.clone();
            let current = obj.clone();
            remove.connect_clicked(move |_| {
                if let Some(s) = weak_store.upgrade()
                    && let Some(pos) = s.find(&current)
                {
                    if idx == 0 {
                        cancel_download(&current);
                    }
                    s.remove(pos);
                }
            });
            line.append(&remove);
            item.set_child(Some(&line));
        });
        factory.connect_unbind(|_, item| {
            item.downcast_ref::<gtk4::ListItem>()
                .unwrap()
                .set_child(gtk4::Widget::NONE)
        });
        let view = gtk4::ListView::new(
            Some(gtk4::NoSelection::new(Some(store.clone()))),
            Some(factory),
        );
        view.add_css_class("spozone-tracks");
        view.add_css_class("download-list");
        view.set_show_separators(true);
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_vexpand(true);
        scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        scroll.set_child(Some(&view));
        page.append(&scroll);
        store
    })
}

fn download_row(entry: &DownloadEntry) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let label = |text: &str, muted: bool| {
        let l = gtk4::Label::new(Some(text));
        l.set_xalign(0.);
        l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        l.set_tooltip_text(Some(text));
        if muted {
            l.add_css_class("spozone-muted");
        }
        row.append(&l);
        l
    };
    label(&entry.track.title, false).add_css_class("download-title");
    label(
        &format!(
            "{} • {} {}",
            entry.track.artist,
            entry.format.label(),
            entry.quality.label()
        ),
        true,
    );
    let (text, fraction) = match &entry.status {
        DownloadStatus::Cancelled => unreachable!(),
        DownloadStatus::Queued => (format!("En cola · {}", entry.folder), None),
        DownloadStatus::Downloading(pct) if *pct > 0. => (format!("{pct:.0} %"), Some(*pct / 100.)),
        DownloadStatus::Downloading(_) => ("Buscando audio…".into(), Some(0.)),
        DownloadStatus::FindingAlternative => ("Buscando otra fuente…".into(), Some(0.)),
        DownloadStatus::Converting => ("Comprobando el audio…".into(), Some(0.99)),
        DownloadStatus::Done => (format!("✓ Guardada en {}", entry.folder), None),
        DownloadStatus::Failed(err) => (err.clone(), None),
    };
    if let Some(progress) = fraction {
        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("spozone-dl-bar");
        bar.set_fraction(progress);
        row.append(&bar);
    }
    let status = label(&text, true);
    if matches!(entry.status, DownloadStatus::Failed(_)) {
        status.set_wrap(true);
        status.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        status.set_lines(3);
    }
    row
}

impl SidePanel {
    pub fn new(images: ImageCache, shared: SharedUiState, cmd_tx: Sender<AppCommand>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root.add_css_class("spozone-side-panel");
        root.set_width_request(300);
        root.set_visible(false);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.set_margin_top(12);
        header.set_margin_start(14);
        header.set_margin_end(10);

        let title_lbl = gtk4::Label::new(Some("Ahora suena"));
        title_lbl.add_css_class("spozone-heading");
        title_lbl.set_hexpand(true);
        title_lbl.set_xalign(0.0);

        let close_btn = gtk4::Button::from_icon_name("window-close-symbolic");
        close_btn.add_css_class("spozone-icon-btn");
        header.append(&title_lbl);
        header.append(&close_btn);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);

        let np_track: Rc<RefCell<Option<Track>>> = Rc::new(RefCell::new(None));
        let np_box = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        np_box.set_margin_top(10);
        np_box.set_margin_bottom(20);
        np_box.set_margin_start(14);
        np_box.set_margin_end(14);

        let np_cover = CoverImage::new(220, 256, false);

        let np_title = gtk4::Label::new(Some("Sin reproducción"));
        np_title.add_css_class("spozone-heading");
        np_title.set_xalign(0.0);
        np_title.set_wrap(true);
        np_title.set_wrap_mode(gtk4::pango::WrapMode::WordChar);

        let np_album_btn = gtk4::Button::new();
        np_album_btn.add_css_class("spozone-link-btn");
        np_album_btn.set_halign(gtk4::Align::Start);
        let np_album_lbl = gtk4::Label::new(Some(""));
        np_album_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        np_album_btn.set_child(Some(&np_album_lbl));

        let nt = np_track.clone();
        let tx_al = cmd_tx.clone();
        np_album_btn.connect_clicked(move |_| {
            if let Some(t) = nt.borrow().as_ref()
                && !t.album_id.is_empty()
            {
                let _ = tx_al.send_blocking(AppCommand::OpenAlbum(t.album_id.clone()));
            }
        });

        let np_artist_card = gtk4::Button::new();
        np_artist_card.add_css_class("spozone-card");
        np_artist_card.set_visible(false);

        let ac_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        let np_artist_cover = CoverImage::new(56, 112, true);
        let ac_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        ac_col.set_valign(gtk4::Align::Center);
        ac_col.set_hexpand(true);

        let ac_tag = gtk4::Label::new(Some("ARTISTA"));
        ac_tag.add_css_class("spozone-section-title");
        ac_tag.set_xalign(0.0);

        let np_artist_name = gtk4::Label::new(None);
        np_artist_name.set_xalign(0.0);
        np_artist_name.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let np_artist_fans = gtk4::Label::new(None);
        np_artist_fans.add_css_class("spozone-muted");
        np_artist_fans.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        np_artist_fans.set_xalign(0.0);

        ac_col.append(&ac_tag);
        ac_col.append(&np_artist_name);
        ac_col.append(&np_artist_fans);
        ac_row.append(&np_artist_cover.widget);
        ac_row.append(&ac_col);
        np_artist_card.set_child(Some(&ac_row));

        let nt2 = np_track.clone();
        let tx_ar = cmd_tx.clone();
        np_artist_card.connect_clicked(move |_| {
            if let Some(t) = nt2.borrow().as_ref()
                && !t.artist_id.is_empty()
            {
                let _ = tx_ar.send_blocking(AppCommand::OpenArtist(t.artist_id.clone()));
            }
        });

        np_box.append(&np_cover.widget);
        np_box.append(&np_title);
        np_box.append(&np_album_btn);
        np_box.append(&np_artist_card);

        let np_scroll = gtk4::ScrolledWindow::new();
        np_scroll.set_vexpand(true);
        np_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        np_scroll.set_child(Some(&np_box));
        stack.add_named(&np_scroll, Some("now_playing"));

        let lyrics_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        lyrics_box.set_margin_top(10);
        lyrics_box.set_margin_bottom(24);
        lyrics_box.set_margin_start(14);
        lyrics_box.set_margin_end(14);

        let lyrics_scroll = gtk4::ScrolledWindow::new();
        lyrics_scroll.set_vexpand(true);
        lyrics_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        lyrics_scroll.set_child(Some(&lyrics_box));
        stack.add_named(&lyrics_scroll, Some("lyrics"));

        let queue_store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let queue_selection = gtk4::NoSelection::new(Some(queue_store.clone()));
        let queue_factory = gtk4::SignalListItemFactory::new();

        let tx_qs = cmd_tx.clone();
        let sh_qs = shared;
        queue_factory.connect_setup(move |_, item| {
            let Some(list_item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.set_valign(gtk4::Align::Center);
            row.set_margin_top(2);
            row.set_margin_bottom(2);

            let cover = CoverImage::new(36, 72, false);

            let col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
            col.set_hexpand(true);
            col.set_valign(gtk4::Align::Center);

            let title = gtk4::Label::new(None);
            title.set_xalign(0.0);
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let artist = gtk4::Label::new(None);
            artist.add_css_class("spozone-muted");
            artist.set_xalign(0.0);
            artist.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            col.append(&title);
            col.append(&artist);

            let more_btn = gtk4::MenuButton::new();
            more_btn.set_child(Some(&gtk4::Image::from_icon_name("view-more-symbolic")));
            more_btn.add_css_class("spozone-icon-btn");
            more_btn.set_tooltip_text(Some("Más opciones"));

            let rm_btn = gtk4::Button::from_icon_name("list-remove-symbolic");
            rm_btn.add_css_class("spozone-icon-btn");
            rm_btn.set_tooltip_text(Some("Quitar de la cola"));

            row.append(&cover.widget);
            row.append(&col);
            row.append(&more_btn);
            row.append(&rm_btn);

            let bound_track: Rc<RefCell<Option<Track>>> = Rc::new(RefCell::new(None));
            let bound_index = Rc::new(Cell::new(0usize));

            let bt_pop = bound_track.clone();
            let bi_pop = bound_index.clone();
            let sh_pop = sh_qs.clone();
            let tx_pop = tx_qs.clone();
            more_btn.set_create_popup_func(move |mb| {
                let Some(track) = bt_pop.borrow().clone() else {
                    return;
                };
                attach_track_popover(
                    mb,
                    track,
                    &sh_pop,
                    Some(TrackRemoveAction::Queue(bi_pop.get())),
                    None,
                    tx_pop.clone(),
                );
            });

            let bi_rm = bound_index.clone();
            let tx_rm = tx_qs.clone();
            rm_btn.connect_clicked(move |_| {
                let _ = tx_rm.send_blocking(AppCommand::RemoveQueueIndex(bi_rm.get()));
            });

            let drag_src = gtk4::DragSource::new();
            drag_src.set_actions(gdk::DragAction::MOVE);
            let bi_drag = bound_index.clone();
            drag_src.connect_prepare(move |_, _, _| {
                let idx = bi_drag.get() as u32;
                Some(gdk::ContentProvider::for_value(&idx.to_value()))
            });
            row.add_controller(drag_src);

            let drop_target = gtk4::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
            let row_enter = row.downgrade();
            drop_target.connect_enter(move |_, _, _| {
                if let Some(r) = row_enter.upgrade() {
                    r.add_css_class("spozone-drop-target");
                }
                gdk::DragAction::MOVE
            });
            let row_leave = row.downgrade();
            drop_target.connect_leave(move |_| {
                if let Some(r) = row_leave.upgrade() {
                    r.remove_css_class("spozone-drop-target");
                }
            });
            let row_drop = row.downgrade();
            let bi_drop = bound_index.clone();
            let tx_drop = tx_qs.clone();
            drop_target.connect_drop(move |_, val, _, _| {
                if let Some(r) = row_drop.upgrade() {
                    r.remove_css_class("spozone-drop-target");
                }
                let Ok(from) = val.get::<u32>() else {
                    return false;
                };
                let to = bi_drop.get();
                if from as usize != to {
                    let _ = tx_drop.send_blocking(AppCommand::ReorderQueue {
                        from: from as usize,
                        to,
                    });
                }
                true
            });
            row.add_controller(drop_target);

            unsafe {
                row.set_data(
                    "spozone-qrow",
                    QueueRowWidgets {
                        cover,
                        title,
                        artist,
                        more_btn,
                        bound_track,
                        bound_index,
                    },
                );
            }
            list_item.set_child(Some(&row));
        });

        let images_qb = images.clone();
        queue_factory.connect_bind(move |_, item| {
            let Some(list_item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let Some(obj) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let entry = obj.borrow::<QueueEntry>();
            let Some(row) = list_item.child() else {
                return;
            };
            let Some(w) = (unsafe { row.data::<QueueRowWidgets>("spozone-qrow") }) else {
                return;
            };
            let w = unsafe { w.as_ref() };

            *w.bound_track.borrow_mut() = Some(entry.track.clone());
            w.bound_index.set(entry.index);
            w.title.set_text(&entry.track.title);
            w.artist.set_text(&entry.track.artist);
            if entry.is_current {
                w.title.add_css_class("spozone-playing-text");
            } else {
                w.title.remove_css_class("spozone-playing-text");
            }
            w.cover.set_url(&images_qb, &entry.track.cover_small);
            w.more_btn.set_popover(gtk4::Popover::NONE);
        });

        queue_factory.connect_unbind(|_, item| {
            if let Some(list_item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(row) = list_item.child()
                && let Some(w) = (unsafe { row.data::<QueueRowWidgets>("spozone-qrow") })
            {
                let w = unsafe { w.as_ref() };
                w.cover.clear();
                w.more_btn.set_popover(gtk4::Popover::NONE);
                *w.bound_track.borrow_mut() = None;
            }
        });

        queue_factory.connect_teardown(|_, item| {
            if let Some(list_item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(row) = list_item.child()
            {
                let _ = unsafe { row.steal_data::<QueueRowWidgets>("spozone-qrow") };
            }
        });

        let queue_view = gtk4::ListView::new(Some(queue_selection), Some(queue_factory));
        queue_view.add_css_class("spozone-tracks");
        queue_view.set_single_click_activate(true);

        let tx_qa = cmd_tx.clone();
        queue_view.connect_activate(move |_, pos| {
            let _ = tx_qa.send_blocking(AppCommand::JumpQueue(pos as usize));
        });

        let queue_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let queue_empty = gtk4::Label::new(Some("La cola está vacía."));
        queue_empty.add_css_class("spozone-muted");
        queue_empty.set_margin_top(14);
        queue_empty.set_margin_start(14);
        queue_empty.set_xalign(0.0);

        let queue_scroll = gtk4::ScrolledWindow::new();
        queue_scroll.set_vexpand(true);
        queue_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        queue_scroll.set_margin_start(6);
        queue_scroll.set_margin_end(6);
        queue_scroll.set_margin_bottom(8);
        queue_scroll.set_child(Some(&queue_view));

        queue_box.append(&queue_empty);
        queue_box.append(&queue_scroll);
        stack.add_named(&queue_box, Some("queue"));

        let dl_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        dl_box.add_css_class("downloads-panel");
        dl_box.set_margin_start(12);
        dl_box.set_margin_end(12);
        dl_box.set_margin_bottom(8);

        let downloads = download_tabs(&dl_box, cmd_tx.clone());
        stack.add_named(&dl_box, Some("downloads"));

        root.append(&header);
        root.append(&stack);

        let tx_close = cmd_tx.clone();
        close_btn.connect_clicked(move |_| {
            let _ = tx_close.send_blocking(AppCommand::CloseSidePanel);
        });

        let panel = Self {
            root,
            mode: Rc::new(Cell::new(SidePanelMode::Closed)),
            title_lbl,
            stack,
            np_cover,
            np_title,
            np_album_btn,
            np_artist_card,
            np_artist_cover,
            np_artist_name,
            np_artist_fans,
            np_track,
            lyrics_box,
            lyrics_scroll,
            lyric_lines: Rc::new(RefCell::new(Vec::new())),
            animation: Rc::new(Cell::new(0)),
            active_lyric: Rc::new(Cell::new(None)),
            pending_lyrics: Default::default(),
            playback_position: Default::default(),
            pending_queue: Default::default(),
            queue_store,
            queue_empty,
            downloads,
            images,
        };
        panel.set_lyrics(LyricsData::Empty);
        panel
    }

    pub fn mode(&self) -> SidePanelMode {
        self.mode.get()
    }

    pub fn set_mode(&self, mode: SidePanelMode) {
        self.mode.set(mode);
        match mode {
            SidePanelMode::Closed => {
                self.root.set_visible(false);
            }
            SidePanelMode::NowPlaying => {
                self.title_lbl.set_text("Ahora suena");
                self.stack.set_visible_child_name("now_playing");
                self.root.set_visible(true);
            }
            SidePanelMode::Lyrics => {
                if let Some(data) = self.pending_lyrics.take() {
                    self.render_lyrics(data);
                }
                self.title_lbl.set_text("Letras");
                self.stack.set_visible_child_name("lyrics");
                self.root.set_visible(true);
                self.highlight_line(self.playback_position.get());
                self.center_line(false);
            }
            SidePanelMode::Queue => {
                if let Some((items, current)) = self.pending_queue.take() {
                    self.set_queue(items, current);
                }
                self.title_lbl.set_text("Cola");
                self.stack.set_visible_child_name("queue");
                self.root.set_visible(true);
            }
            SidePanelMode::Downloads => {
                self.title_lbl.set_text("Descargas");
                self.stack.set_visible_child_name("downloads");
                self.root.set_visible(true);
            }
        }
    }

    pub fn on_download_count(&self, notify: impl Fn(usize) + 'static) {
        self.downloads[0].connect_items_changed(move |store, _, removed, added| {
            if removed != added {
                notify(store.n_items() as usize);
            }
        });
    }

    pub fn upsert_download(&self, entry: DownloadEntry) -> usize {
        let [queue, completed, failed] = &self.downloads;
        let obj = glib::BoxedAnyObject::new(entry.clone());
        if matches!(entry.status, DownloadStatus::Queued) {
            queue.append(&obj);
        } else {
            // El trabajador procesa una sola canción a la vez, en orden FIFO.
            let first = queue.item(0).and_downcast::<glib::BoxedAnyObject>();
            if first.is_some_and(|v| v.borrow::<DownloadEntry>().id == entry.id) {
                match entry.status {
                    DownloadStatus::Cancelled => queue.remove(0),
                    DownloadStatus::Done => {
                        queue.remove(0);
                        completed.append(&obj);
                    }
                    DownloadStatus::Failed(_) => {
                        queue.remove(0);
                        failed.append(&obj);
                    }
                    _ => queue.splice(0, 1, &[obj]),
                }
            }
        }
        queue.n_items() as usize
    }

    pub fn clear_track(&self) {
        self.np_track.borrow_mut().take();
        self.np_cover.clear();
        self.np_artist_cover.clear();
        self.np_title.set_text("Sin reproducción");
        if let Some(lbl) = self.np_album_btn.child().and_downcast::<gtk4::Label>() {
            lbl.set_text("");
        }
        self.np_artist_card.set_visible(false);
        self.clear_lyrics();
    }
    pub fn set_now_playing_track(&self, track: &Track) {
        *self.np_track.borrow_mut() = Some(track.clone());
        self.np_cover.set_url(&self.images, &track.cover_large);
        self.np_title.set_text(&track.title);
        if let Some(lbl) = self.np_album_btn.child().and_downcast::<gtk4::Label>() {
            lbl.set_text(&track.album);
        }
        self.np_artist_name.set_text(&track.artist);
        self.np_artist_fans.set_text("Ver perfil del artista");
        self.np_artist_cover.clear();
        self.np_artist_card.set_visible(true);
    }

    pub fn set_now_playing_artist(&self, artist: &Artist) {
        self.np_artist_name.set_text(&artist.name);
        self.np_artist_fans
            .set_text(&format!("{} fans", artist.fans));
        self.np_artist_cover.set_url(&self.images, &artist.picture);
        self.np_artist_card.set_visible(true);
    }

    pub fn set_lyrics_loading(&self) {
        self.clear_lyrics();
        let lbl = gtk4::Label::new(Some("Buscando letra en LRCLib..."));
        lbl.add_css_class("spozone-muted");
        lbl.set_xalign(0.0);
        self.lyrics_box.append(&lbl);
    }

    pub fn set_lyrics(&self, data: LyricsData) {
        self.clear_lyrics();
        if self.mode.get() != SidePanelMode::Lyrics {
            self.pending_lyrics.replace(Some(data));
            return;
        }
        self.render_lyrics(data);
    }

    fn render_lyrics(&self, data: LyricsData) {
        match data {
            LyricsData::Synced(lines) => {
                let mut vec = self.lyric_lines.borrow_mut();
                for LyricLine { time_secs, text } in lines {
                    let lbl = gtk4::Label::new(Some(&text));
                    lbl.add_css_class("spozone-lyric-line");
                    lbl.set_xalign(0.0);
                    lbl.set_wrap(true);
                    lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                    self.lyrics_box.append(&lbl);
                    vec.push((time_secs, lbl));
                }
            }
            LyricsData::Plain(text) => {
                let lbl = gtk4::Label::new(Some(&text));
                lbl.add_css_class("spozone-lyric-line");
                lbl.set_xalign(0.0);
                lbl.set_wrap(true);
                lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                self.lyrics_box.append(&lbl);
            }
            LyricsData::Empty => {
                let lbl = gtk4::Label::new(Some("No se encontraron letras para esta canción."));
                lbl.add_css_class("spozone-muted");
                lbl.set_xalign(0.0);
                lbl.set_wrap(true);
                lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                self.lyrics_box.append(&lbl);
            }
        }
    }

    pub fn update_position(&self, secs: f64) {
        self.playback_position.set(secs);
        if self.mode.get() == SidePanelMode::Lyrics {
            let animate = self.active_lyric.get().is_some();
            if self.highlight_line(secs) {
                self.center_line(animate);
            }
        }
    }

    fn highlight_line(&self, secs: f64) -> bool {
        let lines = self.lyric_lines.borrow();
        if lines.is_empty() {
            return false;
        }
        let idx = lines
            .partition_point(|(t, _)| *t <= secs + 0.2)
            .checked_sub(1);
        if idx == self.active_lyric.get() {
            return false;
        }
        if let Some(prev) = self.active_lyric.get()
            && let Some((_, lbl)) = lines.get(prev)
        {
            lbl.remove_css_class("spozone-lyric-active");
            lbl.add_css_class("spozone-lyric-line");
        }
        if let Some(cur) = idx
            && let Some((_, lbl)) = lines.get(cur)
        {
            lbl.remove_css_class("spozone-lyric-line");
            lbl.add_css_class("spozone-lyric-active");
        }

        self.active_lyric.set(idx);
        true
    }

    fn center_line(&self, animate: bool) {
        if self.mode.get() != SidePanelMode::Lyrics {
            return;
        }
        let token = self.animation.clone();
        let seq = token.get().wrapping_add(1);
        token.set(seq);
        let line = self
            .active_lyric
            .get()
            .and_then(|i| self.lyric_lines.borrow().get(i).map(|(_, l)| l.clone()));
        let content = self.lyrics_box.clone();
        let start = Cell::new(None);
        let scroll = self.lyrics_scroll.downgrade();
        let created = std::time::Instant::now();
        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            let Some(scroll) = scroll.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if created.elapsed().as_secs() > 1 || !scroll.is_mapped() {
                return glib::ControlFlow::Break;
            }
            if token.get() != seq {
                return glib::ControlFlow::Break;
            }
            let adj = scroll.vadjustment();
            if adj.page_size() <= 0. || line.as_ref().is_some_and(|l| l.height() == 0) {
                return glib::ControlFlow::Continue;
            }
            let y = line
                .as_ref()
                .and_then(|l| l.compute_bounds(&content))
                .map(|b| b.y() as f64)
                .unwrap_or(0.);
            let target =
                (y - adj.page_size() * 0.36).clamp(0., (adj.upper() - adj.page_size()).max(0.));
            let (time, from) = start.get().unwrap_or((glib::monotonic_time(), adj.value()));
            start.set(Some((time, from)));
            let p = if animate && scroll.settings().is_gtk_enable_animations() {
                ((glib::monotonic_time() - time) as f64 / 340000.).min(1.)
            } else {
                1.
            };
            adj.set_value(target + (from - target) * (1. - p).powi(3));
            if p < 1. {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    pub fn set_queue(&self, items: Vec<Track>, current: Option<usize>) {
        if self.mode.get() != SidePanelMode::Queue {
            if self.queue_store.n_items() > 0 {
                self.queue_store.remove_all();
            }
            self.pending_queue.replace(Some((items, current)));
            return;
        }
        self.queue_empty.set_visible(items.is_empty());
        let objs: Vec<glib::BoxedAnyObject> = items
            .into_iter()
            .enumerate()
            .map(|(index, track)| {
                glib::BoxedAnyObject::new(QueueEntry {
                    index,
                    track,
                    is_current: current == Some(index),
                })
            })
            .collect();
        self.queue_store
            .splice(0, self.queue_store.n_items(), &objs);
    }

    fn clear_lyrics(&self) {
        self.pending_lyrics.take();
        self.playback_position.set(0.);
        self.animation.set(self.animation.get().wrapping_add(1));
        self.lyrics_scroll.vadjustment().set_value(0.);
        self.active_lyric.set(None);
        self.lyric_lines.borrow_mut().clear();
        while let Some(child) = self.lyrics_box.first_child() {
            self.lyrics_box.remove(&child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DownloadFormat, DownloadQuality, Playlist};
    fn drain(ms: u64) {
        let ctx = glib::MainContext::default();
        ctx.block_on(glib::timeout_future(std::time::Duration::from_millis(ms)));
    }

    #[test]
    #[ignore = "requires GTK Broadway"]
    fn lyrics_and_menus() {
        if std::env::var("GDK_BACKEND").as_deref() != Ok("broadway") {
            return;
        }
        libadwaita::init().unwrap();
        let _theme = crate::theme::ThemeManager::init(1., 1.);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let cache = ImageCache::new(
            reqwest::Client::new(),
            rt.handle().clone(),
            std::sync::Arc::new(crate::cache::db::LibraryDb::in_memory()),
        );
        let (tx, _rx) = async_channel::unbounded();
        let shared = SharedUiState {
            liked_ids: Default::default(),
            downloaded_ids: Default::default(),
            download_format: Rc::new(Cell::new(DownloadFormat::Mp3)),
            download_quality: Rc::new(Cell::new(DownloadQuality::High)),
            playlists: Rc::new(RefCell::new(
                (1..20)
                    .map(|i| Playlist {
                        id: i.to_string(),
                        name: i.to_string(),
                        cover: String::new(),
                        track_count: 0,
                        is_local: true,
                    })
                    .collect(),
            )),
            current_track_id: Default::default(),
        };
        // Las vistas descartadas deben soltar sus conexiones y los modelos asociados.
        for _ in 0..40 {
            let view = crate::ui::views::SearchView::new(cache.clone(), shared.clone(), tx.clone());
            view.set_loading("Test", crate::models::SearchMode::All);
            view.set_results(
                &cache,
                crate::models::SearchResult::All {
                    top_artist: None,
                    albums: vec![],
                    tracks: vec![],
                },
            );
            drop(view);
            drop(crate::ui::views::HomeView::new(
                cache.clone(),
                shared.clone(),
                tx.clone(),
            ));
            drop(crate::ui::views::DetailView::new(
                cache.clone(),
                shared.clone(),
                tx.clone(),
            ));
            drop(crate::ui::sidebar::Sidebar::new(
                "",
                cache.clone(),
                tx.clone(),
            ));
            assert_eq!(tx.sender_count(), 1);
        }
        {
            use crate::audio::downloader::PlaylistJob;
            use libadwaita::prelude::AlertDialogExt;
            for answer in ["cancel", "copy", "replace"] {
                let (sender, receiver) = async_channel::unbounded();
                let job = PlaylistJob {
                    name: "Prueba".into(),
                    tracks: vec![],
                    format: DownloadFormat::Mp3,
                    quality: DownloadQuality::High,
                    reuse: false,
                    changes: [("test".to_owned(), "test.mp3".into())].into(),
                };
                let dlg = crate::app::download_dialog(job, sender);
                assert_eq!(dlg.default_response().as_deref(), Some("cancel"));
                assert_eq!(dlg.close_response(), "cancel");
                dlg.emit_by_name::<()>("response", &[&answer]);
                if answer == "cancel" {
                    assert!(receiver.is_empty());
                } else {
                    let AppCommand::StartPlaylistDownload(job) = receiver.try_recv().unwrap()
                    else {
                        panic!()
                    };
                    assert_eq!(job.changes.is_empty(), answer == "copy");
                }
            }
        }
        check_panel_sizes(cache.clone(), shared.clone(), async_channel::unbounded().0);
        let picker_state = shared.clone();
        let panel = SidePanel::new(cache, shared.clone(), tx.clone());
        let win = gtk4::Window::builder()
            .default_width(620)
            .default_height(480)
            .build();
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let mb = gtk4::MenuButton::new();
        mb.set_label("Menú");
        mb.set_halign(gtk4::Align::End);
        mb.set_create_popup_func(move |b| {
            let t = Track {
                id: "123".into(),
                title: "Test".into(),
                artist: "Artista".into(),
                artist_id: String::new(),
                album: String::new(),
                album_id: String::new(),
                duration_secs: 180,
                cover_small: String::new(),
                cover_large: String::new(),
            };
            attach_track_popover(b, t, &shared, None, None, tx.clone());
        });
        body.append(&mb);
        body.append(&panel.root);
        win.set_child(Some(&body));
        win.present();
        panel.set_lyrics(LyricsData::Synced(
            (0..100)
                .map(|i| LyricLine {
                    time_secs: i as f64,
                    text: format!("Verso {i}"),
                })
                .collect(),
        ));
        panel.update_position(42.);
        panel.set_mode(SidePanelMode::Lyrics);
        drain(450);
        let adj = panel.lyrics_scroll.vadjustment();
        assert!(adj.value() > 0.);
        let y = adj.value();
        panel.set_mode(SidePanelMode::Closed);
        panel.update_position(68.);
        panel.set_mode(SidePanelMode::Lyrics);
        drain(450);
        assert!(adj.value() > y);
        let y = adj.value();
        panel.update_position(75.);
        drain(430);
        assert!(adj.value() > y);
        for _ in 0..2 {
            mb.popup();
            drain(200);
            let p = mb.popover().unwrap();
            let mut child = p.child().unwrap().first_child();
            let mut count = 0;
            while let Some(c) = child {
                if let Some(b) = c.downcast_ref::<gtk4::MenuButton>() {
                    b.popup();
                    drain(180);
                    assert!(b.popover().unwrap().is_visible());
                    b.popdown();
                    drain(180);
                    count += 1;
                }
                child = c.next_sibling();
            }
            assert_eq!(count, 2);
            mb.popdown();
            drain(200);
        }
        check_download_tabs(&panel, &_rx);
        win.close();
        check_playlist_picker(picker_state);
    }

    fn check_playlist_picker(shared: SharedUiState) {
        shared.playlists.borrow_mut()[0].name = "The Flower Called Nowhere".repeat(8);
        shared.downloaded_ids.borrow_mut().insert("123".into());
        for height in [736, 461, 380] {
            let win = gtk4::Window::builder()
                .decorated(false)
                .default_width(900)
                .default_height(height)
                .build();
            let fixed = gtk4::Fixed::new();
            let mut buttons = Vec::new();
            for (x, y) in [
                (830, 35),
                (830, 170),
                (840, 344),
                (840, 472),
                (842, 660),
                (40, 334),
                (440, 390),
            ] {
                let button = gtk4::MenuButton::new();
                button.set_child(Some(&gtk4::Image::from_icon_name("view-more-symbolic")));
                button.add_css_class("spozone-icon-btn");
                let state = shared.clone();
                button.set_create_popup_func(move |b| {
                    let t = Track {
                        id: "123".into(),
                        title: "Test".into(),
                        artist: "Artista".into(),
                        album: String::new(),
                        artist_id: String::new(),
                        album_id: String::new(),
                        duration_secs: 180,
                        cover_small: String::new(),
                        cover_large: String::new(),
                    };
                    attach_track_popover(
                        b,
                        t,
                        &state,
                        Some(TrackRemoveAction::Queue(1)),
                        None,
                        async_channel::unbounded().0,
                    );
                });
                fixed.put(&button, x as f64, (y * height) as f64 / 736.);
                buttons.push(button);
            }
            win.set_child(Some(&fixed));
            win.present();
            drain(160);
            for (index, button) in buttons.into_iter().enumerate() {
                button.popup();
                drain(140);
                let pop = button.popover().unwrap();
                let surface = pop.surface().unwrap();
                let popup = surface.downcast_ref::<gdk::Popup>().unwrap();
                let (x, y) = (popup.position_x(), popup.position_y());
                assert!(
                    x >= 0
                        && y >= 0
                        && x + surface.width() <= win.width()
                        && y + surface.height() <= win.height(),
                    "Menú {}×{} en ({x}, {y}), ventana {}×{}",
                    surface.width(),
                    surface.height(),
                    win.width(),
                    win.height()
                );
                let picker = pop.child().unwrap().last_child().unwrap();
                let list = picker
                    .last_child()
                    .and_downcast::<gtk4::ScrolledWindow>()
                    .unwrap();
                assert!(list.width() >= 260 && list.height() >= 46);
                assert!(list.vadjustment().upper() > list.vadjustment().page_size());
                if height == 380 && index == 6 {
                    let initial = list.height();
                    // Broadway sin un navegador no procesa peticiones de tamaño de la ventana.
                    win.allocate(900, 736, -1, None);
                    win.surface()
                        .unwrap()
                        .emit_by_name::<()>("layout", &[&900i32, &736i32]);
                    drain(300);
                    assert!(
                        list.height_request() > initial,
                        "La lista sigue en {} px tras ampliar la ventana a {} px",
                        list.height_request(),
                        win.height()
                    );
                    assert!(
                        popup.position_y() >= 0
                            && popup.position_y() + surface.height() <= win.height()
                    );
                    let search = list
                        .prev_sibling()
                        .and_downcast::<gtk4::SearchEntry>()
                        .unwrap();
                    search.set_text("flower");
                    drain(140);
                    let first = list
                        .child()
                        .unwrap()
                        .first_child()
                        .unwrap()
                        .first_child()
                        .unwrap();
                    assert!(first.is_visible());
                    assert!(!first.next_sibling().unwrap().is_visible());
                    search.set_text("");
                    drain(140);
                    assert!(first.next_sibling().unwrap().is_visible());
                }
                button.popdown();
                drain(110);
                assert!(button.popover().is_none());
            }
            win.close();
        }
    }

    fn check_panel_sizes(cache: ImageCache, shared: SharedUiState, tx: Sender<AppCommand>) {
        use crate::ui::window::SpozoneWindow;
        let app = libadwaita::Application::builder()
            .application_id("dev.spozone.LayoutTest")
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let ui = SpozoneWindow::new(&app, &Default::default(), cache.clone(), shared.clone(), tx);
        ui.window.set_default_size(900, 510);

        let t = Track {
            id: "test".into(),
            title: "Título".repeat(60),
            artist: "Artista".repeat(60),
            album: "Álbum".repeat(80),
            cover_small: String::new(),
            cover_large: String::new(),
            album_id: String::new(),
            artist_id: String::new(),
            duration_secs: 123,
        };
        ui.sidebar.set_playlists(&shared.playlists.borrow());
        ui.player_bar.set_track(&cache, &t, false, false);
        ui.side_panel.set_now_playing_track(&t);
        ui.side_panel.set_queue(vec![t.clone(); 100], Some(3));
        ui.detail_view.show_liked(&cache, vec![t.clone(); 20]);
        ui.home_view.set_data(crate::models::HomeData {
            tracks: vec![t.clone(); 30],
            ..Default::default()
        });
        ui.search_view.set_results(
            &cache,
            crate::models::SearchResult::All {
                albums: vec![],
                top_artist: Some(Artist {
                    id: "12".into(),
                    name: "Artista".repeat(100),
                    picture: String::new(),
                    fans: 555,
                }),
                tracks: vec![t.clone(); 10],
            },
        );
        ui.side_panel.upsert_download(DownloadEntry {
            id: 1,
            track: std::sync::Arc::new(t.clone()),
            folder: "Ejemplo".into(),
            format: DownloadFormat::Mp3,
            quality: DownloadQuality::High,
            status: DownloadStatus::Queued,
            mode: crate::audio::downloader::DownloadMode::Copy,
            failed_sources: vec![],
            cancel: None,
        });
        ui.side_panel.set_lyrics(LyricsData::Synced(
            (0..120)
                .map(|i| LyricLine {
                    time_secs: i as f64,
                    text: "Texto".repeat(8),
                })
                .collect(),
        ));
        let size = || {
            (
                ui.window.measure(gtk4::Orientation::Horizontal, -1).0,
                ui.window.measure(gtk4::Orientation::Vertical, 900).0,
            )
        };
        let baseline = size();
        ui.player_bar.set_downloads_badge(100);
        assert!(ui.side_panel.lyric_lines.borrow().is_empty());
        assert_eq!(ui.side_panel.queue_store.n_items(), 0);
        let modes = [
            SidePanelMode::Downloads,
            SidePanelMode::NowPlaying,
            SidePanelMode::Lyrics,
            SidePanelMode::Queue,
            SidePanelMode::Closed,
        ];
        for mode in modes {
            ui.set_side_panel(mode);
            let (w, h) = size();
            assert!(
                w <= baseline.0.max(900) && h <= baseline.1.max(510),
                "{mode:?} {w}x{h}"
            );
        }
        assert_eq!(ui.side_panel.lyric_lines.borrow().len(), 120);
        assert_eq!(ui.side_panel.queue_store.n_items(), 100);
        if std::env::var_os("SPOZONE_PANEL_STRESS").is_some() {
            ui.window.present();
            drain(160);
            let initial = (ui.window.width(), ui.window.height());
            for batch in 1..=6 {
                for cycle in 0..10 {
                    ui.toggle_sidebar();
                    for mode in modes {
                        ui.set_side_panel(mode);
                        ui.side_panel.update_position(cycle as f64);
                        drain(20);
                        assert_eq!((ui.window.width(), ui.window.height()), initial, "{mode:?}");
                        let (w, h) = size();
                        assert!(w <= initial.0 && h <= initial.1, "{mode:?} {w}x{h}");
                    }
                }
                drain(120);
                let status = std::fs::read_to_string("/proc/self/status").unwrap();
                let rss = status.lines().find(|s| s.starts_with("VmRSS:")).unwrap();
                eprintln!(
                    "{} cambios de panel · {} × {} · {rss}",
                    batch * 50,
                    initial.0,
                    initial.1
                );
            }
        }
        crate::ui::playlist_editor::exercise(&ui.window, &cache, t);
        ui.allow_quit_and_close();
    }

    fn check_download_tabs(panel: &SidePanel, rx: &async_channel::Receiver<AppCommand>) {
        fn button(root: &gtk4::Widget, key: &str) -> Option<gtk4::Button> {
            if root.is_mapped()
                && let Some(b) = root.downcast_ref::<gtk4::Button>()
                && (b.has_css_class(key) || b.label().as_deref() == Some(key))
            {
                return Some(b.clone());
            }
            let mut next = root.first_child();
            while let Some(child) = next {
                if let Some(b) = button(&child, key) {
                    return Some(b);
                }
                next = child.next_sibling();
            }
            None
        }
        let press = |key: &str| {
            button(panel.root.upcast_ref(), key)
                .unwrap_or_else(|| panic!("Missing {key}"))
                .emit_clicked();
            drain(100);
        };
        panel.set_mode(SidePanelMode::Downloads);
        let mut job = DownloadEntry {
            id: 0,
            track: std::sync::Arc::new(Track {
                id: "test".into(),
                title: "Oh Yuh (OG Version)".into(),
                artist: "Kempachii".into(),
                album: String::new(),
                artist_id: String::new(),
                album_id: String::new(),
                duration_secs: 171,
                cover_small: String::new(),
                cover_large: String::new(),
            }),
            folder: "Prueba".into(),
            format: DownloadFormat::Mp3,
            quality: DownloadQuality::High,
            status: DownloadStatus::Queued,
            mode: crate::audio::downloader::DownloadMode::Copy,
            cancel: None,
            failed_sources: vec![],
        };
        for id in 1..=64 {
            job.id = id;
            assert_eq!(panel.upsert_download(job.clone()), id as usize);
        }
        drain(150);
        let [queue, done, failed] = &panel.downloads;
        for id in 1..=64 {
            let head = queue
                .item(0)
                .and_downcast::<glib::BoxedAnyObject>()
                .unwrap();
            assert_eq!(head.borrow::<DownloadEntry>().id, id);
            job.id = id;
            job.status = DownloadStatus::Downloading(40.);
            panel.upsert_download(job.clone());
            job.status = if id == 64 {
                job.failed_sources.push("old".into());
                DownloadStatus::Failed("Audio incompleto".into())
            } else {
                DownloadStatus::Done
            };
            panel.upsert_download(job.clone());
        }
        assert_eq!(
            (queue.n_items(), done.n_items(), failed.n_items()),
            (0, 63, 1)
        );
        press("ready");
        press("download-remove");
        assert_eq!(done.n_items(), 62);
        press("Limpiar completadas");
        assert_eq!((done.n_items(), failed.n_items()), (0, 1));
        press("failed");
        press("Reintentar");
        let AppCommand::RetryDownload(mut retry) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(retry.failed_sources, ["old"]);
        assert_eq!(retry.folder, "Prueba");
        assert_eq!(failed.n_items(), 0);
        retry.status = DownloadStatus::Queued;
        assert_eq!(panel.upsert_download(retry.clone()), 1);
        retry.status = DownloadStatus::Done;
        assert_eq!(panel.upsert_download(retry), 0);
        assert_eq!(done.n_items(), 1);

        for id in 65..=67 {
            job.id = id;
            job.status = DownloadStatus::Queued;
            panel.upsert_download(job.clone());
            job.status = DownloadStatus::Failed("Prueba".into());
            panel.upsert_download(job.clone());
        }
        drain(130);
        press("download-remove");
        assert_eq!(failed.n_items(), 2);
        press("Limpiar fallidas");
        assert_eq!((failed.n_items(), done.n_items()), (0, 1));

        let mut signals = Vec::new();
        let badge = Rc::new(Cell::new(0));
        let count = badge.clone();
        panel.on_download_count(move |n| count.set(n));
        for id in 68..=70 {
            job.id = id;
            let (signal, rx) = async_channel::bounded(1);
            signals.push(rx);
            job.cancel = Some(signal);
            job.status = DownloadStatus::Queued;
            panel.upsert_download(job.clone());
        }
        press("waiting");
        job.id = 68;
        job.cancel = queue
            .item(0)
            .and_downcast::<glib::BoxedAnyObject>()
            .unwrap()
            .borrow::<DownloadEntry>()
            .cancel
            .clone();
        job.status = DownloadStatus::Downloading(40.);
        panel.upsert_download(job.clone());
        drain(120);
        press("download-remove");
        assert!(signals[0].is_closed() && !signals[1].is_closed());
        assert_eq!(badge.get(), 2);
        job.status = DownloadStatus::Cancelled;
        assert_eq!(panel.upsert_download(job), 2);
        press("Cancelar todas");
        assert!(signals.iter().all(|s| s.is_closed()));
        assert_eq!(
            (
                badge.get(),
                queue.n_items(),
                done.n_items(),
                failed.n_items()
            ),
            (0, 0, 1, 0)
        );
    }
}
