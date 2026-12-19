use super::cover::CoverImage;
use crate::app::AppCommand;
use crate::cache::images::{ArtSource, ImageCache};
use crate::models::{CoverChange, PlaylistDetail};
use async_channel::Sender;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
const PAGE: usize = 8;

struct Choice {
    url: String,
    caption: String,
    terms: String,
}

fn choices(detail: PlaylistDetail) -> Vec<Choice> {
    let mut index = HashMap::<String, usize>::new();
    let mut covers = Vec::<Choice>::new();
    for t in detail.tracks {
        let url = if t.cover_large.is_empty() {
            t.cover_small
        } else {
            t.cover_large
        };
        if !url.starts_with("https://") && !url.starts_with("http://") {
            continue;
        }
        if let Some(&i) = index.get(&url) {
            covers[i].terms.push(' ');
            covers[i].terms.push_str(&t.title.to_lowercase());
            covers[i].terms.push(' ');
            covers[i].terms.push_str(&t.artist.to_lowercase());
            covers[i].terms.push(' ');
            covers[i].terms.push_str(&t.album.to_lowercase());
        } else {
            index.insert(url.clone(), covers.len());
            covers.push(Choice {
                url,
                caption: format!("{} · {}", t.title, t.artist),
                terms: format!("{} {} {}", t.title, t.artist, t.album).to_lowercase(),
            });
        }
    }
    covers
}

struct Editor {
    images: ImageCache,
    preview: CoverImage,
    generated: gtk::Image,
    stack: gtk::Stack,
    options: Vec<Choice>,
    filtered: RefCell<Vec<usize>>,
    selected: RefCell<Vec<usize>>,
    page: Cell<usize>,
    mosaic: gtk::ToggleButton,
    grid: gtk::Grid,
    prev: gtk::Button,
    next: gtk::Button,
    pages: gtk::Label,
    hint: gtk::Label,
    save: gtk::Button,
    change: RefCell<CoverChange>,
    pending: RefCell<Option<tokio::task::AbortHandle>>,
    epoch: Cell<u64>,
}
impl Editor {
    fn stop(&self) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        if let Some(job) = self.pending.take() {
            job.abort();
        }
    }
    fn generate(self: &Rc<Self>, source: ArtSource) {
        self.stop();
        let epoch = self.epoch.get();
        self.save.set_sensitive(false);
        self.hint.set_text("Preparando la vista previa…");
        let task = self.images.prepare_art(source);
        self.pending.replace(Some(task.abort_handle()));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task
                .await
                .map_err(|_| "No se pudo preparar la portada.".to_string())
                .and_then(|v| v);
            let Some(e) = weak.upgrade() else {
                return;
            };
            if e.epoch.get() != epoch {
                return;
            }
            e.pending.take();
            match result {
                Ok(bytes) => {
                    let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes[..]))
                    else {
                        e.hint.set_text("No se pudo leer la imagen. Elige otra.");
                        return;
                    };
                    e.generated.set_paintable(Some(&texture));
                    e.stack.set_visible_child_name("new");
                    e.change.replace(CoverChange::Image(bytes));
                    let n = e.selected.borrow().len();
                    if n > 1 {
                        e.hint.set_text(&format!(
                            "{n} de 4 · El orden de selección define el mosaico."
                        ));
                    } else {
                        e.hint.set_text("Así quedará la portada al guardar.");
                    }
                    e.save.set_sensitive(true);
                }
                Err(message) => e.hint.set_text(&message),
            }
        });
    }

    fn display(self: &Rc<Self>, url: &str, change: CoverChange, message: &str) {
        self.stop();
        self.selected.borrow_mut().clear();
        self.preview.set_url(&self.images, url);
        self.stack.set_visible_child_name("current");
        self.generated.clear();
        self.change.replace(change);
        self.save.set_sensitive(true);
        self.hint.set_text(message);
        self.render();
    }

    fn pick(self: &Rc<Self>, idx: usize) {
        let mut chosen = self.selected.borrow_mut();
        if self.mosaic.is_active() {
            if let Some(pos) = chosen.iter().position(|&i| i == idx) {
                chosen.remove(pos);
            } else if chosen.len() == 4 {
                self.hint.set_text("Quita una portada para elegir otra.");
                return;
            } else {
                chosen.push(idx);
            }
        } else {
            chosen.clear();
            chosen.push(idx);
        }
        let urls = chosen
            .iter()
            .map(|&i| self.options[i].url.clone())
            .collect::<Vec<_>>();
        drop(chosen);
        self.render();
        if self.mosaic.is_active() && urls.len() < 2 {
            self.stop();
            self.stack.set_visible_child_name("current");
            self.save.set_sensitive(false);
            self.hint
                .set_text("Elige entre 2 y 4 portadas para el mosaico.");
        } else {
            self.generate(ArtSource::Covers(urls));
        }
    }

    fn render(self: &Rc<Self>) {
        while let Some(c) = self.grid.first_child() {
            self.grid.remove(&c);
        }
        let items = self.filtered.borrow();
        let page = self.page.get();
        let pages = items.len().div_ceil(PAGE);
        self.prev.set_sensitive(page > 0);
        self.next.set_sensitive(page + 1 < pages);
        self.pages.set_text(&if pages == 0 {
            "Sin resultados".into()
        } else {
            format!("{} / {pages}", page + 1)
        });
        for (pos, &idx) in items.iter().skip(page * PAGE).take(PAGE).enumerate() {
            let c = &self.options[idx];
            let btn = gtk::Button::new();
            btn.add_css_class("art-choice");
            btn.set_tooltip_text(Some(&c.caption));
            btn.update_property(&[gtk::accessible::Property::Label(&c.caption)]);
            let overlay = gtk::Overlay::new();
            let img = CoverImage::new(76, 192, false);
            img.set_url(&self.images, &c.url);
            overlay.set_child(Some(&img.widget));
            if let Some(i) = self.selected.borrow().iter().position(|&n| n == idx) {
                btn.add_css_class("chosen");
                let badge = gtk::Label::new(Some(&(i + 1).to_string()));
                badge.set_halign(gtk::Align::End);
                badge.set_valign(gtk::Align::Start);
                badge.add_css_class("art-number");
                overlay.add_overlay(&badge);
            }
            btn.set_child(Some(&overlay));
            let weak = Rc::downgrade(self);
            btn.connect_clicked(move |_| {
                if let Some(e) = weak.upgrade() {
                    e.pick(idx)
                }
            });
            self.grid
                .attach(&btn, (pos % 4) as i32, (pos / 4) as i32, 1, 1);
        }
    }
}

pub fn show(
    parent: &adw::ApplicationWindow,
    images: &ImageCache,
    detail: PlaylistDetail,
    original: String,
    tx: Sender<AppCommand>,
) {
    let id = detail.playlist.id.clone();
    let current = detail.playlist.cover.clone();
    let original = if original.trim().is_empty() {
        detail
            .tracks
            .first()
            .map(|t| t.cover_large.clone())
            .unwrap_or_default()
    } else {
        original
    };
    let dialog = adw::Dialog::builder()
        .title("Editar playlist")
        .content_width(436)
        .content_height(534)
        .build();
    let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
    shell.add_css_class("playlist-editor");
    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancelar");
    let save = gtk::Button::with_label("Guardar");
    save.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&save);
    shell.append(&header);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_top(12);
    body.set_margin_bottom(16);
    body.set_margin_start(18);
    body.set_margin_end(18);
    let sc = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&body)
        .build();
    shell.append(&sc);
    dialog.set_child(Some(&shell));
    let hero = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let preview = CoverImage::new(118, 192, false);
    preview.set_url(images, &current);
    let generated = gtk::Image::new();
    generated.set_pixel_size(118);
    let stack = gtk::Stack::new();
    stack.set_valign(gtk::Align::Center);
    stack.add_css_class("spozone-cover-lg");
    stack.set_overflow(gtk::Overflow::Hidden);
    stack.add_named(&preview.widget, Some("current"));
    stack.add_named(&generated, Some("new"));
    hero.append(&stack);
    let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
    fields.set_hexpand(true);
    let name = gtk::Entry::new();
    name.set_placeholder_text(Some("Nombre de la playlist"));
    name.set_text(&detail.playlist.name);
    name.update_property(&[gtk::accessible::Property::Label("Nombre de la playlist")]);
    let file = gtk::Button::with_label("Elegir imagen…");
    file.set_tooltip_text(Some(
        "JPG, PNG o WebP · Hasta 24 MB · Recorte cuadrado centrado",
    ));
    let restore = gtk::Button::with_label("Restaurar portada original");
    restore.add_css_class("flat");
    fields.append(&name);
    fields.append(&file);
    fields.append(&restore);
    hero.append(&fields);
    body.append(&hero);
    let reset = gtk::Button::from_icon_name("edit-undo-symbolic");
    reset.set_tooltip_text(Some("Deshacer cambios de portada"));
    reset.add_css_class("flat");
    let feedback = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let hint = gtk::Label::new(Some(
        "Elige una imagen o usa las portadas de tus canciones.",
    ));
    hint.set_wrap(true);
    hint.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    hint.add_css_class("spozone-muted");
    hint.set_xalign(0.);
    hint.set_hexpand(true);
    feedback.append(&hint);
    feedback.append(&reset);
    body.append(&feedback);
    let options = choices(detail);
    let single = gtk::ToggleButton::with_label("Una portada");
    let mosaic = gtk::ToggleButton::with_label("Mosaico");
    mosaic.set_group(Some(&single));
    single.set_active(true);
    let modes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    modes.add_css_class("linked");
    modes.set_homogeneous(true);
    modes.append(&single);
    modes.append(&mosaic);
    mosaic.set_sensitive(options.len() >= 2);
    if options.len() < 2 {
        mosaic.set_tooltip_text(Some("Necesitas dos portadas distintas."));
    }
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Buscar en la playlist"));
    search.set_hexpand(true);
    let prev = gtk::Button::from_icon_name("go-previous-symbolic");
    prev.set_tooltip_text(Some("Página anterior"));
    let next = gtk::Button::from_icon_name("go-next-symbolic");
    next.set_tooltip_text(Some("Página siguiente"));
    let pages = gtk::Label::new(None);
    tools.append(&search);
    tools.append(&prev);
    tools.append(&pages);
    tools.append(&next);
    let grid = gtk::Grid::new();
    grid.set_halign(gtk::Align::Center);
    grid.set_row_spacing(8);
    grid.set_column_spacing(10);
    if options.len() <= 4 {
        dialog.set_content_height(440);
    }
    if options.is_empty() {
        hint.set_text(
            "Esta playlist aún no tiene carátulas. Puedes elegir una imagen de tu equipo.",
        );
        dialog.set_content_height(270);
    } else {
        body.append(&modes);
        body.append(&tools);
        body.append(&grid);
    }
    let editor = Rc::new(Editor {
        images: images.clone(),
        stack,
        preview,
        generated,
        filtered: RefCell::new((0..options.len()).collect()),
        options,
        selected: Default::default(),
        page: Default::default(),
        grid,
        prev: prev.clone(),
        next: next.clone(),
        pages,
        hint,
        save: save.clone(),
        mosaic: mosaic.clone(),
        change: RefCell::new(CoverChange::Keep),
        pending: Default::default(),
        epoch: Default::default(),
    });
    editor.render();
    for (btn, delta) in [(prev, -1), (next, 1)] {
        let weak = Rc::downgrade(&editor);
        btn.connect_clicked(move |_| {
            if let Some(e) = weak.upgrade() {
                e.page.set(e.page.get().saturating_add_signed(delta));
                e.render();
            }
        });
    }
    let weak = Rc::downgrade(&editor);
    search.connect_search_changed(move |s| {
        if let Some(e) = weak.upgrade() {
            let q = s.text().trim().to_lowercase();
            e.filtered.replace(
                e.options
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| c.terms.contains(&q).then_some(i))
                    .collect(),
            );
            e.page.set(0);
            e.render();
        }
    });
    let weak = Rc::downgrade(&editor);
    let saved = current.clone();
    reset.connect_clicked(move |_| {
        if let Some(e) = weak.upgrade() {
            e.display(
                &saved,
                CoverChange::Keep,
                "Se mantendrá la portada guardada.",
            );
        }
    });
    let weak = Rc::downgrade(&editor);
    mosaic.connect_toggled(move |b| {
        if let Some(e) = weak.upgrade() {
            e.display(
                &current,
                CoverChange::Keep,
                if b.is_active() {
                    "Elige de 2 a 4 portadas en el orden que prefieras."
                } else {
                    "Elige una portada de la playlist."
                },
            );
        }
    });
    let weak = Rc::downgrade(&editor);
    restore.connect_clicked(move |_| {
        if let Some(e) = weak.upgrade() {
            e.display(
                &original,
                CoverChange::Restore,
                "Se usará la portada original.",
            );
        }
    });
    let weak = Rc::downgrade(&editor);
    file.connect_clicked(move |btn| {
        let picker = gtk::FileDialog::builder()
            .title("Elige una portada")
            .build();
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Imágenes JPG, PNG o WebP"));
        for ext in ["jpeg", "jpg", "png", "webp"] {
            filter.add_suffix(ext);
        }
        picker.set_default_filter(Some(&filter));
        let weak = weak.clone();
        picker.open(
            btn.root().and_downcast::<gtk::Window>().as_ref(),
            gio::Cancellable::NONE,
            move |result| {
                if let Some(e) = weak.upgrade()
                    && let Ok(f) = result
                    && let Some(path) = f.path()
                {
                    e.selected.borrow_mut().clear();
                    e.render();
                    e.generate(ArtSource::File(path));
                }
            },
        );
    });
    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let d = dialog.downgrade();
    let weak = Rc::downgrade(&editor);
    save.connect_clicked(move |b| {
        let (Some(dialog), Some(e)) = (d.upgrade(), weak.upgrade()) else {
            return;
        };
        let name = name.text().trim().to_owned();
        if name.is_empty() {
            e.hint.set_text("Escribe un nombre para la playlist.");
            return;
        }
        let (reply, rx) = async_channel::bounded(1);
        if tx
            .try_send(AppCommand::SavePlaylistEdit {
                id: id.clone(),
                name,
                cover: e.change.borrow().clone(),
                reply,
            })
            .is_err()
        {
            e.hint.set_text("No se pudo guardar la playlist.");
            return;
        }
        b.set_sensitive(false);
        dialog.set_can_close(false);
        glib::spawn_future_local(async move {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err("No se pudo guardar la playlist.".into()));
            dialog.set_can_close(true);
            match result {
                Ok(()) => {
                    dialog.close();
                }
                Err(message) => {
                    e.hint.set_text(&message);
                    e.save.set_sensitive(true);
                }
            }
        });
    });
    dialog.connect_closed(move |_| editor.stop());
    dialog.present(Some(parent));
}
#[cfg(test)]
pub(crate) fn exercise(
    parent: &adw::ApplicationWindow,
    cache: &ImageCache,
    mut sample: crate::models::Track,
) {
    fn drain(ms: u64) {
        glib::MainContext::default()
            .block_on(glib::timeout_future(std::time::Duration::from_millis(ms)));
    }
    fn find(widget: &gtk::Widget, test: &impl Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
        if test(widget) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            if let Some(found) = find(&c, test) {
                return Some(found);
            }
            child = c.next_sibling();
        }
        None
    }
    let mut tracks = vec![];
    let mut paths = vec![];
    for (i, color) in [
        [228, 158, 105],
        [39, 30, 61],
        [163, 188, 251],
        [210, 117, 134],
    ]
    .into_iter()
    .enumerate()
    {
        sample.cover_large = format!("https://example.invalid/cover-{}/{i}", std::process::id());
        sample.title = format!("Canción {i}");
        sample.artist = "Artista".into();
        let path = ImageCache::disk_path(&sample.cover_large, 192);
        image::RgbImage::from_pixel(192, 192, image::Rgb(color))
            .save(&path)
            .unwrap();
        paths.push(path);
        tracks.push(sample.clone());
    }
    let (tx, rx) = async_channel::unbounded();

    let detail = PlaylistDetail {
        download_folder: None,
        playlist: crate::models::Playlist {
            id: "42".into(),
            name: "Noche".into(),
            cover: tracks[0].cover_large.clone(),
            track_count: 4,
            is_local: true,
        },
        tracks,
    };
    show(parent, cache, detail, String::new(), tx);
    parent.present();
    drain(300);
    let dialog = parent.visible_dialog().unwrap();
    let root = dialog.child().unwrap();
    let button = |name: &str| {
        find(&root, &|w| {
            w.downcast_ref::<gtk::Button>()
                .is_some_and(|b| b.label().as_deref() == Some(name))
        })
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
    };
    let name = find(&root, &|w| w.is::<gtk::Entry>())
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    name.set_text("  ");
    button("Guardar").emit_clicked();
    assert!(rx.is_empty());
    name.set_text("Luna");
    button("Mosaico").emit_clicked();
    for idx in [2, 0, 3, 1] {
        let grid = find(&root, &|w| w.has_css_class("art-choice"))
            .unwrap()
            .parent()
            .unwrap()
            .downcast::<gtk::Grid>()
            .unwrap();
        grid.child_at(idx, 0)
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        if idx == 2 {
            assert!(!button("Guardar").is_sensitive());
        }
    }
    for _ in 0..100 {
        if button("Guardar").is_sensitive() {
            break;
        }
        drain(40);
    }
    assert!(button("Guardar").is_sensitive());
    drain(150);
    button("Guardar").emit_clicked();
    let AppCommand::SavePlaylistEdit {
        id,
        name,
        cover: CoverChange::Image(bytes),
        reply,
    } = rx.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!((id.as_str(), name.as_str()), ("42", "Luna"));
    let img = image::load_from_memory(&bytes).unwrap().into_rgb8();
    assert_eq!(img.dimensions(), (512, 512));
    assert!(img.get_pixel(50, 50)[2] > 230);
    reply.try_send(Ok(())).unwrap();
    drain(320);
    assert!(parent.visible_dialog().is_none());
    drop(dialog);
    drop(root);
    drain(100);
    assert_eq!(
        rx.sender_count(),
        0,
        "El diálogo cerrado conservó el canal de guardado"
    );
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}
