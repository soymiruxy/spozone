use crate::config::{data_dir, now_secs};
use crate::models::{Playlist, PlaylistDetail, Track};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;
use std::sync::Mutex;

pub struct LibraryDb {
    conn: Mutex<Connection>,
}

impl LibraryDb {
    pub fn open() -> Result<Self, String> {
        let path = data_dir().join("library.db");
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        Self::initialize(conn)
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        Self::initialize(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn initialize(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA cache_size = -1024;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS liked_tracks (
                 track_id TEXT PRIMARY KEY,
                 json TEXT NOT NULL,
                 added_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS playlists (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL,
                 cover_url TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS playlist_edits (
                 playlist_id INTEGER PRIMARY KEY,
                 folder TEXT NOT NULL,
                 art_key TEXT UNIQUE,
                 jpeg BLOB
             );
             CREATE TRIGGER IF NOT EXISTS clear_playlist_edits AFTER DELETE ON playlists
             BEGIN DELETE FROM playlist_edits WHERE playlist_id=OLD.id; END;
             CREATE TABLE IF NOT EXISTS playlist_tracks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 playlist_id INTEGER NOT NULL,
                 track_id TEXT NOT NULL,
                 json TEXT NOT NULL,
                 added_at INTEGER NOT NULL,
                 position INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS lyrics_cache (
                 track_id TEXT PRIMARY KEY,
                 synced TEXT,
                 plain TEXT,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS stream_cache (
                 track_id TEXT PRIMARY KEY,
                 url TEXT NOT NULL,
                 expires_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS track_videos (
                 track_id TEXT PRIMARY KEY,
                 video_id TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS downloads (
                 track_id TEXT PRIMARY KEY,
                 file_path TEXT NOT NULL,
                 format TEXT NOT NULL,
                 quality TEXT NOT NULL,
                 downloaded_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS playback_state (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )
        .map_err(|e| e.to_string())?;

        // Antes solo se recordaba la última copia de cada canción.
        if conn
            .query_row(
                "SELECT pk FROM pragma_table_info('downloads') WHERE name='track_id'",
                [],
                |r| r.get::<_, i32>(0),
            )
            .map_err(|e| e.to_string())?
            != 0
        {
            conn.execute_batch("BEGIN IMMEDIATE;
                ALTER TABLE downloads RENAME TO old_downloads;
                CREATE TABLE downloads(track_id TEXT NOT NULL,file_path TEXT PRIMARY KEY,format TEXT NOT NULL,quality TEXT NOT NULL,downloaded_at INTEGER NOT NULL);
                INSERT OR REPLACE INTO downloads SELECT * FROM old_downloads ORDER BY downloaded_at;
                DROP TABLE old_downloads;
                CREATE INDEX download_track ON downloads(track_id);
                COMMIT;").map_err(|e|e.to_string())?;
        }
        let _ = conn.execute(
            "ALTER TABLE playlists ADD COLUMN cover_url TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE playlist_tracks ADD COLUMN position INTEGER NOT NULL DEFAULT 0",
            [],
        );

        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='playlist_tracks'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();

        if sql.as_deref().is_some_and(|s| s.contains("UNIQUE")) {
            conn.execute_batch(
                "BEGIN TRANSACTION;
                 CREATE TABLE playlist_tracks_v2 (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     playlist_id INTEGER NOT NULL,
                     track_id TEXT NOT NULL,
                     json TEXT NOT NULL,
                     added_at INTEGER NOT NULL,
                     position INTEGER NOT NULL DEFAULT 0
                 );
                 INSERT INTO playlist_tracks_v2 (id, playlist_id, track_id, json, added_at, position)
                 SELECT id, playlist_id, track_id, json, added_at, position FROM playlist_tracks;
                 DROP TABLE playlist_tracks;
                 ALTER TABLE playlist_tracks_v2 RENAME TO playlist_tracks;
                 COMMIT;",
            ).map_err(|e|format!("No se pudo actualizar la biblioteca: {e}"))?;
        }

        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_playlist_tracks_order ON playlist_tracks(playlist_id, position, id)",
            [],
        );
        // Legacy video IDs could come from unrelated radio results. Invalidate
        // both halves together once, preserving playlists, likes and lyrics.
        conn.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS cache_migrations (name TEXT PRIMARY KEY);
            DELETE FROM stream_cache WHERE NOT EXISTS (SELECT 1 FROM cache_migrations WHERE name='audio_v2');
            DELETE FROM track_videos WHERE NOT EXISTS (SELECT 1 FROM cache_migrations WHERE name='audio_v2');
            INSERT OR IGNORE INTO cache_migrations VALUES ('audio_v2');
            COMMIT;").map_err(|e|e.to_string())?;
        let _ = conn.execute(
            "DELETE FROM stream_cache WHERE expires_at <= ?1",
            params![now_secs() as i64],
        );

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn liked_ids(&self) -> HashSet<String> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare("SELECT track_id FROM liked_tracks") else {
            return HashSet::new();
        };
        let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
            return HashSet::new();
        };
        rows.flatten().collect()
    }

    pub fn liked_tracks(&self) -> Vec<Track> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) =
            conn.prepare("SELECT json FROM liked_tracks ORDER BY added_at DESC, rowid DESC")
        else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.flatten()
            .filter_map(|j| serde_json::from_str::<Track>(&j).ok())
            .collect()
    }

    pub fn toggle_like(&self, track: &Track) -> bool {
        let conn = self.conn.lock().unwrap();
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM liked_tracks WHERE track_id = ?1",
                params![&track.id],
                |_| Ok(true),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false);

        if exists {
            let _ = conn.execute(
                "DELETE FROM liked_tracks WHERE track_id = ?1",
                params![&track.id],
            );
            false
        } else {
            if let Ok(json) = serde_json::to_string(track) {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO liked_tracks (track_id, json, added_at) VALUES (?1, ?2, ?3)",
                    params![&track.id, json, now_secs() as i64],
                );
            }
            true
        }
    }

    pub fn list_playlists(&self) -> Vec<Playlist> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(
            "SELECT p.id, p.name, COALESCE(e.art_key,p.cover_url),
             (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id=p.id),
             CASE WHEN e.art_key IS NULL AND trim(p.cover_url)=''
             THEN (SELECT json FROM playlist_tracks WHERE playlist_id=p.id ORDER BY position,id LIMIT 1) END
             FROM playlists p LEFT JOIN playlist_edits e ON p.id=e.playlist_id
             ORDER BY p.id DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            let id: i64 = r.get(0)?;
            let name: String = r.get(1)?;
            let stored_cover: String = r.get(2)?;
            let count: i64 = r.get(3)?;
            let sample: Option<String> = r.get(4)?;
            let cover = if !stored_cover.trim().is_empty() {
                stored_cover
            } else {
                sample
                    .and_then(|j| serde_json::from_str::<Track>(&j).ok())
                    .map(|t| t.cover_large)
                    .unwrap_or_default()
            };
            Ok(Playlist {
                id: id.to_string(),
                name,
                cover,
                track_count: count.max(0) as usize,
                is_local: true,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn playlist_folders(&self) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt)=conn.prepare("SELECT COALESCE(e.folder,p.name) FROM playlists p LEFT JOIN playlist_edits e ON p.id=e.playlist_id") else{return vec![]};
        stmt.query_map([], |row| row.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn original_cover(&self, id: &str) -> String {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT cover_url FROM playlists WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .unwrap_or_default()
    }

    pub fn playlist_jpeg(&self, key: &str) -> Option<Vec<u8>> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT jpeg FROM playlist_edits WHERE art_key=?1",
                [key],
                |r| r.get(0),
            )
            .ok()
    }

    pub fn edit_playlist(
        &self,
        id: &str,
        name: &str,
        change: crate::models::CoverChange,
    ) -> Result<(), String> {
        use crate::models::CoverChange;
        use sha2::{Digest, Sha256};
        let name = name.trim();
        if name.is_empty() {
            return Err("Escribe un nombre para la playlist.".into());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        // El nombre visible puede cambiar sin mover las descargas ni interrumpir una en curso.
        tx.execute("INSERT OR IGNORE INTO playlist_edits(playlist_id,folder) SELECT id,name FROM playlists WHERE id=?1",[id]).map_err(|e|e.to_string())?;
        if tx
            .execute(
                "UPDATE playlists SET name=?1 WHERE id=?2",
                params![name, id],
            )
            .map_err(|e| e.to_string())?
            == 0
        {
            return Err("Esta playlist ya no existe.".into());
        }
        match change {
            CoverChange::Keep => {}
            CoverChange::Restore => {
                tx.execute(
                    "UPDATE playlist_edits SET art_key=NULL,jpeg=NULL WHERE playlist_id=?1",
                    [id],
                )
                .map_err(|e| e.to_string())?;
            }
            CoverChange::Image(jpeg) => {
                let key = format!("spozone-art:{id}:{:x}", Sha256::digest(&jpeg));
                tx.execute(
                    "UPDATE playlist_edits SET art_key=?1,jpeg=?2 WHERE playlist_id=?3",
                    params![key, jpeg, id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn create_playlist(&self, name: &str) -> Result<Playlist, String> {
        self.create_playlist_with_cover(name, "")
    }

    pub fn create_playlist_with_cover(
        &self,
        name: &str,
        cover_url: &str,
    ) -> Result<Playlist, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("El nombre no puede estar vacío.".to_string());
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO playlists (name, cover_url, created_at) VALUES (?1, ?2, ?3)",
            params![trimmed, cover_url.trim(), now_secs() as i64],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        Ok(Playlist {
            id: id.to_string(),
            name: trimmed.to_string(),
            cover: cover_url.trim().to_string(),
            track_count: 0,
            is_local: true,
        })
    }

    pub fn append_tracks(&self, id: &str, tracks: &[Track]) -> Result<(), String> {
        let id = id.parse::<i64>().map_err(|_| "Playlist desconocida.")?;
        self.write_tracks(Some(id), "", "", tracks)
    }
    pub fn import_playlist(&self, name: &str, cover: &str, tracks: &[Track]) -> Result<(), String> {
        self.write_tracks(None, name, cover, tracks)
    }
    fn write_tracks(
        &self,
        dest: Option<i64>,
        name: &str,
        cover: &str,
        tracks: &[Track],
    ) -> Result<(), String> {
        if tracks.is_empty() || (dest.is_none() && name.trim().is_empty()) {
            return Err("La lista no contiene canciones accesibles.".into());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = now_secs() as i64;
        let (id, start) = if let Some(id) = dest {
            let start=tx.query_row("SELECT COALESCE((SELECT MAX(position)+1 FROM playlist_tracks WHERE playlist_id=?1),0) FROM playlists WHERE id=?1",[id],|r|r.get::<_,i64>(0)).map_err(|_|"La playlist ya no existe.")?;
            (id, start)
        } else {
            tx.execute(
                "INSERT INTO playlists (name,cover_url,created_at) VALUES (?1,?2,?3)",
                params![name.trim(), cover, now],
            )
            .map_err(|e| e.to_string())?;
            (tx.last_insert_rowid(), 0)
        };
        {
            let mut insert=tx.prepare("INSERT INTO playlist_tracks (playlist_id,track_id,json,added_at,position) VALUES (?1,?2,?3,?4,?5)").map_err(|e|e.to_string())?;
            for (i, t) in tracks.iter().enumerate() {
                let json = serde_json::to_string(t).map_err(|e| e.to_string())?;
                insert
                    .execute(params![id, t.id, json, now, start + i as i64])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn delete_playlist(&self, playlist_id: &str) {
        let Ok(pid) = playlist_id.parse::<i64>() else {
            return;
        };
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
            params![pid],
        );
        let _ = conn.execute("DELETE FROM playlists WHERE id = ?1", params![pid]);
    }

    pub fn add_track_to_playlist(&self, playlist_id: &str, track: &Track) {
        let Ok(pid) = playlist_id.parse::<i64>() else {
            return;
        };
        let Ok(json) = serde_json::to_string(track) else {
            return;
        };
        let conn = self.conn.lock().unwrap();
        let next_pos: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_tracks WHERE playlist_id = ?1",
                params![pid],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let _ = conn.execute(
            "INSERT INTO playlist_tracks (playlist_id, track_id, json, added_at, position) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![pid, &track.id, json, now_secs() as i64, next_pos],
        );
    }

    pub fn remove_playlist_index(&self, playlist_id: &str, index: usize) {
        let Ok(pid) = playlist_id.parse::<i64>() else {
            return;
        };
        let conn = self.conn.lock().unwrap();
        let row_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC, id ASC LIMIT 1 OFFSET ?2",
                params![pid, index as i64],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if let Some(rid) = row_id {
            let _ = conn.execute("DELETE FROM playlist_tracks WHERE id = ?1", params![rid]);
        }
    }

    pub fn reorder_playlist_track(&self, playlist_id: &str, from: usize, to: usize) {
        let Ok(pid) = playlist_id.parse::<i64>() else {
            return;
        };
        if from == to {
            return;
        }
        let conn = self.conn.lock().unwrap();
        let mut ids: Vec<i64> = {
            let Ok(mut stmt) = conn.prepare(
                "SELECT id FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC, id ASC",
            ) else {
                return;
            };
            let Ok(rows) = stmt.query_map(params![pid], |r| r.get::<_, i64>(0)) else {
                return;
            };
            rows.flatten().collect()
        };
        if from >= ids.len() || to >= ids.len() {
            return;
        }
        let moved = ids.remove(from);
        ids.insert(to, moved);
        let _ = conn.execute_batch("BEGIN IMMEDIATE");
        for (pos, row_id) in ids.into_iter().enumerate() {
            let _ = conn.execute(
                "UPDATE playlist_tracks SET position = ?1 WHERE id = ?2",
                params![pos as i64, row_id],
            );
        }
        let _ = conn.execute_batch("COMMIT");
    }

    pub fn get_local_playlist(&self, playlist_id: &str) -> Option<PlaylistDetail> {
        let pid = playlist_id.parse::<i64>().ok()?;
        let conn = self.conn.lock().unwrap();
        let (name, stored_cover,download_folder): (String, String,Option<String>) = conn
            .query_row(
                "SELECT p.name, COALESCE(e.art_key,p.cover_url),e.folder FROM playlists p LEFT JOIN playlist_edits e ON p.id=e.playlist_id WHERE p.id=?1",
                params![pid],
                |r| Ok((r.get(0)?, r.get(1)?,r.get(2)?)),
            )
            .optional()
            .ok()??;
        let mut stmt = conn
            .prepare(
                "SELECT json FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC, id ASC",
            )
            .ok()?;
        let rows = stmt
            .query_map(params![pid], |r| r.get::<_, String>(0))
            .ok()?;
        let tracks: Vec<Track> = rows
            .flatten()
            .filter_map(|j| serde_json::from_str::<Track>(&j).ok())
            .collect();
        let cover = if !stored_cover.trim().is_empty() {
            stored_cover
        } else {
            tracks
                .first()
                .map(|t| t.cover_large.clone())
                .unwrap_or_default()
        };
        Some(PlaylistDetail {
            download_folder,
            playlist: Playlist {
                id: playlist_id.to_string(),
                name,
                cover,
                track_count: tracks.len(),
                is_local: true,
            },
            tracks,
        })
    }

    pub fn get_cached_lyrics(&self, track_id: &str) -> Option<(Option<String>, Option<String>)> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT synced, plain FROM lyrics_cache WHERE track_id = ?1",
            params![track_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn save_cached_lyrics(&self, track_id: &str, synced: Option<&str>, plain: Option<&str>) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT OR REPLACE INTO lyrics_cache (track_id, synced, plain, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![track_id, synced, plain, now_secs() as i64],
        );
    }

    pub fn get_cached_stream(&self, track_id: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        let now = now_secs() as i64;
        conn.query_row(
            "SELECT url FROM stream_cache WHERE track_id = ?1 AND expires_at > ?2",
            params![track_id, now],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn save_cached_stream(&self, track_id: &str, url: &str, ttl_secs: u64) {
        let conn = self.conn.lock().unwrap();
        let exp = (now_secs() + ttl_secs) as i64;
        let _ = conn.execute(
            "INSERT OR REPLACE INTO stream_cache (track_id, url, expires_at) VALUES (?1, ?2, ?3)",
            params![track_id, url, exp],
        );
    }

    pub fn delete_cached_stream(&self, track_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "DELETE FROM stream_cache WHERE track_id = ?1",
            params![track_id],
        );
    }

    pub fn get_cached_video_id(&self, track_id: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT video_id FROM track_videos WHERE track_id = ?1",
            params![track_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn save_cached_video_id(&self, track_id: &str, video_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT OR REPLACE INTO track_videos (track_id, video_id, updated_at) VALUES (?1, ?2, ?3)",
            params![track_id, video_id, now_secs() as i64],
        );
    }

    pub fn delete_cached_video_id(&self, track_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "DELETE FROM track_videos WHERE track_id = ?1",
            params![track_id],
        );
    }

    pub fn downloaded_ids(&self) -> HashSet<String> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare("SELECT track_id, file_path FROM downloads") else {
            return HashSet::new();
        };
        let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        else {
            return HashSet::new();
        };
        rows.flatten()
            .filter(|(_, path)| std::path::Path::new(path).is_file())
            .map(|(id, _)| id)
            .collect()
    }

    pub fn download_paths(&self, id: &str, prefs: Option<(&str, &str)>) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt)=conn.prepare("SELECT file_path FROM downloads WHERE
        (track_id=?1 OR track_id IN (SELECT track_id FROM track_videos WHERE video_id=(SELECT video_id FROM track_videos WHERE track_id=?1)))
        AND (?2 IS NULL OR (format=?2 AND quality=?3)) ORDER BY downloaded_at DESC,rowid DESC") else{return vec![]};
        let Ok(rows) = stmt.query_map(params![id, prefs.map(|p| p.0), prefs.map(|p| p.1)], |r| {
            r.get::<_, String>(0)
        }) else {
            return vec![];
        };
        rows.flatten()
            .filter(|p| std::path::Path::new(p).is_file())
            .collect()
    }

    pub fn latest_in_folder(
        &self,
        id: &str,
        dir: &std::path::Path,
    ) -> Option<(std::path::PathBuf, String, String)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt=conn.prepare("SELECT file_path,format,quality FROM downloads WHERE track_id=?1 ORDER BY downloaded_at DESC,rowid DESC").ok()?;
        let rows = stmt
            .query_map([id], |r| {
                Ok((
                    std::path::PathBuf::from(r.get::<_, String>(0)?),
                    r.get(1)?,
                    r.get(2)?,
                ))
            })
            .ok()?;
        rows.flatten()
            .find(|(p, _, _)| p.parent() == Some(dir) && p.is_file() && !p.is_symlink())
    }

    pub fn forget_copy(&self, id: &str, path: &std::path::Path) {
        let _ = self.conn.lock().unwrap().execute(
            "DELETE FROM downloads WHERE track_id=?1 AND file_path=?2",
            params![id, path.to_string_lossy()],
        );
    }

    pub fn save_download(
        &self,
        track_id: &str,
        file_path: &str,
        format: &str,
        quality: &str,
    ) -> Result<(), String> {
        self.conn.lock().unwrap().execute(
            "INSERT OR REPLACE INTO downloads (track_id, file_path, format, quality, downloaded_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![track_id, file_path, format, quality, now_secs() as i64],
        ).map(|_|()).map_err(|e|e.to_string())
    }

    pub fn save_queue(&self, items: &[Track], current: Option<usize>) {
        #[derive(serde::Serialize)]
        struct Queue<'a> {
            items: &'a [Track],
            current: Option<usize>,
        }
        if let Ok(json) = serde_json::to_string(&Queue { items, current }) {
            let conn = self.conn.lock().unwrap();
            let _ = conn.execute(
                "INSERT OR REPLACE INTO playback_state (key, value) VALUES ('queue', ?1)",
                params![json],
            );
        }
    }

    pub fn load_queue(&self) -> Option<(Vec<Track>, Option<usize>)> {
        let conn = self.conn.lock().unwrap();
        let raw: String = conn
            .query_row(
                "SELECT value FROM playback_state WHERE key = 'queue'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()??;
        drop(conn);
        #[derive(serde::Deserialize)]
        struct Queue {
            items: Vec<Track>,
            current: Option<usize>,
        }
        let Queue { items, current } = serde_json::from_str(&raw).ok()?;
        if items.is_empty() {
            return None;
        }
        let current = current.map(|i| i.min(items.len() - 1));
        Some((items, current))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_is_atomic_and_preserves_order() {
        let db = LibraryDb::initialize(Connection::open_in_memory().unwrap()).unwrap();
        let t = |id: &str| Track {
            id: id.into(),
            title: id.into(),
            artist: "A".into(),
            artist_id: String::new(),
            album: String::new(),
            album_id: String::new(),
            duration_secs: 150,
            cover_small: String::new(),
            cover_large: String::new(),
        };
        db.conn.lock().unwrap().execute_batch("CREATE TRIGGER fail BEFORE INSERT ON playlist_tracks WHEN NEW.track_id='bad' BEGIN SELECT RAISE(ABORT,'bad'); END;").unwrap();
        assert!(db.import_playlist("List", "", &[t("1"), t("bad")]).is_err());
        assert!(db.list_playlists().is_empty());
        let tracks = [t("B"), t("A"), t("B")];
        db.import_playlist("List", "", &tracks).unwrap();
        let id = &db.list_playlists()[0].id;
        assert_eq!(db.get_local_playlist(id).unwrap().tracks, tracks);
    }

    #[test]
    fn edits_survive_reopening_and_restore_without_moving_music() {
        use crate::models::CoverChange;
        let tmp = tempfile::tempdir().unwrap();
        let open = || {
            LibraryDb::initialize(Connection::open(tmp.path().join("library.db")).unwrap()).unwrap()
        };
        let db = open();
        let track = Track {
            id: "7".into(),
            title: "Test".into(),
            artist: "A".into(),
            artist_id: String::new(),
            album: String::new(),
            album_id: String::new(),
            duration_secs: 100,
            cover_small: String::new(),
            cover_large: "auto".into(),
        };
        db.import_playlist("Antes", "original", &[track.clone(), track.clone()])
            .unwrap();
        let id = db.list_playlists()[0].id.clone();
        db.edit_playlist(&id, " Luna ", CoverChange::Image(vec![1, 2, 3]))
            .unwrap();
        let key = db.list_playlists()[0].cover.clone();
        assert!(db.edit_playlist(&id, "   ", CoverChange::Restore).is_err());
        db.save_queue(&[track.clone(), track.clone()], Some(1));
        drop(db);
        let db = open();
        assert_eq!(
            db.load_queue().unwrap(),
            (vec![track.clone(), track.clone()], Some(1))
        );
        let detail = db.get_local_playlist(&id).unwrap();
        assert_eq!(detail.playlist.name, "Luna");
        assert_eq!(detail.playlist.cover, key);
        assert_eq!(detail.tracks, vec![track.clone(), track]);
        assert_eq!(db.playlist_jpeg(&key), Some(vec![1, 2, 3]));
        db.edit_playlist(&id, "Nueva", CoverChange::Keep).unwrap();
        assert_eq!(db.playlist_folders(), ["Antes"]);
        assert_eq!(db.list_playlists()[0].cover, key);
        db.edit_playlist(&id, "Nueva", CoverChange::Restore)
            .unwrap();
        assert_eq!(db.list_playlists()[0].cover, "original");
        assert_eq!(db.list_playlists()[0].name, "Nueva");
        assert_eq!(db.playlist_jpeg(&key), None);
        db.edit_playlist(&id, "Nueva", CoverChange::Image(vec![1, 2, 3]))
            .unwrap();
        db.delete_playlist(&id);
        assert!(db.playlist_jpeg(&key).is_none());
    }
}
