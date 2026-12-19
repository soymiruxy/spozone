mod backend;
mod navigation;
mod playback;
use crate::audio::downloader::{DownloadMode, Downloader, PlaylistJob};
use crate::audio::mpv::{MpvEngine, MpvEvent};
use crate::audio::queue::PlayQueue;
use crate::audio::resolver::{AudioResolver, ResolvedStream};
use crate::cache::db::LibraryDb;
use crate::cache::images::{ImageCache, ensure_cover_file};
use crate::catalog::deezer::CatalogClient;
use crate::catalog::importer;
use crate::catalog::ytm::YtmClient;
use crate::config::{AppConfig, ensure_playlist_folder, load_config, save_config};
use crate::desktop::discord_rpc::{RpcUpdate, spawn_discord_rpc};
use crate::desktop::mpris::{MprisUpdate, spawn_mpris};
use crate::desktop::tray::{spawn_tray, update_tray};
use crate::lyrics::lrclib::LyricsClient;
use crate::models::{
    AlbumDetail, Artist, ArtistDetail, DownloadEntry, DownloadFormat, DownloadQuality,
    DownloadStatus, HomeData, LyricsData, Playlist, PlaylistDetail, RepeatMode, SearchMode,
    SearchResult, Track,
};
use crate::theme::ThemeManager;
use crate::ui::side_panel::SidePanelMode;
use crate::ui::sidebar::SidebarSelection;
use crate::ui::window::SpozoneWindow;
use async_channel::{Receiver, Sender};
use backend::spawn_backend;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

#[derive(Clone)]
pub struct SharedUiState {
    pub liked_ids: Rc<RefCell<HashSet<String>>>,
    pub downloaded_ids: Rc<RefCell<HashSet<String>>>,
    pub download_format: Rc<Cell<DownloadFormat>>,
    pub download_quality: Rc<Cell<DownloadQuality>>,
    pub playlists: Rc<RefCell<Vec<Playlist>>>,
    pub current_track_id: Rc<RefCell<Option<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    Search,
    Liked,
    Album(String),
    Artist(String),
    Playlist { id: String, is_local: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareTarget {
    Spotify,
    YouTubeMusic,
    YouTube,
}

#[derive(Debug)]
pub enum AppCommand {
    OpenHome,
    OpenSearch,
    OpenLiked,
    OpenAlbum(String),
    OpenArtist(String),
    OpenPlaylist {
        id: String,
        is_local: bool,
    },
    GoBack,
    Search {
        query: String,
        mode: SearchMode,
    },
    ToggleLike(Track),
    CreatePlaylist(String),
    EditPlaylist(String),
    SavePlaylistEdit {
        id: String,
        name: String,
        cover: crate::models::CoverChange,
        reply: Sender<Result<(), String>>,
    },
    DeletePlaylist(String),
    AddToPlaylist {
        playlist_id: String,
        track: Track,
    },
    RemoveFromPlaylist {
        playlist_id: String,
        index: usize,
    },
    ReorderPlaylist {
        playlist_id: String,
        from: usize,
        to: usize,
    },
    SavePublicPlaylist {
        name: String,
        tracks: Vec<Track>,
    },
    ImportLinks(String, Vec<String>),
    SaveImport(Vec<importer::Imported>),
    PlayList {
        tracks: Vec<Track>,
        start_index: usize,
    },
    Enqueue(Track),
    EnqueueMany(Vec<Track>),
    EnqueuePlaylist {
        id: String,
        is_local: bool,
    },
    PlayNext(Track),
    CopyPlaylist {
        source: Option<String>,
        tracks: Vec<Track>,
        dest: String,
    },
    RemoveQueueIndex(usize),
    ReorderQueue {
        from: usize,
        to: usize,
    },
    JumpQueue(usize),
    AlternateVersion,
    TogglePlayPause,
    SetPaused(bool),
    StopPlayback,
    NextTrack,
    PrevTrack,
    SeekAbsolute(f64),
    SeekRelative(f64),
    SetVolume(f64),
    ToggleShuffle,
    SetShuffle(bool),

    SetRepeat(RepeatMode),
    ToggleAutoplay,
    SwitchProfile(String, bool),
    SaveSidebarWidth(i32),
    SavePlayerBarHeight(i32),
    ToggleSidebar,
    ToggleNowPlayingPanel,
    ToggleLyricsPanel,
    ToggleQueuePanel,
    ToggleDownloadsPanel,
    CloseSidePanel,
    ToggleTransparency,
    ToggleWindow,
    ShowWindow,
    CopyTrackLink {
        track: Track,
        target: ShareTarget,
    },
    RetryDownload(DownloadEntry),
    DownloadTrack {
        track: Track,
        playlist_name: Option<String>,
        format: DownloadFormat,
        quality: DownloadQuality,
    },
    StartPlaylistDownload(PlaylistJob),
    DownloadPlaylist {
        reuse: bool,
        tracks: Vec<Track>,
        playlist_name: String,
        format: DownloadFormat,
        quality: DownloadQuality,
    },
    SetDownloadPrefs {
        format: DownloadFormat,
        quality: DownloadQuality,
    },
    QuitApp,
}

#[derive(Debug)]
enum AppEvent {
    ConfirmDownload(PlaylistJob),
    LibraryUpdated {
        liked_ids: HashSet<String>,
        playlists: Vec<Playlist>,
    },
    Downloaded(String),
    DownloadProgress(DownloadEntry),
    HomeLoaded(Result<HomeData, String>),
    SearchStarted {
        query: String,
        mode: SearchMode,
    },
    SearchLoaded(Result<SearchResult, String>),
    LikedLoaded(Vec<Track>),
    AlbumLoading,
    AlbumLoaded(Result<AlbumDetail, String>),
    ArtistLoading,
    ArtistLoaded(Result<ArtistDetail, String>),
    EditPlaylist(PlaylistDetail, String),
    PlaylistEdited(String, Vec<Playlist>),
    PlaylistLoading,
    PlaylistLoaded(Result<PlaylistDetail, String>),
    Notice(String),
    EmptyQueue,
    TrackLoading(Track),
    TrackRestored {
        track: Track,
        position: f64,
    },
    TrackReady(Track),
    NowPlayingArtist(Artist),
    PlaybackError(String),
    PlaybackPaused(bool),
    Position(f64),
    Duration(f64),
    VolumeChanged(f64),
    ShuffleChanged(bool),
    RepeatChanged(RepeatMode),
    AutoplayChanged(bool),

    Preview(importer::Preview),
    ImportStatus {
        message: String,
        busy: bool,
    },
    QueueChanged {
        items: Vec<Track>,
        current: Option<usize>,
    },
    LyricsLoading,
    LyricsLoaded(LyricsData),
    CanGoBack(bool),
    ShowHomePage,
    ShowSearchPage,
    ToggleSidebar,
    ToggleSidePanel(SidePanelMode),
    CloseSidePanel,
    Opacity(f64, f64),
    ToggleWindow,
    ShowWindow,
    TrayReady(bool),
    CopyToClipboard {
        text: String,
        notice: String,
    },
    ExitNow,
}

pub fn build_ui(app: &adw::Application) {
    let cfg = load_config();
    let theme = Rc::new(ThemeManager::init(cfg.window_opacity, cfg.sidebar_opacity));
    let hold_guard = Rc::new(RefCell::new(Some(app.hold())));

    let http = reqwest::Client::builder()
        .user_agent("Spozone/0.1")
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(18))
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()
        .expect("http client");
    let db = Arc::new(LibraryDb::open().expect("sqlite db"));

    let shared = SharedUiState {
        liked_ids: Rc::new(RefCell::new(db.liked_ids())),
        downloaded_ids: Rc::new(RefCell::new(db.downloaded_ids())),
        download_format: Rc::new(Cell::new(cfg.download_format)),
        download_quality: Rc::new(Cell::new(cfg.download_quality)),
        playlists: Rc::new(RefCell::new(db.list_playlists())),
        current_track_id: Rc::new(RefCell::new(None)),
    };

    let (cmd_tx, cmd_rx) = async_channel::unbounded::<AppCommand>();
    let (evt_tx, evt_rx) = async_channel::unbounded::<AppEvent>();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(2)
            .thread_keep_alive(Duration::from_secs(15))
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );

    let images = ImageCache::new(http.clone(), rt.handle().clone(), db.clone());
    let ui = SpozoneWindow::new(app, &cfg, images.clone(), shared.clone(), cmd_tx.clone());
    ui.sidebar.set_playlists(&shared.playlists.borrow());

    let last_pos = Rc::new(Cell::new(0.0_f64));
    let images_hide = images.clone();
    ui.window.connect_hide(move |_| {
        images_hide.clear_ram();
        crate::trim_heap();
    });
    let download_bar = ui.player_bar.clone();
    ui.side_panel
        .on_download_count(move |count| download_bar.set_downloads_badge(count));
    let bar_show = ui.player_bar.clone();
    let panel_show = ui.side_panel.clone();
    let last_pos_show = last_pos.clone();
    ui.window.connect_show(move |_| {
        let p = last_pos_show.get();
        bar_show.set_position(p);
        panel_show.update_position(p);
    });

    spawn_backend(rt, http, db, cfg, cmd_tx.clone(), cmd_rx, evt_tx);

    let ui_ev = ui.clone();

    let theme_ev = theme.clone();
    let images_ev = images;
    let shared_ev = shared;
    let app_c = app.clone();
    let tx_preview = cmd_tx.clone();

    glib::spawn_future_local(async move {
        while let Ok(evt) = evt_rx.recv().await {
            match evt {
                AppEvent::LibraryUpdated {
                    liked_ids,
                    playlists,
                } => {
                    *shared_ev.liked_ids.borrow_mut() = liked_ids;
                    ui_ev.sidebar.set_playlists(&playlists);
                    *shared_ev.playlists.borrow_mut() = playlists;
                    if let Some(cur) = shared_ev.current_track_id.borrow().as_ref() {
                        ui_ev
                            .player_bar
                            .set_liked(shared_ev.liked_ids.borrow().contains(cur));
                    }
                    ui_ev.refresh_all_lists();
                }
                AppEvent::Downloaded(id) => {
                    if shared_ev.downloaded_ids.borrow_mut().insert(id) {
                        ui_ev.refresh_all_lists();
                    }
                }
                AppEvent::DownloadProgress(entry) => {
                    ui_ev.side_panel.upsert_download(entry);
                }
                AppEvent::HomeLoaded(res) => match res {
                    Ok(data) => ui_ev.home_view.set_data(data),
                    Err(e) => ui_ev.home_view.set_error(&e),
                },
                AppEvent::SearchStarted { query, mode } => {
                    ui_ev.show_page("search", SidebarSelection::Search);
                    ui_ev.search_view.set_loading(&query, mode);
                }
                AppEvent::SearchLoaded(res) => match res {
                    Ok(r) => ui_ev.search_view.set_results(&images_ev, r),
                    Err(e) => ui_ev.search_view.set_error(&e),
                },
                AppEvent::LikedLoaded(tracks) => {
                    ui_ev.detail_view.show_liked(&images_ev, tracks);
                    ui_ev.show_page("detail", SidebarSelection::Liked);
                }
                AppEvent::AlbumLoading => {
                    ui_ev.detail_view.show_loading("Cargando álbum...");
                    ui_ev.show_page("detail", SidebarSelection::None);
                }
                AppEvent::AlbumLoaded(res) => match res {
                    Ok(d) => ui_ev.detail_view.show_album(&images_ev, d),
                    Err(e) => ui_ev.detail_view.show_loading(&e),
                },
                AppEvent::ArtistLoading => {
                    ui_ev.detail_view.show_loading("Cargando artista...");
                    ui_ev.show_page("detail", SidebarSelection::None);
                }
                AppEvent::ArtistLoaded(res) => match res {
                    Ok(d) => ui_ev.detail_view.show_artist(&images_ev, d),
                    Err(e) => ui_ev.detail_view.show_loading(&e),
                },
                AppEvent::EditPlaylist(detail, original) => {
                    crate::ui::playlist_editor::show(
                        &ui_ev.window,
                        &images_ev,
                        detail,
                        original,
                        tx_preview.clone(),
                    );
                }
                AppEvent::PlaylistEdited(id, playlists) => {
                    if let Some(pl) = playlists.iter().find(|pl| pl.id == id) {
                        ui_ev.detail_view.update_playlist_header(&images_ev, pl);
                    }
                    ui_ev.sidebar.set_playlists(&playlists);
                    *shared_ev.playlists.borrow_mut() = playlists;
                    ui_ev.show_toast("Playlist actualizada");
                }
                AppEvent::PlaylistLoading => {
                    ui_ev.detail_view.show_loading("Cargando playlist...");
                    ui_ev.show_page("detail", SidebarSelection::Playlist);
                }
                AppEvent::PlaylistLoaded(res) => match res {
                    Ok(d) => {
                        let sel = if d.playlist.is_local {
                            SidebarSelection::Playlist
                        } else {
                            SidebarSelection::None
                        };
                        ui_ev.detail_view.show_playlist(&images_ev, d);
                        ui_ev.show_page("detail", sel);
                    }
                    Err(e) => ui_ev.detail_view.show_loading(&e),
                },
                AppEvent::Notice(message) => ui_ev.show_toast(&message),
                AppEvent::EmptyQueue => {
                    *shared_ev.current_track_id.borrow_mut() = None;
                    ui_ev.player_bar.clear_track();
                    ui_ev.side_panel.clear_track();
                    ui_ev.refresh_all_lists();
                }
                AppEvent::TrackLoading(track) => {
                    last_pos.set(0.);
                    let liked = shared_ev.liked_ids.borrow().contains(&track.id);
                    *shared_ev.current_track_id.borrow_mut() = Some(track.id.clone());
                    ui_ev.player_bar.set_track(&images_ev, &track, liked, true);
                    ui_ev.player_bar.set_playing(false);
                    ui_ev.side_panel.set_now_playing_track(&track);
                    ui_ev.refresh_all_lists();
                }
                AppEvent::TrackRestored { track, position } => {
                    let liked = shared_ev.liked_ids.borrow().contains(&track.id);
                    *shared_ev.current_track_id.borrow_mut() = Some(track.id.clone());
                    last_pos.set(position);
                    ui_ev.player_bar.set_track(&images_ev, &track, liked, false);
                    ui_ev.player_bar.set_position(position);
                    ui_ev.player_bar.set_playing(false);
                    ui_ev.side_panel.set_now_playing_track(&track);
                    ui_ev.side_panel.update_position(position);
                    ui_ev.refresh_all_lists();
                }
                AppEvent::TrackReady(track) => {
                    let liked = shared_ev.liked_ids.borrow().contains(&track.id);
                    ui_ev.player_bar.set_liked(liked);
                    ui_ev.player_bar.set_ready_artist();
                }
                AppEvent::NowPlayingArtist(artist) => {
                    ui_ev.side_panel.set_now_playing_artist(&artist);
                }
                AppEvent::PlaybackError(err) => {
                    ui_ev.show_toast(&err);
                    ui_ev.player_bar.set_status_message(&err);
                    ui_ev.player_bar.set_playing(false);
                }
                AppEvent::PlaybackPaused(paused) => {
                    ui_ev.player_bar.set_playing(!paused);
                }
                AppEvent::Position(pos) => {
                    last_pos.set(pos);
                    if ui_ev.window.is_visible() {
                        ui_ev.player_bar.set_position(pos);
                        ui_ev.side_panel.update_position(pos);
                    }
                }
                AppEvent::Duration(dur) => {
                    ui_ev.player_bar.set_duration(dur);
                }
                AppEvent::VolumeChanged(v) => {
                    ui_ev.player_bar.set_volume(v);
                }
                AppEvent::ShuffleChanged(s) => {
                    ui_ev.player_bar.set_shuffle(s);
                }
                AppEvent::RepeatChanged(r) => {
                    ui_ev.player_bar.set_repeat(r);
                }
                AppEvent::AutoplayChanged(a) => {
                    ui_ev.player_bar.set_autoplay(a);
                }
                AppEvent::ConfirmDownload(job) => {
                    use libadwaita::prelude::*;
                    let dialog = download_dialog(job, tx_preview.clone());
                    dialog.present(Some(&ui_ev.window));
                }
                AppEvent::Preview(preview) => {
                    ui_ev.sidebar.set_import_status("", false);
                    crate::ui::import::show(&ui_ev.window, &images_ev, preview, tx_preview.clone());
                }
                AppEvent::ImportStatus { message, busy } => {
                    if !busy {
                        ui_ev.show_toast(&message);
                    }
                    ui_ev.sidebar.set_import_status(&message, busy);
                }
                AppEvent::QueueChanged { items, current } => {
                    ui_ev.side_panel.set_queue(items, current);
                }
                AppEvent::LyricsLoading => {
                    ui_ev.side_panel.set_lyrics_loading();
                }
                AppEvent::LyricsLoaded(data) => {
                    ui_ev.side_panel.set_lyrics(data);
                    ui_ev.side_panel.update_position(last_pos.get());
                }
                AppEvent::CanGoBack(can) => {
                    ui_ev.set_can_go_back(can);
                }
                AppEvent::ShowHomePage => {
                    ui_ev.show_page("home", SidebarSelection::Home);
                }
                AppEvent::ShowSearchPage => {
                    ui_ev.show_page("search", SidebarSelection::Search);
                }
                AppEvent::ToggleSidebar => {
                    ui_ev.toggle_sidebar();
                }
                AppEvent::ToggleSidePanel(target) => {
                    let next = if ui_ev.side_panel.mode() == target {
                        SidePanelMode::Closed
                    } else {
                        target
                    };
                    ui_ev.set_side_panel(next);
                }
                AppEvent::CloseSidePanel => {
                    ui_ev.set_side_panel(SidePanelMode::Closed);
                }
                AppEvent::Opacity(window, sidebar) => theme_ev.set_opacity(window, sidebar),
                AppEvent::ToggleWindow => {
                    if ui_ev.window.is_visible() {
                        ui_ev.window.set_visible(false);
                    } else {
                        ui_ev.window.present();
                    }
                }
                AppEvent::ShowWindow => {
                    ui_ev.window.present();
                }
                AppEvent::TrayReady(active) => {
                    ui_ev.set_tray_active(active);
                }
                AppEvent::CopyToClipboard { text, notice } => {
                    if let Some(display) = gtk4::gdk::Display::default() {
                        display.clipboard().set_text(&text);
                    }
                    ui_ev.show_toast(&notice);
                }
                AppEvent::ExitNow => {
                    hold_guard.borrow_mut().take();
                    ui_ev.allow_quit_and_close();
                    app_c.quit();
                    break;
                }
            }
        }
    });

    let _ = cmd_tx.send_blocking(AppCommand::OpenHome);
    ui.window.present();
}

pub(crate) fn download_dialog(job: PlaylistJob, tx: Sender<AppCommand>) -> adw::AlertDialog {
    use libadwaita::prelude::*;
    let n = job.changes.len();
    let target = if job.format == DownloadFormat::Flac {
        "FLAC".to_owned()
    } else {
        format!(
            "{} · calidad {}",
            job.format.label(),
            job.quality.label().to_lowercase()
        )
    };
    let body = format!(
        "Vas a descargar «{}» en {target}.\n\nArchivos con otro formato o calidad en esta carpeta: {n}. Puedes reemplazar la última versión de cada uno o guardar copias numeradas. Las demás canciones se descargarán como copias nuevas.",
        job.name
    );
    let dialog = adw::AlertDialog::new(Some("¿Reemplazar las descargas anteriores?"), Some(&body));
    dialog.add_response("replace", "Reemplazar versiones");
    dialog.add_response("copy", "Descargar copias");
    dialog.add_response("cancel", "Cancelar");
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("cancel", adw::ResponseAppearance::Suggested);
    let pending = RefCell::new(Some(job));
    dialog.connect_response(None, move |_, response| {
        let Some(mut job) = pending.take() else {
            return;
        };
        match response {
            "copy" => job.changes.clear(),
            "replace" => {}
            _ => return,
        }
        let _ = tx.try_send(AppCommand::StartPlaylistDownload(job));
    });
    dialog
}
