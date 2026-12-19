use crate::cache::db::LibraryDb;
use crate::catalog::deezer::CatalogClient;
use crate::catalog::ytm::normalize_key;
use crate::models::{LyricLine, LyricsData, Track};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;

const LRCLIB_BASE: &str = "https://lrclib.net/api";

#[derive(Clone)]
pub struct LyricsClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcEntry {
    track_name: Option<String>,
    artist_name: Option<String>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

impl LyricsClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    pub async fn fetch_lyrics(&self, track: &Track, db: &Arc<LibraryDb>) -> LyricsData {
        if let Some((synced, plain)) = db.get_cached_lyrics(&track.id) {
            return build_lyrics_data(synced, plain);
        }

        let exact = self
            .http
            .get(format!("{LRCLIB_BASE}/get"))
            .header("User-Agent", "Spozone/0.1")
            .query(&[
                ("artist_name", track.artist.as_str()),
                ("track_name", track.title.as_str()),
                ("album_name", track.album.as_str()),
                ("duration", &track.duration_secs.to_string()),
            ])
            .send()
            .await
            .ok();

        if let Some(resp) = exact
            && resp.status().is_success()
            && let Ok(entry) = resp.json::<LrcEntry>().await
        {
            db.save_cached_lyrics(
                &track.id,
                entry.synced_lyrics.as_deref(),
                entry.plain_lyrics.as_deref(),
            );
            return build_lyrics_data(entry.synced_lyrics, entry.plain_lyrics);
        }

        let q = format!("{} {}", track.artist, track.title);
        let fallback = self
            .http
            .get(format!("{LRCLIB_BASE}/search"))
            .header("User-Agent", "Spozone/0.1")
            .query(&[("q", q.as_str())])
            .send()
            .await
            .ok();

        if let Some(resp) = fallback
            && resp.status().is_success()
            && let Ok(entries) = resp.json::<Vec<LrcEntry>>().await
        {
            let key = normalize_key(&track.artist, &track.title);
            let best = entries
                .iter()
                .filter(|e| {
                    normalize_key(
                        e.artist_name.as_deref().unwrap_or_default(),
                        e.track_name.as_deref().unwrap_or_default(),
                    ) == key
                })
                .max_by_key(|e| {
                    e.synced_lyrics
                        .as_ref()
                        .is_some_and(|s| !s.trim().is_empty())
                });
            if let Some(entry) = best {
                db.save_cached_lyrics(
                    &track.id,
                    entry.synced_lyrics.as_deref(),
                    entry.plain_lyrics.as_deref(),
                );
                return build_lyrics_data(entry.synced_lyrics.clone(), entry.plain_lyrics.clone());
            }
        }

        LyricsData::Empty
    }

    pub async fn search_tracks_by_lyrics(
        &self,
        snippet: &str,
        catalog: &CatalogClient,
    ) -> Result<Vec<Track>, String> {
        let resp = self
            .http
            .get(format!("{LRCLIB_BASE}/search"))
            .header("User-Agent", "Spozone/0.1")
            .query(&[("q", snippet)])
            .send()
            .await
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("LRCLib ({})", resp.status()));
        }

        let entries: Vec<LrcEntry> = resp.json().await.map_err(|e| e.to_string())?;
        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        for e in entries {
            let title = e.track_name.unwrap_or_default();
            let artist = e.artist_name.unwrap_or_default();
            if title.trim().is_empty() || artist.trim().is_empty() {
                continue;
            }
            let key = format!("{}::{}", artist.to_lowercase(), title.to_lowercase());
            if seen.insert(key) {
                candidates.push((title, artist));
                if candidates.len() >= 10 {
                    break;
                }
            }
        }

        let mut tasks = tokio::task::JoinSet::new();
        for (index, (title, artist)) in candidates.into_iter().enumerate() {
            let cat = catalog.clone();
            tasks.spawn(async move { (index, cat.match_track_confident(&title, &artist).await) });
        }
        let mut hits = Vec::new();
        while let Some(result) = tasks.join_next().await {
            if let Ok((index, Some(t))) = result {
                hits.push((index, t));
            }
        }
        hits.sort_by_key(|hit| hit.0);
        let mut seen_ids = HashSet::new();
        let results = hits
            .into_iter()
            .map(|(_, t)| t)
            .filter(|t| seen_ids.insert(t.id.clone()))
            .collect();
        Ok(results)
    }
}

fn build_lyrics_data(synced: Option<String>, plain: Option<String>) -> LyricsData {
    if let Some(s) = synced {
        let lines = parse_lrc(&s);
        if !lines.is_empty() {
            return LyricsData::Synced(lines);
        }
    }
    if let Some(p) = plain {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return LyricsData::Plain(trimmed.to_string());
        }
    }
    LyricsData::Empty
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw in lrc.lines() {
        let mut rest = raw.trim();
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..end];
            if let Some(secs) = parse_timestamp(tag) {
                timestamps.push(secs);
            }
            rest = &rest[end + 1..];
        }
        let text = rest.trim().to_string();
        for t in timestamps {
            lines.push(LyricLine {
                time_secs: t,
                text: if text.is_empty() {
                    "♪".to_string()
                } else {
                    text.clone()
                },
            });
        }
    }
    lines.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    lines
}

fn parse_timestamp(tag: &str) -> Option<f64> {
    let (m, s) = tag.split_once(':')?;
    let mins: f64 = m.parse().ok()?;
    let secs: f64 = s.parse().ok()?;
    Some(mins * 60.0 + secs)
}
