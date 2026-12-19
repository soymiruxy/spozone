use crate::catalog::ytm::{normalize_key, normalize_text};
use crate::models::{RepeatMode, Track};
use rand::seq::SliceRandom;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct RadioSeedContext {
    pub anchor_tracks: Vec<Track>,
    pub queue_artists: Vec<(String, String, usize)>,
    pub exclude_ids: HashSet<String>,
    pub exclude_keys: HashSet<String>,
}

pub struct PlayQueue {
    items: Vec<Track>,
    current: Option<usize>,
    shuffle: bool,
    repeat: RepeatMode,
    played_ids: HashSet<String>,
    played_keys: HashSet<String>,
    recent_artists: Vec<String>,
    context_tracks: Vec<Track>,
}

impl PlayQueue {
    pub fn new(shuffle: bool, repeat: RepeatMode) -> Self {
        Self {
            items: Vec::new(),
            current: None,
            shuffle,
            repeat,
            played_ids: HashSet::new(),
            played_keys: HashSet::new(),
            recent_artists: Vec::new(),
            context_tracks: Vec::new(),
        }
    }

    pub fn items(&self) -> &[Track] {
        &self.items
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.current.and_then(|i| self.items.get(i))
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn record_played(&mut self, track: &Track) {
        if self.played_ids.len() >= 500 {
            self.played_ids.clear();
        }
        if self.played_keys.len() >= 500 {
            self.played_keys.clear();
        }
        self.played_ids.insert(track.id.clone());
        let key = normalize_key(&track.artist, &track.title);
        if !key.is_empty() {
            self.played_keys.insert(key);
        }
        if !track.artist_id.is_empty() {
            self.recent_artists.retain(|a| a != &track.artist_id);
            self.recent_artists.insert(0, track.artist_id.clone());
            self.recent_artists.truncate(6);
        }
    }

    pub fn remaining_after_current(&self) -> usize {
        match self.current {
            Some(cur) => self.items.len().saturating_sub(cur + 1),
            None => 0,
        }
    }

    pub fn radio_seed_context(&self) -> RadioSeedContext {
        let source = if self.context_tracks.is_empty() {
            &self.items
        } else {
            &self.context_tracks
        };

        let mut artist_counts: HashMap<String, (String, String, usize)> = HashMap::new();
        for t in source {
            let norm = normalize_text(&t.artist);
            if norm.is_empty() {
                continue;
            }
            let entry = artist_counts
                .entry(norm)
                .or_insert_with(|| (t.artist_id.clone(), t.artist.clone(), 0));
            if entry.0.is_empty() && !t.artist_id.is_empty() {
                entry.0 = t.artist_id.clone();
            }
            entry.2 += 1;
        }

        let mut queue_artists: Vec<(String, String, usize)> = artist_counts.into_values().collect();
        queue_artists.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        if queue_artists.is_empty() {
            for aid in &self.recent_artists {
                queue_artists.push((aid.clone(), String::new(), 1));
            }
        }
        queue_artists.truncate(8);

        let mut anchor_tracks = Vec::new();
        let mut seen_anchor_ids = HashSet::new();
        let mut seen_anchor_artists = HashSet::new();

        if let Some(cur) = self.current_track() {
            seen_anchor_ids.insert(cur.id.clone());
            seen_anchor_artists.insert(normalize_text(&cur.artist));
            anchor_tracks.push(cur.clone());
        }

        for (_, artist_name, _) in &queue_artists {
            if anchor_tracks.len() >= 3 {
                break;
            }
            let anorm = normalize_text(artist_name);
            if anorm.is_empty() || seen_anchor_artists.contains(&anorm) {
                continue;
            }
            if let Some(found) = source.iter().find(|t| {
                normalize_text(&t.artist) == anorm && seen_anchor_ids.insert(t.id.clone())
            }) {
                seen_anchor_artists.insert(anorm);
                anchor_tracks.push(found.clone());
            }
        }

        for t in source {
            if anchor_tracks.len() >= 3 {
                break;
            }
            if seen_anchor_ids.insert(t.id.clone()) {
                anchor_tracks.push(t.clone());
            }
        }

        let mut exclude_ids = self.played_ids.clone();
        let mut exclude_keys = self.played_keys.clone();
        for t in &self.items {
            exclude_ids.insert(t.id.clone());
            let k = normalize_key(&t.artist, &t.title);
            if !k.is_empty() {
                exclude_keys.insert(k);
            }
        }

        RadioSeedContext {
            anchor_tracks,
            queue_artists,
            exclude_ids,
            exclude_keys,
        }
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        self.shuffle = enabled;
        if enabled
            && self.items.len() > 2
            && let Some(index) = self.current
        {
            let mut rest = std::mem::take(&mut self.items);
            let cur = rest.remove(index);
            rest.shuffle(&mut rand::rng());
            rest.insert(0, cur);
            self.items = rest;
            self.current = Some(0);
        }
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn set_list(&mut self, mut tracks: Vec<Track>, start_index: usize) -> Option<Track> {
        if tracks.is_empty() {
            return None;
        }
        self.recent_artists.clear();
        let idx = start_index.min(tracks.len() - 1);
        if self.shuffle && tracks.len() > 2 {
            let chosen = tracks.remove(idx);
            tracks.shuffle(&mut rand::rng());
            tracks.insert(0, chosen);
            self.items = tracks;
            self.current = Some(0);
        } else {
            self.items = tracks;
            self.current = Some(idx);
        }
        self.context_tracks = sample_tracks(&self.items, 40);
        self.current_track().cloned()
    }

    pub fn restore(&mut self, items: Vec<Track>, current: Option<usize>) {
        self.items = items;
        self.current = if self.items.is_empty() {
            None
        } else {
            Some(current.unwrap_or(0).min(self.items.len() - 1))
        };
        self.context_tracks = sample_tracks(&self.items, 40);
    }

    pub fn enqueue(&mut self, track: Track) {
        self.push_context_track(&track);
        self.items.push(track);
        if self.current.is_none() {
            self.current = Some(0);
        }
    }

    pub fn append_many(&mut self, tracks: Vec<Track>) {
        for t in &tracks {
            self.push_context_track(t);
        }
        self.items.extend(tracks);
        if self.current.is_none() && !self.items.is_empty() {
            self.current = Some(0);
        }
    }

    pub fn append_radio(&mut self, tracks: Vec<Track>) {
        self.items.extend(tracks);
        if self.current.is_none() && !self.items.is_empty() {
            self.current = Some(0);
        }
    }

    pub fn insert_next(&mut self, tracks: Vec<Track>) {
        if self.current.is_none() {
            self.append_many(tracks);
            return;
        }
        for track in &tracks {
            self.push_context_track(track);
        }
        let index = self.current.unwrap() + 1;
        self.items.splice(index..index, tracks);
    }

    fn push_context_track(&mut self, track: &Track) {
        if self.context_tracks.len() < 60 && !self.context_tracks.iter().any(|t| t.id == track.id) {
            self.context_tracks.push(track.clone());
        }
    }

    pub fn remove_at(&mut self, idx: usize) {
        if idx >= self.items.len() {
            return;
        }
        self.items.remove(idx);
        if self.items.is_empty() {
            self.current = None;
        } else if let Some(cur) = self.current {
            if idx < cur {
                self.current = Some(cur - 1);
            } else if cur >= self.items.len() {
                self.current = Some(self.items.len() - 1);
            }
        }
    }

    pub fn move_item(&mut self, from: usize, to: usize) {
        if from == to || from >= self.items.len() || to >= self.items.len() {
            return;
        }
        let track = self.items.remove(from);
        self.items.insert(to, track);
        if let Some(cur) = self.current {
            self.current = Some(if cur == from {
                to
            } else if from < cur && to >= cur {
                cur - 1
            } else if from > cur && to <= cur {
                cur + 1
            } else {
                cur
            });
        }
    }

    pub fn jump_to(&mut self, idx: usize) -> Option<Track> {
        if idx < self.items.len() {
            self.current = Some(idx);
            self.items.get(idx).cloned()
        } else {
            None
        }
    }

    pub fn next(&mut self, automatic: bool) -> Option<Track> {
        let cur = self.current?;
        if automatic && self.repeat == RepeatMode::One {
            return self.items.get(cur).cloned();
        }
        if cur + 1 < self.items.len() {
            self.current = Some(cur + 1);
            return self.items.get(cur + 1).cloned();
        }
        if self.repeat == RepeatMode::All && !self.items.is_empty() {
            self.current = Some(0);
            return self.items.first().cloned();
        }
        None
    }

    pub fn previous(&mut self) -> Option<Track> {
        let cur = self.current?;
        if cur > 0 {
            self.current = Some(cur - 1);
            return self.items.get(cur - 1).cloned();
        }
        if self.repeat == RepeatMode::All && !self.items.is_empty() {
            let last = self.items.len() - 1;
            self.current = Some(last);
            return self.items.get(last).cloned();
        }
        self.items.get(cur).cloned()
    }

    pub fn upcoming(&self, count: usize) -> impl Iterator<Item = &Track> {
        (1..=count.min(self.items.len())).filter_map(move |offset| {
            let cur = self.current?;
            match self.repeat {
                RepeatMode::One => (offset == 1).then(|| &self.items[cur]),
                RepeatMode::All => self.items.get((cur + offset) % self.items.len()),
                RepeatMode::Off => self.items.get(cur + offset),
            }
        })
    }
}

fn sample_tracks(tracks: &[Track], max: usize) -> Vec<Track> {
    if tracks.len() <= max {
        return tracks.to_vec();
    }
    let mut out = Vec::with_capacity(max);
    for i in 0..max {
        let idx = i * tracks.len() / max;
        out.push(tracks[idx].clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(id: &str, artist: &str, artist_id: &str, title: &str) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: artist_id.to_string(),
            album: String::new(),
            album_id: String::new(),
            duration_secs: 180,
            cover_small: String::new(),
            cover_large: String::new(),
        }
    }

    #[test]
    fn append_radio_preserves_context_and_set_list_isolates() {
        let mut q = PlayQueue::new(false, RepeatMode::Off);
        q.record_played(&mk_track("old", "OldArtist", "999", "OldSong"));
        let pl = vec![
            mk_track("1", "LOONA", "78", "Hi High"),
            mk_track("2", "LOONA", "78", "Butterfly"),
            mk_track("3", "NewJeans", "17", "Attention"),
        ];
        q.set_list(pl, 0);
        q.append_radio(vec![mk_track("r1", "ARTMS", "55", "Virtual Angel")]);

        let ctx = q.radio_seed_context();
        assert!(!ctx.queue_artists.iter().any(|(id, _, _)| id == "999"));
        assert!(!ctx.queue_artists.iter().any(|(_, n, _)| n == "ARTMS"));
        assert_eq!(ctx.queue_artists[0].1, "LOONA");
        assert_eq!(ctx.anchor_tracks[0].id, "1");
        assert!(ctx.exclude_ids.contains("r1"));
    }

    #[test]
    fn prefetch_respects_repeat_and_shuffle_preserves_duplicates() {
        let mut q = PlayQueue::new(false, RepeatMode::One);
        let t = mk_track("a", "a", "1", "song");
        q.set_list(
            vec![t.clone(), t.clone(), mk_track("b", "b", "2", "other")],
            1,
        );
        assert_eq!(q.upcoming(2).collect::<Vec<_>>(), vec![&t]);
        q.set_shuffle(true);
        assert_eq!(q.items().len(), 3);
        assert_eq!(q.current_track(), Some(&t));
        q.set_repeat(RepeatMode::All);
        q.jump_to(2);
        assert_eq!(q.upcoming(1).next(), Some(&t));
    }

    #[test]
    fn play_next_preserves_order_on_empty_and_populated_queues() {
        let mut q = PlayQueue::new(false, RepeatMode::Off);
        let tracks = |ids: &str| {
            ids.chars()
                .map(|c| mk_track(&c.to_string(), "a", "1", "t"))
                .collect()
        };
        q.insert_next(tracks("abc"));
        q.insert_next(tracks("de"));
        assert_eq!(q.items(), tracks("adebc"));
    }
}
