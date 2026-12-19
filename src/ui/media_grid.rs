use crate::app::AppCommand;
use crate::cache::images::ImageCache;
use crate::models::{Album, Artist, Playlist};
use crate::ui::cover::CoverImage;
use async_channel::Sender;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;

#[derive(Clone)]
pub enum MediaCard {
    Album(Album),
    Artist(Artist),
    Playlist(Playlist),
}

impl MediaCard {
    fn title(&self) -> &str {
        match self {
            Self::Album(a) => &a.title,
            Self::Artist(a) => &a.name,
            Self::Playlist(p) => &p.name,
        }
    }

    fn subtitle(&self) -> String {
        match self {
            Self::Album(a) => a.artist.clone(),
            Self::Artist(_) => "Artista".to_string(),
            Self::Playlist(p) => format!("{} canciones", p.track_count),
        }
    }

    fn image_url(&self) -> &str {
        match self {
            Self::Album(a) => &a.cover,
            Self::Artist(a) => &a.picture,
            Self::Playlist(p) => &p.cover,
        }
    }
}

#[derive(Clone)]
struct CardWidgets {
    cover: CoverImage,
    title: gtk4::Label,
    subtitle: gtk4::Label,
}

#[derive(Clone)]
pub struct MediaGrid {
    pub widget: gtk4::GridView,
    store: gio::ListStore,
}

impl MediaGrid {
    pub fn new(images: ImageCache, circular: bool, cmd_tx: Sender<AppCommand>) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk4::NoSelection::new(Some(store.clone()));
        let factory = gtk4::SignalListItemFactory::new();

        factory.connect_setup(move |_, item| {
            let Some(list_item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
            card.add_css_class("spozone-card");
            card.set_width_request(156);
            card.set_margin_top(4);
            card.set_margin_bottom(4);
            card.set_margin_start(4);
            card.set_margin_end(4);

            let cover = CoverImage::new(136, 180, circular);

            let title = gtk4::Label::new(None);
            title.set_xalign(if circular { 0.5 } else { 0.0 });
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title.set_max_width_chars(18);

            let subtitle = gtk4::Label::new(None);
            subtitle.add_css_class("spozone-muted");
            subtitle.set_xalign(if circular { 0.5 } else { 0.0 });
            subtitle.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            subtitle.set_max_width_chars(18);

            card.append(&cover.widget);
            card.append(&title);
            card.append(&subtitle);

            unsafe {
                card.set_data(
                    "spozone-card",
                    CardWidgets {
                        cover,
                        title,
                        subtitle,
                    },
                );
            }
            list_item.set_child(Some(&card));
        });

        let images_b = images;
        factory.connect_bind(move |_, item| {
            let Some(list_item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let Some(obj) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let card = obj.borrow::<MediaCard>();
            let Some(child) = list_item.child() else {
                return;
            };
            let Some(w) = (unsafe { child.data::<CardWidgets>("spozone-card") }) else {
                return;
            };
            let w = unsafe { w.as_ref() };

            w.title.set_text(card.title());
            w.subtitle.set_text(&card.subtitle());
            w.cover.set_url(&images_b, card.image_url());
        });

        factory.connect_unbind(|_, item| {
            if let Some(list_item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(child) = list_item.child()
                && let Some(w) = (unsafe { child.data::<CardWidgets>("spozone-card") })
            {
                unsafe { w.as_ref() }.cover.clear();
            }
        });

        factory.connect_teardown(|_, item| {
            if let Some(list_item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(child) = list_item.child()
            {
                let _ = unsafe { child.steal_data::<CardWidgets>("spozone-card") };
            }
        });

        let widget = gtk4::GridView::new(Some(selection), Some(factory));
        widget.add_css_class("spozone-grid");
        widget.set_min_columns(1);
        widget.set_max_columns(6);
        widget.set_single_click_activate(true);

        let store_a = store.clone();
        widget.connect_activate(move |_, pos| {
            if let Some(obj) = store_a.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                match &*obj.borrow::<MediaCard>() {
                    MediaCard::Album(a) => {
                        let _ = cmd_tx.send_blocking(AppCommand::OpenAlbum(a.id.clone()));
                    }
                    MediaCard::Artist(a) => {
                        let _ = cmd_tx.send_blocking(AppCommand::OpenArtist(a.id.clone()));
                    }
                    MediaCard::Playlist(p) => {
                        let _ = cmd_tx.send_blocking(AppCommand::OpenPlaylist {
                            id: p.id.clone(),
                            is_local: p.is_local,
                        });
                    }
                }
            }
        });

        Self { widget, store }
    }

    pub fn set_cards(&self, cards: Vec<MediaCard>) {
        self.store.remove_all();
        let objs: Vec<glib::BoxedAnyObject> =
            cards.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.store.extend_from_slice(&objs);
    }
}
