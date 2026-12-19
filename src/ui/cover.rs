use crate::cache::images::ImageCache;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub struct CoverImage {
    pub widget: gtk4::Box,
    image: gtk4::Image,
    generation: Rc<Cell<u64>>,
    current_url: Rc<RefCell<String>>,
    fetch_size: u32,
    circular: bool,
}

impl CoverImage {
    pub fn new(display_px: i32, fetch_size: u32, circular: bool) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        widget.set_size_request(display_px, display_px);
        widget.set_overflow(gtk4::Overflow::Hidden);
        widget.set_halign(gtk4::Align::Center);
        widget.set_valign(gtk4::Align::Center);
        widget.set_hexpand(false);
        widget.set_vexpand(false);
        if circular {
            widget.add_css_class("spozone-avatar");
        } else if display_px >= 100 {
            widget.add_css_class("spozone-cover-lg");
        } else {
            widget.add_css_class("spozone-cover");
        }

        let image = gtk4::Image::from_icon_name(if circular {
            "avatar-default-symbolic"
        } else {
            "audio-x-generic-symbolic"
        });
        image.set_pixel_size(display_px);
        image.set_halign(gtk4::Align::Center);
        image.set_valign(gtk4::Align::Center);

        widget.append(&image);

        Self {
            widget,
            image,
            generation: Rc::new(Cell::new(0)),
            current_url: Rc::new(RefCell::new(String::new())),
            fetch_size,
            circular,
        }
    }

    pub fn set_display_size(&self, display_px: i32) {
        self.widget.set_size_request(display_px, display_px);
        self.image.set_pixel_size(display_px);
    }

    pub fn clear(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.current_url.borrow_mut().clear();
        self.image.set_icon_name(Some(if self.circular {
            "avatar-default-symbolic"
        } else {
            "audio-x-generic-symbolic"
        }));
    }

    pub fn set_url(&self, cache: &ImageCache, url: &str) {
        let trimmed = url.trim();
        if !trimmed.is_empty() && self.current_url.borrow().as_str() == trimmed {
            return;
        }

        let epoch = self.generation.get().wrapping_add(1);
        self.generation.set(epoch);

        if trimmed.is_empty() {
            self.current_url.borrow_mut().clear();
            self.image.set_icon_name(Some(if self.circular {
                "avatar-default-symbolic"
            } else {
                "audio-x-generic-symbolic"
            }));
            return;
        }

        *self.current_url.borrow_mut() = trimmed.to_string();

        if let Some(tex) = cache.get_ram(trimmed, self.fetch_size) {
            self.image.set_paintable(Some(&tex));
            return;
        }

        self.image.set_icon_name(Some(if self.circular {
            "avatar-default-symbolic"
        } else {
            "audio-x-generic-symbolic"
        }));

        let img = self.image.downgrade();
        let gen_ref = self.generation.clone();
        cache.load_into(trimmed.to_string(), self.fetch_size, move |tex| {
            if gen_ref.get() == epoch
                && let Some(img) = img.upgrade()
            {
                img.set_paintable(Some(&tex));
            }
        });
    }
}
