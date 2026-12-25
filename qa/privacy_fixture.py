#!/usr/bin/env python3
"""Loopback-only privacy fixture. One synthetic cookie, never log header/value."""
import argparse
import json
import re
from pathlib import Path
from urllib.parse import urlsplit

from fixture_server import FixtureServer, Handler, manifest, page

COOKIE = 'qa_privacy_marker=fixture-only'
COOKIE_ROUTES = {f'/privacy-{action}-{profile}' for profile in ('a', 'b')
                 for action in ('set', 'read')}
READY = {'/privacy-ready-a', '/privacy-ready-b'}
CACHE_PAGES = {f'/privacy-cache-{i}' for i in (1, 2, 3)}
CACHE_READY = {f'/privacy-cache-ready-{i}' for i in (1, 2, 3)}
CACHE_ASSET = '/privacy-cache-asset'
ROUTES = COOKIE_ROUTES | READY | CACHE_PAGES | CACHE_READY | {CACHE_ASSET}


class PrivacyFixtureServer(FixtureServer):
    def __init__(self, port=0, log_path=None):
        super().__init__(port, log_path)
        self.RequestHandlerClass = PrivacyHandler

    def info(self):
        result = manifest(self.base_url)
        result['privacy_fixture'] = 1
        return result


class PrivacyHandler(Handler):
    def respond(self, head):
        parsed = urlsplit(self.path)
        route = parsed.path
        if route not in ROUTES:
            return super().respond(head)
        headers = {'Cache-Control': 'no-store'}
        body, status = b'', 400
        marker_present = None
        if not parsed.query and not head:
            if route in COOKIE_ROUTES:
                profile = route[-1]  # exact allowlist above
                marker_present = any(pair.strip() == COOKIE
                                     for line in self.headers.get_all('Cookie', [])
                                     for pair in line.split(';'))
                if route.startswith('/privacy-set-'):
                    headers['Set-Cookie'] = COOKIE + '; Path=/; Max-Age=7200; SameSite=Lax; HttpOnly'
                # Non-setting routes never send Set-Cookie. JS only signals
                # renderer execution; it cannot access the HttpOnly marker.
                headers['Content-Type'] = 'text/html; charset=utf-8'
                body = page('Fixture Privacy', f'''<p>Local privacy marker check.</p>
<script>fetch('/privacy-ready-{profile}',{{cache:'no-store'}}).catch(()=>{{}});</script>''')
                status = 200
            elif route in READY or route in CACHE_READY:
                status = 204
            elif route == CACHE_ASSET:
                headers.update({'Cache-Control': 'public, max-age=3600, immutable',
                                'Content-Type': 'application/octet-stream'})
                body, status = b'fixture cache marker bytes', 200
            elif route in CACHE_PAGES:
                # Each no-store document is a fresh ordinary navigation; same
                # cacheable resource URL. Ready means the fetch/body completed.
                idx = route[-1]
                headers['Content-Type'] = 'text/html; charset=utf-8'
                body = page('Fixture HTTP Cache', f'''<p>Local cache fixture {idx}.</p>
<script>fetch('{CACHE_ASSET}').then(r=>{{if(!r.ok)throw Error();return r.arrayBuffer()}})
.then(b=>{{if(b.byteLength!=={len(b'fixture cache marker bytes')})throw Error();return fetch('/privacy-cache-ready-{idx}',{{cache:'no-store'}})}}).catch(()=>{{}});</script>''')
                status = 200
        sent = 0
        completed = False
        try:
            self.send_response(status)
            for k, v in headers.items():
                self.send_header(k, v)
            self.send_header('Content-Length', str(len(body)))
            self.send_header('Connection', 'close')
            self.end_headers()
            if not head:
                self.wfile.write(body)
                self.wfile.flush()
                sent = len(body)
            completed = True
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError):
            pass
        # No request headers, cookie values, arbitrary path or query contents.
        fields = dict(route=route, method=self.command, status=status, sent=sent,
                      completed=completed)
        if completed and status == 200 and marker_present is not None:
            fields['marker_present'] = marker_present
        self.server.record(**fields)
        self.close_connection = True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--port', type=int, default=0)
    parser.add_argument('--ready-file', type=Path, required=True)
    parser.add_argument('--log', type=Path, required=True)
    args = parser.parse_args()
    root = args.ready_file.parent.resolve(strict=True)
    if not re.fullmatch(r'ChromeRust-QA-[a-f0-9]{32}', root.name):
        parser.error('privacy fixture requires the owned smoke QA directory')
    if args.log.parent.resolve(strict=True) != root:
        parser.error('log must be within the same QA directory')
    with PrivacyFixtureServer(args.port, args.log) as server:
        info = server.info()
        tmp = args.ready_file.with_suffix('.tmp')
        tmp.write_text(json.dumps(info, indent=2), encoding='utf-8')
        tmp.replace(args.ready_file)
        print(json.dumps(info), flush=True)
        server.serve_forever()


if __name__ == '__main__':
    main()
