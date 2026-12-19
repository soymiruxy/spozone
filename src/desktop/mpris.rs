use crate::app::AppCommand;
use crate::models::{RepeatMode, Track};
#[cfg(target_os = "linux")]
use async_channel::Receiver;
use async_channel::Sender;
#[cfg(target_os = "linux")]
use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum MprisUpdate {
    Track {
        track: Box<Track>,
        art_file: Option<PathBuf>,
    },
    Status(bool),
    Position(f64),
    Seeked(f64),
    Volume(f64),
    Shuffle(bool),
    Repeat(RepeatMode),
    Stopped,
    Clear,
}

#[cfg(target_os = "linux")]
pub fn spawn_mpris(cmd_tx: Sender<AppCommand>) -> Sender<MprisUpdate> {
    let (tx, rx) = async_channel::unbounded::<MprisUpdate>();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("mpris runtime");
        let local = tokio::task::LocalSet::new();
        local.block_on(&rt, run_mpris(cmd_tx, rx));
    });

    tx
}

#[cfg(not(target_os = "linux"))]
pub fn spawn_mpris(_cmd_tx: Sender<AppCommand>) -> Sender<MprisUpdate> {
    let (tx, _rx) = async_channel::unbounded::<MprisUpdate>();
    tx
}

#[cfg(target_os = "linux")]
async fn run_mpris(cmd_tx: Sender<AppCommand>, rx: Receiver<MprisUpdate>) {
    let Ok(player) = Player::builder("spozone")
        .identity("Spozone")
        .desktop_entry("dev.spozone.app")
        .can_quit(true)
        .can_raise(true)
        .can_play(true)
        .can_pause(true)
        .can_go_next(true)
        .can_go_previous(true)
        .can_seek(true)
        .can_control(true)
        .playback_status(PlaybackStatus::Stopped)
        .build()
        .await
    else {
        return;
    };

    let tx = cmd_tx.clone();
    player.connect_play_pause(move |_| {
        let _ = tx.send_blocking(AppCommand::TogglePlayPause);
    });
    let tx = cmd_tx.clone();
    player.connect_play(move |_| {
        let _ = tx.send_blocking(AppCommand::SetPaused(false));
    });
    let tx = cmd_tx.clone();
    player.connect_pause(move |_| {
        let _ = tx.send_blocking(AppCommand::SetPaused(true));
    });
    let tx = cmd_tx.clone();
    player.connect_stop(move |_| {
        let _ = tx.send_blocking(AppCommand::StopPlayback);
    });
    let tx = cmd_tx.clone();
    player.connect_next(move |_| {
        let _ = tx.send_blocking(AppCommand::NextTrack);
    });
    let tx = cmd_tx.clone();
    player.connect_previous(move |_| {
        let _ = tx.send_blocking(AppCommand::PrevTrack);
    });
    let tx = cmd_tx.clone();
    player.connect_seek(move |_, offset| {
        let secs = offset.as_micros() as f64 / 1_000_000.0;
        let _ = tx.send_blocking(AppCommand::SeekRelative(secs));
    });
    let tx = cmd_tx.clone();
    player.connect_set_position(move |player, requested, pos| {
        if player.metadata().trackid().as_ref() != Some(requested) || pos.as_micros() < 0 {
            return;
        }
        let secs = pos.as_micros() as f64 / 1_000_000.0;
        let _ = tx.send_blocking(AppCommand::SeekAbsolute(secs));
    });
    let tx = cmd_tx.clone();
    player.connect_set_volume(move |_, vol| {
        let _ = tx.send_blocking(AppCommand::SetVolume(vol));
    });
    let tx = cmd_tx.clone();
    player.connect_set_shuffle(move |_, shuffle| {
        let _ = tx.send_blocking(AppCommand::SetShuffle(shuffle));
    });
    let tx = cmd_tx.clone();
    player.connect_set_loop_status(move |_, status| {
        let mode = match status {
            LoopStatus::None => RepeatMode::Off,
            LoopStatus::Playlist => RepeatMode::All,
            LoopStatus::Track => RepeatMode::One,
        };
        let _ = tx.send_blocking(AppCommand::SetRepeat(mode));
    });
    let tx = cmd_tx.clone();
    player.connect_raise(move |_| {
        let _ = tx.send_blocking(AppCommand::ShowWindow);
    });
    let tx = cmd_tx.clone();
    player.connect_quit(move |_| {
        let _ = tx.send_blocking(AppCommand::QuitApp);
    });

    tokio::task::spawn_local(player.run());

    let mut generation = 0u64;
    while let Ok(update) = rx.recv().await {
        match update {
            MprisUpdate::Track { track, art_file } => {
                // A cover refresh belongs to the same queue entry, including repeats.
                if art_file.is_none() {
                    generation = generation.wrapping_add(1);
                }
                let Ok(id) = TrackId::try_from(format!("/dev/spozone/track/{generation}")) else {
                    continue;
                };
                let mut builder = Metadata::builder()
                    .trackid(id)
                    .title(track.title)
                    .artist([track.artist])
                    .album(track.album)
                    .length(Time::from_secs(track.duration_secs as i64));
                if let Some(path) = art_file {
                    builder = builder.art_url(format!("file://{}", path.display()));
                } else if !track.cover_large.is_empty() {
                    builder = builder.art_url(track.cover_large);
                }
                let _ = player.set_metadata(builder.build()).await;
            }
            MprisUpdate::Status(playing) => {
                let st = if playing {
                    PlaybackStatus::Playing
                } else {
                    PlaybackStatus::Paused
                };
                let _ = player.set_playback_status(st).await;
            }
            MprisUpdate::Seeked(secs) => {
                let position = Time::from_micros((secs * 1_000_000.) as i64);
                player.set_position(position);
                let _ = player.seeked(position).await;
            }
            MprisUpdate::Position(secs) => {
                player.set_position(Time::from_micros((secs * 1_000_000.0) as i64));
            }
            MprisUpdate::Volume(vol) => {
                let _ = player.set_volume(vol).await;
            }
            MprisUpdate::Shuffle(s) => {
                let _ = player.set_shuffle(s).await;
            }
            MprisUpdate::Repeat(mode) => {
                let ls = match mode {
                    RepeatMode::Off => LoopStatus::None,
                    RepeatMode::All => LoopStatus::Playlist,
                    RepeatMode::One => LoopStatus::Track,
                };
                let _ = player.set_loop_status(ls).await;
            }
            MprisUpdate::Clear => {
                let _ = player.set_metadata(Metadata::builder().build()).await;
            }
            MprisUpdate::Stopped => {
                let _ = player.set_playback_status(PlaybackStatus::Stopped).await;
            }
        }
    }
}
