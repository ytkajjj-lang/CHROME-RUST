#!/usr/bin/env python3
"""Dependency-free, loopback-only browser smoke fixture (no personal data)."""
import argparse
import hashlib
import io
import json
import math
import re
import struct
import threading
import time
import wave
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

HOST = "127.0.0.1"
FAST_DATA = bytes(range(256)) * 4096
SLOW_DATA = bytes(range(255, -1, -1)) * (16 * 1024 * 1024 // 256)
DOWNLOADS = {
    "/download": ("fixture-1m.bin", FAST_DATA, 0.0),
    "/slow-download": ("fixture-16m.bin", SLOW_DATA, 0.075),
    "/slow-download-cancel": ("fixture-16m.bin", SLOW_DATA, 0.075),
    "/large-download": ("fixture-fast-16m.bin", SLOW_DATA, 0.0),
    # Separate long media workload: 512 × 64 KiB chunks, ~51 s nominal.
    "/media-long-download": ("fixture-media-32m.bin", SLOW_DATA * 2, 0.1),
}
PIXEL = bytes.fromhex("47494638396101000100800000ffffff00000021f90401000000002c00000000010001000002024401003b")
CHUNK = 65536
EVENTS = {"play", "pause", "visibility", "tick"}

def tone_wav():
    # One quiet, synthetic 440 Hz test signal; no captured microphone or music.
    buf = io.BytesIO()
    rate = 16000
    with wave.open(buf, "wb") as w:
        w.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        w.writeframes(b"".join(struct.pack("<h", int(1500 * math.sin(2 * math.pi * 440 * i / rate)))
                               for i in range(rate * 20)))
    return buf.getvalue()

TONE = tone_wav()

def manifest(base):
    return {"base_url": base, "start_url": base + "/one",
            "downloads": {route: {"filename": name, "bytes": len(data),
                                 "sha256": hashlib.sha256(data).hexdigest()}
                          for route, (name, data, _) in DOWNLOADS.items()}}

def parse_range(value, length):
    """Return inclusive byte range (None means no Range; ValueError is 416)."""
    if value is None:
        return None
    m = re.fullmatch(r"bytes=([0-9]*)-([0-9]*)", value)
    if not m or not any(m.groups()) or not length:
        raise ValueError("invalid single range")
    a, b = m.groups()
    if not a:
        suffix = int(b)
        if suffix == 0:
            raise ValueError("empty suffix")
        return max(0, length - suffix), length - 1
    start, end = int(a), min(int(b), length - 1) if b else length - 1
    if start >= length or end < start:
        raise ValueError("unsatisfiable")
    return start, end

def page(title, contents):
    return f"""<!doctype html><html lang="en"><meta charset="utf-8"><title>{title}</title>
<style>body{{font:20px system-ui;margin:2em;line-height:1.55;background:#f4f6fb;color:#142332}}
nav{{display:flex;flex-wrap:wrap;gap:14px}} a{{color:#1356a1}} h1{{font-size:35px}}
output{{font:18px monospace}} audio{{display:block;margin:20px 0}}</style>
<h1>{title}</h1><nav><a href="/one">One</a><a href="/two">Two</a>
<a href="/redirect">Redirect to Two</a><a href="/media">Media</a>
<a href="/download">Download 1 MiB</a><a href="/slow-download">Download 16 MiB (paced)</a>
<a href="/slow-download-cancel">Cancel fixture</a><a href="/large-download">Fast fixture 16 MiB</a>
<a href="/block-test">Inert request check</a></nav><hr>{contents}</html>""".encode("utf-8")

PAGES = {
    "/one": page("Fixture One", """<p id='marker'>ONE • Первая вкладка • local fixture</p>
<script>
// A native-engine smoke waits for this same-origin request from JavaScript.
// This demonstrates DOM/script execution, not visual frame or audio quality.
if (document.getElementById('marker').textContent.startsWith('ONE')) {
  fetch('/render-ready', {cache:'no-store'}).catch(()=>{});
}
</script>"""),
    "/two": page("Fixture Two", "<p id='marker'>TWO • Вторая вкладка • local fixture</p>"),
    "/media": page("Fixture Media", """<p>Click Play yourself; volume is low. Switch tabs for 5 seconds and return.</p>
<audio id="tone" controls loop preload="metadata" src="/tone.wav"></audio>
<output id="meter">0.00 s</output>
<script>
const a = document.getElementById('tone'), out = document.getElementById('meter');
let prev = 0;
function send(kind) {
  fetch('/event?kind='+kind+'&seconds='+a.currentTime.toFixed(2), {cache:'no-store'}).catch(()=>{});
}
function update() { out.textContent = a.currentTime.toFixed(2)+' s; '+document.visibilityState; }
a.addEventListener('play',()=>{update();send('play')});
a.addEventListener('pause',()=>{update();send('pause')});
document.addEventListener('visibilitychange',()=>{update();send('visibility')});
a.addEventListener('timeupdate',()=>{update();if(Math.abs(a.currentTime-prev)>=2){prev=a.currentTime;send('tick')}});
</script>"""),
    "/block-test": page("Fixture Inert Request", "<p>Expected baseline: both local GIF requests arrive. Configure a test-only blocker rule for /blocked.gif to test suppression.</p><img src='/allowed.gif' alt='allowed'><img src='/blocked.gif' alt='blocked'>"),
}

class FixtureServer(ThreadingHTTPServer):
    daemon_threads = True
    def __init__(self, port=0, log_path=None):
        super().__init__((HOST, port), Handler)
        self.log_path = Path(log_path) if log_path else None
        self.records = []
        self.lock = threading.Lock()
        self.request_serial = 0
    @property
    def base_url(self):
        return f"http://{HOST}:{self.server_port}"
    def next_request_id(self):
        with self.lock:
            self.request_serial += 1
            return self.request_serial
    def record(self, **fields):
        record = {"time_utc": datetime.now(timezone.utc).isoformat(), **fields}
        with self.lock:
            self.records.append(record)
            if self.log_path:
                with self.log_path.open("a", encoding="utf-8") as f:
                    f.write(json.dumps(record, ensure_ascii=False) + "\n")

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "ChromeRustFixture/1"
    sys_version = ""
    def log_message(self, fmt, *args):
        # Never log browser headers, addresses, arbitrary paths or query strings.
        pass
    def do_GET(self):
        self.respond(False)
    def do_HEAD(self):
        self.respond(True)
    def respond(self, head):
        parsed = urlsplit(self.path)
        route = parsed.path
        category = route if route in set(PAGES) | set(DOWNLOADS) | {
            "/redirect", "/tone.wav", "/allowed.gif", "/blocked.gif", "/event", "/manifest.json", "/render-ready",
            "/history-error", "/history-error-ready"
        } else "/unknown"
        headers, body, delay, status = {}, b"", 0.0, 200
        span = None
        if route in PAGES:
            body = PAGES[route]
            headers["Content-Type"] = "text/html; charset=utf-8"
        elif route == "/history-error":
            # Main-frame 404 still commits an HTML body and executes its own
            # local marker. The history test must not treat it as a visit.
            status = 404
            headers["Content-Type"] = "text/html; charset=utf-8"
            body = page("Fixture History Error", """<p>Local 404 regression fixture.</p>
<script>fetch('/history-error-ready',{cache:'no-store'}).catch(()=>{});</script>""")
        elif route == "/history-error-ready":
            status = 204
        elif route in DOWNLOADS or route == "/tone.wav":
            if route in DOWNLOADS:
                name, data, delay = DOWNLOADS[route]
                headers["Content-Type"] = "application/octet-stream"
                headers["Content-Disposition"] = f'attachment; filename="{name}"'
            else:
                data = TONE
                headers["Content-Type"] = "audio/wav"
            headers["Accept-Ranges"] = "bytes"
            try:
                span = parse_range(self.headers.get("Range"), len(data))
                if span:
                    start, end = span
                    headers["Content-Range"] = f"bytes {start}-{end}/{len(data)}"
                    status, body = 206, data[start:end+1]
                else:
                    body = data
            except ValueError:
                status, body = 416, b""
                headers["Content-Range"] = f"bytes */{len(data)}"
        elif route == "/redirect":
            status = 302
            headers["Location"] = "/two"
        elif route in {"/allowed.gif", "/blocked.gif"}:
            body = PIXEL
            headers["Content-Type"] = "image/gif"
        elif route == "/manifest.json":
            body = json.dumps(manifest(self.server.base_url), sort_keys=True).encode("utf-8")
            headers["Content-Type"] = "application/json"
        elif route == "/render-ready":
            status = 204
        elif route == "/event":
            q = parse_qs(parsed.query)
            kind = q.get("kind", [""])[0]
            raw = q.get("seconds", [""])[0]
            if kind in EVENTS and re.fullmatch(r"[0-9]{1,2}(?:\.[0-9]{1,2})?", raw) and 0 <= float(raw) <= 20.1:
                self.server.record(route=category, event=kind, seconds=float(raw))
                status = 204
            else:
                status = 400
        else:
            status = 404
        sent = 0
        request_id = self.server.next_request_id()
        started = time.monotonic()
        self.server.record(request_id=request_id, route=category, method=self.command, status=status,
                           bytes_planned=len(body), byte_range=list(span) if span else None)
        try:
            self.send_response(status)
            for k, v in headers.items():
                self.send_header(k, v)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            if not head:
                for i in range(0, len(body), CHUNK):
                    chunk = body[i:i + CHUNK]
                    self.wfile.write(chunk)
                    self.wfile.flush()
                    sent += len(chunk)
                    if delay and sent % (CHUNK * 4) == 0:
                        self.server.record(request_id=request_id, route=category, method=self.command,
                                           status=status, sent_progress=sent)
                    if delay and sent < len(body):
                        time.sleep(delay)
            self.server.record(request_id=request_id, route=category, method=self.command, status=status,
                               sent=sent, elapsed_seconds=round(time.monotonic()-started, 6), completed=True)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError):
            self.server.record(request_id=request_id, route=category, method=self.command, status=status,
                               sent=sent, elapsed_seconds=round(time.monotonic()-started, 6), completed=False)
        self.close_connection = True

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=0, help="loopback port (0 selects available port)")
    parser.add_argument("--ready-file", type=Path, help="JSON manifest for isolated smoke harness")
    parser.add_argument("--log", type=Path, help="append test route records as JSON lines")
    args = parser.parse_args()
    with FixtureServer(args.port, args.log) as server:
        info = manifest(server.base_url)
        if args.ready_file:
            # Write once, atomically, after bind completes.
            temp = args.ready_file.with_suffix(".tmp")
            temp.write_text(json.dumps(info, indent=2), encoding="utf-8")
            temp.replace(args.ready_file)
        print(json.dumps(info), flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass

if __name__ == "__main__":
    main()
