use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
    pub album: String,
    pub album_id: String,
    pub duration_secs: u64,
    pub cover_small: String,
    pub cover_large: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
    pub cover: String,
    pub release_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub picture: String,
    pub fans: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub cover: String,
    pub track_count: usize,
    pub is_local: bool,
}

#[derive(Debug, Clone)]
pub struct AlbumDetail {
    pub album: Album,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone)]
pub struct ArtistDetail {
    pub artist: Artist,
    pub top_tracks: Vec<Track>,
    pub albums: Vec<Album>,
}

#[derive(Debug, Clone)]
pub enum CoverChange {
    Keep,
    Restore,
    Image(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct PlaylistDetail {
    pub download_folder: Option<String>,
    pub playlist: Playlist,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default)]
pub struct HomeData {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
    All,
    Tracks,
    Albums,
    Artists,
    Playlists,
    Apple,
    Spotify,
    YouTube,
    SoundCloud,
    Lyrics,
}

#[derive(Debug, Clone)]
pub enum SearchResult {
    All {
        albums: Vec<Album>,
        top_artist: Option<Artist>,
        tracks: Vec<Track>,
    },
    Tracks {
        top_artist: Option<Artist>,
        tracks: Vec<Track>,
    },
    Albums(Vec<Album>),
    Artists(Vec<Artist>),
    Playlists(Vec<Playlist>),
    Lyrics(Vec<Track>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum LyricsData {
    Synced(Vec<LyricLine>),
    Plain(String),
    Empty,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum DownloadFormat {
    #[default]
    Mp3,
    M4a,
    Opus,
    Flac,
}

impl DownloadFormat {
    pub fn ext(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Opus => "opus",
            Self::Flac => "flac",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3",
            Self::M4a => "M4A",
            Self::Opus => "OPUS",
            Self::Flac => "FLAC",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum DownloadQuality {
    #[default]
    High,
    Medium,
    Low,
}

impl DownloadQuality {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "Alta",
            Self::Medium => "Media",
            Self::Low => "Baja",
        }
    }

    pub fn bitrate(self, format: DownloadFormat) -> &'static str {
        if format == DownloadFormat::Flac {
            return "0";
        }
        match self {
            Self::High if format == DownloadFormat::Opus => "256K",
            Self::High => "320K",
            Self::Medium => "192K",
            Self::Low => "128K",
        }
    }
}

#[derive(Debug, Clone)]
pub enum DownloadStatus {
    Queued,
    Downloading(f64),
    Cancelled,
    FindingAlternative,
    Converting,
    Done,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct DownloadEntry {
    pub id: u64,
    pub track: std::sync::Arc<Track>,
    pub folder: String,
    pub format: DownloadFormat,
    pub quality: DownloadQuality,
    pub status: DownloadStatus,
    pub mode: crate::audio::downloader::DownloadMode,
    pub cancel: Option<async_channel::Sender<()>>,
    pub failed_sources: Vec<String>,
}

pub fn format_duration(secs: u64) -> String {
    let m = secs / 60;
    let s = secs % 60;
    format!("{m}:{s:02}")
}
