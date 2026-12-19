use crate::audio::queue::RadioSeedContext;
use crate::cache::db::LibraryDb;
use crate::catalog::ytm::{YtmCandidate, YtmClient, normalize_key, normalize_text};
use crate::models::{
    Album, AlbumDetail, Artist, ArtistDetail, HomeData, Playlist, PlaylistDetail, Track,
};
use lru::LruCache;
use rand::Rng;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const BASE: &str = "https://api.deezer.com";
const CACHE_TTL: Duration = Duration::from_secs(600);

struct CatalogCache {
    albums: LruCache<String, (Instant, AlbumDetail)>,
    artists: LruCache<String, (Instant, ArtistDetail)>,
    artist_basic: LruCache<String, (Instant, Artist)>,
    playlists: LruCache<String, (Instant, PlaylistDetail)>,
}

impl CatalogCache {
    fn new() -> Self {
        Self {
            albums: LruCache::new(NonZeroUsize::new(8).unwrap()),
            artists: LruCache::new(NonZeroUsize::new(8).unwrap()),
            artist_basic: LruCache::new(NonZeroUsize::new(32).unwrap()),
            playlists: LruCache::new(NonZeroUsize::new(6).unwrap()),
        }
    }
}

#[derive(Clone)]
pub struct CatalogClient {
    http: reqwest::Client,
    cache: Arc<Mutex<CatalogCache>>,
}

impl CatalogClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            cache: Arc::new(Mutex::new(CatalogCache::new())),
        }
    }

    pub async fn single_track(&self, id: &str) -> Result<Track, String> {
        let t: DzTrack = self
            .http
            .get(format!("{BASE}/track/{id}"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(t.into())
    }
    pub async fn get_home(&self) -> Result<HomeData, String> {
        let resp: DzChart = self
            .http
            .get(format!("{BASE}/chart/0?limit=25"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;

        Ok(HomeData {
            tracks: resp.tracks.data.into_iter().map(Into::into).collect(),
            albums: resp.albums.data.into_iter().map(Into::into).collect(),
            artists: resp.artists.data.into_iter().map(Into::into).collect(),
        })
    }

    pub async fn search_ranked(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(Option<Artist>, Vec<Track>), String> {
        let q_norm = normalize(query);
        let (artists_res, tracks_res) = tokio::join!(
            self.search_artists(query, 6),
            self.search_tracks_raw(query, limit),
        );

        let artists = artists_res.unwrap_or_default();
        let raw_tracks = tracks_res?;

        let matched_artist = artists
            .iter()
            .max_by_key(|a| artist_match_score(a, &q_norm))
            .filter(|a| artist_match_score(a, &q_norm) >= 500)
            .cloned();

        let mut artist_top = Vec::new();
        if let Some(ref artist) = matched_artist
            && let Ok(top) = self.get_artist_top(&artist.id, 15).await
        {
            artist_top = top;
        }

        let mut combined = Vec::new();
        let mut seen = HashSet::new();

        for t in artist_top {
            if seen.insert(t.id.clone()) {
                combined.push((2000_i64, t));
            }
        }

        for (idx, t) in raw_tracks.into_iter().enumerate() {
            if seen.insert(t.id.clone()) {
                let score =
                    track_match_score(&t, &q_norm, matched_artist.as_ref()) - (idx as i64 * 2);
                combined.push((score, t));
            }
        }

        combined.sort_by_key(|item| std::cmp::Reverse(item.0));
        let tracks = combined.into_iter().map(|(_, t)| t).take(limit).collect();

        Ok((matched_artist, tracks))
    }

    async fn search_tracks_raw(&self, query: &str, limit: usize) -> Result<Vec<Track>, String> {
        let resp: DzList<DzTrack> = self
            .http
            .get(format!("{BASE}/search/track"))
            .query(&[("q", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(resp.data.into_iter().map(Into::into).collect())
    }

    pub async fn search_albums(&self, query: &str, limit: usize) -> Result<Vec<Album>, String> {
        let resp: DzList<DzAlbum> = self
            .http
            .get(format!("{BASE}/search/album"))
            .query(&[("q", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(resp.data.into_iter().map(Into::into).collect())
    }

    pub async fn search_artists(&self, query: &str, limit: usize) -> Result<Vec<Artist>, String> {
        let q_norm = normalize(query);
        let resp: DzList<DzArtist> = self
            .http
            .get(format!("{BASE}/search/artist"))
            .query(&[("q", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let mut artists: Vec<Artist> = resp.data.into_iter().map(Into::into).collect();
        artists.sort_by_key(|a| std::cmp::Reverse(artist_match_score(a, &q_norm)));
        Ok(artists)
    }

    pub async fn search_playlists(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Playlist>, String> {
        let resp: DzList<DzPlaylist> = self
            .http
            .get(format!("{BASE}/search/playlist"))
            .query(&[("q", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(resp.data.into_iter().map(Into::into).collect())
    }

    pub async fn get_album(&self, id: &str) -> Result<AlbumDetail, String> {
        if let Some((ts, cached)) = self.cache.lock().unwrap().albums.get(id)
            && ts.elapsed() < CACHE_TTL
        {
            return Ok(cached.clone());
        }
        let raw: DzAlbumFull = self
            .http
            .get(format!("{BASE}/album/{id}"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;

        let cover_small = raw.cover_medium.clone().unwrap_or_default();
        let cover_large = raw
            .cover_xl
            .clone()
            .or_else(|| raw.cover_big.clone())
            .unwrap_or_else(|| cover_small.clone());
        let album_id = raw.id.to_string();
        let album_title = raw.title.clone();
        let artist_name = raw
            .artist
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let artist_id = raw
            .artist
            .as_ref()
            .map(|a| a.id.to_string())
            .unwrap_or_default();

        let tracks = raw
            .tracks
            .map(|l| l.data)
            .unwrap_or_default()
            .into_iter()
            .map(|t| Track {
                id: t.id.to_string(),
                title: t.title,
                artist: t
                    .artist
                    .as_ref()
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| artist_name.clone()),
                artist_id: t
                    .artist
                    .as_ref()
                    .map(|a| a.id.to_string())
                    .unwrap_or_else(|| artist_id.clone()),
                album: album_title.clone(),
                album_id: album_id.clone(),
                duration_secs: t.duration,
                cover_small: cover_small.clone(),
                cover_large: cover_large.clone(),
            })
            .collect();

        let detail = AlbumDetail {
            album: Album {
                id: album_id,
                title: album_title,
                artist: artist_name,
                artist_id,
                cover: cover_large,
                release_date: raw.release_date.unwrap_or_default(),
            },
            tracks,
        };
        self.cache
            .lock()
            .unwrap()
            .albums
            .put(id.to_string(), (Instant::now(), detail.clone()));
        Ok(detail)
    }

    pub async fn get_artist_basic(&self, id: &str) -> Result<Artist, String> {
        if let Some((ts, cached)) = self.cache.lock().unwrap().artist_basic.get(id)
            && ts.elapsed() < CACHE_TTL
        {
            return Ok(cached.clone());
        }
        let raw: DzArtist = self
            .http
            .get(format!("{BASE}/artist/{id}"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let artist: Artist = raw.into();
        self.cache
            .lock()
            .unwrap()
            .artist_basic
            .put(id.to_string(), (Instant::now(), artist.clone()));
        Ok(artist)
    }

    pub async fn get_artist(&self, id: &str) -> Result<ArtistDetail, String> {
        if let Some((ts, cached)) = self.cache.lock().unwrap().artists.get(id)
            && ts.elapsed() < CACHE_TTL
        {
            return Ok(cached.clone());
        }
        let (artist_res, top_res, albums_res) = tokio::join!(
            self.http.get(format!("{BASE}/artist/{id}")).send(),
            self.http
                .get(format!("{BASE}/artist/{id}/top?limit=25"))
                .send(),
            self.http
                .get(format!("{BASE}/artist/{id}/albums?limit=30"))
                .send(),
        );

        let artist_raw: DzArtist = artist_res
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let top_raw: DzList<DzTrack> = top_res
            .map_err(|e| e.to_string())?
            .json()
            .await
            .unwrap_or_default();
        let albums_raw: DzList<DzAlbum> = albums_res
            .map_err(|e| e.to_string())?
            .json()
            .await
            .unwrap_or_default();

        let artist: Artist = artist_raw.into();
        let artist_name = artist.name.clone();
        let artist_id = artist.id.clone();

        let albums = albums_raw
            .data
            .into_iter()
            .map(|a| {
                let mut al: Album = a.into();
                if al.artist.is_empty() {
                    al.artist = artist_name.clone();
                    al.artist_id = artist_id.clone();
                }
                al
            })
            .collect();

        let detail = ArtistDetail {
            artist: artist.clone(),
            top_tracks: top_raw.data.into_iter().map(Into::into).collect(),
            albums,
        };
        let now = Instant::now();
        {
            let mut c = self.cache.lock().unwrap();
            c.artist_basic.put(id.to_string(), (now, artist));
            c.artists.put(id.to_string(), (now, detail.clone()));
        }
        Ok(detail)
    }

    pub async fn get_artist_top(&self, id: &str, limit: usize) -> Result<Vec<Track>, String> {
        let resp: DzList<DzTrack> = self
            .http
            .get(format!("{BASE}/artist/{id}/top?limit={limit}"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(resp.data.into_iter().map(Into::into).collect())
    }

    pub async fn get_vibe_radio_tracks(
        &self,
        ctx: &RadioSeedContext,
        ytm: &YtmClient,
        db: &Arc<LibraryDb>,
        desired: usize,
    ) -> Vec<Track> {
        let anchors: Vec<Track> = ctx.anchor_tracks.iter().take(3).cloned().collect();
        let mut ytm_set = JoinSet::new();
        for (idx, anchor) in anchors.into_iter().enumerate() {
            let ytm_c = ytm.clone();
            let db_c = db.clone();
            ytm_set.spawn(async move {
                let vid = if let Some(v) = anchor.id.strip_prefix("yt_") {
                    Some(v.to_string())
                } else if let Some(v) = db_c.get_cached_video_id(&anchor.id) {
                    Some(v)
                } else {
                    ytm_c.search_video_ids(&anchor).await.into_iter().next()
                };
                let items = match vid {
                    Some(ref v) => ytm_c.get_track_radio(v).await,
                    None => Vec::new(),
                };
                (idx, items)
            });
        }

        let dz_seeds: Vec<String> = ctx
            .queue_artists
            .iter()
            .filter(|(id, _, _)| !id.trim().is_empty())
            .map(|(id, _, _)| id.clone())
            .take(4)
            .collect();

        let mut dz_top_set = JoinSet::new();
        for aid in &dz_seeds {
            let cat_top = self.clone();
            let aid_top = aid.clone();
            dz_top_set.spawn(async move {
                cat_top
                    .get_artist_top(&aid_top, 10)
                    .await
                    .unwrap_or_default()
            });
        }

        let mut ytm_results: Vec<(usize, Vec<YtmCandidate>)> = Vec::new();
        while let Some(res) = ytm_set.join_next().await {
            if let Ok(pair) = res {
                ytm_results.push(pair);
            }
        }
        ytm_results.sort_by_key(|(idx, _)| *idx);

        let mut dz_queue_tops: Vec<Track> = Vec::new();
        while let Some(res) = dz_top_set.join_next().await {
            if let Ok(list) = res {
                dz_queue_tops.extend(list);
            }
        }

        let mut queue_artist_norms: HashSet<String> = HashSet::new();
        for (_, name, _) in &ctx.queue_artists {
            let full = normalize_text(name);
            if !full.is_empty() {
                queue_artist_norms.insert(full);
            }
            let prim = primary_artist_norm(name);
            if !prim.is_empty() {
                queue_artist_norms.insert(prim);
            }
        }

        let mut pool: HashMap<String, CandidateEntry> = HashMap::new();

        for (anchor_idx, items) in ytm_results {
            for (pos, cand) in items.into_iter().enumerate() {
                let key = normalize_key(&cand.artist, &cand.title);
                let yt_id = format!("yt_{}", cand.video_id);
                if key.is_empty()
                    || ctx.exclude_keys.contains(&key)
                    || ctx.exclude_ids.contains(&yt_id)
                {
                    continue;
                }
                let anorm = primary_artist_norm(&cand.artist);
                let is_qa = is_queue_artist_match(&cand.artist, &queue_artist_norms);
                let base = match anchor_idx {
                    0 => 42_i32,
                    1 => 36_i32,
                    _ => 34_i32,
                };
                let pos_score = base - (pos.min(20) as i32);

                let entry = pool
                    .entry(key)
                    .or_insert_with(|| CandidateEntry::new(anorm, is_qa));
                entry.score += pos_score;
                entry.ytm_hits = entry.ytm_hits.saturating_add(1);
                if entry.ytm_hits == 2 {
                    entry.score += 55;
                } else if entry.ytm_hits == 3 {
                    entry.score += 45;
                }
                if !entry.has_ytm {
                    entry.has_ytm = true;
                    if entry.has_dz && !entry.overlap_bonus_added {
                        entry.score += 45;
                        entry.overlap_bonus_added = true;
                    }
                }
                if entry.is_queue_artist && !entry.queue_bonus_added {
                    entry.score += 24;
                    entry.queue_bonus_added = true;
                }
                if entry.ytm.is_none() {
                    entry.ytm = Some(cand);
                }
            }
        }

        for t in dz_queue_tops {
            let key = normalize_key(&t.artist, &t.title);
            if key.is_empty() || ctx.exclude_keys.contains(&key) || ctx.exclude_ids.contains(&t.id)
            {
                continue;
            }
            let anorm = primary_artist_norm(&t.artist);
            let entry = pool
                .entry(key)
                .or_insert_with(|| CandidateEntry::new(anorm, true));
            if !entry.queue_bonus_added {
                entry.score += 34;
                entry.queue_bonus_added = true;
            }
            entry.is_queue_artist = true;
            if !entry.has_dz {
                entry.has_dz = true;
                if entry.has_ytm && !entry.overlap_bonus_added {
                    entry.score += 45;
                    entry.overlap_bonus_added = true;
                }
            }
            if entry.deezer_track.is_none() {
                entry.deezer_track = Some(t);
            }
        }

        if pool.len() < desired && !dz_seeds.is_empty() {
            let mut dz_rel_set = JoinSet::new();
            for aid in dz_seeds.iter().take(3) {
                let http_rel = self.http.clone();
                let aid_rel = aid.clone();
                dz_rel_set.spawn(async move {
                    let Ok(resp) = http_rel
                        .get(format!("{BASE}/artist/{aid_rel}/related?limit=8"))
                        .timeout(Duration::from_secs(6))
                        .send()
                        .await
                    else {
                        return Vec::new();
                    };
                    resp.json::<DzList<DzArtist>>()
                        .await
                        .map(|l| l.data.into_iter().map(|a| a.id.to_string()).collect())
                        .unwrap_or_default()
                });
            }

            let seed_set: HashSet<String> = dz_seeds.iter().cloned().collect();
            let mut rel_counts: HashMap<String, u8> = HashMap::new();
            while let Some(res) = dz_rel_set.join_next().await {
                if let Ok(rel_ids) = res {
                    let mut per_seed_seen = HashSet::new();
                    for rid in rel_ids {
                        if !seed_set.contains(&rid) && per_seed_seen.insert(rid.clone()) {
                            *rel_counts.entry(rid).or_insert(0) += 1;
                        }
                    }
                }
            }

            let mut rel_ranked: Vec<(String, u8)> = rel_counts.into_iter().collect();
            rel_ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            rel_ranked.truncate(4);

            let mut rel_tracks_set = JoinSet::new();
            for (rid, hits) in rel_ranked {
                let cat_c = self.clone();
                rel_tracks_set.spawn(async move {
                    let tracks = cat_c.get_artist_top(&rid, 5).await.unwrap_or_default();
                    (hits, tracks)
                });
            }

            while let Some(res) = rel_tracks_set.join_next().await {
                if let Ok((rel_hits, list)) = res {
                    for t in list {
                        let key = normalize_key(&t.artist, &t.title);
                        if key.is_empty()
                            || ctx.exclude_keys.contains(&key)
                            || ctx.exclude_ids.contains(&t.id)
                        {
                            continue;
                        }
                        let anorm = primary_artist_norm(&t.artist);
                        let is_qa = is_queue_artist_match(&t.artist, &queue_artist_norms);
                        let entry = pool
                            .entry(key)
                            .or_insert_with(|| CandidateEntry::new(anorm, is_qa));
                        if !entry.dz_related_added {
                            entry.score += 16;
                            if rel_hits >= 2 {
                                entry.score += 24;
                            }
                            entry.dz_related_added = true;
                        }
                        if entry.is_queue_artist && !entry.queue_bonus_added {
                            entry.score += 24;
                            entry.queue_bonus_added = true;
                        }
                        if !entry.has_dz {
                            entry.has_dz = true;
                            if entry.has_ytm && !entry.overlap_bonus_added {
                                entry.score += 45;
                                entry.overlap_bonus_added = true;
                            }
                        }
                        if entry.deezer_track.is_none() {
                            entry.deezer_track = Some(t);
                        }
                    }
                }
            }
        }

        let mut ranked: Vec<CandidateEntry> = pool.into_values().collect();
        ranked.sort_by_key(|item| std::cmp::Reverse(item.score));
        ranked.truncate(desired.saturating_mul(2).max(16));

        let sem = Arc::new(Semaphore::new(4));
        let mut enrich_set = JoinSet::new();
        let mut ready: Vec<(i32, bool, String, Track)> = Vec::new();
        let mut ytm_enrich_count = 0_usize;

        for entry in ranked {
            match (entry.deezer_track, entry.ytm) {
                // Radio recommendations are not verified playback sources.
                (Some(dz), _) => {
                    ready.push((entry.score, entry.is_queue_artist, entry.norm_artist, dz));
                }
                (None, Some(yt)) => {
                    if ytm_enrich_count < 16 {
                        ytm_enrich_count += 1;
                        let cat_c = self.clone();
                        let sem_c = sem.clone();
                        let ex_ids = ctx.exclude_ids.clone();
                        let ex_keys = ctx.exclude_keys.clone();
                        let score = entry.score;
                        let is_qa = entry.is_queue_artist;
                        let anorm = entry.norm_artist;
                        enrich_set.spawn(async move {
                            let _permit = sem_c.acquire().await.ok()?;
                            let matched = tokio::time::timeout(
                                Duration::from_millis(2500),
                                cat_c.match_track_confident(&yt.title, &yt.artist),
                            )
                            .await
                            .ok()
                            .flatten();

                            let track = if let Some(dz) = matched.filter(|t| {
                                t.duration_secs == 0
                                    || yt.duration_secs == 0
                                    || t.duration_secs.abs_diff(yt.duration_secs) <= 10
                            }) {
                                let dk = normalize_key(&dz.artist, &dz.title);
                                if ex_ids.contains(&dz.id) || ex_keys.contains(&dk) {
                                    return None;
                                }
                                dz
                            } else {
                                let id = format!("yt_{}", yt.video_id);
                                Track {
                                    id,
                                    title: yt.title,
                                    artist: yt.artist,
                                    artist_id: String::new(),
                                    album: String::new(),
                                    album_id: String::new(),
                                    duration_secs: yt.duration_secs,
                                    cover_small: yt.cover.clone(),
                                    cover_large: yt.cover,
                                }
                            };
                            Some((score, is_qa, anorm, track))
                        });
                    } else {
                        let id = format!("yt_{}", yt.video_id);
                        let track = Track {
                            id,
                            title: yt.title,
                            artist: yt.artist,
                            artist_id: String::new(),
                            album: String::new(),
                            album_id: String::new(),
                            duration_secs: yt.duration_secs,
                            cover_small: yt.cover.clone(),
                            cover_large: yt.cover,
                        };
                        ready.push((entry.score, entry.is_queue_artist, entry.norm_artist, track));
                    }
                }
                (None, None) => {}
            }
        }

        while let Some(res) = enrich_set.join_next().await {
            if let Ok(Some(item)) = res {
                ready.push(item);
            }
        }

        let mut rng = rand::rng();
        for item in &mut ready {
            item.0 += rng.random_range(0..=8);
        }
        ready.sort_by_key(|item| std::cmp::Reverse(item.0));

        let max_queue_picks = desired / 3 + 1;
        let mut queue_picked = 0_usize;
        let mut artist_picked: HashMap<String, usize> = HashMap::new();
        let mut picked_ids = HashSet::new();
        let mut prev_artist: Option<String> = None;
        let mut out = Vec::with_capacity(desired);

        for (_, is_qa, anorm, track) in &ready {
            if out.len() >= desired {
                break;
            }
            if prev_artist.as_deref() == Some(anorm.as_str()) {
                continue;
            }
            let cap = if *is_qa { 3 } else { 2 };
            if artist_picked.get(anorm).copied().unwrap_or(0) >= cap {
                continue;
            }
            if *is_qa && queue_picked >= max_queue_picks {
                continue;
            }
            if picked_ids.insert(track.id.clone()) {
                *artist_picked.entry(anorm.clone()).or_insert(0) += 1;
                if *is_qa {
                    queue_picked += 1;
                }
                prev_artist = Some(anorm.clone());
                out.push(track.clone());
            }
        }

        if out.len() < desired {
            for (_, _, _, track) in ready {
                if out.len() >= desired {
                    break;
                }
                if picked_ids.insert(track.id.clone()) {
                    out.push(track);
                }
            }
        }

        out
    }

    pub async fn match_track_confident(&self, title: &str, artist: &str) -> Option<Track> {
        let q = format!("{artist} {title}");
        let results = self.search_tracks_raw(&q, 3).await.ok()?;
        let key = normalize_key(artist, title);
        results.into_iter().find(|cand| {
            !artist.trim().is_empty()
                && !title.trim().is_empty()
                && normalize_key(&cand.artist, &cand.title) == key
                && crate::catalog::ytm::matches_version(title, &cand.title)
        })
    }

    pub async fn get_playlist(&self, id: &str) -> Result<PlaylistDetail, String> {
        if let Some((ts, cached)) = self.cache.lock().unwrap().playlists.get(id)
            && ts.elapsed() < CACHE_TTL
        {
            return Ok(cached.clone());
        }
        let raw: DzPlaylistFull = self
            .http
            .get(format!("{BASE}/playlist/{id}"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;

        let tracks: Vec<Track> = raw
            .tracks
            .map(|l| l.data)
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect();
        let cover = raw
            .picture_xl
            .or(raw.picture_big)
            .or(raw.picture_medium)
            .unwrap_or_default();

        let detail = PlaylistDetail {
            download_folder: None,
            playlist: Playlist {
                id: raw.id.to_string(),
                name: raw.title,
                cover,
                track_count: raw.nb_tracks.unwrap_or(tracks.len()),
                is_local: false,
            },
            tracks,
        };
        self.cache
            .lock()
            .unwrap()
            .playlists
            .put(id.to_string(), (Instant::now(), detail.clone()));
        Ok(detail)
    }
}

fn normalize(s: &str) -> String {
    s.trim().to_lowercase()
}

struct CandidateEntry {
    score: i32,
    norm_artist: String,
    is_queue_artist: bool,
    deezer_track: Option<Track>,
    ytm: Option<YtmCandidate>,
    ytm_hits: u8,
    dz_related_added: bool,
    queue_bonus_added: bool,
    overlap_bonus_added: bool,
    has_ytm: bool,
    has_dz: bool,
}

impl CandidateEntry {
    fn new(norm_artist: String, is_queue_artist: bool) -> Self {
        Self {
            score: 0,
            norm_artist,
            is_queue_artist,
            deezer_track: None,
            ytm: None,
            ytm_hits: 0,
            dz_related_added: false,
            queue_bonus_added: false,
            overlap_bonus_added: false,
            has_ytm: false,
            has_dz: false,
        }
    }
}

fn primary_artist_norm(artist: &str) -> String {
    let lc = artist.trim().to_lowercase();
    let cut = [
        " feat.", " feat ", " ft.", " ft ", " & ", ", ", " / ", " x ",
    ]
    .iter()
    .filter_map(|sep| lc.find(sep))
    .min()
    .unwrap_or(lc.len());
    normalize_text(&lc[..cut])
}

fn is_queue_artist_match(artist: &str, queue_artist_norms: &HashSet<String>) -> bool {
    let full = normalize_text(artist);
    let prim = primary_artist_norm(artist);
    queue_artist_norms.contains(&full) || queue_artist_norms.contains(&prim)
}

fn artist_match_score(a: &Artist, q: &str) -> i64 {
    let name = normalize(&a.name);
    let base = if name == q {
        1500
    } else if name.starts_with(q) {
        900
    } else if name.contains(q) {
        500
    } else {
        0
    };
    base + (a.fans.min(50_000_000) as i64 / 500_000)
}

fn track_match_score(t: &Track, q: &str, matched_artist: Option<&Artist>) -> i64 {
    let artist = normalize(&t.artist);
    let title = normalize(&t.title);
    let mut score = 0_i64;

    if let Some(ma) = matched_artist
        && t.artist_id == ma.id
    {
        score += 1200;
    }

    if artist == q {
        score += 1100;
    } else if artist.starts_with(q) {
        score += 650;
    } else if artist.contains(q) {
        score += 320;
    }

    if title == q {
        score += 950;
    } else if title.starts_with(q) {
        score += 500;
    } else if title.contains(q) {
        score += 200;
    }

    score
}

#[derive(Deserialize)]
struct DzList<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

impl<T> Default for DzList<T> {
    fn default() -> Self {
        Self { data: Vec::new() }
    }
}

#[derive(Deserialize)]
struct DzChart {
    tracks: DzList<DzTrack>,
    albums: DzList<DzAlbum>,
    artists: DzList<DzArtist>,
}

#[derive(Deserialize)]
struct DzTrack {
    id: u64,
    title: String,
    #[serde(default)]
    duration: u64,
    artist: Option<DzArtistBrief>,
    album: Option<DzAlbumBrief>,
}

#[derive(Deserialize)]
struct DzArtistBrief {
    id: u64,
    name: String,
}

#[derive(Deserialize)]
struct DzAlbumBrief {
    id: u64,
    title: String,
    cover_medium: Option<String>,
    cover_big: Option<String>,
    cover_xl: Option<String>,
}

#[derive(Deserialize)]
struct DzAlbum {
    id: u64,
    title: String,
    cover_medium: Option<String>,
    cover_big: Option<String>,
    cover_xl: Option<String>,
    release_date: Option<String>,
    artist: Option<DzArtistBrief>,
}

#[derive(Deserialize)]
struct DzAlbumFull {
    id: u64,
    title: String,
    cover_medium: Option<String>,
    cover_big: Option<String>,
    cover_xl: Option<String>,
    release_date: Option<String>,
    artist: Option<DzArtistBrief>,
    tracks: Option<DzList<DzTrack>>,
}

#[derive(Deserialize)]
struct DzArtist {
    id: u64,
    name: String,
    picture_medium: Option<String>,
    picture_big: Option<String>,
    picture_xl: Option<String>,
    #[serde(default)]
    nb_fan: u64,
}

#[derive(Deserialize)]
struct DzPlaylist {
    id: u64,
    title: String,
    #[serde(default)]
    nb_tracks: usize,
    picture_medium: Option<String>,
    picture_big: Option<String>,
    picture_xl: Option<String>,
}

#[derive(Deserialize)]
struct DzPlaylistFull {
    nb_tracks: Option<usize>,
    id: u64,
    title: String,
    picture_medium: Option<String>,
    picture_big: Option<String>,
    picture_xl: Option<String>,
    tracks: Option<DzList<DzTrack>>,
}

impl From<DzTrack> for Track {
    fn from(t: DzTrack) -> Self {
        let cover_small = t
            .album
            .as_ref()
            .and_then(|a| a.cover_medium.clone())
            .unwrap_or_default();
        let cover_large = t
            .album
            .as_ref()
            .and_then(|a| a.cover_xl.clone().or_else(|| a.cover_big.clone()))
            .unwrap_or_else(|| cover_small.clone());
        Self {
            id: t.id.to_string(),
            title: t.title,
            artist: t
                .artist
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_default(),
            artist_id: t
                .artist
                .as_ref()
                .map(|a| a.id.to_string())
                .unwrap_or_default(),
            album: t
                .album
                .as_ref()
                .map(|a| a.title.clone())
                .unwrap_or_default(),
            album_id: t
                .album
                .as_ref()
                .map(|a| a.id.to_string())
                .unwrap_or_default(),
            duration_secs: t.duration,
            cover_small,
            cover_large,
        }
    }
}

impl From<DzAlbum> for Album {
    fn from(a: DzAlbum) -> Self {
        Self {
            id: a.id.to_string(),
            title: a.title,
            artist: a
                .artist
                .as_ref()
                .map(|x| x.name.clone())
                .unwrap_or_default(),
            artist_id: a
                .artist
                .as_ref()
                .map(|x| x.id.to_string())
                .unwrap_or_default(),
            cover: a
                .cover_big
                .or(a.cover_xl)
                .or(a.cover_medium)
                .unwrap_or_default(),
            release_date: a.release_date.unwrap_or_default(),
        }
    }
}

impl From<DzArtist> for Artist {
    fn from(a: DzArtist) -> Self {
        Self {
            id: a.id.to_string(),
            name: a.name,
            picture: a
                .picture_big
                .or(a.picture_xl)
                .or(a.picture_medium)
                .unwrap_or_default(),
            fans: a.nb_fan,
        }
    }
}

impl From<DzPlaylist> for Playlist {
    fn from(p: DzPlaylist) -> Self {
        Self {
            id: p.id.to_string(),
            name: p.title,
            cover: p
                .picture_big
                .or(p.picture_xl)
                .or(p.picture_medium)
                .unwrap_or_default(),
            track_count: p.nb_tracks,
            is_local: false,
        }
    }
}
