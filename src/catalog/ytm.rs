use crate::models::Track;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

const YTM_SEARCH_URL: &str = "https://music.youtube.com/youtubei/v1/search";
const YTM_NEXT_URL: &str = "https://music.youtube.com/youtubei/v1/next";
const YT_SEARCH_URL: &str = "https://www.youtube.com/youtubei/v1/search";
const YTM_SONGS_PARAMS: &str = "EgWKAQIIAWoMEAMQBBAJEAoQBRAV";

#[derive(Debug, Clone)]
pub struct YtmCandidate {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration_secs: u64,
    pub cover: String,
}

#[derive(Clone)]
pub struct YtmClient {
    http: reqwest::Client,
}

impl YtmClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    pub async fn search_video_ids(&self, track: &Track) -> Vec<String> {
        let title = &track.title;
        let artist = &track.artist;
        let query = if artist.trim().is_empty() {
            title.trim().to_string()
        } else {
            format!("{} {}", artist.trim(), title.trim())
        };
        if query.is_empty() {
            return Vec::new();
        }

        if let Some(v) = self.post_ytm_search(&query, Some(YTM_SONGS_PARAMS)).await {
            let ranked = rank_search_results(&v, track);
            if !ranked.is_empty() {
                return ranked;
            }
        }

        if let Some(v) = self.post_ytm_search(&query, None).await {
            let ranked = rank_search_results(&v, track);
            if !ranked.is_empty() {
                return ranked;
            }
        }

        let yt_body = json!({
            "context": {
                "client": {
                    "clientName": "WEB",
                    "clientVersion": "2.20250101.00.00",
                    "hl": "en",
                    "gl": "US"
                }
            },
            "query": query
        });
        if let Ok(resp) = self
            .http
            .post(YT_SEARCH_URL)
            .timeout(Duration::from_secs(6))
            .json(&yt_body)
            .send()
            .await
            && let Ok(v) = resp.json::<Value>().await
        {
            return rank_search_results(&v, track);
        }

        Vec::new()
    }

    async fn post_ytm_search(&self, query: &str, params: Option<&str>) -> Option<Value> {
        let mut body = json!({
            "context": {
                "client": {
                    "clientName": "WEB_REMIX",
                    "clientVersion": "1.20250101.01.00",
                    "hl": "en",
                    "gl": "US"
                }
            },
            "query": query
        });
        if let Some(p) = params {
            body["params"] = Value::String(p.to_string());
        }
        let resp = self
            .http
            .post(YTM_SEARCH_URL)
            .timeout(Duration::from_secs(6))
            .json(&body)
            .send()
            .await
            .ok()?;
        resp.json::<Value>().await.ok()
    }

    pub async fn get_track_radio(&self, video_id: &str) -> Vec<YtmCandidate> {
        if video_id.trim().is_empty() {
            return Vec::new();
        }
        let body = json!({
            "context": {
                "client": {
                    "clientName": "WEB_REMIX",
                    "clientVersion": "1.20250101.01.00",
                    "hl": "en",
                    "gl": "US"
                }
            },
            "videoId": video_id,
            "playlistId": format!("RDAMVM{video_id}"),
            "isAudioOnly": true
        });

        let Ok(resp) = self
            .http
            .post(YTM_NEXT_URL)
            .timeout(Duration::from_secs(6))
            .json(&body)
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(v) = resp.json::<Value>().await else {
            return Vec::new();
        };

        let mut out = Vec::new();
        let mut seen = HashSet::new();
        seen.insert(video_id.to_string());
        collect_panel_items(&v, &mut seen, &mut out);
        out.truncate(22);
        out
    }
}

pub fn normalize_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

pub fn normalize_key(artist: &str, title: &str) -> String {
    let a = normalize_primary_artist(artist);
    let t = normalize_title_core(title);
    format!("{a}|{t}")
}

fn normalize_primary_artist(artist: &str) -> String {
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

fn normalize_title_core(title: &str) -> String {
    let mut cleaned = String::with_capacity(title.len());
    let chars: Vec<char> = title.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' || ch == '[' {
            let close = if ch == '(' { ')' } else { ']' };
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == close) {
                let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                let ilc = inner.to_lowercase();
                if ilc.contains("feat")
                    || ilc.contains("ft.")
                    || ilc.contains("with ")
                    || ilc.contains("official")
                    || ilc.contains("audio")
                    || ilc.contains("video")
                    || ilc.contains("lyric")
                    || ilc.contains("remaster")
                    || ilc.contains("explicit")
                    || ilc.contains("clean")
                    || ilc.contains("mv")
                {
                    i += rel_end + 2;
                    continue;
                }
            }
        }
        cleaned.push(ch);
        i += 1;
    }
    let lc = cleaned.to_lowercase();
    for sep in [" - feat", " - ft.", " feat.", " ft."] {
        if let Some(idx) = lc.find(sep) {
            return normalize_text(&lc[..idx]);
        }
    }
    normalize_text(&cleaned)
}

pub fn parse_duration_str(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    match parts.len() {
        2 => {
            let m: u64 = parts[0].trim().parse().ok()?;
            let sec: u64 = parts[1].trim().parse().ok()?;
            (sec < 60).then_some(())?;
            m.checked_mul(60)?.checked_add(sec)
        }
        3 => {
            let h: u64 = parts[0].trim().parse().ok()?;
            let m: u64 = parts[1].trim().parse().ok()?;
            let sec: u64 = parts[2].trim().parse().ok()?;
            (sec < 60 && m < 60).then_some(())?;
            h.checked_mul(3600)?.checked_add(m * 60 + sec)
        }
        _ => None,
    }
}

fn join_runs(val: Option<&Value>) -> String {
    let Some(arr) = val.and_then(|v| v.get("runs")).and_then(|r| r.as_array()) else {
        return String::new();
    };
    let mut out = String::new();
    for r in arr {
        if let Some(t) = r.get("text").and_then(|x| x.as_str()) {
            out.push_str(t);
        }
    }
    out.trim().to_string()
}

fn rewrite_cover(url: &str) -> String {
    if url.contains("lh3.googleusercontent.com")
        && let Some(idx) = url.rfind("=w")
    {
        return format!("{}=w544-h544-l90-rj", &url[..idx]);
    }
    url.to_string()
}

struct RawSearchItem {
    video_id: String,
    title: String,
    artist: String,
    meta: String,
    duration_secs: u64,
}

fn collect_search_items(v: &Value, out: &mut Vec<RawSearchItem>) {
    match v {
        Value::Object(map) => {
            if let Some(it) = map.get("musicResponsiveListItemRenderer")
                && let Some(vid) = it
                    .get("playlistItemData")
                    .and_then(|d| d.get("videoId"))
                    .and_then(|x| x.as_str())
                && !vid.is_empty()
            {
                let cols = it
                    .get("flexColumns")
                    .and_then(|c| c.as_array())
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let title = cols
                    .first()
                    .map(|c| {
                        join_runs(
                            c.get("musicResponsiveListItemFlexColumnRenderer")
                                .and_then(|r| r.get("text")),
                        )
                    })
                    .unwrap_or_default();
                let mut meta_parts = Vec::new();
                for c in cols.iter().skip(1) {
                    let s = join_runs(
                        c.get("musicResponsiveListItemFlexColumnRenderer")
                            .and_then(|r| r.get("text")),
                    );
                    if !s.is_empty() {
                        meta_parts.push(s);
                    }
                }
                let meta = meta_parts.join(" • ");
                let (artist, duration_secs) = parse_meta(&meta);
                out.push(RawSearchItem {
                    video_id: vid.to_string(),
                    title,
                    artist,
                    meta,
                    duration_secs,
                });
            }
            if let Some(vr) = map.get("videoRenderer")
                && let Some(id) = vr["videoId"].as_str().filter(|id| !id.is_empty())
            {
                let artist = join_runs(vr.get("ownerText").or_else(|| vr.get("longBylineText")));
                out.push(RawSearchItem {
                    video_id: id.into(),
                    title: join_runs(vr.get("title")),
                    meta: artist.clone(),
                    artist,
                    duration_secs: vr["lengthText"]["simpleText"]
                        .as_str()
                        .and_then(parse_duration_str)
                        .unwrap_or(0),
                });
            }
            for val in map.values() {
                collect_search_items(val, out);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                collect_search_items(val, out);
            }
        }
        _ => {}
    }
}

fn parse_meta(meta: &str) -> (String, u64) {
    let mut artist = String::new();
    let mut duration_secs = 0_u64;
    for seg in meta.split(" • ") {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(d) = parse_duration_str(trimmed) {
            duration_secs = d;
            continue;
        }
        let lc = trimmed.to_lowercase();
        if matches!(lc.as_str(), "song" | "video" | "ep" | "single" | "album") {
            continue;
        }
        if artist.is_empty() && !lc.ends_with(" views") && !lc.ends_with(" plays") {
            artist = trimmed.to_string();
        }
    }
    (artist, duration_secs)
}

pub fn matches_version(target: &str, candidate: &str) -> bool {
    let a = format!(" {} ", normalize_text(target));
    let b = format!(" {} ", normalize_text(candidate));
    [
        "live",
        "en vivo",
        "remix",
        "slowed",
        "sped up",
        "karaoke",
        "instrumental",
        "nightcore",
        "mashup",
        "reverb",
        "speed up",
        "cover",
        "8d",
        "1 hour",
        "acoustic",
        "acústico",
    ]
    .iter()
    .all(|word| {
        let token = format!(" {word} ");
        a.contains(&token) == b.contains(&token)
    })
}

pub async fn search_alternatives(track: &Track) -> Vec<String> {
    let mut cmd = tokio::process::Command::new("yt-dlp");
    cmd.args([
        "--ignore-config",
        "--flat-playlist",
        "--no-warnings",
        "--dump-json",
        "--retries",
        "0",
        "--socket-timeout",
        "5",
    ])
    .arg(format!("ytsearch10:{} {}", track.artist, track.title))
    .kill_on_drop(true);
    let Ok(Ok(result)) = tokio::time::timeout(Duration::from_secs(8), cmd.output()).await else {
        return vec![];
    };
    let items = String::from_utf8_lossy(&result.stdout)
        .lines()
        .filter_map(|line| {
            let v: Value = serde_json::from_str(line).ok()?;
            Some(RawSearchItem {
                video_id: v["id"].as_str()?.into(),
                title: v["title"].as_str()?.into(),
                artist: v["channel"]
                    .as_str()
                    .or_else(|| v["uploader"].as_str())
                    .unwrap_or_default()
                    .into(),
                meta: String::new(),
                duration_secs: v["duration"].as_f64().unwrap_or_default().round() as u64,
            })
        })
        .collect();
    rank_items(items, track)
}

fn rank_search_results(v: &Value, track: &Track) -> Vec<String> {
    let mut raw = Vec::new();
    collect_search_items(v, &mut raw);
    rank_items(raw, track)
}

pub fn rank_soundcloud(entries: &[Value], track: &Track) -> Option<String> {
    let raw = entries
        .iter()
        .filter_map(|item| {
            let url = item["url"].as_str()?;
            if !url.starts_with("http") || url.contains("/preview/") {
                return None;
            }
            let artist = item["artist"]
                .as_str()
                .or_else(|| item["uploader"].as_str())
                .unwrap_or_default();
            Some(RawSearchItem {
                video_id: url.to_owned(),
                title: item["title"].as_str()?.into(),
                artist: artist.into(),
                meta: item["album"].as_str().unwrap_or_default().into(),
                duration_secs: item["duration"].as_f64().unwrap_or_default().round() as u64,
            })
        })
        .collect();
    rank_items(raw, track).into_iter().next()
}

fn rank_items(raw: Vec<RawSearchItem>, track: &Track) -> Vec<String> {
    let target_title = &track.title;
    let target_artist = &track.artist;
    let target_dur = track.duration_secs;
    let album = normalize_text(&track.album);
    let t_core = normalize_title_core(target_title);
    let t_norm = normalize_text(target_title);
    let a_norm = normalize_text(target_artist);
    let a_primary = normalize_primary_artist(target_artist);
    let mut scored: Vec<(i32, usize, String)> = Vec::new();
    for (idx, item) in raw.into_iter().enumerate() {
        let mut score = 40_i32 - (idx as i32 * 2);
        let c_title = normalize_text(&item.title);
        let c_title_core = normalize_title_core(&item.title);
        let c_artist = normalize_text(&item.artist);
        let c_meta = normalize_text(&item.meta);

        let contains = |s: &str, phrase: &str| {
            !phrase.is_empty() && format!(" {s} ").contains(&format!(" {phrase} "))
        };
        if t_core.is_empty() || !matches_version(target_title, &item.title) {
            continue;
        }
        let exact_title = c_title_core == t_core || c_title == t_norm;
        let exact_artist = !a_norm.is_empty()
            && (c_artist == a_norm
                || c_artist == a_primary
                || c_artist == format!("{a_norm} topic"));
        let close_duration = target_dur > 0
            && item.duration_secs > 0
            && target_dur.abs_diff(item.duration_secs) <= 5;
        let labelled = [&a_primary, &a_norm].iter().any(|a| {
            !a.is_empty()
                && (c_title_core == format!("{a} {t_core}")
                    || c_title_core == format!("{t_core} {a}"))
        });
        if !(exact_title
            || labelled
            || exact_artist && close_duration && contains(&c_title, &t_core))
        {
            continue;
        }
        if exact_artist {
            score += 45;
        }
        if exact_title {
            score += 65;
        } else if labelled || contains(&c_title, &t_core) {
            score += 35;
        } else {
            continue;
        }
        if !a_primary.is_empty() {
            if c_artist == a_norm || c_artist == a_primary || contains(&c_artist, &a_primary) {
                score += 45;
            } else if close_duration
                && (labelled
                    || (exact_title && contains(&c_title, "remix") && contains(&c_title, &a_norm)))
            {
                score += 25;
            } else {
                continue;
            }
        }
        if contains(&c_meta, &album) {
            score += 18;
        }
        if c_artist.ends_with(" topic") || c_artist.ends_with(" official") {
            score += 6;
        }
        if target_dur > 0 && item.duration_secs > 0 {
            let diff = target_dur.abs_diff(item.duration_secs);
            if diff <= 2 {
                score += 65;
            } else if diff <= 8 {
                score += 45;
            } else if diff <= 12 && exact_artist && exact_title {
                score += 20;
            } else {
                continue;
            }
        }
        scored.push((score, idx, item.video_id));
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(4);
    for (_, _, vid) in scored {
        if seen.insert(vid.clone()) {
            out.push(vid);
            if out.len() >= 4 {
                break;
            }
        }
    }
    out
}

fn collect_panel_items(v: &Value, seen: &mut HashSet<String>, out: &mut Vec<YtmCandidate>) {
    match v {
        Value::Object(map) => {
            if let Some(pv) = map.get("playlistPanelVideoRenderer")
                && let Some(vid) = pv.get("videoId").and_then(|x| x.as_str())
                && !vid.is_empty()
                && seen.insert(vid.to_string())
            {
                let title = join_runs(pv.get("title"));
                let mut artist = join_runs(pv.get("shortBylineText"));
                if artist.is_empty() {
                    let long_by = join_runs(pv.get("longBylineText"));
                    artist = long_by.split(" • ").next().unwrap_or("").trim().to_string();
                }
                let dur_str = join_runs(pv.get("lengthText"));
                let duration_secs = parse_duration_str(&dur_str).unwrap_or(0);
                let cover = pv
                    .get("thumbnail")
                    .and_then(|t| t.get("thumbnails"))
                    .and_then(|a| a.as_array())
                    .and_then(|a| a.last())
                    .and_then(|x| x.get("url"))
                    .and_then(|u| u.as_str())
                    .map(rewrite_cover)
                    .unwrap_or_default();

                let valid_dur = duration_secs == 0 || (45..=540).contains(&duration_secs);
                if !title.is_empty() && !artist.is_empty() && valid_dur {
                    out.push(YtmCandidate {
                        video_id: vid.to_string(),
                        title,
                        artist,
                        duration_secs,
                        cover,
                    });
                }
            }
            for val in map.values() {
                collect_panel_items(val, seen, out);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                collect_panel_items(val, seen, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_key_matches_featured_variants() {
        assert_eq!(
            normalize_key("jnhygs & 9lives", "JERK!"),
            normalize_key("jnhygs", "JERK!")
        );
        assert_eq!(
            normalize_key("Tyler, The Creator", "Like Him (feat. Lola Young)"),
            normalize_key("Tyler", "Like Him")
        );
        assert_ne!(
            normalize_key("jnhygs", "JERK! (Slowed)"),
            normalize_key("jnhygs", "JERK!")
        );
    }

    #[test]
    fn parse_duration_formats() {
        assert_eq!(parse_duration_str("3:28"), Some(208));
        assert_eq!(parse_duration_str("1:02:05"), Some(3725));
        assert_eq!(parse_duration_str("invalid"), None);
    }

    #[test]
    fn reject_wrong_recordings_and_previews() {
        let track = Track {
            id: "1".into(),
            title: "One".into(),
            artist: "A".into(),
            album: "Blue".into(),
            duration_secs: 180,
            artist_id: String::new(),
            album_id: String::new(),
            cover_small: String::new(),
            cover_large: String::new(),
        };
        let fairy = Track {
            title: "fairy".into(),
            artist: "9lives".into(),
            duration_secs: 136,
            ..track.clone()
        };
        let candidate = |title: &str, artist: &str| RawSearchItem {
            title: title.into(),
            artist: artist.into(),
            meta: "9lives".into(),
            duration_secs: 136,
            video_id: title.into(),
        };
        let official = "(SOLD) kaystrueno x lostrushi x 9lives type beat fairy (prod.9lives)";
        assert_eq!(
            rank_items(
                vec![
                    candidate("Fairy Waltz", "Release - Topic"),
                    candidate("Fairy", "Other"),
                    candidate("Fairy - 9lives", "Night"),
                    candidate(official, "9lives")
                ],
                &fairy
            ),
            vec![official, "Fairy - 9lives"]
        );
        let item = |title: &str, artist: &str, duration: u64, url: &str| json!({"title":title,"artist":artist,"duration":duration,"url":url});
        let mut entries = vec![
            item("One (Live)", "A", 180, "https://live"),
            item("One", "Band", 180, "https://other"),
            item("One", "A", 33, "https://short"),
            item("One", "A", 180, "https://x/preview/1"),
            item("Someone", "A", 180, "https://bad"),
        ];
        assert_eq!(rank_soundcloud(&entries, &track), None);
        entries.push(item("One (Official Audio)", "A", 179, "https://correct"));
        assert_eq!(
            rank_soundcloud(&entries, &track).as_deref(),
            Some("https://correct")
        );
        assert!(!matches_version("One (Remix)", "One"));
        assert_eq!(parse_duration_str("9:98"), None);
        assert_eq!(parse_duration_str("18446744073709551615:12"), None);
    }
}
