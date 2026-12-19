use crate::cache::db::LibraryDb;
use crate::catalog::deezer::CatalogClient;
use crate::models::Track;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ImportTarget {
    SpotifyPlaylist(String),
    SpotifyTrack(String),
    External(&'static str, String),
    DeezerTrack(String),
    DeezerAlbum(String),
    Short(String),
    SpotifyAlbum(String),
    SpotifyUser(String),
    DeezerUser(String),
    DeezerPlaylist(String),
}

#[derive(Deserialize)]
struct DzUserPlaylists {
    #[serde(default = "Vec::new")]
    data: Vec<DzUserPlItem>,
    total: Option<usize>,
}

#[derive(Deserialize)]
struct DzUserPlItem {
    id: u64,
}

pub async fn preview<F>(
    raw_input: &str,
    csv: Vec<String>,
    http: &reqwest::Client,
    catalog: &CatalogClient,
    mut on_progress: F,
) -> Result<Preview, String>
where
    F: FnMut(String),
{
    let mut pending: VecDeque<_> = csv
        .into_iter()
        .map(|p| ImportTarget::External("csv", p))
        .collect();
    let mut lists = Vec::new();
    let mut failures = 0;
    let mut reason = String::new();
    for token in raw_input.split_whitespace() {
        if let Some(t) = parse_target(token) {
            pending.push_back(t);
        } else {
            failures += 1;
            reason = "Enlace no reconocido.".into();
        }
    }
    if pending.is_empty() {
        return Err("Pega un enlace de música o elige un CSV.".into());
    }
    let mut seen = HashSet::new();
    let mut missing = 0;
    while let Some(target) = pending.pop_front() {
        if !seen.insert(target.clone()) {
            continue;
        }
        on_progress(format!("Leyendo lista {}…", seen.len()));
        let result: Result<(), String> = async {
            let list = match target {
                ImportTarget::Short(url) => {
                    let resp = http.get(url).send().await.map_err(|e| e.to_string())?;
                    pending.push_back(
                        parse_target(resp.url().as_str())
                            .ok_or("No se pudo abrir el enlace corto.")?,
                    );
                    return Ok(());
                }
                ImportTarget::External(mode, url) => {
                    let batch = source(mode, &url).await?;
                    if batch.links.is_empty() && batch.lists.is_empty() {
                        return Err("No hay canciones o playlists públicas disponibles.".into());
                    }
                    missing += batch.skipped;
                    for link in batch.links {
                        if let Some(t) = parse_target(&link) {
                            pending.push_back(t)
                        } else {
                            failures += 1;
                        }
                    }
                    lists.extend(batch.lists);
                    return Ok(());
                }
                ImportTarget::DeezerAlbum(id) => {
                    let d = catalog.get_album(&id).await?;
                    Imported {
                        deferred:None,
                        name: d.album.title,
                        cover: d.album.cover,
                        expected: d.tracks.len(),
                        tracks: d.tracks,
                    }
                }
                ImportTarget::DeezerTrack(id) => {
                    let t = catalog.single_track(&id).await?;
                    Imported {
                        deferred:None,
                        name: t.title.clone(),
                        cover: t.cover_large.clone(),
                        expected: 1,
                        tracks: vec![t],
                    }
                }
                ImportTarget::SpotifyTrack(id) => {
                    fetch_spotify_embed(http, catalog, "track", &id).await?
                }
                ImportTarget::SpotifyUser(uid) => {
                    let ids = fetch_spotify_user_playlists(http, &uid).await?;
                    if ids.is_empty() {
                        return Err("No se encontraron listas públicas en Spotify.".into());
                    }
                    pending.extend(ids.into_iter().map(ImportTarget::SpotifyPlaylist));
                    return Ok(());
                }
                ImportTarget::DeezerUser(uid) => {
                    let mut offset=0;
                    loop{
                        let data:DzUserPlaylists=http.get(format!("https://api.deezer.com/user/{uid}/playlists?limit=100&index={offset}"))
                            .send().await.and_then(|r|r.error_for_status()).map_err(|e|e.to_string())?.json().await.map_err(|e|e.to_string())?;
                        if data.data.is_empty(){return Err("Deezer no mostró más playlists públicas.".into());}
                        offset+=data.data.len();
                        pending.extend(data.data.into_iter().map(|i|ImportTarget::DeezerPlaylist(i.id.to_string())));
                        if offset>=data.total.unwrap_or(offset){break;}
                    }
                    return Ok(());
                }
                ImportTarget::SpotifyPlaylist(id) => {
                    fetch_spotify_embed(http, catalog, "playlist", &id).await?
                }
                ImportTarget::SpotifyAlbum(id) => {
                    fetch_spotify_embed(http, catalog, "album", &id).await?
                }
                ImportTarget::DeezerPlaylist(id) => {
                    let d = catalog.get_playlist(&id).await?;
                    Imported {
                        deferred:None,
                        name: d.playlist.name,
                        cover: d.playlist.cover,
                        expected: d.playlist.track_count,
                        tracks: d.tracks,
                    }
                }
            };
            lists.push(list);
            Ok(())
        }
        .await;
        if let Err(e) = result {
            failures += 1;
            reason = e;
        }
    }
    missing += lists
        .iter()
        .filter(|l| l.deferred.is_none())
        .map(|l| l.expected.saturating_sub(l.tracks.len()))
        .sum::<usize>();
    lists.retain(|l| l.deferred.is_some() || !l.tracks.is_empty());
    if lists.is_empty() {
        return Err(if reason.is_empty() {
            "No encontramos canciones públicas en esos enlaces.".into()
        } else {
            reason
        });
    }
    let mut note = String::new();
    if missing > 0 {
        note.push_str(&format!("Canciones omitidas: {missing}. "));
    }
    if failures > 0 {
        note.push_str(&format!("Enlaces fallidos: {failures}. {reason}"));
    }
    Ok(Preview { lists, note })
}

#[derive(Debug)]
pub struct Preview {
    pub lists: Vec<Imported>,
    pub note: String,
}

#[derive(Debug, Deserialize)]
pub struct Imported {
    #[serde(default)]
    pub deferred: Option<String>,
    pub name: String,
    pub cover: String,
    pub expected: usize,
    pub tracks: Vec<Track>,
}

pub async fn save(db: &LibraryDb, lists: Vec<Imported>, progress: impl Fn(String)) -> String {
    let total = lists.len();
    let mut omitted = 0;
    let mut saved = 0;
    let mut count = 0;
    let mut errors = vec![];
    for (i, mut l) in lists.into_iter().enumerate() {
        if let Some(link) = l.deferred.take() {
            progress(format!("Importando {} de {total} · {}", i + 1, l.name));
            if !link.starts_with("https://soundcloud.com/") {
                errors.push(l.name);
                continue;
            }
            match source("media", &link)
                .await
                .ok()
                .and_then(|mut b| b.lists.pop())
            {
                Some(loaded) if !loaded.tracks.is_empty() => {
                    omitted += l.expected.saturating_sub(loaded.tracks.len());
                    l.tracks = loaded.tracks;
                }
                _ => {
                    errors.push(l.name);
                    continue;
                }
            }
        }
        match db.import_playlist(&l.name, &l.cover, &l.tracks) {
            Ok(()) => {
                saved += 1;
                count += l.tracks.len();
            }
            Err(e) => errors.push(format!("{} · {e}", l.name)),
        }
    }
    let mut msg = format!("Listas guardadas: {saved} · Canciones: {count}");
    if omitted > 0 {
        msg.push_str(&format!(" · Omitidas: {omitted}"));
    }
    if !errors.is_empty() {
        msg.push_str(&format!(
            " · Fallaron {} listas, entre ellas «{}».",
            errors.len(),
            errors[0]
        ));
    }
    msg
}

#[derive(Deserialize)]
struct Batch {
    lists: Vec<Imported>,
    links: Vec<String>,
    skipped: usize,
}

async fn source(mode: &str, arg: &str) -> Result<Batch, String> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new("python3")
        .args(["-c", include_str!("sources.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(serde_json::json!([mode, arg]).to_string().as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let out = tokio::time::timeout(std::time::Duration::from_secs(50), child.wait_with_output())
        .await
        .map_err(|_| "El servicio tardó demasiado. Inténtalo de nuevo.")?
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&out.stdout).map_err(|_| {
        if mode == "csv" {
            "No se pudo leer el CSV. Usa UTF-8 y columnas de título y artista."
        } else {
            "No pudimos leer los datos públicos. Comprueba el enlace o inténtalo más tarde."
        }
        .into()
    })
}

pub async fn search(mode: &str, query: &str) -> Result<Vec<Track>, String> {
    let (mode, arg) = match mode {
        "youtube" => ("media", format!("ytsearch16:{query}")),
        "soundcloud" => ("media", format!("scsearch12:{query}")),
        _ => (mode, query.to_string()),
    };
    let batch = source(mode, &arg).await?;
    Ok(batch.lists.into_iter().flat_map(|l| l.tracks).collect())
}

fn spotify_entity(html: &str) -> Result<Value, String> {
    for script in html.split("<script").skip(1) {
        let Some((attrs, content)) = script.split_once('>') else {
            continue;
        };
        if !attrs.contains("__NEXT_DATA__") {
            continue;
        }
        let (json, _) = content
            .split_once("</script>")
            .ok_or("Respuesta incompleta de Spotify.")?;
        let mut data: Value =
            serde_json::from_str(json).map_err(|_| "Datos de Spotify no válidos.")?;
        for path in [
            "/props/pageProps/state/data/entity",
            "/props/pageProps/data/entity",
        ] {
            if let Some(v) = data.pointer_mut(path)
                && v.is_object()
            {
                return Ok(v.take());
            }
        }
        return Err("Formato de Spotify desconocido. No se guardó esta lista.".into());
    }
    Err("Spotify no devolvió datos públicos para este enlace.".into())
}

async fn fetch_spotify_user_playlists(
    http: &reqwest::Client,
    user_id: &str,
) -> Result<Vec<String>, String> {
    if let Ok(token) = std::env::var("SPOTIFY_ACCESS_TOKEN") {
        let mut ids = Vec::new();
        let mut offset = 0;
        loop {
            let Ok(response) = http
                .get(format!(
                    "https://api.spotify.com/v1/users/{user_id}/playlists"
                ))
                .query(&[("limit", 50), ("offset", offset)])
                .bearer_auth(&token)
                .send()
                .await
                .and_then(|r| r.error_for_status())
            else {
                break;
            };
            let Ok(page) = response.json::<Value>().await else {
                break;
            };
            let Some(items) = page["items"].as_array() else {
                break;
            };
            ids.extend(
                items
                    .iter()
                    .filter(|p| p["public"].as_bool() == Some(true))
                    .filter_map(|p| p["id"].as_str().map(String::from)),
            );
            offset += items.len();
            if page["next"].is_null() || items.is_empty() {
                return Ok(ids);
            }
        }
    }
    let html = http
        .get(format!("https://open.spotify.com/user/{user_id}"))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut slice = html.as_str();
    let needle = "/playlist/";

    while let Some(pos) = slice.find(needle) {
        let after = &slice[pos + needle.len()..];
        let cand: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if cand.len() == 22 && seen.insert(cand.clone()) {
            ids.push(cand);
        }
        slice = after;
    }

    Ok(ids)
}

async fn fetch_spotify_embed(
    http: &reqwest::Client,
    catalog: &CatalogClient,
    kind: &str,
    id: &str,
) -> Result<Imported, String> {
    let url = format!("https://open.spotify.com/embed/{kind}/{id}");
    let html = http
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let entity = spotify_entity(&html)?;
    if kind == "playlist" && (entity["public"] == false || entity["isPrivate"] == true) {
        return Err("Solo se pueden importar playlists públicas.".into());
    }
    let name = entity["name"]
        .as_str()
        .or_else(|| entity["title"].as_str())
        .unwrap_or("Playlist importada")
        .to_string();

    let cover = entity["coverArt"]["sources"][0]["url"]
        .as_str()
        .or_else(|| entity["visualIdentity"]["image"][0]["url"].as_str())
        .unwrap_or("")
        .to_string();

    if kind == "track" {
        let artist = entity["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["name"].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if artist.is_empty() {
            return Err("Spotify no mostró el artista de la canción.".into());
        }
        let track = Track {
            id: format!("sp_{id}"),
            title: name.clone(),
            artist,
            artist_id: String::new(),
            album: String::new(),
            album_id: String::new(),
            duration_secs: entity["duration"].as_u64().unwrap_or(0) / 1000,
            cover_small: cover.clone(),
            cover_large: cover.clone(),
        };
        return Ok(Imported {
            deferred: None,
            name,
            cover,
            expected: 1,
            tracks: vec![track],
        });
    }
    let list = entity["trackList"]
        .as_array()
        .ok_or_else(|| "La playlist no contiene canciones accesibles.".to_string())?;

    let expected = entity["totalTracks"]
        .as_u64()
        .or_else(|| entity["tracks"]["total"].as_u64())
        .unwrap_or(0) as usize;
    let expected = expected.max(list.len());
    let mut tasks = tokio::task::JoinSet::new();
    let mut ordered = Vec::with_capacity(list.len());
    for (idx, item) in list.iter().enumerate() {
        if tasks.len() >= 6
            && let Some(Ok(t)) = tasks.join_next().await
        {
            ordered.push(t);
        }
        let title = item["title"].as_str().unwrap_or("").trim().to_string();
        if title.is_empty() {
            continue;
        }
        let artist = item["subtitle"]
            .as_str()
            .unwrap_or("")
            .replace('\u{00a0}', " ")
            .trim()
            .to_string();
        let dur_secs = item["duration"].as_u64().unwrap_or(0) / 1000;
        let uri_id = item["uri"]
            .as_str()
            .and_then(|u| u.rsplit(':').next())
            .unwrap_or("")
            .to_string();

        let cat = catalog.clone();

        let fb_cover = cover.clone();
        let album_fallback = name.clone();

        tasks.spawn(async move {
            let first_artist = artist.split(',').next().unwrap_or(&artist).trim();
            if let Some(matched) = cat.match_track_confident(&title, first_artist).await
                && (dur_secs == 0
                    || matched.duration_secs == 0
                    || matched.duration_secs.abs_diff(dur_secs) <= 10)
            {
                return (idx, matched);
            }
            let fallback_id = if uri_id.is_empty() {
                format!("sp_{artist}_{idx}_{title}")
            } else {
                format!("sp_{uri_id}")
            };
            (
                idx,
                Track {
                    id: fallback_id,
                    title,
                    artist,
                    artist_id: String::new(),
                    album: album_fallback,
                    album_id: String::new(),
                    duration_secs: dur_secs,
                    cover_small: fb_cover.clone(),
                    cover_large: fb_cover,
                },
            )
        });
    }
    while let Some(result) = tasks.join_next().await {
        if let Ok(t) = result {
            ordered.push(t);
        }
    }
    ordered.sort_by_key(|(idx, _)| *idx);
    let tracks = ordered.into_iter().map(|(_, t)| t).collect();

    Ok(Imported {
        deferred: None,
        name,
        cover,
        tracks,
        expected,
    })
}

fn parse_target(raw: &str) -> Option<ImportTarget> {
    let clean = raw.split(['?', '#']).next()?.trim_end_matches('/');
    if let Some(uri) = clean.strip_prefix("spotify:") {
        let (kind, id) = uri.split_once(':')?;
        if id.is_empty() || id.contains([':', '/']) {
            return None;
        }
        return match kind {
            "playlist" => Some(ImportTarget::SpotifyPlaylist(id.into())),
            "track" => Some(ImportTarget::SpotifyTrack(id.into())),
            "album" => Some(ImportTarget::SpotifyAlbum(id.into())),
            "user" => Some(ImportTarget::SpotifyUser(id.into())),
            _ => None,
        };
    }
    let url = reqwest::Url::parse(clean)
        .or_else(|_| reqwest::Url::parse(&format!("https://{clean}")))
        .ok()?;
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    let host = url.host_str()?;
    let full = reqwest::Url::parse(raw)
        .or_else(|_| reqwest::Url::parse(&format!("https://{raw}")))
        .ok()?;
    if (host == "soundcloud.com" || host.ends_with(".soundcloud.com"))
        && (full.query_pairs().any(|(k, _)| k == "secret_token")
            || full
                .path()
                .split('/')
                .nth(4)
                .is_some_and(|s| s.starts_with("s-")))
    {
        return None;
    }
    if matches!(
        host,
        "spotify.link" | "spoti.fi" | "link.deezer.com" | "deezer.page.link" | "on.soundcloud.com"
    ) {
        return Some(ImportTarget::Short(full.into()));
    }
    if host == "music.apple.com" {
        return Some(ImportTarget::External("apple_link", full.into()));
    }
    if [
        "youtube.com",
        "youtu.be",
        "soundcloud.com",
        "bandcamp.com",
        "mixcloud.com",
        "audiomack.com",
        "music.amazon.com",
        "tidal.com",
        "vimeo.com",
        "dailymotion.com",
        "jamendo.com",
    ]
    .iter()
    .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    {
        return Some(ImportTarget::External("media", full.into()));
    }
    let clean = url.path();
    if host == "spotify.com" || host.ends_with(".spotify.com") {
        let segs: Vec<&str> = clean.split('/').collect();
        for w in segs.windows(2) {
            match w[0] {
                "playlist" if !w[1].is_empty() => {
                    return Some(ImportTarget::SpotifyPlaylist(w[1].to_string()));
                }
                "track" if !w[1].is_empty() => {
                    return Some(ImportTarget::SpotifyTrack(w[1].into()));
                }
                "album" if !w[1].is_empty() => {
                    return Some(ImportTarget::SpotifyAlbum(w[1].to_string()));
                }
                "user" if !w[1].is_empty() => {
                    return Some(ImportTarget::SpotifyUser(w[1].to_string()));
                }
                _ => {}
            }
        }
    }

    if host == "deezer.com" || host.ends_with(".deezer.com") {
        let segs: Vec<&str> = clean.split('/').collect();
        for w in segs.windows(2) {
            match w[0] {
                "track" if w[1].parse::<u64>().is_ok() => {
                    return Some(ImportTarget::DeezerTrack(w[1].into()));
                }
                "album" if w[1].parse::<u64>().is_ok() => {
                    return Some(ImportTarget::DeezerAlbum(w[1].into()));
                }
                "profile" | "user"
                    if w[1].chars().all(|c| c.is_ascii_digit()) && !w[1].is_empty() =>
                {
                    return Some(ImportTarget::DeezerUser(w[1].to_string()));
                }
                "playlist" if w[1].chars().all(|c| c.is_ascii_digit()) && !w[1].is_empty() => {
                    return Some(ImportTarget::DeezerPlaylist(w[1].to_string()));
                }
                _ => {}
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_reordered_script_attributes() {
        let html = r#"<script type='application/json' nonce='x' id='__NEXT_DATA__'>{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Mix"}}}}}}</script>"#;
        assert_eq!(spotify_entity(html).unwrap()["name"], "Mix");
        assert!(spotify_entity(&html.replace("entity", "other")).is_err());
        assert!(spotify_entity("<script id='__NEXT_DATA__'>{").is_err());
    }
    #[test]
    fn checks_host_and_id() {
        assert_eq!(
            parse_target("https://open.spotify.com/intl-es/playlist/abc?si=123"),
            parse_target("spotify:playlist:abc")
        );
        assert!(parse_target("https://notspotify.com/playlist/bad").is_none());
        assert!(parse_target("spotify:user:").is_none());
        assert!(parse_target("https://soundcloud.com/user/sets/name/s-secret").is_none());
        assert!(parse_target("https://soundcloud.com/user/sets/name?secret_token=x").is_none());
        assert!(parse_target("https://soundcloud.com/user/sets/name").is_some());
        assert_eq!(
            parse_target("deezer.com/es/playlist/123"),
            Some(ImportTarget::DeezerPlaylist("123".into()))
        );
    }

    #[tokio::test]
    async fn csv_preview_only_saves_selected_lists() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(),"Playlist,Título,Artista\nA,Fairy,9lives\nB,Attention,NewJeans\nA,\"Uno, dos\",Prueba\n").unwrap();
        let client = reqwest::Client::new();
        let catalog = CatalogClient::new(client.clone());
        let mut p = preview(
            "",
            vec![file.path().to_string_lossy().into_owned()],
            &client,
            &catalog,
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(p.lists.len(), 2);
        assert_eq!(p.lists[0].tracks[1].title, "Uno, dos");
        let db = LibraryDb::in_memory();
        assert!(db.list_playlists().is_empty());
        let a = p.lists.remove(0);
        save(&db, p.lists, |_| {}).await;
        let lists = db.list_playlists();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].name, "B");
        db.append_tracks(&lists[0].id, &a.tracks).unwrap();
        let list = db.get_local_playlist(&lists[0].id).unwrap();
        assert_eq!(
            list.tracks
                .iter()
                .map(|t| t.title.as_str())
                .collect::<Vec<_>>(),
            ["Attention", "Fairy", "Uno, dos"]
        );
    }

    #[tokio::test]
    #[ignore = "accesses Spotify and Deezer"]
    async fn public_album_import() {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(16))
            .build()
            .unwrap();
        let catalog = CatalogClient::new(client.clone());
        let db = LibraryDb::in_memory();
        let uri = "spotify:album:4aawyAB9vmqN3uQ7FjRGTy";
        let summary = preview(
            &format!("{uri} {uri} invalid"),
            vec![],
            &client,
            &catalog,
            |_| {},
        )
        .await
        .unwrap();
        assert!(summary.note.contains("Enlaces fallidos: 1"));
        assert!(db.list_playlists().is_empty());
        save(&db, summary.lists, |_| {}).await;
        let lists = db.list_playlists();
        assert_eq!(lists.len(), 1);
        assert!(lists[0].track_count > 0);
        let loaded = db.get_local_playlist(&lists[0].id).unwrap();
        assert_eq!(loaded.tracks.len(), lists[0].track_count);
    }
}
