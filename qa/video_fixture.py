#!/usr/bin/env python3
"""Local synthetic silent VP9 playback proof. No remote URLs or autoplay overrides."""
import argparse
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from fixture_server import FixtureServer, Handler, parse_range

WIDTH, HEIGHT, FPS, DURATION = 1280, 720, 30, 15
PAGE, VIDEO, EVENT = "/video-proof", "/video-proof.webm", "/video-proof-event"
STREAMS = ("a", "b")
FIELDS = {"page", "seq", "kind", "seconds", "media", "width", "height",
          "presented", "total", "dropped", "paused", "hidden"}
EVENTS = {"ready", "playing", "frame", "ended", "error"}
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


def make_video():
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        return None, "ffmpeg not preinstalled"
    encoders = subprocess.run([ffmpeg, "-hide_banner", "-encoders"],
                              capture_output=True, timeout=15, check=True).stdout
    if not re.search(rb"(?m)^\s*V\S*\s+libvpx-vp9\s", encoders):
        return None, "preinstalled ffmpeg has no libvpx-vp9 encoder"
    videos = {}
    with tempfile.TemporaryDirectory(prefix="ChromeRust-Video-") as tmp:
        for stream in STREAMS:
            target = Path(tmp) / (stream + ".webm")
            filters = [] if stream == "a" else ["-vf", "hflip"]
            subprocess.run([ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error",
                            "-f", "lavfi", "-i", f"testsrc2=size={WIDTH}x{HEIGHT}:rate={FPS}",
                            *filters, "-t", str(DURATION), "-an", "-c:v", "libvpx-vp9",
                            "-pix_fmt", "yuv420p", "-b:v", "1200k", "-deadline", "realtime",
                            "-cpu-used", "6", "-threads", "2", str(target)],
                           capture_output=True, timeout=60, check=True)
            if not 1024 < target.stat().st_size <= 16 * 1024 * 1024:
                raise RuntimeError("Unexpected synthetic video size")
            video = target.read_bytes()
            if not video.startswith(b"\x1a\x45\xdf\xa3"):
                raise RuntimeError("Synthetic video is not WebM/EBML")
            videos[stream] = video
    if videos["a"] == videos["b"]:
        raise RuntimeError("Synthetic streams must be distinct")
    return videos, None


def parse_event(query):
    try:
        values = parse_qs(query, keep_blank_values=True, max_num_fields=len(FIELDS))
    except ValueError:
        return None
    if set(values) != FIELDS or any(len(v) != 1 for v in values.values()):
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
    if v["kind"] == "frame" and (int(v["width"]) != WIDTH or int(v["height"]) != HEIGHT
                                    or int(v["presented"]) < 1 or int(v["total"]) < 1):
        return None
    return {"page_id": v["page"], "event": v["kind"], "sequence": int(v["seq"]),
            **{k: int(v[k]) for k in ("width", "height", "presented", "total", "dropped")},
            **{k: float(v[k]) for k in ("seconds", "media")},
            **{k: v[k] == "1" for k in ("paused", "hidden")}}


class VideoServer(FixtureServer):
    def __init__(self, videos, log_path):
        super().__init__(0, log_path)
        self.videos = videos
        self.RequestHandlerClass = VideoHandler


class VideoHandler(Handler):
    def respond(self, head):
        parsed = urlsplit(self.path)
        route = parsed.path
        body, headers, status = b"", {}, 404
        span = None
        stream = next((name for name in STREAMS if route in {
            PAGE + "/" + name, VIDEO + "/" + name, EVENT + "/" + name}), None)
        if stream and route == PAGE + "/" + stream and not parsed.query:
            status = 200
            body = MARKUP.replace(VIDEO.encode(), (VIDEO + "/" + stream).encode()).replace(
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
            event = None if head else parse_event(parsed.query)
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
    args = parser.parse_args()
    videos, reason = make_video()
    if reason:
        ready(args.ready_file, {"result": "SKIP", "reason": reason})
        return
    with VideoServer(videos, args.log) as server:
        ready(args.ready_file, {"result": "READY", "base_url": server.base_url,
              "codec": "VP9", "width": WIDTH, "height": HEIGHT, "fps": FPS,
              "duration": DURATION, "silent": True, "streams": {
                  key: {"page": server.base_url + PAGE + "/" + key,
                        "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
                  for key, data in videos.items()}})
        server.serve_forever()


if __name__ == "__main__":
    main()
