use super::navigation::Navigation;
use super::playback::*;
use super::*;

enum BackendEvent {
    Details((u64, Metadata)),
    Prepared((u64, ResolvedStream)),
    Command(AppCommand),
    Resolved((u64, Track, Result<ResolvedStream, String>)),
    Radio((u64, Vec<Track>)),
    Player((u64, MpvEvent)),
    Download(DownloadEntry),
}

pub(super) fn spawn_backend(
    rt: Arc<tokio::runtime::Runtime>,
    http: reqwest::Client,
    db: Arc<LibraryDb>,
    cfg: AppConfig,
    cmd_tx: Sender<AppCommand>,
    cmd_rx: Receiver<AppCommand>,
    evt_tx: Sender<AppEvent>,
) {
    std::thread::spawn(move || {
        rt.block_on(run_backend(http, db, cfg, cmd_tx, cmd_rx, evt_tx));
    });
}

async fn run_backend(
    http: reqwest::Client,
    db: Arc<LibraryDb>,
    mut cfg: AppConfig,
    cmd_tx: Sender<AppCommand>,
    cmd_rx: Receiver<AppCommand>,
    evt_tx: Sender<AppEvent>,
) {
    let mpris_tx = spawn_mpris(cmd_tx.clone());
    let catalog = CatalogClient::new(http.clone());
    let ytm = YtmClient::new(http.clone());
    let lyrics = LyricsClient::new(http.clone());
    let resolver = AudioResolver::new(db.clone(), ytm.clone());
    let importing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut pending_downloads = 0usize;
    let (dl_tx, dl_rx) = async_channel::unbounded::<DownloadEntry>();
    let downloader = Downloader::new(db.clone(), resolver.clone(), dl_tx);
    for folder in db.playlist_folders() {
        ensure_playlist_folder(&folder);
    }
    let tray = spawn_tray(cmd_tx.clone()).await;
    let _ = evt_tx.send(AppEvent::TrayReady(tray.is_some())).await;
    let rpc_tx = spawn_discord_rpc(cfg.discord_rpc, cfg.discord_client_id.clone());

    let (mpv_tx, mpv_rx) = async_channel::unbounded::<(u64, MpvEvent)>();
    let mut mpv: Option<Arc<MpvEngine>> = None;
    let mut mpv_init: Option<MpvInit> = None;

    let mut queue = PlayQueue::new(cfg.shuffle, cfg.repeat);
    let mut nav = Navigation::new();
    let mut current_pos = 0.0_f64;
    let mut current_dur = 0.0_f64;
    let mut is_playing = false;
    let mut restored_pending = false;
    let mut pending_seek: Option<f64> = None;
    let mut play_seq: u64 = 0;
    let mut retry = ResolveRetryState::default();
    let mut active_resolve: Option<JoinHandle<()>> = None;
    let mut radio = Radio::default();
    let mut preload = Preload::default();

    let (meta_tx, meta_rx) = async_channel::unbounded();
    let mut meta_tasks = tokio::task::JoinSet::new();
    let (prepared_tx, prepared_rx) = async_channel::unbounded();
    let mut started = false;
    let mut load_time = None;
    // Bound only MPV startup. Buffering during playback is managed by MPV.
    let mut startup_deadline: Option<tokio::time::Instant> = None;
    let startup_timeout = Duration::from_secs(8);
    let trace = std::env::var_os("SPOZONE_TIMINGS").is_some();

    let _ = mpris_tx.send(MprisUpdate::Volume(cfg.volume)).await;
    let _ = mpris_tx.send(MprisUpdate::Shuffle(cfg.shuffle)).await;
    let _ = mpris_tx.send(MprisUpdate::Repeat(cfg.repeat)).await;

    if let Some((saved_items, saved_idx)) = db.load_queue() {
        queue.restore(saved_items, saved_idx);
        if let Some(last) = queue.current_track().cloned() {
            let same_track = cfg.last_track.as_ref().is_some_and(|t| t.id == last.id);
            let pos = if same_track
                && cfg.last_position > 3.0
                && cfg.last_position + 5.0 < last.duration_secs as f64
            {
                cfg.last_position
            } else {
                0.0
            };
            current_pos = pos;
            current_dur = last.duration_secs as f64;
            restored_pending = true;
            pending_seek = if pos > 3.0 { Some(pos) } else { None };
            emit_queue(&db, &queue, &evt_tx).await;
            let _ = evt_tx
                .send(AppEvent::TrackRestored {
                    track: last.clone(),
                    position: pos,
                })
                .await;
            update_tray(&tray, format!("{} — {}", last.title, last.artist), false).await;
            let _ = mpris_tx
                .send(MprisUpdate::Track {
                    track: Box::new(last.clone()),
                    art_file: None,
                })
                .await;
            let _ = mpris_tx.send(MprisUpdate::Position(pos)).await;
            meta_tasks = metadata(&last, play_seq, &catalog, &lyrics, &db, &http, &meta_tx);
        }
    } else if let Some(last) = cfg.last_track.clone() {
        let pos = if cfg.last_position > 3.0 && cfg.last_position + 5.0 < last.duration_secs as f64
        {
            cfg.last_position
        } else {
            0.0
        };
        queue.enqueue(last.clone());
        current_pos = pos;
        current_dur = last.duration_secs as f64;
        restored_pending = true;
        pending_seek = if pos > 3.0 { Some(pos) } else { None };
        emit_queue(&db, &queue, &evt_tx).await;
        let _ = evt_tx
            .send(AppEvent::TrackRestored {
                track: last.clone(),
                position: pos,
            })
            .await;
        update_tray(&tray, format!("{} — {}", last.title, last.artist), false).await;
        let _ = mpris_tx
            .send(MprisUpdate::Track {
                track: Box::new(last.clone()),
                art_file: None,
            })
            .await;
        let _ = mpris_tx.send(MprisUpdate::Position(pos)).await;
        meta_tasks = metadata(&last, play_seq, &catalog, &lyrics, &db, &http, &meta_tx);
    }

    let (resolved_tx, resolved_rx) =
        async_channel::unbounded::<(u64, Track, Result<ResolvedStream, String>)>();
    let (radio_tx, radio_rx) = async_channel::unbounded::<(u64, Vec<Track>)>();

    loop {
        let mut start = None;
        let mut seamless = None;
        let mut failure = None;
        let mut alternate = false;
        let mut stop = false;
        let event = tokio::select! {
            Some(Ok(event))=nav.detail.join_next()=>{let _=evt_tx.send(event).await;continue;}
            Some(Ok(event))=nav.search.join_next()=>{let _=evt_tx.send(event).await;continue;}
            Ok(v) = meta_rx.recv() => BackendEvent::Details(v),
            Ok(v) = prepared_rx.recv() => BackendEvent::Prepared(v),
            Ok(v) = cmd_rx.recv() => BackendEvent::Command(v),
            Ok(v) = resolved_rx.recv() => BackendEvent::Resolved(v),
            Ok(v) = radio_rx.recv() => BackendEvent::Radio(v),
            Ok(v) = mpv_rx.recv() => BackendEvent::Player(v),
            Ok(v) = dl_rx.recv() => BackendEvent::Download(v),
            _ = tokio::time::sleep_until(startup_deadline.unwrap_or_else(tokio::time::Instant::now)), if startup_deadline.is_some() =>
                BackendEvent::Player((play_seq,MpvEvent::LoadFailed("El servidor de audio no respondió a tiempo".into()))),
        };
        match event {
            BackendEvent::Details((seq, data)) => {
                if seq != play_seq {
                    continue;
                }
                match data {
                    Metadata::Artist(a) => {
                        let _ = evt_tx.send(AppEvent::NowPlayingArtist(a)).await;
                    }
                    Metadata::Lyrics(l) => {
                        let _ = evt_tx.send(AppEvent::LyricsLoaded(l)).await;
                    }
                    Metadata::Cover(track, art_file) => {
                        if art_file.is_some() {
                            let _ = mpris_tx
                                .send(MprisUpdate::Track {
                                    track: Box::new(track),
                                    art_file,
                                })
                                .await;
                        }
                    }
                }
            }
            BackendEvent::Prepared((token, stream)) => {
                if let Some(engine) = &mpv {
                    preload.stage(token, stream, engine).await;
                }
            }
            BackendEvent::Download(entry) => {
                if matches!(
                    entry.status,
                    DownloadStatus::Done | DownloadStatus::Failed(_) | DownloadStatus::Cancelled
                ) {
                    pending_downloads = pending_downloads.saturating_sub(1);
                }
                if matches!(entry.status, DownloadStatus::Done) {
                    let _ = evt_tx
                        .send(AppEvent::Downloaded(entry.track.id.clone()))
                        .await;
                }
                let _ = evt_tx.send(AppEvent::DownloadProgress(entry)).await;
            }
            BackendEvent::Command(cmd) => match cmd {
                AppCommand::OpenHome => nav.open(Some(Route::Home), &catalog, &db, &evt_tx).await,
                AppCommand::OpenSearch => {
                    nav.open(Some(Route::Search), &catalog, &db, &evt_tx).await
                }
                AppCommand::OpenLiked => nav.open(Some(Route::Liked), &catalog, &db, &evt_tx).await,
                AppCommand::OpenAlbum(id) => {
                    nav.open(Some(Route::Album(id)), &catalog, &db, &evt_tx)
                        .await
                }
                AppCommand::OpenArtist(id) => {
                    nav.open(Some(Route::Artist(id)), &catalog, &db, &evt_tx)
                        .await
                }
                AppCommand::OpenPlaylist { id, is_local } => {
                    nav.open(
                        Some(Route::Playlist { id, is_local }),
                        &catalog,
                        &db,
                        &evt_tx,
                    )
                    .await
                }
                AppCommand::GoBack => nav.open(None, &catalog, &db, &evt_tx).await,
                AppCommand::Search { query, mode } => {
                    nav.find(
                        query,
                        mode,
                        catalog.clone(),
                        lyrics.clone(),
                        http.clone(),
                        &evt_tx,
                    )
                    .await
                }
                AppCommand::ToggleLike(track) => {
                    db.toggle_like(&track);
                    emit_library(&db, &evt_tx).await;
                    if matches!(nav.current, Route::Liked) {
                        let _ = evt_tx.send(AppEvent::LikedLoaded(db.liked_tracks())).await;
                    }
                }
                AppCommand::CreatePlaylist(name) => match db.create_playlist(&name) {
                    Ok(pl) => {
                        ensure_playlist_folder(&pl.name);
                        emit_library(&db, &evt_tx).await;
                    }
                    Err(e) => {
                        let _ = evt_tx.send(AppEvent::Notice(e)).await;
                    }
                },
                AppCommand::EditPlaylist(id) => {
                    let event = if let Some(detail) = db.get_local_playlist(&id) {
                        AppEvent::EditPlaylist(detail, db.original_cover(&id))
                    } else {
                        AppEvent::Notice("Esta playlist ya no existe.".into())
                    };
                    let _ = evt_tx.send(event).await;
                }
                AppCommand::SavePlaylistEdit {
                    id,
                    name,
                    cover,
                    reply,
                } => {
                    let result = db.edit_playlist(&id, &name, cover);
                    if result.is_ok() {
                        let _ = evt_tx
                            .send(AppEvent::PlaylistEdited(id, db.list_playlists()))
                            .await;
                    }
                    let _ = reply.try_send(result);
                }
                AppCommand::DeletePlaylist(pid) => {
                    db.delete_playlist(&pid);
                    emit_library(&db, &evt_tx).await;
                    if matches!(&nav.current, Route::Playlist { id, is_local: true } if id == &pid)
                    {
                        nav.current = Route::Home;
                        let _ = evt_tx.send(AppEvent::ShowHomePage).await;
                    }
                }
                AppCommand::AddToPlaylist { playlist_id, track } => {
                    db.add_track_to_playlist(&playlist_id, &track);
                    emit_library(&db, &evt_tx).await;
                    if matches!(&nav.current, Route::Playlist { id, is_local: true } if id == &playlist_id)
                        && let Some(detail) = db.get_local_playlist(&playlist_id)
                    {
                        let _ = evt_tx.send(AppEvent::PlaylistLoaded(Ok(detail))).await;
                    }
                }
                AppCommand::RemoveFromPlaylist { playlist_id, index } => {
                    db.remove_playlist_index(&playlist_id, index);
                    emit_library(&db, &evt_tx).await;
                    if matches!(&nav.current,Route::Playlist{id,is_local:true} if id==&playlist_id)
                        && let Some(detail) = db.get_local_playlist(&playlist_id)
                    {
                        let _ = evt_tx.send(AppEvent::PlaylistLoaded(Ok(detail))).await;
                    }
                }
                AppCommand::ReorderPlaylist {
                    playlist_id,
                    from,
                    to,
                } => {
                    db.reorder_playlist_track(&playlist_id, from, to);
                    emit_library(&db, &evt_tx).await;
                    if matches!(&nav.current,Route::Playlist{id,is_local:true} if id==&playlist_id)
                        && let Some(detail) = db.get_local_playlist(&playlist_id)
                    {
                        let _ = evt_tx.send(AppEvent::PlaylistLoaded(Ok(detail))).await;
                    }
                }
                AppCommand::SavePublicPlaylist { name, tracks } => {
                    let cover = tracks.first().map(|t| t.cover_large.as_str()).unwrap_or("");
                    match db.import_playlist(&name, cover, &tracks) {
                        Ok(()) => {
                            ensure_playlist_folder(&name);
                            emit_library(&db, &evt_tx).await;
                        }
                        Err(e) => {
                            let _ = evt_tx
                                .send(AppEvent::Notice(format!(
                                    "No se pudo guardar la lista. {e}"
                                )))
                                .await;
                        }
                    }
                }
                AppCommand::ImportLinks(raw, files) => {
                    let _ = evt_tx
                        .send(AppEvent::ImportStatus {
                            message: "Buscando playlists…".into(),
                            busy: true,
                        })
                        .await;
                    let (http, cat, tx) = (http.clone(), catalog.clone(), evt_tx.clone());
                    tokio::spawn(async move {
                        let result = importer::preview(&raw, files, &http, &cat, |message| {
                            let _ = tx.try_send(AppEvent::ImportStatus {
                                message,
                                busy: true,
                            });
                        })
                        .await;
                        let _ = tx
                            .send(match result {
                                Ok(p) => AppEvent::Preview(p),
                                Err(message) => AppEvent::ImportStatus {
                                    message,
                                    busy: false,
                                },
                            })
                            .await;
                    });
                }
                AppCommand::SaveImport(lists) => {
                    let (db, tx, active) = (db.clone(), evt_tx.clone(), importing.clone());
                    active.store(true, std::sync::atomic::Ordering::Relaxed);
                    let _ = tx.try_send(AppEvent::ImportStatus {
                        message: "Guardando playlists…".into(),
                        busy: true,
                    });
                    tokio::spawn(async move {
                        let message = importer::save(&db, lists, |message| {
                            let _ = tx.try_send(AppEvent::ImportStatus {
                                message,
                                busy: true,
                            });
                        })
                        .await;
                        emit_library(&db, &tx).await;
                        active.store(false, std::sync::atomic::Ordering::Relaxed);
                        let _ = tx
                            .send(AppEvent::ImportStatus {
                                message,
                                busy: false,
                            })
                            .await;
                    });
                }
                AppCommand::PlayList {
                    tracks,
                    start_index,
                } => {
                    if let Some(track) = queue.set_list(tracks, start_index) {
                        emit_queue(&db, &queue, &evt_tx).await;
                        restored_pending = false;
                        pending_seek = None;
                        start = Some(track);
                    }
                }
                AppCommand::Enqueue(_) | AppCommand::PlayNext(_) | AppCommand::EnqueueMany(_) => {
                    let empty = queue.current_track().is_none();
                    match cmd {
                        AppCommand::Enqueue(track) => queue.enqueue(track),
                        AppCommand::PlayNext(track) => queue.insert_next(vec![track]),
                        AppCommand::EnqueueMany(tracks) => queue.append_many(tracks),

                        _ => unreachable!(),
                    }
                    emit_queue(&db, &queue, &evt_tx).await;
                    if empty {
                        start = queue.current_track().cloned();
                        pending_seek = None;
                    }
                }
                AppCommand::CopyPlaylist {
                    source,
                    tracks,
                    dest,
                } => {
                    let tracks = match source {
                        Some(id) => db
                            .get_local_playlist(&id)
                            .map(|l| l.tracks)
                            .unwrap_or_default(),
                        None => tracks,
                    };
                    let msg = match db.append_tracks(&dest, &tracks) {
                        Ok(()) => {
                            emit_library(&db, &evt_tx).await;
                            if matches!(&nav.current,Route::Playlist{id,is_local:true} if id==&dest)
                                && let Some(d) = db.get_local_playlist(&dest)
                            {
                                let _ = evt_tx.send(AppEvent::PlaylistLoaded(Ok(d))).await;
                            }
                            format!("Se añadieron {} canciones.", tracks.len())
                        }
                        Err(e) => e,
                    };
                    let _ = evt_tx.send(AppEvent::Notice(msg)).await;
                }
                AppCommand::EnqueuePlaylist { id, is_local } => {
                    let (db, cat, ctx, etx) =
                        (db.clone(), catalog.clone(), cmd_tx.clone(), evt_tx.clone());
                    tokio::spawn(async move {
                        let detail = if is_local {
                            db.get_local_playlist(&id)
                                .ok_or("Lista local no disponible.".to_string())
                        } else {
                            cat.get_playlist(&id).await
                        };
                        match detail {
                            Ok(d) => {
                                let _ = ctx.send(AppCommand::EnqueueMany(d.tracks)).await;
                            }
                            Err(e) => {
                                let _ = etx.send(AppEvent::Notice(e)).await;
                            }
                        }
                    });
                }
                AppCommand::RemoveQueueIndex(idx) => {
                    let active = queue.current_index() == Some(idx);
                    queue.remove_at(idx);
                    if active {
                        if let Some(track) = queue.current_track().cloned() {
                            pending_seek = None;
                            restored_pending = false;
                            start = Some(track);
                        } else {
                            cfg.last_track = None;
                            let _ = evt_tx.send(AppEvent::EmptyQueue).await;
                            stop = true;
                        }
                    }
                    emit_queue(&db, &queue, &evt_tx).await;
                }
                AppCommand::ReorderQueue { from, to } => {
                    queue.move_item(from, to);
                    emit_queue(&db, &queue, &evt_tx).await;
                }
                AppCommand::JumpQueue(idx) => {
                    if let Some(track) = queue.jump_to(idx) {
                        emit_queue(&db, &queue, &evt_tx).await;
                        restored_pending = false;
                        pending_seek = None;
                        start = Some(track);
                    }
                }
                AppCommand::AlternateVersion => {
                    if let Some(track) = queue.current_track().cloned() {
                        alternate = true;
                        db.delete_cached_stream(&track.id);
                        db.delete_cached_video_id(&track.id);
                        restored_pending = false;
                        pending_seek = None;
                        start = Some(track);
                    }
                }
                AppCommand::TogglePlayPause => {
                    if restored_pending {
                        restored_pending = false;
                        if let Some(track) = queue.current_track().cloned() {
                            start = Some(track);
                        }
                    } else if let Some(ref m) = mpv {
                        m.toggle_pause().await;
                    }
                }
                AppCommand::SetPaused(p) => {
                    if !p && restored_pending {
                        restored_pending = false;
                        if let Some(track) = queue.current_track().cloned() {
                            start = Some(track);
                        }
                    } else if let Some(ref m) = mpv {
                        m.set_paused(p).await;
                    }
                }
                AppCommand::StopPlayback => stop = true,
                AppCommand::NextTrack => {
                    if let Some(track) = queue.next(false) {
                        emit_queue(&db, &queue, &evt_tx).await;
                        restored_pending = false;
                        pending_seek = None;
                        start = Some(track);
                    } else if cfg.autoplay {
                        radio.request(&queue, true, &catalog, &ytm, &db, &radio_tx);
                    }
                }
                AppCommand::PrevTrack => {
                    if current_pos > 3.5 && started {
                        current_pos = 0.0;
                        if let Some(ref m) = mpv {
                            m.seek_absolute(0.0).await;
                        }
                        let _ = evt_tx.send(AppEvent::Position(0.0)).await;
                        let _ = mpris_tx.send(MprisUpdate::Seeked(0.0)).await;
                        if is_playing && let Some(track) = queue.current_track().cloned() {
                            let _ = rpc_tx
                                .send(RpcUpdate::Playing {
                                    track,
                                    position_secs: 0.0,
                                    duration_secs: current_dur,
                                })
                                .await;
                        }
                    } else if let Some(track) = queue.previous() {
                        emit_queue(&db, &queue, &evt_tx).await;
                        restored_pending = false;
                        pending_seek = None;
                        start = Some(track);
                    }
                }
                AppCommand::SeekAbsolute(_) | AppCommand::SeekRelative(_) => {
                    let target = match cmd {
                        AppCommand::SeekAbsolute(secs) => secs,
                        AppCommand::SeekRelative(delta) => current_pos + delta,
                        _ => unreachable!(),
                    };
                    if !target.is_finite() || queue.current_track().is_none() {
                        continue;
                    }
                    current_pos = if current_dur > 0. {
                        target.clamp(0., current_dur)
                    } else {
                        target.max(0.)
                    };
                    if !started {
                        pending_seek = Some(current_pos);
                    } else if let Some(m) = &mpv {
                        m.seek_absolute(current_pos).await;
                    }
                    let _ = evt_tx.send(AppEvent::Position(current_pos)).await;
                    let _ = mpris_tx.send(MprisUpdate::Seeked(current_pos)).await;
                    if is_playing && let Some(track) = queue.current_track().cloned() {
                        let _ = rpc_tx
                            .send(RpcUpdate::Playing {
                                track,
                                position_secs: current_pos,
                                duration_secs: current_dur,
                            })
                            .await;
                    }
                }
                AppCommand::SetVolume(vol) => {
                    cfg.volume = vol.clamp(0.0, 1.0);
                    save_config(&cfg);
                    if let Some(ref m) = mpv {
                        m.set_volume(cfg.volume).await;
                    }
                    let _ = evt_tx.send(AppEvent::VolumeChanged(cfg.volume)).await;
                    let _ = mpris_tx.send(MprisUpdate::Volume(cfg.volume)).await;
                }
                AppCommand::ToggleShuffle => {
                    let next = !queue.shuffle();
                    queue.set_shuffle(next);
                    cfg.shuffle = next;
                    save_config(&cfg);
                    let _ = evt_tx.send(AppEvent::ShuffleChanged(next)).await;
                    let _ = mpris_tx.send(MprisUpdate::Shuffle(next)).await;
                    emit_queue(&db, &queue, &evt_tx).await;
                }
                AppCommand::SetShuffle(s) => {
                    queue.set_shuffle(s);
                    cfg.shuffle = s;
                    save_config(&cfg);
                    let _ = evt_tx.send(AppEvent::ShuffleChanged(s)).await;
                    let _ = mpris_tx.send(MprisUpdate::Shuffle(s)).await;
                    emit_queue(&db, &queue, &evt_tx).await;
                }
                AppCommand::SetRepeat(mode) => {
                    queue.set_repeat(mode);
                    cfg.repeat = mode;
                    save_config(&cfg);
                    let _ = evt_tx.send(AppEvent::RepeatChanged(mode)).await;
                    let _ = mpris_tx.send(MprisUpdate::Repeat(mode)).await;
                }
                AppCommand::ToggleAutoplay => {
                    cfg.autoplay = !cfg.autoplay;
                    save_config(&cfg);
                    let _ = evt_tx.send(AppEvent::AutoplayChanged(cfg.autoplay)).await;
                    if cfg.autoplay {
                        radio.request(&queue, false, &catalog, &ytm, &db, &radio_tx);
                    } else {
                        radio.cancel();
                    }
                }
                AppCommand::SwitchProfile(name, create) => {
                    if pending_downloads > 0 || importing.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        let _ = evt_tx
                            .send(AppEvent::Notice(
                                "Espera a que terminen las descargas e importaciones para cambiar de perfil."
                                    .into(),
                            ))
                            .await;
                    } else {
                        match crate::config::switch_profile(
                            &crate::config::app_root_dir(),
                            &name,
                            create,
                        ) {
                            Ok(()) => {
                                crate::RESTART.store(true, std::sync::atomic::Ordering::SeqCst);
                                let _ = cmd_tx.try_send(AppCommand::QuitApp);
                            }
                            Err(e) => {
                                let _ = evt_tx.send(AppEvent::Notice(e)).await;
                            }
                        }
                    }
                }
                AppCommand::SaveSidebarWidth(w) => {
                    if cfg.sidebar_width != w {
                        cfg.sidebar_width = w;
                        save_config(&cfg);
                    }
                }
                AppCommand::SavePlayerBarHeight(h) => {
                    if cfg.player_bar_height != h {
                        cfg.player_bar_height = h;
                        save_config(&cfg);
                    }
                }
                AppCommand::ToggleSidebar => {
                    let _ = evt_tx.send(AppEvent::ToggleSidebar).await;
                }
                AppCommand::ToggleNowPlayingPanel => {
                    let _ = evt_tx
                        .send(AppEvent::ToggleSidePanel(SidePanelMode::NowPlaying))
                        .await;
                }
                AppCommand::ToggleLyricsPanel => {
                    let _ = evt_tx
                        .send(AppEvent::ToggleSidePanel(SidePanelMode::Lyrics))
                        .await;
                }
                AppCommand::ToggleQueuePanel => {
                    let _ = evt_tx
                        .send(AppEvent::ToggleSidePanel(SidePanelMode::Queue))
                        .await;
                }
                AppCommand::ToggleDownloadsPanel => {
                    let _ = evt_tx
                        .send(AppEvent::ToggleSidePanel(SidePanelMode::Downloads))
                        .await;
                }
                AppCommand::CloseSidePanel => {
                    let _ = evt_tx.send(AppEvent::CloseSidePanel).await;
                }
                AppCommand::ToggleTransparency => {
                    (cfg.window_opacity, cfg.sidebar_opacity) = if cfg.window_opacity < 0.95 {
                        (1., 1.)
                    } else {
                        (0.82, 0.72)
                    };
                    save_config(&cfg);
                    let _ = evt_tx
                        .send(AppEvent::Opacity(cfg.window_opacity, cfg.sidebar_opacity))
                        .await;
                }
                AppCommand::ToggleWindow => {
                    let _ = evt_tx.send(AppEvent::ToggleWindow).await;
                }
                AppCommand::ShowWindow => {
                    let _ = evt_tx.send(AppEvent::ShowWindow).await;
                }
                AppCommand::CopyTrackLink { track, target } => match target {
                    ShareTarget::Spotify => {
                        let url = if let Some(sp_id) = track.id.strip_prefix("sp_") {
                            format!("https://open.spotify.com/track/{sp_id}")
                        } else {
                            let q = format!("{} {}", track.artist.trim(), track.title.trim());
                            format!("https://open.spotify.com/search/{}", encode_url_part(&q))
                        };
                        let _ = evt_tx
                            .send(AppEvent::CopyToClipboard {
                                text: url,
                                notice: "Enlace de Spotify copiado".to_string(),
                            })
                            .await;
                    }
                    ShareTarget::YouTubeMusic | ShareTarget::YouTube => {
                        let cached = track
                            .id
                            .strip_prefix("yt_")
                            .map(ToString::to_string)
                            .or_else(|| db.get_cached_video_id(&track.id));
                        let is_music = target == ShareTarget::YouTubeMusic;
                        let notice = if is_music {
                            "Enlace de YouTube Music copiado".to_string()
                        } else {
                            "Enlace de YouTube copiado".to_string()
                        };
                        if let Some(vid) = cached {
                            let url = if is_music {
                                format!("https://music.youtube.com/watch?v={vid}")
                            } else {
                                format!("https://www.youtube.com/watch?v={vid}")
                            };
                            let _ = evt_tx
                                .send(AppEvent::CopyToClipboard { text: url, notice })
                                .await;
                        } else {
                            let ytm_c = ytm.clone();
                            let etx = evt_tx.clone();
                            tokio::spawn(async move {
                                let url = if let Some(vid) =
                                    ytm_c.search_video_ids(&track).await.into_iter().next()
                                {
                                    if is_music {
                                        format!("https://music.youtube.com/watch?v={vid}")
                                    } else {
                                        format!("https://www.youtube.com/watch?v={vid}")
                                    }
                                } else {
                                    let q =
                                        format!("{} {}", track.artist.trim(), track.title.trim());
                                    let enc = encode_url_part(&q);
                                    if is_music {
                                        format!("https://music.youtube.com/search?q={enc}")
                                    } else {
                                        format!(
                                            "https://www.youtube.com/results?search_query={enc}"
                                        )
                                    }
                                };
                                let _ = etx
                                    .send(AppEvent::CopyToClipboard { text: url, notice })
                                    .await;
                            });
                        }
                    }
                },
                AppCommand::RetryDownload(entry) => {
                    pending_downloads += 1;
                    downloader.submit(entry);
                }
                AppCommand::DownloadTrack {
                    track,
                    playlist_name,
                    format,
                    quality,
                } => {
                    cfg.download_format = format;
                    cfg.download_quality = quality;
                    save_config(&cfg);
                    pending_downloads += 1;
                    downloader.enqueue(track, playlist_name, format, quality, DownloadMode::Copy);
                }
                AppCommand::DownloadPlaylist {
                    reuse,
                    tracks,
                    playlist_name,
                    format,
                    quality,
                } => {
                    let mut job = PlaylistJob {
                        name: playlist_name,
                        tracks,
                        format,
                        quality,
                        reuse,
                        changes: Default::default(),
                    };
                    if !reuse && let Ok(dir) = ensure_playlist_folder(&job.name).canonicalize() {
                        job.inspect(&db, &dir);
                    }
                    if job.changes.is_empty() {
                        let _ = cmd_tx.try_send(AppCommand::StartPlaylistDownload(job));
                    } else {
                        let _ = evt_tx.send(AppEvent::ConfirmDownload(job)).await;
                    }
                }
                AppCommand::StartPlaylistDownload(mut job) => {
                    cfg.download_format = job.format;
                    cfg.download_quality = job.quality;
                    save_config(&cfg);
                    pending_downloads += job.tracks.len();
                    for track in job.tracks {
                        let mode = if job.reuse {
                            DownloadMode::Reuse
                        } else if let Some(path) = job.changes.remove(&track.id) {
                            DownloadMode::Replace(path)
                        } else {
                            DownloadMode::Copy
                        };
                        downloader.enqueue(
                            track,
                            Some(job.name.clone()),
                            job.format,
                            job.quality,
                            mode,
                        );
                    }
                    let _ = evt_tx
                        .send(AppEvent::Notice(format!("Guardando «{}»…", job.name)))
                        .await;
                }
                AppCommand::SetDownloadPrefs { format, quality } => {
                    cfg.download_format = format;
                    cfg.download_quality = quality;
                    save_config(&cfg);
                }
                AppCommand::QuitApp => {
                    cfg.last_position = current_pos;
                    save_config(&cfg);
                    db.save_queue(queue.items(), queue.current_index());
                    let _ = rpc_tx.send(RpcUpdate::Shutdown).await;
                    if let Some(h) = active_resolve.take() {
                        h.abort();
                    }
                    if let Some(h) = mpv_init.take() {
                        h.abort();
                    }
                    preload.cancel();
                    radio.cancel();
                    meta_tasks.abort_all();
                    resolver.shutdown().await;
                    if let Some(ref m) = mpv {
                        m.shutdown().await;
                    }
                    let _ = evt_tx.send(AppEvent::ExitNow).await;
                    break;
                }
            },
            BackendEvent::Resolved((seq, track, res)) => {
                if seq != play_seq {
                    continue;
                }
                match res {
                    Ok(stream) => {
                        retry.current_video_id = stream.video_id;
                        if trace && let Some(t) = load_time {
                            eprintln!(
                                "Spozone resolución {} ms, caché {}",
                                std::time::Instant::elapsed(&t).as_millis(),
                                stream.from_cache
                            );
                        }
                        if let Err(e) = load_stream(
                            &mut mpv,
                            &mut mpv_init,
                            &mpv_tx,
                            cfg.volume,
                            &stream.url,
                            seq,
                        )
                        .await
                        {
                            failure = Some(e);
                        } else {
                            startup_deadline = Some(tokio::time::Instant::now() + startup_timeout);
                            current_dur = track.duration_secs as f64;
                        }
                    }
                    Err(e) => failure = Some(e),
                }
            }
            BackendEvent::Radio((token, tracks)) => {
                let Some(auto_advance) = radio.finish(token) else {
                    continue;
                };
                if !cfg.autoplay || queue.repeat() != RepeatMode::Off {
                    continue;
                }
                if !tracks.is_empty() {
                    queue.append_radio(tracks);
                    emit_queue(&db, &queue, &evt_tx).await;
                    if auto_advance && let Some(track) = queue.next(true) {
                        emit_queue(&db, &queue, &evt_tx).await;
                        restored_pending = false;
                        pending_seek = None;
                        start = Some(track);
                    }
                } else if auto_advance {
                    let _ = evt_tx.send(AppEvent::PlaybackPaused(true)).await;
                    let _ = mpris_tx.send(MprisUpdate::Stopped).await;
                    let _ = rpc_tx.send(RpcUpdate::Clear).await;
                    is_playing = false;
                }
            }
            BackendEvent::Player((token, ev)) => {
                if matches!(ev, MpvEvent::Accepted) {
                    preload.accept(token);
                    continue;
                }
                if (token != play_seq || token == 0) && !matches!(ev, MpvEvent::ProcessExited) {
                    continue;
                }
                match ev {
                    MpvEvent::Accepted => {}
                    MpvEvent::Position(pos) => {
                        current_pos = pos;
                        let _ = evt_tx.send(AppEvent::Position(pos)).await;
                        let _ = mpris_tx.send(MprisUpdate::Position(pos)).await;
                    }
                    MpvEvent::Duration(dur) => {
                        current_dur = dur;
                        let _ = evt_tx.send(AppEvent::Duration(dur)).await;
                        if is_playing && let Some(track) = queue.current_track().cloned() {
                            let _ = rpc_tx
                                .send(RpcUpdate::Playing {
                                    track,
                                    position_secs: current_pos,
                                    duration_secs: dur,
                                })
                                .await;
                        }
                    }
                    MpvEvent::PlaybackStarted => {
                        startup_deadline = None;
                        if started {
                            continue;
                        }
                        {
                            started = true;
                            if let Some(t) = load_time.take()
                                && trace
                            {
                                eprintln!("Spozone inicio {} ms", t.elapsed().as_millis());
                            }
                            if let Some(track) = queue.current_track() {
                                let _ = evt_tx.send(AppEvent::TrackReady(track.clone())).await;
                            }
                        }
                        is_playing = true;
                        if let Some(seek_to) = pending_seek.take() {
                            current_pos = seek_to;
                            if let Some(ref m) = mpv {
                                m.seek_absolute(seek_to).await;
                            }
                        }
                        let _ = evt_tx.send(AppEvent::PlaybackPaused(false)).await;
                        let _ = mpris_tx.send(MprisUpdate::Status(true)).await;
                        if let Some(track) = queue.current_track().cloned() {
                            let title = format!("{} — {}", track.title, track.artist);
                            update_tray(&tray, title, true).await;
                            let _ = rpc_tx
                                .send(RpcUpdate::Playing {
                                    track,
                                    position_secs: current_pos,
                                    duration_secs: current_dur,
                                })
                                .await;
                        }
                    }
                    MpvEvent::Paused(paused) => {
                        if !started || is_playing != paused {
                            continue;
                        }
                        is_playing = !paused;
                        if paused {
                            cfg.last_position = current_pos;
                            save_config(&cfg);
                        }
                        let _ = evt_tx.send(AppEvent::PlaybackPaused(paused)).await;
                        let _ = mpris_tx.send(MprisUpdate::Status(!paused)).await;
                        if let Some(track) = queue.current_track().cloned() {
                            let title = format!("{} — {}", track.title, track.artist);
                            update_tray(&tray, title, !paused).await;
                            let update = if paused {
                                RpcUpdate::Paused { track }
                            } else {
                                RpcUpdate::Playing {
                                    track,
                                    position_secs: current_pos,
                                    duration_secs: current_dur,
                                }
                            };
                            let _ = rpc_tx.send(update).await;
                        }
                    }
                    MpvEvent::ProcessExited => {
                        if mpv.as_ref().is_some_and(|m| !m.is_alive()) {
                            mpv = None;
                            if started || active_resolve.as_ref().is_some_and(|h| h.is_finished()) {
                                failure =
                                    Some("MPV se cerró. Pulsa reproducir para reintentar.".into());
                            }
                            if is_playing {
                                is_playing = false;
                                let _ = evt_tx.send(AppEvent::PlaybackPaused(true)).await;
                                let _ = mpris_tx.send(MprisUpdate::Status(false)).await;
                                if let Some(track) = queue.current_track().cloned() {
                                    let title = format!("{} — {}", track.title, track.artist);
                                    update_tray(&tray, title, false).await;
                                    let _ = rpc_tx.send(RpcUpdate::Paused { track }).await;
                                }
                            }
                        }
                    }
                    MpvEvent::LoadFailed(reason) => {
                        startup_deadline = None;
                        preload.cancel();
                        started = false;
                        if let Some(m) = &mpv {
                            m.stop().await;
                        }
                        is_playing = false;
                        if let Some(track) = queue.current_track().cloned() {
                            db.delete_cached_stream(&track.id);
                            if retry.retry_count < 2 {
                                retry.retry_count += 1;
                                if retry.retry_count >= 2
                                    && let Some(vid) = retry.current_video_id.take()
                                    && !retry.failed_video_ids.contains(&vid)
                                {
                                    retry.failed_video_ids.push(vid);
                                }
                                if let Some(h) = active_resolve.take() {
                                    h.abort();
                                }
                                let res_c = resolver.clone();
                                let rtx = resolved_tx.clone();
                                play_seq = next_token();
                                meta_tasks = metadata(
                                    &track, play_seq, &catalog, &lyrics, &db, &http, &meta_tx,
                                );
                                let seq = play_seq;
                                let failed_clone = retry.failed_video_ids.clone();
                                let video = retry.current_video_id.clone();
                                active_resolve = Some(tokio::spawn(async move {
                                    let res =
                                        res_c.recover_stream(&track, video, &failed_clone).await;
                                    let _ = rtx.send((seq, track, res)).await;
                                }));
                            } else {
                                failure = Some(format!(
                                    "MPV no pudo reproducir esta pista ({reason}). Prueba otra versión."
                                ));
                            }
                        }
                    }
                    MpvEvent::TrackFinished => {
                        startup_deadline = None;
                        started = false;
                        restored_pending = true;

                        if let Some(track) = queue.next(true) {
                            seamless = preload.take(&track);
                            emit_queue(&db, &queue, &evt_tx).await;
                            restored_pending = false;
                            pending_seek = None;
                            start = Some(track);
                        } else {
                            if cfg.autoplay {
                                radio.request(&queue, true, &catalog, &ytm, &db, &radio_tx);
                            }
                            let _ = evt_tx.send(AppEvent::PlaybackPaused(true)).await;
                            let _ = mpris_tx.send(MprisUpdate::Stopped).await;
                            let _ = rpc_tx.send(RpcUpdate::Clear).await;
                            is_playing = false;
                        }
                    }
                }
            }
        }
        if stop {
            startup_deadline = None;
            play_seq = next_token();
            meta_tasks.abort_all();
            cfg.last_position = 0.;
            save_config(&cfg);
            let _ = mpris_tx.send(MprisUpdate::Position(0.)).await;
            if let Some(h) = active_resolve.take() {
                h.abort();
            }
            preload.cancel();
            radio.cancel();
            started = false;
            restored_pending = queue.current_track().is_some();
            pending_seek = None;
            current_pos = 0.;
            let _ = evt_tx.send(AppEvent::Position(0.)).await;
            is_playing = false;
            if let Some(ref m) = mpv {
                m.stop().await;
            }
            let _ = mpris_tx.send(MprisUpdate::Stopped).await;
            let _ = rpc_tx.send(RpcUpdate::Clear).await;
            if let Some(t) = queue.current_track() {
                update_tray(&tray, format!("{} — {}", t.title, t.artist), false).await;
                let _ = evt_tx.send(AppEvent::TrackReady(t.clone())).await;
                meta_tasks = metadata(t, play_seq, &catalog, &lyrics, &db, &http, &meta_tx);
            } else {
                update_tray(&tray, "Spozone".into(), false).await;
                let _ = mpris_tx.send(MprisUpdate::Clear).await;
            }
            let _ = evt_tx.send(AppEvent::PlaybackPaused(true)).await;
        }

        if let Some(error) = failure {
            startup_deadline = None;
            is_playing = false;
            started = false;
            preload.cancel();
            restored_pending = true;
            let _ = evt_tx.send(AppEvent::PlaybackError(error)).await;
            let _ = mpris_tx.send(MprisUpdate::Stopped).await;
            let _ = rpc_tx.send(RpcUpdate::Clear).await;
            if let Some(t) = queue.current_track() {
                update_tray(&tray, format!("{} — {}", t.title, t.artist), false).await;
            }
        }
        if let Some(track) = start {
            startup_deadline = None;
            queue.record_played(&track);
            if let Some(h) = active_resolve.take() {
                h.abort();
            }
            preload.cancel();
            radio.cancel();
            started = false;
            restored_pending = false;
            is_playing = false;
            current_pos = pending_seek.unwrap_or(0.);
            current_dur = track.duration_secs as f64;
            let previous = if alternate {
                retry
                    .current_video_id
                    .take()
                    .or_else(|| track.id.strip_prefix("yt_").map(str::to_owned))
            } else {
                None
            };
            if !alternate || previous.is_none() {
                retry = ResolveRetryState::default();
            } else {
                retry.retry_count = 0;
            }
            if let Some(vid) = previous
                && !retry.failed_video_ids.contains(&vid)
            {
                retry.failed_video_ids.push(vid);
            }
            cfg.last_track = Some(track.clone());
            cfg.last_position = current_pos;
            save_config(&cfg);
            let _ = evt_tx.send(AppEvent::TrackLoading(track.clone())).await;
            let _ = evt_tx.send(AppEvent::LyricsLoading).await;
            load_time = Some(std::time::Instant::now());
            let _ = mpris_tx
                .send(MprisUpdate::Track {
                    track: Box::new(track.clone()),
                    art_file: None,
                })
                .await;
            let _ = mpris_tx.send(MprisUpdate::Position(current_pos)).await;
            if let Some((token, stream)) = seamless {
                startup_deadline = Some(tokio::time::Instant::now() + startup_timeout);
                play_seq = token;
                retry.current_video_id = stream.video_id;
            } else {
                play_seq = next_token();
                if let Some(m) = &mpv {
                    m.stop().await;
                } else if mpv_init.is_none() {
                    let (vol, tx) = (cfg.volume, mpv_tx.clone());
                    mpv_init = Some(tokio::spawn(async move {
                        MpvEngine::start(vol, tx).await.map(Arc::new)
                    }));
                }
                let (res, tx, t, seq) = (
                    resolver.clone(),
                    resolved_tx.clone(),
                    track.clone(),
                    play_seq,
                );
                let excluded = retry.failed_video_ids.clone();
                active_resolve = Some(tokio::spawn(async move {
                    let result = if excluded.is_empty() {
                        res.resolve(&t).await
                    } else {
                        res.resolve_excluding(&t, &excluded).await
                    };
                    let _ = tx.send((seq, t, result)).await;
                }));
                let _ = mpris_tx.send(MprisUpdate::Status(false)).await;
                let _ = rpc_tx.send(RpcUpdate::Clear).await;
                update_tray(&tray, format!("{} — {}", track.title, track.artist), false).await;
            }
            meta_tasks = metadata(&track, play_seq, &catalog, &lyrics, &db, &http, &meta_tx);
            if cfg.autoplay {
                radio.request(&queue, false, &catalog, &ytm, &db, &radio_tx);
            }
        }
        if started && let Some(engine) = &mpv {
            preload.sync(&queue, &resolver, engine, &prepared_tx).await;
        }
    }
}

#[derive(Default)]
struct ResolveRetryState {
    current_video_id: Option<String>,
    failed_video_ids: Vec<String>,
    retry_count: u8,
}

async fn emit_library(db: &Arc<LibraryDb>, evt_tx: &Sender<AppEvent>) {
    let _ = evt_tx
        .send(AppEvent::LibraryUpdated {
            liked_ids: db.liked_ids(),
            playlists: db.list_playlists(),
        })
        .await;
}

async fn emit_queue(db: &Arc<LibraryDb>, queue: &PlayQueue, evt_tx: &Sender<AppEvent>) {
    db.save_queue(queue.items(), queue.current_index());
    let _ = evt_tx
        .send(AppEvent::QueueChanged {
            items: queue.items().to_vec(),
            current: queue.current_index(),
        })
        .await;
}

fn encode_url_part(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len() * 2);
    for b in raw.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*b as char);
            }
            b' ' => encoded.push_str("%20"),
            _ => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    encoded
}
