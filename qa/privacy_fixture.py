#!/usr/bin/env python3
"""Loopback-only privacy fixture. One synthetic cookie, never log header/value."""
import argparse
import base64
import json
import re
from pathlib import Path
from urllib.parse import urlsplit

from fixture_server import FixtureServer, Handler, manifest, page

COOKIE = 'qa_privacy_marker=fixture-only'
COOKIE_ROUTES = {f'/privacy-{action}-{profile}' for profile in ('a', 'b')
                 for action in ('set', 'read')}
READY = {'/privacy-ready-a', '/privacy-ready-b'}
CACHE_PAGES = {f'/privacy-cache-{i}' for i in range(1, 8)}
CACHE_READY = {f'/privacy-cache-ready-{i}' for i in range(1, 8)}
CACHE_ASSET = '/privacy-cache-asset'
CACHE_FONT = '/privacy-cache-font.woff'
NO_STORE_ASSET = '/privacy-no-store-asset'
# Original synthetic 3-glyph WOFF1 (not extracted from any font): .notdef
# rectangle, space, and one asymmetric polygon A. Generated with fontTools
# FontBuilder(1000, isTTF=True) + TTGlyphPen; A coordinates
# (50,0),(300,810),(650,0),(500,0),(400,250),(210,250),(130,0),
# advance 713; .notdef (50,0),(400,0),(400,600),(50,600), advance 500;
# space advance 300. Fixed head timestamp 3850000000. WOFF1 uses zlib.
# Runtime fixture remains stdlib-only; 780 original bytes, SHA-256
# 795931fa1226836262481a9f33031629cfd9b76e521813e2e27a602cacacf2d6.
FONT_WOFF = base64.b64decode(
    'd09GRgABAAAAAAMMAAoAAAAABAQAAQAAAAAAAAAAAAAAAAAAAAAAAAAAAABPUy8yAAABZAAAAC4AAABgRQBEnWNtYXAAAAGgAAAAMQAA'
    'ADwAdABcZ2x5ZgAAAdwAAAA+AAAAPqstmfxoZWFkAAAA9AAAADYAAAA2LMbxCmhoZWEAAAEsAAAAIAAAACQGQgKoaG10eAAAAZQAAAAM'
    'AAAADAXpAGRsb2NhAAAB1AAAAAgAAAAIAA0ALG1heHAAAAFMAAAAGAAAACAABQAJbmFtZQAAAhwAAADdAAABwiLAflVwb3N0AAAC/AAA'
    'ABAAAAAoAAgAJAABAAAAAQAADLv1718PPPUAAwPoAAAAAOV6VoAAAAAA5XpWgAAyAAACigMqAAAAAwACAAAAAAAAeJxjYGRgYG75P4eB'
    'gekkgxGDPVMXA1AEBTADAGgpA/B4nGNgZGBgYGZgZwDRDAxMDGgAAAF4AA94nGNgZvzBOIGBlYGFgTBgRObYAwGQUmBwZG75P4eBgb'
    'mFIQVNvQIDAwAMSQYiAAAB9AAyASwAAALJADJ4nGNgYGBiYGBgBmIRIMkIplkYNIA0G5BmBMoqMDj+/w/kg+n/D/8fBKsCAgCMDQjK'
    'AAAAAAAADQANAB8AAQAyAAABkAJYAAMAADMhESEyAV7+ogJYAAABADIAAAKKAyoABgAAMxMBIycjBzL6AV6WZL5QAyr81vr6AAAAeJy'
    'FkMFqwkAURU9MVKSly3Qj7fyAorvSRSG4cJ0shC4DHaKgBibJwt/ooms/y8/xTfIEa6G+xePcd+9lYIBHfgjwE/Dcbj89hqI6Dhnzo'
    'hzxyrtynwc+lQdtJiSIRnKZ8qXc44lv5ZA3jsoRH5yU+8RBrDzwmcXalTtrsqaqTZqYpRVVu0Nmi2abu871ZppcrMkv70/TqL2yrtq'
    'UezOfzliwxlGyw2LIaKiohVIS2Uu5dl4tqYP4lkIyW3LR191L0/duW5N/evffNDftlSgnjY2k9uLO5Z9nZyL0UHAAAAB4nGNgYsAP'
    'mMFYBQAAuAAt'
)
CACHE_BODY = b'fixture cache marker bytes'
NO_STORE_BODY = b'fixture no-store marker bytes'
ROUTES = COOKIE_ROUTES | READY | CACHE_PAGES | CACHE_READY | {CACHE_ASSET, CACHE_FONT, NO_STORE_ASSET}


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
            elif route in {CACHE_ASSET, CACHE_FONT, NO_STORE_ASSET}:
                if route in {CACHE_ASSET, CACHE_FONT}:
                    headers['Cache-Control'] = 'public, max-age=3600, immutable'
                headers['Content-Type'] = 'font/woff' if route == CACHE_FONT else 'application/octet-stream'
                body = {CACHE_ASSET: CACHE_BODY, CACHE_FONT: FONT_WOFF, NO_STORE_ASSET: NO_STORE_BODY}[route]
                status = 200
            elif route in CACHE_PAGES:
                # Fresh no-store documents request the exact same font and
                # resource URLs via normal cache policy, plus a no-store response.
                # Only a successfully loaded font with its own advance metric
                # and both exact resource bodies can emit the ready signal.
                idx = route[-1]
                headers['Content-Type'] = 'text/html; charset=utf-8'
                body = page('Fixture HTTP Cache', f'''<style>.cache-font {{font:25px CRQAFont}}</style>
<p>Local cache fixture {idx}. <span class="cache-font">AAAA</span></p>
<script>(async()=>{{
const [a,n,fontBytes]=await Promise.all([
  fetch('{CACHE_ASSET}').then(r=>{{if(!r.ok)throw Error();return r.text()}}),
  fetch('{NO_STORE_ASSET}').then(r=>{{if(!r.ok)throw Error();return r.text()}}),
  fetch('{CACHE_FONT}').then(r=>{{if(!r.ok)throw Error();return r.arrayBuffer()}})
]);
if(a!=={CACHE_BODY.decode()!r}||n!=={NO_STORE_BODY.decode()!r}||fontBytes.byteLength!=={len(FONT_WOFF)})throw Error('resource body');
// Font bytes use ordinary HTTP fetch policy rather than retaining a CSS font
// from a previous renderer document. ClearHttpCache is not a promise to purge
// every renderer's separate in-memory resource/FontFace state.
const face=await new FontFace('CRQAFont',fontBytes).load(); document.fonts.add(face);
const faces=await document.fonts.load('25px CRQAFont','AAAA'); await document.fonts.ready;
if(faces.length!==1||faces[0].status!=='loaded'||!document.fonts.check('25px CRQAFont','AAAA'))throw Error('font load');
const ctx=document.createElement('canvas').getContext('2d');ctx.font='25px CRQAFont';
if(Math.abs(ctx.measureText('AAAA').width-71.3)>0.25)throw Error('font metric');
await fetch('/privacy-cache-ready-{idx}',{{cache:'no-store'}});
}})().catch(()=>{{}});</script>''')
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
