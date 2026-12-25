import hashlib
import io
import time
import threading
import unittest
import wave
from urllib.parse import urlencode
from urllib.request import Request, urlopen

from fixture_server import DOWNLOADS
from media_fixture import (DURATION, SAMPLE_RATE, TONE, PAGE_ROUTE, EVENT_ROUTE, WAV_ROUTE,
                           MediaFixtureServer, media_manifest, parse_event)


def event(**changes):
    values = {"page": "a" * 32, "seq": "1", "kind": "gesture", "seconds": "0.00",
              "paused": "1", "hidden": "0", "trusted": "1", "activated": "1"}
    values.update(changes)
    return urlencode(values)


class MediaFixtureTests(unittest.TestCase):
    def test_wave_format_and_duration(self):
        with wave.open(io.BytesIO(TONE), "rb") as wav:
            self.assertEqual((wav.getnchannels(), wav.getsampwidth(), wav.getframerate()), (1, 2, SAMPLE_RATE))
            self.assertEqual(wav.getnframes(), SAMPLE_RATE * DURATION)

    def test_event_allowlist(self):
        self.assertEqual(parse_event(event())["page_id"], "a" * 32)
        self.assertTrue(parse_event(event())["trusted"])
        for bad in (event(page="arbitrary"), event(seq="0"), event(seconds="999.00"),
                    event(kind="tick"), event(activated="2"), event(extra="private"),
                    event() + "&seq=2", event(seconds="NaN")):
            with self.subTest(bad=bad):
                self.assertIsNone(parse_event(bad))

    def test_long_media_download_contract(self):
        route = "/media-long-download"
        name, data, delay = DOWNLOADS[route]
        self.assertEqual((name, len(data)), ("fixture-media-32m.bin", 32 * 1024 * 1024))
        self.assertGreaterEqual(delay * (len(data) // 65536 - 1), 45)
        with MediaFixtureServer() as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                entry = media_manifest(server.base_url)["downloads"][route]
                self.assertEqual(entry, {"filename": name, "bytes": len(data),
                                         "sha256": hashlib.sha256(data).hexdigest()})
                with urlopen(Request(server.base_url + route, method="HEAD"), timeout=3) as response:
                    self.assertEqual(int(response.headers["Content-Length"]), len(data))
                    self.assertEqual(response.headers["Content-Disposition"], f'attachment; filename="{name}"')
                    self.assertEqual(response.read(), b"")
                start = time.monotonic()
                with urlopen(Request(server.base_url + route, headers={"Range":"bytes=0-262143"}), timeout=3) as response:
                    self.assertEqual(response.status, 206)
                    self.assertEqual(response.read(), data[:262144])
                self.assertGreaterEqual(time.monotonic() - start, 0.25)
            finally:
                server.shutdown()
                thread.join(3)

    def test_native_user_gesture_fixture_has_no_autoplay_attribute(self):
        with MediaFixtureServer() as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                self.assertTrue(media_manifest(server.base_url)["media_proof"]["page_url"].endswith(PAGE_ROUTE))
                with urlopen(server.base_url + PAGE_ROUTE, timeout=3) as response:
                    html = response.read().decode()
                self.assertIn("event.isTrusted", html)
                self.assertIn("navigator.userActivation.isActive", html)
                self.assertNotRegex(html, r'<audio[^>]*\bautoplay\b')
                with urlopen(Request(server.base_url + WAV_ROUTE, headers={"Range":"bytes=0-43"}), timeout=3) as response:
                    self.assertEqual(response.status, 206)
                    self.assertEqual(response.read(), TONE[:44])
                with urlopen(server.base_url + EVENT_ROUTE + "?" + event(), timeout=3) as response:
                    self.assertEqual(response.status, 204)
                rows = [r for r in server.records if r.get("event") == "gesture"]
                self.assertEqual(len(rows), 1)
                self.assertTrue(rows[0]["activated"])
                # Existing startup route still works through base fixture.
                with urlopen(server.base_url + "/one", timeout=3) as response:
                    self.assertEqual(response.status, 200)
            finally:
                server.shutdown()
                thread.join(3)


if __name__ == "__main__":
    unittest.main()
