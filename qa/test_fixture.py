"""Loopback HTTP protocol tests; these do not run the Windows browser."""
import hashlib
import http.client
import json
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import urlsplit
import threading
import time
import unittest
from fixture_server import FixtureServer, parse_range, DOWNLOADS, TONE

class FixtureTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = FixtureServer()
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.thread.join(timeout=3)

    def request(self, path, headers=None, method="GET"):
        conn = http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=5)
        try:
            conn.request(method, path, headers=headers or {})
            response = conn.getresponse()
            return response.status, {k.lower(): v for k,v in response.getheaders()}, response.read()
        finally:
            conn.close()

    def test_bind_loopback_only(self):
        self.assertEqual(self.server.server_address[0], "127.0.0.1")
        self.assertGreater(self.server.server_port, 0)

    def test_html_and_redirect(self):
        for route, marker in [("/one", "ONE"), ("/two", "TWO"), ("/media", "Fixture Media")]:
            status, h, body = self.request(route)
            self.assertEqual(status, 200)
            self.assertIn(marker.encode(), body)
            self.assertIn("text/html", h["content-type"])
        status, h, body = self.request("/redirect")
        self.assertEqual(status, 302)
        self.assertEqual(h["location"], "/two")
        self.assertEqual(body, b"")

    def test_history_error_fixture(self):
        status, _, body = self.request("/history-error")
        self.assertEqual(status, 404)
        self.assertIn(b"/history-error-ready", body)
        status, _, body = self.request("/history-error-ready")
        self.assertEqual((status, body), (204, b""))
        self.assertTrue(any(r.get("route") == "/history-error" and r.get("status") == 404 and
                            r.get("completed") is True for r in self.server.records))

    def test_script_execution_marker_route(self):
        status, _, body = self.request("/one")
        self.assertEqual(status, 200)
        self.assertIn(b"fetch('/render-ready'", body)
        status, _, body = self.request("/render-ready")
        self.assertEqual(status, 204)
        self.assertEqual(body, b"")

    def test_manifest_and_fast_download(self):
        status, _, body = self.request("/manifest.json")
        self.assertEqual(status, 200)
        info = json.loads(body)["downloads"]["/download"]
        status, h, body = self.request("/download")
        self.assertEqual(status, 200)
        self.assertIn(info["filename"], h["content-disposition"])
        self.assertEqual(len(body), info["bytes"])
        self.assertEqual(hashlib.sha256(body).hexdigest(), info["sha256"])

    def test_single_range_download(self):
        status, h, body = self.request("/slow-download", {"Range":"bytes=1024-2047"})
        self.assertEqual(status, 206)
        self.assertEqual(h["content-range"], "bytes 1024-2047/16777216")
        self.assertEqual(body, DOWNLOADS["/slow-download"][1][1024:2048])
        status, h, body = self.request("/download", {"Range":"bytes=-33"})
        self.assertEqual(status, 206)
        self.assertEqual(body, DOWNLOADS["/download"][1][-33:])

    def test_invalid_ranges(self):
        for value in ["bytes=1048576-", "bytes=12-1", "bytes=-0", "bytes=0-1,2-3"]:
            status, h, body = self.request("/download", {"Range":value})
            self.assertEqual(status, 416)
            self.assertEqual(h["content-range"], "bytes */1048576")
            self.assertEqual(body, b"")

    def test_range_parser(self):
        for inp, want in [(None,None),("bytes=2-6",(2,6)),("bytes=2-",(2,7)),
                          ("bytes=2-20",(2,7)),("bytes=-99",(0,7))]:
            self.assertEqual(parse_range(inp, 8), want)

    def test_paced_download(self):
        start = time.monotonic()
        status, _, body = self.request("/slow-download", {"Range":"bytes=0-262143"})
        self.assertEqual(status, 206)
        self.assertEqual(len(body), 262144)
        self.assertGreaterEqual(time.monotonic()-start, .19)

    def test_large_fast_fixture_hash_and_request_ids(self):
        status, _, info = self.request("/manifest.json")
        self.assertEqual(status, 200)
        expected = json.loads(info)["downloads"]["/large-download"]
        status, _, body = self.request("/large-download")
        self.assertEqual(status, 200)
        self.assertEqual(len(body), 16*1024*1024)
        self.assertEqual(hashlib.sha256(body).hexdigest(), expected["sha256"])
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            rows = [r for r in self.server.records if r.get("route") == "/large-download"]
            done = next((r for r in rows if r.get("completed")), None)
            if done:
                break
            time.sleep(.02)
        self.assertIsNotNone(done)
        self.assertTrue(any(r.get("bytes_planned") == len(body) and r["request_id"] == done["request_id"] for r in rows))
        self.assertGreaterEqual(done["elapsed_seconds"], 0)

    def test_cancel_fixture_disconnect(self):
        import socket
        import struct
        import os
        sock = socket.socket()
        sock.settimeout(3)
        sock.connect(("127.0.0.1", self.server.server_port))
        sock.sendall(b"GET /slow-download-cancel HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        received = sock.recv(65536)
        self.assertIn(b"HTTP/1.1 200", received)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("HH" if os.name == "nt" else "ii", 1, 0))
        sock.close()
        deadline = time.monotonic() + 3
        abort = None
        while time.monotonic() < deadline:
            abort = next((r for r in self.server.records if r.get("route") == "/slow-download-cancel" and r.get("completed") is False), None)
            if abort:
                break
            time.sleep(.05)
        self.assertIsNotNone(abort)
        self.assertLess(abort["sent"], 16*1024*1024)

    def test_head(self):
        status, h, body = self.request("/slow-download", method="HEAD")
        self.assertEqual(status, 200)
        self.assertEqual(int(h["content-length"]), 16*1024*1024)
        self.assertEqual(body, b"")

    def test_wav_range(self):
        status, h, body = self.request("/tone.wav", {"Range":"bytes=0-63"})
        self.assertEqual(status, 206)
        self.assertEqual(h["content-type"], "audio/wav")
        self.assertEqual(body, TONE[:64])
        self.assertEqual(body[:4], b"RIFF")

    def test_standalone_ready_manifest_and_log(self):
        with tempfile.TemporaryDirectory(prefix="chrome-rust-fixture-") as directory:
            ready = Path(directory) / "ready.json"
            log = Path(directory) / "requests.jsonl"
            script = Path(__file__).with_name("fixture_server.py")
            child = subprocess.Popen([sys.executable, "-B", str(script),
                                      "--ready-file", str(ready), "--log", str(log)],
                                     stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            try:
                deadline = time.monotonic() + 5
                while not ready.exists() and child.poll() is None and time.monotonic() < deadline:
                    time.sleep(.025)
                self.assertTrue(ready.is_file(), "fixture did not create its ready file")
                info = json.loads(ready.read_text(encoding="utf-8"))
                url = urlsplit(info["start_url"])
                self.assertEqual(url.hostname, "127.0.0.1")
                self.assertEqual(url.path, "/one")
                conn = http.client.HTTPConnection(url.hostname, url.port, timeout=3)
                try:
                    conn.request("GET", url.path)
                    response = conn.getresponse()
                    self.assertEqual(response.status, 200)
                    self.assertIn(b"ONE", response.read())
                finally:
                    conn.close()
                deadline = time.monotonic() + 3
                rows = []
                while time.monotonic() < deadline:
                    if log.exists():
                        rows = [json.loads(row) for row in log.read_text(encoding="utf-8").splitlines()]
                        if any(row.get("completed") is True for row in rows):
                            break
                    time.sleep(.025)
                self.assertTrue(any(row["route"] == "/one" and row.get("completed") is True for row in rows))
            finally:
                child.terminate()
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=3)
                if child.stderr:
                    child.stderr.close()

    def test_inert_pixels_and_events(self):
        for route in ["/allowed.gif", "/blocked.gif"]:
            status,h,body=self.request(route)
            self.assertEqual(status,200)
            self.assertEqual(h["content-type"],"image/gif")
            self.assertTrue(body.startswith(b"GIF89a"))
        self.assertEqual(self.request("/event?kind=tick&seconds=2.00")[0],204)
        self.assertEqual(self.request("/event?kind=unknown&seconds=239")[0],400)
        self.assertEqual(self.request("/unrecognized?q=not-recorded")[0],404)
        self.assertTrue(any(r.get("event")=="tick" and r.get("seconds")==2 for r in self.server.records))
        self.assertFalse(any("not-recorded" in str(r) for r in self.server.records))

if __name__ == "__main__":
    unittest.main(verbosity=2)
