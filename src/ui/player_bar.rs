use crate::app::AppCommand;
use crate::cache::images::ImageCache;
use crate::models::{RepeatMode, Track, format_duration};
use crate::ui::cover::CoverImage;
use async_channel::Sender;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub struct PlayerBar {
    pub root: gtk4::CenterBox,
    cover: CoverImage,
    title_label: gtk4::Label,
    artist_label: gtk4::Label,
    like_btn: gtk4::Button,
    shuffle_btn: gtk4::Button,
    play_btn: gtk4::Button,
    repeat_btn: gtk4::MenuButton,
    repeat_mode: Rc<Cell<RepeatMode>>,
    autoplay_btn: gtk4::Button,
    elapsed_label: gtk4::Label,
    duration_label: gtk4::Label,
    seek_scale: gtk4::Scale,
    vol_scale: gtk4::Scale,
    now_playing_btn: gtk4::Button,
    lyrics_btn: gtk4::Button,
    queue_btn: gtk4::Button,
    downloads_btn: gtk4::Button,
    downloads_lbl: gtk4::Label,
    current_track: Rc<RefCell<Option<Track>>>,
    duration_secs: Rc<Cell<f64>>,
    updating_vol: Rc<Cell<bool>>,
}

impl PlayerBar {
    pub fn new(
        initial_volume: f64,
        initial_shuffle: bool,
        initial_repeat: RepeatMode,
        initial_autoplay: bool,
        cmd_tx: Sender<AppCommand>,
    ) -> Self {
        let root = gtk4::CenterBox::new();
        root.add_css_class("spozone-player-bar");
        root.set_height_request(72);

        let current_track: Rc<RefCell<Option<Track>>> = Rc::new(RefCell::new(None));
        let duration_secs = Rc::new(Cell::new(0.0_f64));
        let updating_vol = Rc::new(Cell::new(false));

        let left = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        left.set_valign(gtk4::Align::Center);
        left.set_width_request(240);
        root.set_width_request(900);

        let cover = CoverImage::new(50, 160, false);
        let cover_btn = gtk4::Button::new();
        cover_btn.add_css_class("spozone-link-btn");
        cover_btn.set_valign(gtk4::Align::Center);
        cover_btn.set_child(Some(&cover.widget));

        let ct = current_track.clone();
        let tx = cmd_tx.clone();
        cover_btn.connect_clicked(move |_| {
            if let Some(t) = ct.borrow().as_ref()
                && !t.album_id.is_empty()
            {
                let _ = tx.send_blocking(AppCommand::OpenAlbum(t.album_id.clone()));
            }
        });

        let meta = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        meta.set_valign(gtk4::Align::Center);
        meta.set_hexpand(true);

        let title_label = gtk4::Label::new(Some("Sin reproducción"));
        title_label.set_xalign(0.0);
        title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        title_label.set_max_width_chars(24);

        let artist_btn = gtk4::Button::new();
        artist_btn.add_css_class("spozone-link-btn");
        artist_btn.set_halign(gtk4::Align::Start);
        let artist_label = gtk4::Label::new(Some("Spozone"));
        artist_label.set_xalign(0.0);
        artist_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        artist_label.set_max_width_chars(24);
        artist_btn.set_child(Some(&artist_label));

        let ct = current_track.clone();
        let tx = cmd_tx.clone();
        artist_btn.connect_clicked(move |_| {
            if let Some(t) = ct.borrow().as_ref()
                && !t.artist_id.is_empty()
            {
                let _ = tx.send_blocking(AppCommand::OpenArtist(t.artist_id.clone()));
            }
        });

        meta.append(&title_label);
        meta.append(&artist_btn);

        let like_btn = gtk4::Button::with_label("♡");
        like_btn.add_css_class("spozone-heart-btn");
        like_btn.set_tooltip_text(Some("Me gusta"));
        let ct = current_track.clone();
        let tx = cmd_tx.clone();
        like_btn.connect_clicked(move |_| {
            if let Some(t) = ct.borrow().clone() {
                let _ = tx.send_blocking(AppCommand::ToggleLike(t));
            }
        });

        left.append(&cover_btn);
        left.append(&meta);
        left.append(&like_btn);
        let alternate = gtk4::Button::from_icon_name("view-refresh-symbolic");
        alternate.add_css_class("flat");
        alternate.set_tooltip_text(Some("¿Versión incorrecta? Buscar otra grabación"));
        let tx = cmd_tx.clone();
        alternate.connect_clicked(move |_| {
            let _ = tx.try_send(AppCommand::AlternateVersion);
        });
        left.append(&alternate);

        let center = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        center.set_valign(gtk4::Align::Center);
        center.set_width_request(302);
        center.set_hexpand(true);

        let controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        controls.set_halign(gtk4::Align::Center);

        let shuffle_btn = icon_btn("media-playlist-shuffle-symbolic", "Mezclar la cola");
        let prev_btn = icon_btn("media-skip-backward-symbolic", "Anterior");
        let play_btn = gtk4::Button::from_icon_name("media-playback-start-symbolic");
        play_btn.add_css_class("spozone-play-btn");
        play_btn.set_tooltip_text(Some("Reproducir / Pausar"));
        let next_btn = icon_btn("media-skip-forward-symbolic", "Siguiente");
        let repeat_btn = gtk4::MenuButton::new();
        repeat_btn.add_css_class("spozone-icon-btn");
        repeat_btn.set_direction(gtk4::ArrowType::Up);
        let repeat_mode = Rc::new(Cell::new(initial_repeat));

        let autoplay_btn = gtk4::Button::new();
        let waves = gtk4::DrawingArea::new();
        waves.set_halign(gtk4::Align::Center);
        waves.set_valign(gtk4::Align::Center);
        waves.set_content_width(20);
        waves.set_content_height(20);
        waves.set_draw_func(|area, c, _, _| {
            let color = area.color();
            c.set_source_rgba(
                color.red() as _,
                color.green() as _,
                color.blue() as _,
                color.alpha() as _,
            );
            c.set_line_width(1.6);
            c.set_line_cap(gtk4::cairo::LineCap::Round);
            c.arc(10., 10., 2., 0., std::f64::consts::TAU);
            let _ = c.fill();
            for a in [0., std::f64::consts::PI] {
                for r in [5., 8.5] {
                    c.arc(10., 10., r, a - 0.77, a + 0.77);
                    let _ = c.stroke();
                }
            }
        });
        autoplay_btn.set_child(Some(&waves));
        autoplay_btn.add_css_class("spozone-icon-btn");
        autoplay_btn.set_tooltip_text(Some(
            "Radio automática · sigue con canciones similares al terminar la playlist",
        ));

        let tx = cmd_tx.clone();
        shuffle_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::ToggleShuffle);
        });
        let tx = cmd_tx.clone();
        prev_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::PrevTrack);
        });
        let tx = cmd_tx.clone();
        play_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::TogglePlayPause);
        });
        let tx = cmd_tx.clone();
        next_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::NextTrack);
        });
        let tx = cmd_tx.clone();
        let mode = repeat_mode.clone();
        repeat_btn.set_create_popup_func(move |mb| {
            let pop = gtk4::Popover::new();
            pop.add_css_class("spozone-popover");
            let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
            for (value, label) in [
                (RepeatMode::Off, "Sin repetir"),
                (RepeatMode::One, "Repetir canción"),
                (RepeatMode::All, "Repetir playlist"),
            ] {
                let b = gtk4::Button::with_label(label);
                b.add_css_class(if value == mode.get() {
                    "spozone-accent-btn"
                } else {
                    "flat"
                });
                let tx = tx.clone();
                let p = pop.downgrade();
                b.connect_clicked(move |_| {
                    let _ = tx.try_send(AppCommand::SetRepeat(value));
                    if let Some(p) = p.upgrade() {
                        p.popdown();
                    }
                });
                menu.append(&b);
            }
            pop.set_child(Some(&menu));
            crate::ui::track_list::attach_menu(mb, &pop);
        });
        let tx = cmd_tx.clone();
        autoplay_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::ToggleAutoplay);
        });

        for btn in [&shuffle_btn, &prev_btn, &play_btn, &next_btn, &autoplay_btn] {
            btn.set_valign(gtk4::Align::Center);
        }
        repeat_btn.set_valign(gtk4::Align::Center);
        controls.append(&shuffle_btn);
        controls.append(&prev_btn);
        controls.append(&play_btn);
        controls.append(&next_btn);
        controls.append(&repeat_btn);
        controls.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
        controls.append(&autoplay_btn);

        let progress_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let elapsed_label = gtk4::Label::new(Some("0:00"));
        elapsed_label.add_css_class("spozone-muted");
        elapsed_label.set_width_chars(5);
        elapsed_label.set_xalign(1.0);

        let seek_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 0.5);
        seek_scale.add_css_class("spozone-scale");
        seek_scale.set_draw_value(false);
        seek_scale.set_hexpand(true);

        let tx = cmd_tx.clone();
        let dur_c = duration_secs.clone();
        seek_scale.connect_change_value(move |_, _, val| {
            let max = dur_c.get().max(1.0);
            let clamped = val.clamp(0.0, max);
            let _ = tx.send_blocking(AppCommand::SeekAbsolute(clamped));
            glib::Propagation::Proceed
        });

        let duration_label = gtk4::Label::new(Some("0:00"));
        duration_label.add_css_class("spozone-muted");
        duration_label.set_width_chars(5);
        duration_label.set_xalign(0.0);

        progress_row.append(&elapsed_label);
        progress_row.append(&seek_scale);
        progress_row.append(&duration_label);

        center.append(&controls);
        center.append(&progress_row);

        let right = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        right.set_valign(gtk4::Align::Center);
        right.set_halign(gtk4::Align::End);
        // El contador comparte espacio con el volumen si la ventana es estrecha.

        let downloads_btn = gtk4::Button::new();
        downloads_btn.add_css_class("spozone-icon-btn");
        downloads_btn.set_tooltip_text(Some("Descargas"));
        let dl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        dl_row.set_halign(gtk4::Align::Center);
        dl_row.set_valign(gtk4::Align::Center);
        let dl_icon = gtk4::Image::from_icon_name("folder-download-symbolic");
        dl_icon.set_pixel_size(16);
        let downloads_lbl = gtk4::Label::new(Some(""));
        downloads_lbl.add_css_class("spozone-dl-count");
        downloads_lbl.set_visible(false);
        dl_row.append(&dl_icon);
        dl_row.append(&downloads_lbl);
        downloads_btn.set_child(Some(&dl_row));
        downloads_btn.set_visible(false);

        let now_playing_btn = icon_btn(
            "audio-x-generic-symbolic",
            "Ahora suena (canción y artista)",
        );
        let lyrics_btn = gtk4::Button::new();
        lyrics_btn.add_css_class("spozone-icon-btn");
        lyrics_btn.set_tooltip_text(Some("Letra sincronizada"));
        for (btn, score) in [(&lyrics_btn, true), (&now_playing_btn, false)] {
            let icon = gtk4::DrawingArea::new();
            icon.set_halign(gtk4::Align::Center);
            icon.set_valign(gtk4::Align::Center);
            icon.set_content_width(20);
            icon.set_content_height(20);
            icon.set_draw_func(move |area, c, _, _| {
                let color = area.color();
                c.set_source_rgba(
                    color.red() as _,
                    color.green() as _,
                    color.blue() as _,
                    color.alpha() as _,
                );
                c.set_line_width(1.6);
                c.set_line_cap(gtk4::cairo::LineCap::Round);
                if score {
                    for y in [4., 8., 12., 16.] {
                        c.move_to(1., y);
                        c.line_to(8., y);
                    }
                    c.move_to(14., 14.);
                    c.line_to(14., 3.);
                    c.line_to(18., 6.);
                } else {
                    c.move_to(7., 15.);
                    c.line_to(7., 5.);
                    c.line_to(17., 3.);
                    c.line_to(17., 13.);
                }
                let _ = c.stroke();
                for &(x, y) in if score {
                    &[(11.8, 14.6)][..]
                } else {
                    &[(4.8, 15.5), (14.8, 13.5)][..]
                } {
                    c.arc(x, y, 2.9, 0., std::f64::consts::TAU);
                    let _ = c.fill();
                }
            });
            btn.set_child(Some(&icon));
        }
        let queue_btn = icon_btn("view-list-bullet-symbolic", "Cola de reproducción");

        let tx = cmd_tx.clone();
        downloads_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::ToggleDownloadsPanel);
        });
        let tx = cmd_tx.clone();
        now_playing_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::ToggleNowPlayingPanel);
        });
        let tx = cmd_tx.clone();
        lyrics_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::ToggleLyricsPanel);
        });
        let tx = cmd_tx.clone();
        queue_btn.connect_clicked(move |_| {
            let _ = tx.send_blocking(AppCommand::ToggleQueuePanel);
        });

        let vol_icon = gtk4::Image::from_icon_name("audio-volume-high-symbolic");
        let vol_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 1.0, 0.02);
        vol_scale.add_css_class("spozone-scale");
        vol_scale.set_draw_value(false);
        vol_scale.set_width_request(52);
        vol_scale.set_hexpand(true);
        right.set_width_request(302);
        vol_scale.set_value(initial_volume.clamp(0.0, 1.0));

        let uv = updating_vol.clone();
        vol_scale.connect_value_changed(move |s| {
            if !uv.get() {
                let _ = cmd_tx.send_blocking(AppCommand::SetVolume(s.value()));
            }
        });

        for btn in [&downloads_btn, &now_playing_btn, &lyrics_btn, &queue_btn] {
            btn.set_valign(gtk4::Align::Center);
        }
        right.append(&downloads_btn);
        right.append(&now_playing_btn);
        right.append(&lyrics_btn);
        right.append(&queue_btn);
        right.append(&vol_icon);

        root.set_start_widget(Some(&left));
        root.set_center_widget(Some(&center));
        let volume_area = libadwaita::Clamp::new();
        volume_area.set_maximum_size(92);
        volume_area.set_tightening_threshold(52);
        volume_area.set_child(Some(&vol_scale));
        right.append(&volume_area);
        root.set_end_widget(Some(&right));

        let bar = Self {
            root,
            cover,
            title_label,
            artist_label,
            like_btn,
            shuffle_btn,
            play_btn,
            repeat_btn,
            repeat_mode,
            autoplay_btn,
            elapsed_label,
            duration_label,
            seek_scale,
            vol_scale,
            now_playing_btn,
            lyrics_btn,
            queue_btn,
            downloads_btn,
            downloads_lbl,
            current_track,
            duration_secs,
            updating_vol,
        };
        bar.set_shuffle(initial_shuffle);
        bar.set_repeat(initial_repeat);
        bar.set_autoplay(initial_autoplay);
        bar
    }

    pub fn set_cover_size(&self, px: i32) {
        self.cover.set_display_size(px.clamp(44, 128));
    }

    pub fn set_track(&self, cache: &ImageCache, track: &Track, liked: bool, loading: bool) {
        *self.current_track.borrow_mut() = Some(track.clone());
        self.title_label.set_text(&track.title);
        self.artist_label.set_tooltip_text(None);
        self.artist_label.set_text(if loading {
            "Cargando audio..."
        } else {
            &track.artist
        });
        self.cover.set_url(cache, &track.cover_small);
        self.set_liked(liked);
        self.set_duration(track.duration_secs as f64);
        self.set_position(0.0);
    }

    pub fn clear_track(&self) {
        self.current_track.borrow_mut().take();
        self.cover.clear();
        self.title_label.set_text("Sin reproducción");
        self.artist_label.set_text("Spozone");
        self.artist_label.set_tooltip_text(None);
        self.set_playing(false);
        self.set_liked(false);
        self.set_duration(0.);
        self.duration_label.set_text("0:00");
        self.set_position(0.);
    }
    pub fn set_ready_artist(&self) {
        self.artist_label.set_tooltip_text(None);
        if let Some(t) = self.current_track.borrow().as_ref() {
            self.artist_label.set_text(&t.artist);
        }
    }

    pub fn set_status_message(&self, msg: &str) {
        self.artist_label.set_text(msg);
        self.artist_label.set_tooltip_text(Some(msg));
    }

    pub fn set_playing(&self, playing: bool) {
        self.play_btn.set_icon_name(if playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
    }

    pub fn set_liked(&self, liked: bool) {
        if liked {
            self.like_btn.add_css_class("active");
            self.like_btn.set_label("♥");
        } else {
            self.like_btn.remove_css_class("active");
            self.like_btn.set_label("♡");
        }
    }

    pub fn set_duration(&self, secs: f64) {
        let s = secs.max(1.0);
        self.duration_secs.set(s);
        self.seek_scale.set_range(0.0, s);
        self.duration_label
            .set_text(&format_duration(s.round() as u64));
    }

    pub fn set_position(&self, secs: f64) {
        self.seek_scale
            .set_value(secs.clamp(0.0, self.duration_secs.get().max(1.0)));
        self.elapsed_label
            .set_text(&format_duration(secs.max(0.0).round() as u64));
    }

    pub fn set_volume(&self, vol: f64) {
        self.updating_vol.set(true);
        self.vol_scale.set_value(vol.clamp(0.0, 1.0));
        self.updating_vol.set(false);
    }

    pub fn set_shuffle(&self, enabled: bool) {
        if enabled {
            self.shuffle_btn.add_css_class("active");
        } else {
            self.shuffle_btn.remove_css_class("active");
        }
    }

    pub fn set_autoplay(&self, enabled: bool) {
        if enabled {
            self.autoplay_btn.add_css_class("active");
        } else {
            self.autoplay_btn.remove_css_class("active");
        }
    }

    pub fn set_repeat(&self, mode: RepeatMode) {
        self.repeat_mode.set(mode);
        self.repeat_btn.set_tooltip_text(Some(match mode {
            RepeatMode::Off => "Sin repetir",
            RepeatMode::One => "Repetir canción",
            RepeatMode::All => "Repetir playlist",
        }));
        match mode {
            RepeatMode::Off => {
                self.repeat_btn.remove_css_class("active");
                self.repeat_btn
                    .set_icon_name("media-playlist-repeat-symbolic");
            }
            RepeatMode::All => {
                self.repeat_btn.add_css_class("active");
                self.repeat_btn
                    .set_icon_name("media-playlist-repeat-symbolic");
            }
            RepeatMode::One => {
                self.repeat_btn.add_css_class("active");
                self.repeat_btn
                    .set_icon_name("media-playlist-repeat-song-symbolic");
            }
        }
    }

    pub fn set_downloads_badge(&self, active_count: usize) {
        if active_count > 0 {
            if self.downloads_lbl.is_visible()
                && self.downloads_lbl.text() == active_count.to_string()
            {
                return;
            }
            self.downloads_btn.set_visible(true);
            self.downloads_lbl.set_text(&active_count.to_string());
            self.downloads_lbl.set_visible(true);
            self.downloads_btn
                .set_tooltip_text(Some(&format!("Descargas ({active_count} en curso)")));
        } else {
            self.downloads_lbl.set_visible(false);
            self.downloads_btn.set_tooltip_text(Some("Descargas"));
        }
    }

    pub fn set_panel_state(
        &self,
        now_playing_open: bool,
        lyrics_open: bool,
        queue_open: bool,
        downloads_open: bool,
    ) {
        if now_playing_open {
            self.now_playing_btn.add_css_class("active");
        } else {
            self.now_playing_btn.remove_css_class("active");
        }
        if lyrics_open {
            self.lyrics_btn.add_css_class("active");
        } else {
            self.lyrics_btn.remove_css_class("active");
        }
        if queue_open {
            self.queue_btn.add_css_class("active");
        } else {
            self.queue_btn.remove_css_class("active");
        }
        if downloads_open {
            self.downloads_btn.add_css_class("active");
            self.downloads_btn.set_visible(true);
        } else {
            self.downloads_btn.remove_css_class("active");
        }
    }
}

fn icon_btn(icon: &str, tooltip: &str) -> gtk4::Button {
    let btn = gtk4::Button::from_icon_name(icon);
    btn.add_css_class("spozone-icon-btn");
    btn.set_tooltip_text(Some(tooltip));
    btn
}
