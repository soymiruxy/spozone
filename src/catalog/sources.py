"""Read public music metadata. Input and output are single JSON documents."""
import csv
import hashlib
import io
import json
import re
import sys
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlparse
from urllib.request import Request, urlopen

lists, links, skipped = [], [], 0


def fetch(url, headers=None):
    req = Request(url, headers=headers or {"User-Agent": "Mozilla/5.0"})
    with urlopen(req, timeout=14) as response:
        return response.read(12_000_000).decode()


def track(uid, title, artist, duration=0, cover="", album=""):
    return dict(id=uid, title=title.strip(), artist=(artist or "").strip(),
                artist_id="", album=album or "", album_id="",
                duration_secs=round(float(duration or 0)), cover_small=cover,
                cover_large=cover)


def add(name, songs, cover="", total=0):
    if songs:
        lists.append(dict(name=name or songs[0]["title"], tracks=songs,
                          cover=cover or songs[0]["cover_small"], expected=max(total, len(songs))))


def apple(url):
    raw = fetch(url)
    page = json.loads(re.search(r'id="serialized-server-data"[^>]*>(.*?)</script>', raw, re.S)[1])
    sections = page["data"][0]["data"]["sections"]
    header = sections[0]["items"][0]
    parsed = urlparse(url)
    if "/playlist/" not in parsed.path and "/album/" not in parsed.path and "/song/" not in parsed.path:
        for section in sections:
            for item in section.get("items", []):
                desc = item.get("contentDescriptor") or {}
                if desc.get("kind") == "playlist" and desc.get("url"):
                    links.append(desc["url"])
        if not links:
            links.extend(dict.fromkeys(re.findall(r'https://music\.apple\.com/[a-z]+/playlist/[^"<>? ]+/pl\.[\w-]+', raw)))
        return

    def art(item):
        template = ((item.get("artwork") or {}).get("dictionary") or {}).get("url", "")
        return template.replace("{w}", "400").replace("{h}", "400").replace("{f}", "jpg")

    cover = art(header)
    selected = parse_qs(parsed.query).get("i", [None])[0]
    if "/song/" in parsed.path:
        selected = parsed.path.rstrip("/").split("/")[-1]
        match = re.search(r'"timeRequired"\s*:\s*"PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?"', raw)
        if match and header.get("artists"):
            h, m, sec = (int(v or 0) for v in match.groups())
            add(header["title"], [track("am_" + selected, header["title"], header["artists"],
                                        h * 3600 + m * 60 + sec, cover, header.get("album"))])
            return
    songs = []
    for section in sections:
        for item in section.get("items", []):
            desc = item.get("contentDescriptor") or {}
            if desc.get("kind") != "song":
                continue
            uid = str(desc["identifiers"]["storeAdamID"])
            if selected and selected != uid:
                continue
            songs.append(track("am_" + uid, item["title"], item.get("artistName") or item.get("artists"),
                               (item.get("duration") or 0) / 1000, art(item) or cover,
                               header["title"] if "/album/" in parsed.path else ""))
    count = re.search(r'"numTracks"\s*:\s*(\d+)', raw)
    add(None if selected else header["title"], songs, cover, int(count[1]) if count and not selected else 0)


def catalog_search(mode, query):
    if mode == "apple":
        params = urlencode(dict(term=query, country="PE", entity="song", limit=24))
        items = json.loads(fetch("https://itunes.apple.com/search?" + params))["results"]
        songs = [track("am_" + str(i["trackId"]), i["trackName"], i["artistName"],
                       i.get("trackTimeMillis", 0) / 1000,
                       i.get("artworkUrl100", "").replace("100x100", "400x400"),
                       i.get("collectionName")) for i in items if "trackName" in i]
    else:
        import os
        params = urlencode(dict(q=query, type="track", limit=10))
        result = json.loads(fetch("https://api.spotify.com/v1/search?" + params,
                                  {"Authorization": "Bearer " + os.environ["SPOTIFY_ACCESS_TOKEN"]}))
        songs = [track("sp_" + i["id"], i["name"], ", ".join(a["name"] for a in i["artists"]),
                       i["duration_ms"] / 1000, (i["album"]["images"] or [{}])[0].get("url", ""),
                       i["album"]["name"]) for i in result["tracks"]["items"] if i]
    add(query, songs)


def soundcloud_entries(ydl, entries):
    # Flat playlists often contain only IDs. Fetch metadata in batches, preserving order.
    missing = [e for e in entries if e and not e.get("title") and e.get("ie_key") == "Soundcloud"]
    if not missing:
        return
    extractor = ydl.get_info_extractor("SoundcloudSet")
    extractor.initialize()
    for start in range(0, len(missing), 50):
        batch = missing[start:start+50]
        ids = ",".join(str(e["id"]) for e in batch)
        try:
            records = extractor._call_api(extractor._API_V2_BASE + "tracks", "playlist",
                                          query={"ids": ids}, headers=extractor._HEADERS)
        except Exception:
            continue
        by_id = {str(record["id"]): record for record in records}
        for e in batch:
            record = by_id.get(str(e["id"]))
            if record:
                e.update(title=record["title"], uploader=record["user"]["username"],
                         webpage_url=record["permalink_url"], duration=record["duration"]/1000,
                         thumbnail=record.get("artwork_url") or record["user"].get("avatar_url"))


def soundcloud_profile(ydl, username):
    # Load titles and counts first. Track metadata is needed only after confirmation.
    extractor = ydl.get_info_extractor("SoundcloudUser")
    extractor.initialize()
    user = extractor._call_api(extractor._resolv_url("https://soundcloud.com/" + username),
                               username, headers=extractor._HEADERS)
    endpoint = extractor._API_V2_BASE + "users/{}/playlists".format(user["id"])
    seen = set()
    offset = 0
    while True:
        page = extractor._call_api(endpoint, username, headers=extractor._HEADERS,
                                   query={"limit": 100, "offset": offset, "linked_partitioning": 1})
        previous = len(seen)
        for item in page["collection"]:
            if item["id"] in seen:
                continue
            seen.add(item["id"])
            if item.get("public") is False or item.get("sharing", "public") != "public":
                continue
            cover = item.get("artwork_url") or next((t["artwork_url"] for t in item.get("tracks", [])
                                                    if t.get("artwork_url")), "") or user.get("avatar_url")
            lists.append(dict(name=item["title"], cover=cover or "", expected=item["track_count"],
                              tracks=[], deferred=item["permalink_url"]))
        offset += len(page["collection"])
        if not page.get("next_href") or previous == len(seen):
            return


def media(url):
    global skipped
    from yt_dlp import YoutubeDL
    parsed = urlparse(url)
    path = parsed.path.strip("/")
    parts = path.split("/")
    host = parsed.hostname or ""
    sc = host.endswith("soundcloud.com") or url.startswith("scsearch")
    if host.endswith("youtube.com") and "list" not in parse_qs(parsed.query):
        if (path.startswith("@") and len(parts) == 1) or (parts[0] in ("channel", "c", "user") and len(parts) == 2):
            url = "https://www.youtube.com/" + path + "/playlists"
    if host in ("soundcloud.com", "www.soundcloud.com", "m.soundcloud.com") and len(parts) == 1:
        url = "https://soundcloud.com/" + path + "/sets"
    opts = dict(quiet=True, no_warnings=True, skip_download=True, ignoreerrors=True,
                extract_flat="in_playlist", socket_timeout=9, retries=1, extractor_retries=1,
                source_address="0.0.0.0", cachedir=False)
    with YoutubeDL(opts) as ydl:
        if host in ("soundcloud.com", "www.soundcloud.com", "m.soundcloud.com") and (len(parts) == 1 or parts[1:] == ["sets"]):
            try:
                soundcloud_profile(ydl, parts[0])
                if lists:
                    return
            except Exception:
                if lists:
                    skipped += 1
                    return
        data = ydl.extract_info(url, download=False)
        if not data or data.get("availability") in ("private", "unlisted", "premium_only", "subscriber_only", "needs_auth"):
            return
        songs = []
        entries = data.get("entries", [data])
        if sc:
            soundcloud_entries(ydl, entries)
        for item in entries:
            if not item:
                skipped += 1
                continue
            ref = item.get("webpage_url") or item.get("url") or ""
            if (item.get("ie_key") in ("YoutubeTab", "SoundcloudPlaylist", "SoundcloudSet")
                    or "/sets/" in ref and item.get("_type") == "url"
                    or "youtube.com/playlist?" in ref):
                links.append(ref)
                continue
            uid, title = item.get("id", ""), item.get("track") or item.get("title")
            if not title or title in ("[Private video]", "[Deleted video]"):
                skipped += 1
                continue
            if sc or item.get("extractor_key") == "Soundcloud":
                if not ref.startswith(("https://soundcloud.com/", "https://api.soundcloud.com/",
                                       "https://api-v2.soundcloud.com/")):
                    skipped += 1
                    continue
                key = "sc_" + ref
            elif item.get("ie_key") == "Youtube" or item.get("extractor_key") == "Youtube":
                if not re.fullmatch(r"[a-zA-Z0-9_-]{11}", uid):
                    skipped += 1
                    continue
                key = "yt_" + uid
            else:
                key = "ext_" + hashlib.sha256(ref.encode()).hexdigest()[:24]
            artist = item.get("artist") or item.get("uploader") or item.get("channel") or ""
            cover = item.get("thumbnail") or (item.get("thumbnails") or [{}])[-1].get("url", "")
            songs.append(track(key, title, artist.removesuffix(" - Topic"), item.get("duration"),
                               cover or "", item.get("album")))
        add(data.get("title"), songs, total=data.get("playlist_count") or 0)


def read_csv(filename):
    global skipped
    file = Path(filename)
    if not file.is_file() or file.stat().st_size > 16_000_000:
        raise ValueError("CSV")
    text = file.read_text(encoding="utf-8-sig")
    first = text.splitlines()[0]
    delim = max(",;\t", key=first.count)
    reader = csv.DictReader(io.StringIO(text), delimiter=delim)
    groups = {}
    for row in reader:
        fields = {k.strip().lower(): (v or "").strip() for k, v in row.items() if k}
        def value(*names):
            return next((fields[n] for n in names if fields.get(n)), "")
        title = value("track name", "track", "title", "song", "canción", "titulo", "título", "track title")
        artist = value("artist name(s)", "artist name", "artist", "artists", "artista", "artist names")
        name = value("playlist name", "playlist", "lista", "nombre de playlist") or file.stem
        uri = value("track uri", "spotify uri", "track url", "url", "link", "enlace", "playlist url", "playlist uri")
        if not (title and artist):
            if uri:
                links.append(uri)
            else:
                skipped += 1
            continue
        match = re.search(r'(?:spotify:track:|open\.spotify\.com/track/)([a-zA-Z0-9]{22})', uri)
        uid = "sp_" + match[1] if match else "csv_" + hashlib.sha256((artist + "\0" + title).encode()).hexdigest()[:24]
        ms = value("duration (ms)", "duration ms", "duration_ms")
        cover = value("cover", "artwork", "portada", "cover url", "album image url")
        groups.setdefault(name, []).append(track(uid, title, artist, int(ms)/1000 if ms.isdigit() else 0,
                                                  cover if cover.startswith("https://") else "",
                                                  value("album", "album name", "álbum")))
    for name, songs in groups.items():
        add(name, songs)


if __name__ == "__main__":
    mode, arg = json.load(sys.stdin)
    if mode == "csv":
        read_csv(arg)
    elif mode == "apple_link":
        apple(arg)
    elif mode in ("apple", "spotify"):
        catalog_search(mode, arg)
    else:
        media(arg)
    print(json.dumps(dict(lists=lists, links=links, skipped=skipped)))
