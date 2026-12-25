#!/usr/bin/env python3
"""Loopback-only CEF media QA: trusted activation and non-looping PCM playback.

Extends the normal fixture server without changing its existing routes.
Receipts report the media timeline, never sound-device output.
"""
import argparse
import hashlib
import io
import json
import math
import re
import struct
import wave
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from fixture_server import FixtureServer, Handler, manifest, parse_range, page

DURATION = 120
SAMPLE_RATE = 16000
PAGE_ROUTE = "/media-proof"
WAV_ROUTE = "/media-proof.wav"
EVENT_ROUTE = "/media-proof-event"
BUTTON = "Start fixture audio"
TITLE = "Fixture One"  # Reuse the existing narrowly allowlisted native tab selector.
EVENTS = {"ready", "gesture", "play", "playing", "pause", "visibility", "tick",
          "waiting", "stalled", "ended", "error", "seeking"}
FIELDS = {"page", "seq", "kind", "seconds", "paused", "hidden", "trusted", "activated"}


def tone_wav():
    # 120 s of a quiet synthetic test signal, not music or captured audio.
    period = b"".join(struct.pack("<h", round(1000 * math.sin(2 * math.pi * 440 * i / SAMPLE_RATE)))
                      for i in range(SAMPLE_RATE))
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as stream:
        stream.setparams((1, 2, SAMPLE_RATE, 0, "NONE", "not compressed"))
        stream.writeframes(period * DURATION)
    return buffer.getvalue()


TONE = tone_wav()

MEDIA_PAGE = page(TITLE, """
<p id="marker">Isolated local media proof; no autoplay. Activate the button to begin.</p>
<button id="start" type="button" autofocus>Start fixture audio</button>
<audio id="proof-audio" preload="auto" src="/media-proof.wav"></audio>
<output id="meter">0.00 s</output>
<script>
"use strict";
const a = document.getElementById("proof-audio");
const button = document.getElementById("start");
const meter = document.getElementById("meter");
const pageId = Array.from(crypto.getRandomValues(new Uint8Array(16)),
  b => b.toString(16).padStart(2, "0")).join("");
let seq = 0, lastTick = 0;
function send(kind, gestureEvent = null) {
  const params = new URLSearchParams({
    page: pageId, seq: String(++seq), kind: kind,
    seconds: a.currentTime.toFixed(2), paused: String(Number(a.paused)),
    hidden: String(Number(document.hidden)),
    trusted: String(Number(!!gestureEvent && gestureEvent.isTrusted)),
    activated: String(Number(!!gestureEvent && navigator.userActivation.isActive))
  });
  fetch("/media-proof-event?" + params, {cache: "no-store"}).catch(() => {});
}
function update() {
  meter.textContent = a.currentTime.toFixed(2) + " s, " + document.visibilityState
    + (a.paused ? ", paused" : ", playing");
}
button.addEventListener("click", event => {
  // Native UI testing must cause an actual trusted browser activation.
  // Never simulate the DOM click or relax the browser's autoplay policy.
  send("gesture", event);
  if (!event.isTrusted || !navigator.userActivation.isActive || !a.paused) return;
  a.play().catch(() => send("error"));
});
for (const kind of ["play", "playing", "pause", "waiting", "stalled", "ended", "error", "seeking"]) {
  a.addEventListener(kind, () => { update(); send(kind); });
}
document.addEventListener("visibilitychange", () => { update(); send("visibility"); });
a.addEventListener("timeupdate", () => {
  update();
  if (a.currentTime - lastTick >= 1) {
    lastTick = a.currentTime;
    send("tick");
  }
});
send("ready");
</script>""")


def parse_event(query):
    """Allow only synthetic fixture fields; never log unvalidated query text."""
    try:
        values = parse_qs(query, keep_blank_values=True, max_num_fields=len(FIELDS))
    except ValueError:
        return None
    if set(values) != FIELDS or any(len(v) != 1 for v in values.values()):
        return None
    v = {field: value[0] for field, value in values.items()}
    if not re.fullmatch(r"[a-f0-9]{32}", v["page"]):
        return None
    if not re.fullmatch(r"[1-9][0-9]{0,5}", v["seq"]):
        return None
    if v["kind"] not in EVENTS:
        return None
    if not re.fullmatch(r"[0-9]{1,3}\.[0-9]{2}", v["seconds"]):
        return None
    seconds = float(v["seconds"])
    if not 0 <= seconds <= DURATION + 0.1:
        return None
    if any(v[k] not in {"0", "1"} for k in ("paused", "hidden", "trusted", "activated")):
        return None
    if v["kind"] != "gesture" and (v["trusted"] != "0" or v["activated"] != "0"):
        return None
    return {"page_id": v["page"], "sequence": int(v["seq"]), "event": v["kind"], "seconds": seconds,
            **{k: v[k] == "1" for k in ("paused", "hidden", "trusted", "activated")}}


def media_manifest(base_url):
    result = manifest(base_url)
    result["media_proof"] = {"page_url": base_url + PAGE_ROUTE, "event_route": EVENT_ROUTE,
                             "wav_route": WAV_ROUTE, "wav_sha256": hashlib.sha256(TONE).hexdigest(),
                             "duration_seconds": DURATION, "button": BUTTON, "title": TITLE}
    return result


class MediaFixtureServer(FixtureServer):
    def __init__(self, port=0, log_path=None):
        super().__init__(port, log_path)
        self.RequestHandlerClass = MediaHandler


class MediaHandler(Handler):
    def respond(self, head):
        parsed = urlsplit(self.path)
        route = parsed.path
        if route not in {PAGE_ROUTE, WAV_ROUTE, EVENT_ROUTE}:
            return super().respond(head)
        status, body, headers = 200, b"", {}
        span = None
        if route == PAGE_ROUTE:
            body = MEDIA_PAGE
            headers["Content-Type"] = "text/html; charset=utf-8"
        elif route == WAV_ROUTE:
            headers["Content-Type"] = "audio/wav"
            headers["Accept-Ranges"] = "bytes"
            try:
                span = parse_range(self.headers.get("Range"), len(TONE))
                if span:
                    start, end = span
                    status, body = 206, TONE[start:end + 1]
                    headers["Content-Range"] = f"bytes {start}-{end}/{len(TONE)}"
                else:
                    body = TONE
            except ValueError:
                status = 416
                headers["Content-Range"] = f"bytes */{len(TONE)}"
        else:
            event = None if head else parse_event(parsed.query)
            if event is None:
                status = 400
            else:
                status = 204
                self.server.record(route=EVENT_ROUTE, **event)
        self.server.record(route=route, method=self.command, status=status,
                           bytes_planned=len(body), byte_range=list(span) if span else None)
        sent = 0
        try:
            self.send_response(status)
            for key, value in headers.items():
                self.send_header(key, value)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            if not head:
                for i in range(0, len(body), 65536):
                    chunk = body[i:i + 65536]
                    self.wfile.write(chunk)
                    self.wfile.flush()
                    sent += len(chunk)
            self.server.record(route=route, method=self.command, status=status, sent=sent, completed=True)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError):
            self.server.record(route=route, method=self.command, status=status, sent=sent, completed=False)
        self.close_connection = True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--ready-file", type=Path)
    parser.add_argument("--log", type=Path)
    args = parser.parse_args()
    with MediaFixtureServer(args.port, args.log) as server:
        info = media_manifest(server.base_url)
        if args.ready_file:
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
