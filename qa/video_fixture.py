#!/usr/bin/env python3
"""Pinned silent VP9 baseline or HD/4K VP9+AV1 matrix, loopback only."""
import argparse
import hashlib
import json
import re
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from fixture_server import FixtureServer, Handler, parse_range

WIDTH, HEIGHT, FPS, DURATION = 1280, 720, 30, 15
PAGE, VIDEO, EVENT = "/video-proof", "/video-proof.webm", "/video-proof-event"
STREAMS = ("a", "b")
FIELDS = {"page", "seq", "kind", "seconds", "media", "width", "height",
          "presented", "total", "dropped", "paused", "hidden"}
EVENTS = {"ready", "playing", "frame", "ended", "error"}
MATRIX_FIELDS = FIELDS | {"support", "error_code"}
MARKUP = b"""<!doctype html><meta charset="utf-8"><title>Fixture VP9 Video</title>
<h1>Local synthetic 720p VP9 video</h1>
<p>Silent, muted playback under ordinary browser policy. No remote media.</p>
<video id="v" width="640" height="360" muted autoplay playsinline></video>
<output id="meter"></output>
<script>
"use strict";
const v = document.getElementById("v");
const pageId = Array.from(crypto.getRandomValues(new Uint8Array(16)),
  b => b.toString(16).padStart(2, "0")).join("");
let seq = 0, last = -1, presented = 0, media = 0;
function send(kind) {
  const q = v.getVideoPlaybackQuality ? v.getVideoPlaybackQuality() : null;
  const params = new URLSearchParams({
    page: pageId, seq: String(++seq), kind: kind,
    seconds: v.currentTime.toFixed(3), media: media.toFixed(3),
    width: String(v.videoWidth), height: String(v.videoHeight), presented: String(presented),
    total: String(q ? q.totalVideoFrames : 0), dropped: String(q ? q.droppedVideoFrames : 0),
    paused: String(Number(v.paused)), hidden: String(Number(document.hidden))
  });
  fetch("/video-proof-event?" + params, {cache:"no-store"}).catch(() => {});
}
function frame(now, m) {
  presented = m.presentedFrames; media = m.mediaTime;
  if (media-last >= .75) {
    last = media; send("frame");
    document.getElementById("meter").textContent = "Presented frames: " + presented;
  }
  v.requestVideoFrameCallback(frame);
}
for (const kind of ["playing","ended","error"]) v.addEventListener(kind, () => send(kind));
send("ready");
if (!v.requestVideoFrameCallback || !v.getVideoPlaybackQuality) {
  send("error");
} else {
  v.requestVideoFrameCallback(frame);
  v.src = "/video-proof.webm";
  // Ordinary muted, user-visible autoplay is allowed by the engine's own policy.
  // Never force an activation, alter permissions or relax autoplay policy.
  v.play().catch(() => send("error"));
}
</script>"""


# Original synthetic testsrc streams generated once and pinned in this repo.
# Runtime QA on Windows does not require FFmpeg or access any external media.
PINNED = {
    "a": (855302, "d4d3c481ca01f5a89513c06f8e9b360a5aaae263e2ec8f388ebd190a28e698f7"),
    "b": (862621, "d252110402e89e9fe0fce3538b24eee5fc3707eafbfdbd93d5325204334f721d"),
}


# Deliberately low-complexity moving originals, not a workload representative
# of streaming sites. Each source is full intrinsic 30 fps, 8-bit 4:2:0.
# tuple = (codec, width, height, title, size in bytes, SHA-256)
MATRIX = {
    "vp9-1080p": ("VP9", 1920, 1080, "Fixture VP9 1080p", 37908, "c6bd2e6916dcc29d971ed8334c283f717013c5d44772af8e28c7a3c3d49f55b1"),
    "vp9-2160p": ("VP9", 3840, 2160, "Fixture VP9 2160p", 65064, "2d554aa58fd8425bcbb2471bb344c79ea6b7cf7bd7b58ad42de7d4fb94256d1f"),
    "av1-1080p": ("AV1", 1920, 1080, "Fixture AV1 1080p", 46495, "2cee6ee9687fb7fb9604b1c530e1b2f816a33990fa942922e827dc20c8740651"),
    "av1-2160p": ("AV1", 3840, 2160, "Fixture AV1 2160p", 32830, "f125b083e0509b40a48894be71d6f0b1c69b0f094c7a1237972162815f365365"),
}


def matrix_markup(spec):
    codec, width, height, title, _, _ = spec
    # Loop only our matrix fixture so we can test genuine return-to-tab even
    # when software-only decoding and the second clip take longer than 15 s.
    # No seek, forced activation or permissions changes to the browser.
    kind = "vp9" if codec == "VP9" else "av01"
    support = (f"const support = v.canPlayType('video/webm; codecs=\"{kind}\"') || 'no';\nlet seq = 0").encode()
    return (MARKUP.replace(b"Fixture VP9 Video", title.encode())
            .replace(b"720p VP9", f"{width}x{height} {codec}".encode())
            .replace(b"muted autoplay playsinline", b"muted autoplay playsinline loop")
            .replace(b"let seq = 0", support)
            .replace(b"hidden: String(Number(document.hidden))", b"hidden: String(Number(document.hidden)), support: support, error_code: String(v.error ? v.error.code : 0)")
            .replace(b"if (media-last >= .75)", b"if (media < last) last = -1;\n  if (media-last >= .75)"))


def load_video_fixtures(matrix=False):
    root = Path(__file__).resolve().parent / "fixtures"
    videos = {}
    pins = {k: (v[4], v[5]) for k, v in MATRIX.items()} if matrix else PINNED
    for key, (expected_size, expected_hash) in pins.items():
        name = f"video-{'matrix' if matrix else 'proof'}-{key}.webm"
        path = root / name
        if not path.is_file() or path.is_symlink() or path.stat().st_size != expected_size:
            raise RuntimeError(f"Pinned synthetic video fixture missing or changed: {name}")
        data = path.read_bytes()
        if not data.startswith(b"\x1a\x45\xdf\xa3") or hashlib.sha256(data).hexdigest() != expected_hash:
            raise RuntimeError(f"Pinned synthetic video fixture SHA-256 mismatch: {name}")
        videos[key] = data
    if len(set(videos.values())) != len(videos):
        raise RuntimeError("Expected distinct synthetic video streams")
    return videos


def parse_event(query, spec=None):
    fields = MATRIX_FIELDS if spec else FIELDS
    width, height = (spec[1], spec[2]) if spec else (WIDTH, HEIGHT)
    try:
        values = parse_qs(query, keep_blank_values=True, max_num_fields=len(fields))
    except ValueError:
        return None
    if set(values) != fields or any(len(v) != 1 for v in values.values()):
        return None
    v = {field: value[0] for field, value in values.items()}
    if not re.fullmatch(r"[a-f0-9]{32}", v["page"]) or v["kind"] not in EVENTS:
        return None
    for field in ("seq", "width", "height", "presented", "total", "dropped"):
        if not re.fullmatch(r"(?:0|[1-9][0-9]{0,5})", v[field]):
            return None
    if not 1 <= int(v["seq"]) <= 1000:
        return None
    for field in ("seconds", "media"):
        if not re.fullmatch(r"[0-9]{1,2}\.[0-9]{3}", v[field]) or not 0 <= float(v[field]) <= DURATION + .1:
            return None
    if any(v[k] not in {"0", "1"} for k in ("paused", "hidden")):
        return None
    if int(v["dropped"]) > int(v["total"]):
        return None
    if v["kind"] == "frame" and (int(v["width"]) != width or int(v["height"]) != height
                                    or int(v["presented"]) < 1 or int(v["total"]) < 1):
        return None
    capability = {}
    if spec:
        if v["support"] not in {"no", "maybe", "probably"} or v["error_code"] not in {"0", "1", "2", "3", "4"}:
            return None
        if v["kind"] == "frame" and v["error_code"] != "0":
            return None
        capability = {"codec_support": v["support"], "media_error_code": int(v["error_code"])}
    return {"page_id": v["page"], "event": v["kind"], "sequence": int(v["seq"]), **capability,
            **{k: int(v[k]) for k in ("width", "height", "presented", "total", "dropped")},
            **{k: float(v[k]) for k in ("seconds", "media")},
            **{k: v[k] == "1" for k in ("paused", "hidden")}}


class VideoServer(FixtureServer):
    def __init__(self, videos, log_path, matrix=False):
        super().__init__(0, log_path)
        self.videos = videos
        self.specs = MATRIX if matrix else {}
        self.RequestHandlerClass = VideoHandler


class VideoHandler(Handler):
    def respond(self, head):
        parsed = urlsplit(self.path)
        route = parsed.path
        body, headers, status = b"", {}, 404
        span = None
        stream = next((name for name in self.server.videos if route in {
            PAGE + "/" + name, VIDEO + "/" + name, EVENT + "/" + name}), None)
        if stream and route == PAGE + "/" + stream and not parsed.query:
            status = 200
            markup = matrix_markup(self.server.specs[stream]) if self.server.specs else MARKUP
            body = markup.replace(VIDEO.encode(), (VIDEO + "/" + stream).encode()).replace(
                EVENT.encode(), (EVENT + "/" + stream).encode())
            headers["Content-Type"] = "text/html; charset=utf-8"
        elif stream and route == VIDEO + "/" + stream and not parsed.query:
            video = self.server.videos[stream]
            headers.update({"Content-Type": "video/webm", "Accept-Ranges": "bytes"})
            try:
                span = parse_range(self.headers.get("Range"), len(video))
                if span:
                    start, end = span
                    status, body = 206, video[start:end+1]
                    headers["Content-Range"] = f"bytes {start}-{end}/{len(video)}"
                else:
                    status, body = 200, video
            except ValueError:
                status = 416
                headers["Content-Range"] = f"bytes */{len(video)}"
        elif stream and route == EVENT + "/" + stream:
            event = None if head else parse_event(parsed.query, self.server.specs.get(stream))
            status = 204 if event else 400
            if event:
                self.server.record(route=route, stream=stream, **event)
        else:
            route = "/unknown"
        request_id = self.server.next_request_id()
        self.server.record(route=route, method=self.command, status=status,
                           request_id=request_id, phase="start", planned=len(body))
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
                    self.wfile.write(body[i:i+65536])
                self.wfile.flush()
            self.server.record(route=route, method=self.command, status=status, request_id=request_id, phase="finish", completed=True)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError):
            self.server.record(route=route, method=self.command, status=status, request_id=request_id, phase="finish", completed=False)
        self.close_connection = True


def ready(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data), encoding="utf-8")
    tmp.replace(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ready-file", type=Path, required=True)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--matrix", action="store_true", help="Pinned 1080p/2160p VP9+AV1 instead of the legacy 720p pair")
    args = parser.parse_args()
    videos = load_video_fixtures(args.matrix)
    with VideoServer(videos, args.log, args.matrix) as server:
        streams = {}
        for key, data in videos.items():
            streams[key] = {"page": server.base_url + PAGE + "/" + key,
                            "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
            if args.matrix:
                codec, width, height, title, _, _ = MATRIX[key]
                streams[key].update(codec=codec, width=width, height=height, title=title)
        manifest = {"result": "READY", "base_url": server.base_url, "fps": FPS,
                    "duration": DURATION, "silent": True, "streams": streams}
        if args.matrix:
            manifest.update(suite="matrix", codec="VP9+AV1", loop=True)
        else:
            manifest.update(codec="VP9", width=WIDTH, height=HEIGHT)
        ready(args.ready_file, manifest)
        server.serve_forever()


if __name__ == "__main__":
    main()
