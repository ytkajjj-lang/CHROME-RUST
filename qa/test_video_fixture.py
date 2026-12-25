"""Pure wire validation for the local video proof; no native playback claim."""
import threading
import unittest
from urllib.parse import urlencode
from urllib.request import urlopen, Request
from urllib.error import HTTPError

from video_fixture import MARKUP, PINNED, VideoServer, load_video_fixtures, parse_event


class VideoFixtureTests(unittest.TestCase):
    def test_exact_pinned_original_streams_exist(self):
        import hashlib
        videos = load_video_fixtures()
        for stream, data in videos.items():
            self.assertEqual((len(data), hashlib.sha256(data).hexdigest()), PINNED[stream])
            self.assertTrue(data.startswith(b"\x1a\x45\xdf\xa3"))
        self.assertNotEqual(videos["a"], videos["b"])

    def test_strict_event_schema(self):
        params = dict(page="a"*32, seq="1", kind="frame", seconds="2.500", media="2.466",
                      width="1280", height="720", presented="74", total="74", dropped="0",
                      hidden="0", paused="0")
        valid = parse_event(urlencode(params))
        self.assertEqual(valid["presented"], 74)
        self.assertEqual(valid["width"], 1280)
        for override in ({"page": "external-url"}, {"width": "640"}, {"dropped": "75"},
                         {"seconds": "nan"}, {"media": "99.000"}, {"seq": "0"},
                         {"hidden": "false"}, {"kind": "arbitrary"}, {"extra": "value"}):
            self.assertIsNone(parse_event(urlencode(params | override)), override)
        self.assertIsNone(parse_event(urlencode(params) + "&page=" + "a"*32))

    def test_exact_routes_and_ranges(self):
        # Wire test only; use fixed bytes instead of generated streams here.
        with VideoServer({"a": b"abcdef", "b": b"ghijkl"}, None) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                base = server.base_url
                for stream in ("a", "b"):
                    page = urlopen(base+"/video-proof/"+stream, timeout=5).read()
                    self.assertIn(("/video-proof.webm/"+stream).encode(), page)
                    self.assertIn(("/video-proof-event/"+stream).encode(), page)
                req = Request(base+"/video-proof.webm/b", headers={"Range":"bytes=1-3"})
                with urlopen(req, timeout=5) as response:
                    self.assertEqual(response.status, 206)
                    self.assertEqual(response.headers["Content-Range"], "bytes 1-3/6")
                    self.assertEqual(response.read(), b"hij")
                for path, code in (("/video-proof/c", 404), ("/video-proof.webm/a?secret=test", 404),
                                   ("/video-proof-event/a?invalid=1", 400)):
                    with self.assertRaises(HTTPError) as error:
                        urlopen(base+path, timeout=5)
                    self.assertEqual(error.exception.code, code)
                self.assertNotIn("secret=test", str(server.records))
                self.assertTrue(any(row.get("phase") == "finish" for row in server.records))
            finally:
                server.shutdown()
                thread.join(5)

    def test_fixture_reports_real_presented_frames(self):
        self.assertIn(b"requestVideoFrameCallback", MARKUP)
        self.assertIn(b"getVideoPlaybackQuality", MARKUP)
        self.assertIn(b"muted autoplay playsinline", MARKUP)
        self.assertNotIn(b"http://", MARKUP)
        self.assertNotIn(b"https://", MARKUP)


if __name__ == "__main__":
    unittest.main()
