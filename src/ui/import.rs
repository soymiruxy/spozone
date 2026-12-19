use super::cover::CoverImage;
use crate::app::AppCommand;
use crate::cache::images::ImageCache;
use crate::catalog::importer::Preview;
use async_channel::Sender;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub fn show(
    parent: &libadwaita::ApplicationWindow,
    images: &ImageCache,
    preview: Preview,
    tx: Sender<AppCommand>,
) {
    let window = gtk4::Window::builder()
        .title("Importar playlists")
        .transient_for(parent)
        .modal(true)
        .default_width(480)
        .default_height(480.min(parent.height() - 50))
        .destroy_with_parent(true)
        .build();
    let body = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    body.set_margin_top(16);
    body.set_margin_bottom(16);
    body.set_margin_start(18);
    body.set_margin_end(18);
    let title = gtk4::Label::new(Some("Elige qué playlists guardar"));
    title.add_css_class("spozone-heading");
    title.set_xalign(0.);
    body.append(&title);
    if !preview.note.is_empty() {
        let note = gtk4::Label::new(Some(&preview.note));
        note.set_wrap(true);
        note.set_xalign(0.);
        note.set_max_width_chars(50);
        body.append(&note);
    }
    let toolbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    body.append(&toolbar);
    let rows = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&rows)
        .build();
    body.append(&scroll);
    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let cancel = gtk4::Button::with_label("Cancelar");
    let w = window.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = w.upgrade() {
            w.close();
        }
    });
    let save = gtk4::Button::new();
    save.add_css_class("spozone-accent-btn");
    save.set_hexpand(true);
    let count = Rc::new(Cell::new(preview.lists.len()));
    save.set_label(&format!("Importar ({})", count.get()));
    let mut checks = Vec::new();
    for list in &preview.lists {
        let check = gtk4::CheckButton::new();
        check.set_active(true);
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let cover = CoverImage::new(44, 88, false);
        cover.set_url(images, &list.cover);
        row.append(&cover.widget);
        let info = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        let name = gtk4::Label::new(Some(&list.name));
        name.set_xalign(0.);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let n = if list.deferred.is_some() {
            list.expected
        } else {
            list.tracks.len()
        };
        let text = if n < list.expected {
            format!("{n} de {} canciones disponibles", list.expected)
        } else if n == 1 {
            "1 canción".into()
        } else {
            format!("{n} canciones")
        };
        let detail = gtk4::Label::new(Some(&text));
        detail.set_xalign(0.);
        detail.add_css_class("spozone-muted");
        info.append(&name);
        info.append(&detail);
        row.append(&info);
        check.set_child(Some(&row));
        rows.append(&check);
        let button = save.downgrade();
        let number = count.clone();
        check.connect_toggled(move |c| {
            let n = if c.is_active() {
                number.get() + 1
            } else {
                number.get().saturating_sub(1)
            };
            number.set(n);
            if let Some(b) = button.upgrade() {
                b.set_sensitive(n > 0);
                b.set_label(&format!("Importar ({n})"));
            }
        });
        checks.push(check);
    }
    let checks = Rc::new(checks);
    for (label, value) in [("Seleccionar todo", true), ("Deseleccionar todo", false)] {
        let btn = gtk4::Button::with_label(label);
        btn.add_css_class("flat");
        let checks = checks.clone();
        btn.connect_clicked(move |_| {
            for c in checks.iter() {
                c.set_active(value);
            }
        });
        toolbar.append(&btn);
    }
    let lists = RefCell::new(preview.lists);
    let w = window.downgrade();
    save.connect_clicked(move |b| {
        b.set_sensitive(false);
        let selected = lists
            .take()
            .into_iter()
            .zip(checks.iter())
            .filter_map(|(l, c)| c.is_active().then_some(l))
            .collect();
        let _ = tx.try_send(AppCommand::SaveImport(selected));
        if let Some(w) = w.upgrade() {
            w.close();
        }
    });
    actions.append(&cancel);
    actions.append(&save);
    body.append(&actions);
    window.set_child(Some(&body));
    window.present();
}
