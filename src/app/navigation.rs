use super::*;
use tokio::task::JoinSet;

pub(super) struct Navigation {
    pub current: Route,
    history: Vec<Route>,
    home_loaded: bool,
    pub detail: JoinSet<AppEvent>,
    pub search: JoinSet<AppEvent>,
}

impl Navigation {
    pub fn new() -> Self {
        Self {
            current: Route::Home,
            history: Vec::new(),
            home_loaded: false,
            detail: JoinSet::new(),
            search: JoinSet::new(),
        }
    }

    fn change(&mut self, next: Option<Route>) -> bool {
        if let Some(next) = next {
            if self.current != next {
                self.history
                    .push(std::mem::replace(&mut self.current, next));
                if self.history.len() > 40 {
                    self.history.remove(0);
                }
            }
        } else if let Some(prev) = self.history.pop() {
            self.current = prev;
        } else {
            return false;
        }
        // Drop even completed but unconsumed responses from the old page.
        self.detail = JoinSet::new();
        true
    }

    pub async fn open(
        &mut self,
        next: Option<Route>,
        catalog: &CatalogClient,
        db: &LibraryDb,
        tx: &Sender<AppEvent>,
    ) {
        if !self.change(next) {
            return;
        }
        let _ = tx.send(AppEvent::CanGoBack(!self.history.is_empty())).await;
        let cat = catalog.clone();
        let event = match self.current.clone() {
            Route::Home => {
                if !self.home_loaded {
                    self.home_loaded = true;
                    let out = tx.clone();
                    tokio::spawn(async move {
                        let _ = out.send(AppEvent::HomeLoaded(cat.get_home().await)).await;
                    });
                }
                AppEvent::ShowHomePage
            }
            Route::Search => AppEvent::ShowSearchPage,
            Route::Liked => AppEvent::LikedLoaded(db.liked_tracks()),
            Route::Album(id) => {
                self.detail
                    .spawn(async move { AppEvent::AlbumLoaded(cat.get_album(&id).await) });
                AppEvent::AlbumLoading
            }
            Route::Artist(id) => {
                self.detail
                    .spawn(async move { AppEvent::ArtistLoaded(cat.get_artist(&id).await) });
                AppEvent::ArtistLoading
            }
            Route::Playlist { id, is_local: true } => AppEvent::PlaylistLoaded(
                db.get_local_playlist(&id)
                    .ok_or_else(|| "Playlist no encontrada.".into()),
            ),
            Route::Playlist {
                id,
                is_local: false,
            } => {
                self.detail
                    .spawn(async move { AppEvent::PlaylistLoaded(cat.get_playlist(&id).await) });
                AppEvent::PlaylistLoading
            }
        };
        let _ = tx.send(event).await;
    }

    pub async fn find(
        &mut self,
        query: String,
        mode: SearchMode,
        cat: CatalogClient,
        lyr: LyricsClient,
        http: reqwest::Client,
        tx: &Sender<AppEvent>,
    ) {
        self.change(Some(Route::Search));
        let _ = tx.send(AppEvent::CanGoBack(!self.history.is_empty())).await;
        let _ = tx
            .send(AppEvent::SearchStarted {
                query: query.clone(),
                mode,
            })
            .await;
        self.search = JoinSet::new();
        self.search.spawn(async move {
            let res = match mode {
                SearchMode::All
                    if query.starts_with("https://") || query.starts_with("spotify:") =>
                {
                    importer::preview(&query, vec![], &http, &cat, |_| {})
                        .await
                        .map(|p| SearchResult::Tracks {
                            top_artist: None,
                            tracks: p.lists.into_iter().flat_map(|l| l.tracks).collect(),
                        })
                }
                SearchMode::All => {
                    let (songs, albums) =
                        tokio::join!(cat.search_ranked(&query, 30), cat.search_albums(&query, 6));
                    let albums = albums.unwrap_or_default();
                    let (top_artist, tracks) = songs.unwrap_or_default();
                    let tracks = if tracks.is_empty() && albums.is_empty() {
                        importer::search("apple", &query).await.unwrap_or_default()
                    } else {
                        tracks
                    };
                    Ok(SearchResult::All {
                        top_artist,
                        tracks,
                        albums,
                    })
                }
                SearchMode::Apple
                | SearchMode::YouTube
                | SearchMode::Spotify
                | SearchMode::SoundCloud => {
                    let service = match mode {
                        SearchMode::Apple => "apple",
                        SearchMode::YouTube => "youtube",
                        SearchMode::Spotify => "spotify",
                        _ => "soundcloud",
                    };
                    let result = if mode == SearchMode::Spotify
                        && (query.starts_with("spotify:") || query.contains("open.spotify.com/"))
                    {
                        importer::preview(&query, vec![], &http, &cat, |_| {})
                            .await
                            .map(|p| p.lists.into_iter().flat_map(|l| l.tracks).collect())
                    } else if mode == SearchMode::Spotify
                        && std::env::var_os("SPOTIFY_ACCESS_TOKEN").is_none()
                    {
                        Err(
                            "Abre la búsqueda en Spotify o pega aquí un enlace público de Spotify."
                                .into(),
                        )
                    } else {
                        importer::search(service, &query).await
                    };
                    result.map(|tracks| SearchResult::Tracks {
                        top_artist: None,
                        tracks,
                    })
                }
                SearchMode::Tracks => cat
                    .search_ranked(&query, 30)
                    .await
                    .map(|(top_artist, tracks)| SearchResult::Tracks { top_artist, tracks }),
                SearchMode::Albums => cat
                    .search_albums(&query, 24)
                    .await
                    .map(SearchResult::Albums),
                SearchMode::Artists => cat
                    .search_artists(&query, 24)
                    .await
                    .map(SearchResult::Artists),
                SearchMode::Playlists => cat
                    .search_playlists(&query, 24)
                    .await
                    .map(SearchResult::Playlists),
                SearchMode::Lyrics => lyr
                    .search_tracks_by_lyrics(&query, &cat)
                    .await
                    .map(SearchResult::Lyrics),
            };

            AppEvent::SearchLoaded(res)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn going_back_discards_old_details_and_distinguishes_playlist_sources() {
        let mut nav = Navigation::new();
        let playlist = |is_local| Route::Playlist {
            id: "1".into(),
            is_local,
        };
        nav.change(Some(playlist(true)));
        nav.change(Some(playlist(false)));
        nav.detail.spawn(async { AppEvent::PlaylistLoading });
        tokio::task::yield_now().await;
        nav.change(None);
        assert_eq!(nav.current, playlist(true));
        assert!(nav.detail.is_empty());
        nav.change(None);
        assert_eq!(nav.current, Route::Home);
    }
}
