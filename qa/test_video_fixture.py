"""Pure wire validation for the local video proof; no native playback claim."""
import threading
import unittest
from urllib.parse import urlencode
from urllib.request import urlopen, Request
from urllib.error import HTTPError

from video_fixture import MARKUP, PINNED, MATRIX, VideoServer, load_video_fixtures, parse_event, matrix_markup


class VideoFixtureTests(unittest.TestCase):
    def test_exact_pinned_original_streams_exist(self):
        import hashlib
        videos = load_video_fixtures()
        for stream, data in videos.items():
            self.assertEqual((len(data), hashlib.sha256(data).hexdigest()), PINNED[stream])
            self.assertTrue(data.startswith(b"\x1a\x45\xdf\xa3"))
        self.assertNotEqual(videos["a"], videos["b"])

    def test_matrix_pins_compact_and_provenance(self):
        import hashlib, json
        from pathlib import Path
        videos = load_video_fixtures(matrix=True)
        self.assertEqual(set(videos), {"vp9-1080p", "vp9-2160p", "av1-1080p", "av1-2160p"})
        manifest = json.loads((Path(__file__).parent / "fixtures/video-matrix-manifest.json").read_text())
        self.assertLess(sum(map(len, videos.values())), 256 * 1024)
        for stream, data in videos.items():
            codec, width, height, _, length, digest = MATRIX[stream]
            self.assertEqual((len(data), hashlib.sha256(data).hexdigest()), (length, digest))
            proof = manifest["streams"][stream]
            self.assertEqual((proof["bytes"], proof["sha256"]), (length, digest))
            info = proof["ffprobe"]["streams"]
            self.assertEqual(len(info), 1)
            self.assertEqual((info[0]["codec_type"], info[0]["codec_name"], info[0]["width"], info[0]["height"], info[0]["pix_fmt"], info[0]["r_frame_rate"]),
                             ("video", codec.lower(), width, height, "yuv420p", "30/1"))
            self.assertEqual(float(proof["ffprobe"]["format"]["duration"]), 15)
            self.assertEqual(int(info[0]["nb_read_frames"]), 450)
            self.assertEqual(len(set(proof["decoded_frame_md5"])), 3)

    def test_matrix_event_exact_resolution_capability_and_no_fake_frames(self):
        for stream, spec in MATRIX.items():
            codec, width, height, *_ = spec
            params = dict(page="a"*32, seq="1", kind="frame", seconds="2.500", media="2.466",
                          width=str(width), height=str(height), presented="74", total="74", dropped="0",
                          hidden="0", paused="0", support="probably", error_code="0")
            valid = parse_event(urlencode(params), spec)
            self.assertEqual((valid["width"], valid["height"], valid["codec_support"]), (width, height, "probably"))
            self.assertIsNone(parse_event(urlencode(params)))
            for override in ({"width": "1280"}, {"height": "720"}, {"support": "untrusted"}, {"error_code": "4"}, {"presented": "0"}, {"dropped": "75"}):
                self.assertIsNone(parse_event(urlencode(params | override), spec), (stream, override))
            # A source-not-supported report is diagnostic only, never a frame.
            err = parse_event(urlencode(params | {"kind": "error", "support": "no", "error_code": "4"}), spec)
            self.assertEqual((err["event"], err["codec_support"], err["media_error_code"]), ("error", "no", 4))
            page = matrix_markup(spec)
            self.assertIn(spec[3].encode(), page)
            self.assertIn(b"muted autoplay playsinline loop", page)
            self.assertIn(b"canPlayType", page)
            self.assertIn(b"if (media < last) last = -1", page)
            self.assertNotIn(b"http://", page)
            self.assertNotIn(b"https://", page)

    def test_matrix_exact_routes(self):
        with VideoServer({key: b"abcdef" for key in MATRIX}, None, matrix=True) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                for stream, spec in MATRIX.items():
                    page = urlopen(server.base_url + "/video-proof/" + stream, timeout=5).read()
                    self.assertIn(spec[3].encode(), page)
                    self.assertIn(("/video-proof.webm/" + stream).encode(), page)
                    self.assertIn(("/video-proof-event/" + stream).encode(), page)
                    req = Request(server.base_url+"/video-proof.webm/"+stream, headers={"Range":"bytes=1-3"})
                    with urlopen(req, timeout=5) as response:
                        self.assertEqual((response.status, response.read()), (206, b"bcd"))
                for path in ("/video-proof/a", "/video-proof/av1-720p", "/video-proof.webm/vp9-1080p?invalid=1"):
                    with self.assertRaises(HTTPError) as error:
                        urlopen(server.base_url+path, timeout=5)
                    self.assertEqual(error.exception.code, 404)
            finally:
                server.shutdown()
                thread.join(5)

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
