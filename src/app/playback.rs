use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::task::JoinSet;

static NEXT: AtomicU64 = AtomicU64::new(1);
pub(super) fn next_token() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) type MpvInit = JoinHandle<Result<Arc<MpvEngine>, String>>;
pub(super) type MpvSender = Sender<(u64, MpvEvent)>;

pub(super) async fn load_stream(
    mpv: &mut Option<Arc<MpvEngine>>,
    init: &mut Option<MpvInit>,
    tx: &MpvSender,
    volume: f64,
    url: &str,
    token: u64,
) -> Result<(), String> {
    if let Some(handle) = init.take() {
        *mpv = Some(
            handle
                .await
                .map_err(|e| format!("Inicio de MPV interrumpido: {e}"))??,
        );
    }
    if let Some(engine) = mpv
        && engine.is_alive()
        && engine.load_url(url, volume, token).await
    {
        return Ok(());
    }
    let engine = Arc::new(MpvEngine::start(volume, tx.clone()).await?);
    if !engine.load_url(url, volume, token).await {
        return Err("MPV no respondió al cargar el audio.".into());
    }
    *mpv = Some(engine);
    Ok(())
}

pub(super) enum Metadata {
    Artist(Artist),
    Lyrics(LyricsData),
    Cover(Track, Option<std::path::PathBuf>),
}

// Dropping the set cancels all three requests. The generation also guards
// against results that were already queued when the selection changed.
pub(super) fn metadata(
    track: &Track,
    seq: u64,
    catalog: &CatalogClient,
    lyrics: &LyricsClient,
    db: &Arc<LibraryDb>,
    http: &reqwest::Client,
    tx: &Sender<(u64, Metadata)>,
) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    if !track.artist_id.is_empty() {
        let (cat, id, out) = (catalog.clone(), track.artist_id.clone(), tx.clone());
        tasks.spawn(async move {
            if let Ok(artist) = cat.get_artist_basic(&id).await {
                let _ = out.send((seq, Metadata::Artist(artist))).await;
            }
        });
    }
    let (client, t, out) = (http.clone(), track.clone(), tx.clone());
    tasks.spawn(async move {
        let file = ensure_cover_file(&client, &t.cover_large, 256).await;
        let _ = out.send((seq, Metadata::Cover(t, file))).await;
    });
    let (lyr, t, db, out) = (lyrics.clone(), track.clone(), db.clone(), tx.clone());
    tasks.spawn(async move {
        let data = lyr.fetch_lyrics(&t, &db).await;
        let _ = out.send((seq, Metadata::Lyrics(data))).await;
    });
    tasks
}

#[derive(Default)]
pub(super) struct Preload {
    plan: Vec<Track>,
    task: Option<JoinHandle<()>>,
    token: u64,
    staged: Option<ResolvedStream>,
    accepted: bool,
}

impl Preload {
    pub(super) fn cancel(&mut self) {
        if let Some(h) = self.task.take() {
            h.abort();
        }
        *self = Self::default();
    }
    pub(super) async fn sync(
        &mut self,
        queue: &PlayQueue,
        resolver: &AudioResolver,
        engine: &MpvEngine,
        tx: &Sender<(u64, ResolvedStream)>,
    ) {
        if queue.upcoming(2).eq(self.plan.iter()) {
            return;
        }
        let plan: Vec<_> = queue.upcoming(2).cloned().collect();
        if self.staged.is_some() {
            engine.clear_upcoming().await;
        }
        self.cancel();
        if plan.is_empty() {
            return;
        }
        self.plan = plan.clone();
        let token = next_token();
        self.token = token;
        let (resolver, tx) = (resolver.clone(), tx.clone());
        self.task = Some(tokio::spawn(async move {
            for (i, track) in plan.into_iter().enumerate() {
                if let Ok(stream) = resolver.resolve(&track).await
                    && i == 0
                {
                    let _ = tx.send((token, stream)).await;
                }
            }
        }));
    }
    pub(super) async fn stage(&mut self, token: u64, stream: ResolvedStream, engine: &MpvEngine) {
        if token == self.token && engine.append(&stream.url, token).await {
            self.staged = Some(stream);
        }
    }
    pub(super) fn accept(&mut self, token: u64) {
        if token == self.token {
            self.accepted = true;
        }
    }
    pub(super) fn take(&mut self, track: &Track) -> Option<(u64, ResolvedStream)> {
        if self.accepted && self.plan.first() == Some(track) {
            self.staged.take().map(|s| (self.token, s))
        } else {
            None
        }
    }
}

#[derive(Default)]
pub(super) struct Radio {
    task: Option<JoinHandle<()>>,
    token: u64,
    advance: bool,
}
impl Radio {
    pub(super) fn cancel(&mut self) {
        if let Some(h) = self.task.take() {
            h.abort();
        }
        *self = Self::default();
    }
    pub(super) fn finish(&mut self, token: u64) -> Option<bool> {
        if self.token != token {
            return None;
        }
        let advance = self.advance;
        self.cancel();
        Some(advance)
    }
    pub(super) fn request(
        &mut self,
        queue: &PlayQueue,
        advance: bool,
        catalog: &CatalogClient,
        ytm: &YtmClient,
        db: &Arc<LibraryDb>,
        tx: &Sender<(u64, Vec<Track>)>,
    ) {
        if queue.repeat() != RepeatMode::Off
            || queue.remaining_after_current() > 1
            || queue.current_track().is_none()
        {
            return;
        }
        self.advance |= advance;
        if self.task.is_some() {
            return;
        }
        let ctx = queue.radio_seed_context();
        let (cat, ytm, db, tx) = (catalog.clone(), ytm.clone(), db.clone(), tx.clone());
        let token = next_token();
        self.token = token;
        self.task = Some(tokio::spawn(async move {
            let tracks = cat.get_vibe_radio_tracks(&ctx, &ytm, &db, 15).await;
            let _ = tx.send((token, tracks)).await;
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_radio_result_cannot_advance_new_queue() {
        let mut radio = Radio {
            token: 3,
            advance: true,
            ..Default::default()
        };
        assert_eq!(radio.finish(2), None);
        assert_eq!(radio.finish(3), Some(true));
        assert_eq!(radio.finish(3), None);
    }
}
