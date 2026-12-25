"""Wire checks only. These tests do not establish native CEF behavior."""
import hashlib
import json
import struct
import zlib
import tempfile
import threading
import time
import unittest
from http.cookiejar import CookieJar
from pathlib import Path
from urllib.request import build_opener, HTTPCookieProcessor, Request, urlopen
from urllib.error import HTTPError

from privacy_fixture import (PrivacyFixtureServer, COOKIE, CACHE_ASSET, CACHE_BODY,
                             CACHE_FONT, FONT_WOFF, NO_STORE_ASSET, NO_STORE_BODY)


class PrivacyFixtureTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.path = Path(self.folder.name) / 'requests.jsonl'
        self.server = PrivacyFixtureServer(log_path=self.path)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.base = self.server.base_url

    def tearDown(self):
        self.server.shutdown()
        self.thread.join(3)
        self.server.server_close()
        self.folder.cleanup()

    def get(self, opener, route):
        path = route.split('?', 1)[0]
        count = lambda: sum(r['route'] == path and r.get('completed', False)
                            for r in self.server.records)
        before = count()
        with opener.open(self.base+route, timeout=3) as r:
            result = r.headers, r.read()
        # Server appends evidence after the response body reaches the socket;
        # the client may finish slightly earlier on a busy runner.
        deadline = time.monotonic() + 2
        while count() <= before and time.monotonic() < deadline:
            time.sleep(.01)
        self.assertGreater(count(), before)
        return result

    def marker(self, route):
        records = [r for r in self.server.records if r['route']==route and r.get('completed')]
        return records[-1]['marker_present']

    def test_cookie_lifecycle_read_never_sets_and_log_is_boolean(self):
        jar_a, jar_b = CookieJar(), CookieJar()
        a, b = [build_opener(HTTPCookieProcessor(jar)) for jar in (jar_a, jar_b)]
        headers, _ = self.get(a, '/privacy-read-a')
        self.assertIsNone(headers.get('Set-Cookie'))
        self.assertIs(self.marker('/privacy-read-a'), False)
        headers, body = self.get(a, '/privacy-set-a')
        self.assertIn('HttpOnly', headers['Set-Cookie'])
        self.assertIn('Max-Age=7200', headers['Set-Cookie'])
        self.assertNotIn(COOKIE.encode(), body)
        self.get(a, '/privacy-read-a')
        self.assertIs(self.marker('/privacy-read-a'), True)
        self.get(b, '/privacy-read-b')
        self.assertIs(self.marker('/privacy-read-b'), False)
        self.get(b, '/privacy-set-b')
        self.get(b, '/privacy-read-b')
        self.assertIs(self.marker('/privacy-read-b'), True)
        jar_a.clear()  # wire-only model, not native CEF test
        self.get(a, '/privacy-read-a')
        self.get(b, '/privacy-read-b')
        self.assertIs(self.marker('/privacy-read-a'), False)
        self.assertIs(self.marker('/privacy-read-b'), True)
        before = sum(r['route'] == '/privacy-read-a' for r in self.server.records)
        with urlopen(Request(self.base+'/privacy-read-a', headers={'Cookie': 'unrelated=synthetic-secret'}), timeout=3) as response:
            response.read()
        deadline = time.monotonic() + 2
        while sum(r['route'] == '/privacy-read-a' for r in self.server.records) <= before and time.monotonic() < deadline:
            time.sleep(.01)
        self.assertGreater(sum(r['route'] == '/privacy-read-a' for r in self.server.records), before)
        self.assertIs(self.marker('/privacy-read-a'), False)
        log = self.path.read_text()
        self.assertNotIn(COOKIE, log)
        self.assertNotIn('synthetic-secret', log)
        for row in map(json.loads, log.splitlines()):
            if 'marker_present' in row:
                self.assertIs(type(row['marker_present']), bool)

    def test_cache_fixture_reuses_identical_cacheable_asset(self):
        opener = build_opener()
        self.assertEqual(self.server.server_address[0], '127.0.0.1')
        self.assertEqual(self.server.info()['privacy_fixture'], 1)
        for idx in range(1, 8):
            headers, body = self.get(opener, '/privacy-cache-'+str(idx))
            self.assertEqual(headers['Cache-Control'], 'no-store')
            self.assertIn(CACHE_ASSET.encode(), body)
            self.assertIn(CACHE_FONT.encode(), body)
            self.assertIn(NO_STORE_ASSET.encode(), body)
            self.assertIn(b"document.fonts.load('25px CRQAFont','AAAA')", body)
            self.assertIn(b"measureText('AAAA').width-71.3", body)
            self.assertIn(f'/privacy-cache-ready-{idx}'.encode(), body)
            headers, _ = self.get(opener, f'/privacy-cache-ready-{idx}')
            self.assertEqual(headers['Cache-Control'], 'no-store')
        h1,b1 = self.get(opener,CACHE_ASSET)
        h2,b2 = self.get(opener,CACHE_ASSET)
        self.assertEqual(h1['Cache-Control'], 'public, max-age=3600, immutable')
        self.assertEqual(b1,b2)
        self.assertEqual(b1, CACHE_BODY)
        for _ in range(2):
            headers, font = self.get(opener, CACHE_FONT)
            self.assertEqual(headers['Cache-Control'], 'public, max-age=3600, immutable')
            self.assertEqual(headers['Content-Type'], 'font/woff')
            self.assertEqual(font, FONT_WOFF)
            headers, no_store = self.get(opener, NO_STORE_ASSET)
            self.assertEqual(headers['Cache-Control'], 'no-store')
            self.assertEqual(no_store, NO_STORE_BODY)
        with self.assertRaises(HTTPError): self.get(opener, '/privacy-read-a?unrelated=fixture-sentinel')
        self.assertNotIn('fixture-sentinel', self.path.read_text())

    def test_original_font_woff_structure_and_exact_geometry_metrics(self):
        # Stdlib-only verification of the known original bytes, all compressed
        # table bounds/lengths and the one specific advance used by renderer QA.
        self.assertEqual(hashlib.sha256(FONT_WOFF).hexdigest(),
                         '795931fa1226836262481a9f33031629cfd9b76e521813e2e27a602cacacf2d6')
        self.assertEqual(FONT_WOFF[:4], b'wOFF')
        self.assertEqual(struct.unpack_from('>I', FONT_WOFF, 8)[0], len(FONT_WOFF))
        n = struct.unpack_from('>H', FONT_WOFF, 12)[0]
        tables = {}
        for i in range(n):
            tag, offset, packed, size, _checksum = struct.unpack_from('>4s4I', FONT_WOFF, 44 + 20*i)
            self.assertGreaterEqual(offset, 44+20*n)
            self.assertLessEqual(offset+packed, len(FONT_WOFF))
            self.assertLessEqual(packed, size)
            data = FONT_WOFF[offset:offset+packed]
            tables[tag] = zlib.decompress(data) if packed < size else data
            self.assertEqual(len(tables[tag]), size)
        self.assertEqual(struct.unpack_from('>H', tables[b'head'], 18)[0], 1000)
        self.assertEqual(struct.unpack_from('>H', tables[b'maxp'], 4)[0], 3)
        self.assertEqual(struct.unpack_from('>Hh', tables[b'hmtx'], 8), (713, 50))


if __name__ == '__main__':
    unittest.main()
