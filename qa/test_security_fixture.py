"""Loopback wire validation only; not a native security-policy test."""
import tempfile
import threading
import unittest
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import urlopen

from security_fixture import (SecurityFixtureServer, MARKER_URI, FILE_NAME,
                              PAGE_ROUTE, EVENT_ROUTE, marker_file_uri, parse_event)


class SecurityFixtureTests(unittest.TestCase):
    def test_strict_event_allowlist(self):
        base = dict(page="a"*32, kind="marker", stage="attempt", trusted="1", activated="1")
        self.assertEqual(parse_event(urlencode(base))["kind"], "marker")
        for override in ({"page":"arbitrary"}, {"kind":"unknown"}, {"stage":"evil"},
                         {"trusted":"2"}, {"extra":"secret"}, {"kind":"ready"}):
            self.assertIsNone(parse_event(urlencode(base | override)))
        self.assertIsNone(parse_event(urlencode(base)+"&kind=popup"))

    def test_permission_requires_trusted_denied_or_explicit_negative_result(self):
        base = dict(page="a"*32, kind="permission", stage="denied", trusted="1", activated="1")
        self.assertEqual(parse_event(urlencode(base))["stage"], "denied")
        self.assertEqual(parse_event(urlencode(base | {"stage":"not-denied"}))["stage"], "not-denied")
        for override in ({"stage":"after"}, {"trusted":"0"}, {"activated":"0"}, {"kind":"marker"}):
            self.assertIsNone(parse_event(urlencode(base | override)))

    def test_nonexistent_fixture_and_loopback(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            missing = root / FILE_NAME
            self.assertEqual(marker_file_uri(root), missing.as_uri())
            self.assertFalse(missing.exists())
            with SecurityFixtureServer(root) as server:
                thread = threading.Thread(target=server.serve_forever, daemon=True)
                thread.start()
                try:
                    manifest = server.info()
                    self.assertEqual(manifest["security_proof"]["marker_uri"], MARKER_URI)
                    self.assertEqual(manifest["security_proof"]["file_uri"], missing.as_uri())
                    self.assertEqual(server.server_address[0], "127.0.0.1")
                    with urlopen(server.base_url + PAGE_ROUTE, timeout=3) as response:
                        body = response.read()
                        self.assertEqual(response.status, 200)
                    self.assertIn(MARKER_URI.encode(), body)
                    self.assertIn(missing.as_uri().encode(), body)
                    self.assertIn(b"event.isTrusted", body)
                    self.assertIn(b"navigator.userActivation.isActive", body)
                    self.assertIn(b"Notification.requestPermission()", body)
                    q = urlencode(dict(page="a"*32, kind="verify", stage="after", trusted="1", activated="1"))
                    with urlopen(server.base_url + EVENT_ROUTE + "?" + q, timeout=3) as response:
                        self.assertEqual(response.status, 204)
                    with self.assertRaises(HTTPError) as error:
                        urlopen(server.base_url + EVENT_ROUTE + "?private=invalid", timeout=3)
                    self.assertEqual(error.exception.code, 400)
                    self.assertNotIn("private=invalid", str(server.records))
                    self.assertFalse(missing.exists())
                finally:
                    server.shutdown()
                    thread.join(3)


if __name__ == "__main__":
    unittest.main()
