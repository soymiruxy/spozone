"""Regression tests for public metadata parsing. No network or user library needed."""
import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch

path = Path(__file__).resolve().parents[1] / "src/catalog/sources.py"
spec = importlib.util.spec_from_file_location("sources", path)
sources = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sources)


class MusicSources(unittest.TestCase):
    def setUp(self):
        sources.lists.clear()
        sources.links.clear()

    def parse_apple(self, suffix, sections):
        data = {"data": [{"data": {"sections": [{"items": i} for i in sections]}}]}
        page = '<script id="serialized-server-data">' + json.dumps(data) + '</script>'
        with patch.object(sources, "fetch", return_value=page):
            sources.apple("https://music.apple.com/us/" + suffix)

    def test_apple_song_preserves_artist_and_duration(self):
        data = {"data": [{"data": {"sections": [{"items": [
            {"title": "Attention", "artists": "NewJeans", "album": "New Jeans"}
        ]}]}}]}
        page = '<script id="serialized-server-data">' + json.dumps(data) + '</script>'
        page += '<script type="application/ld+json">{"timeRequired":"PT3M"}</script>'
        with patch.object(sources, "fetch", return_value=page):
            sources.apple("https://music.apple.com/us/song/attention/1635469694")
        song, = sources.lists[0]["tracks"]
        self.assertEqual((song["artist"], song["title"], song["duration_secs"]),
                         ("NewJeans", "Attention", 180))

    def test_apple_selected_album_track(self):
        entries = [dict(title=name, artistName="Test", duration=180000,
                        contentDescriptor=dict(kind="song", identifiers=dict(storeAdamID=uid)))
                   for uid, name in [("10", "Primera"), ("11", "Segunda")]]
        self.parse_apple("album/test/9?i=11", [[{"title": "Álbum"}], entries])
        song, = sources.lists[0]["tracks"]
        self.assertEqual(song["title"], "Segunda")

    def test_profile_returns_playlists_only(self):
        url = "https://music.apple.com/us/playlist/one/pl.123"
        self.parse_apple("profile/test", [[{"title": "Perfil"}], [
            {"contentDescriptor": {"kind": "playlist", "url": url}},
            {"contentDescriptor": {"kind": "artist", "url": "other"}}
        ]])
        self.assertEqual(sources.links, [url])
        self.assertFalse(sources.lists)

    def test_soundcloud_profile_skips_private_lists(self):
        from unittest.mock import MagicMock
        client = MagicMock()
        extractor = client.get_info_extractor.return_value
        extractor._API_V2_BASE = "https://example.org/"
        extractor._call_api.side_effect = [
            {"id": 123},
            {"collection": [
                {"id": 1, "sharing": "private"},
                {"id": 2, "public": False},
                {"id": 3, "public": True, "title": "Visible", "track_count": 5,
                 "permalink_url": "https://soundcloud.com/test/sets/visible"}
            ]}
        ]
        sources.soundcloud_profile(client, "test")
        self.assertEqual([item["name"] for item in sources.lists], ["Visible"])

    def test_soundcloud_flat_playlist_preserves_order(self):
        class Client:
            _API_V2_BASE = "https://example.org/"
            _HEADERS = {}

            def get_info_extractor(self, name):
                return self

            def initialize(self):
                pass

            def _call_api(self, url, label, query, headers):
                return [dict(id=i, title=str(i), user={"username": "Artist"},
                             permalink_url=f"https://soundcloud.com/test/{i}", duration=150000)
                        for i in [2, 1]]

        entries = [{"ie_key": "Soundcloud", "id": str(i)} for i in [1, 2]]
        sources.soundcloud_entries(Client(), entries)
        self.assertEqual([t["title"] for t in entries], ["1", "2"])
        self.assertEqual(entries[0]["duration"], 150)


if __name__ == "__main__":
    unittest.main()
