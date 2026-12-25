"""Wire/markup checks, not a native browser or pixel rendering test."""
import threading
import unittest
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import urlopen

from long_page_fixture import LongPageServer, EVENT, ROUTES, parse_event


class LongPageFixtureTests(unittest.TestCase):
    def test_strict_state(self):
        v = dict(page="a"*32, which="a", seq="2", width="800", height="500", scroll="7840", mark="set", visible="1", trusted="1")
        self.assertEqual(parse_event(urlencode(v))["scroll"], 7840)
        for extra in ({"width": "16385"}, {"height": "-1"}, {"scroll": "NaN"}, {"seq": "0"}, {"page": "not-id"}, {"mark": "private-value"}, {"visible":"0"}, {"trusted":"2"}, {"extra":"secret"}):
            self.assertIsNone(parse_event(urlencode(v | extra)))
        self.assertIsNone(parse_event(urlencode(v)+"&which=b"))

    def test_isolated_pages_and_receipts(self):
        with LongPageServer() as server:
            t = threading.Thread(target=server.serve_forever, daemon=True); t.start()
            try:
                self.assertEqual(server.server_address[0], "127.0.0.1")
                self.assertEqual(server.info()["start_url"], server.base_url+"/one")
                for route, which in ROUTES.items():
                    with urlopen(server.base_url+route, timeout=3) as f:
                        body=f.read()
                    self.assertIn(("Fixture Long "+which.upper()).encode(), body)
                    self.assertEqual(body.count(b'<section id='), 160)
                    self.assertIn(('aria-label="Fixture '+which.upper()+' form marker"').encode(), body)
                    self.assertIn(('aria-label="Scroll fixture article '+which.upper()+'"').encode(), body)
                    self.assertNotIn(b'A_OR_B', body)
                    self.assertIn(b'event.isTrusted', body)
                    self.assertNotIn(b'https://', body)
                v = dict(page="c"*32, which="b", seq="7", width="800", height="500", scroll="10640", mark="set", visible="1", trusted="1")
                with urlopen(server.base_url+EVENT+"?"+urlencode(v), timeout=3) as f:
                    self.assertEqual(f.status, 204)
                with self.assertRaises(HTTPError) as err:
                    urlopen(server.base_url+EVENT+"?mark=private-value", timeout=3)
                self.assertEqual(err.exception.code, 400)
                self.assertNotIn("private-value",str(server.records))
                self.assertTrue(any(row.get("page_id")=="c"*32 and row.get("seq")==7 for row in server.records))
            finally:
                server.shutdown(); t.join(3)
