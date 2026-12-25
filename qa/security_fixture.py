#!/usr/bin/env python3
"""Harmless loopback-only browser navigation-policy fixture.

Only an unregistered synthetic marker scheme and a nonexistent file URI under
the run's own temp directory are used. No OS handlers, programs, commands,
registry state, real file contents, remote network paths or external services.
"""
import argparse
import json
import re
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from fixture_server import FixtureServer, Handler, manifest, page

MARKER_URI = "chromerust-marker:ignored"
FILE_NAME = "never-created-security-marker.txt"
PAGE_ROUTE = "/security-proof"
EVENT_ROUTE = "/security-proof-event"
KINDS = {"ready", "marker", "file", "popup", "verify", "blob", "permission"}
FIELDS = {"page", "kind", "stage", "trusted", "activated"}


def marker_file_uri(directory):
    root = Path(directory).resolve(strict=True)
    file = root / FILE_NAME
    if not root.is_dir() or file.exists() or file.is_symlink():
        raise ValueError("security fixture file must be nonexistent")
    return file.as_uri()


def proof_page(file_uri):
    parsed = urlsplit(file_uri)
    if parsed.scheme != "file" or parsed.netloc or not parsed.path.endswith("/" + FILE_NAME) or parsed.query or parsed.fragment:
        raise ValueError("only the nonexistent local fixture path is allowed")
    # JSON string quoting is sufficient for our own path; also escape '<' so
    # a path in any supported temp directory cannot terminate the script tag.
    file_literal = json.dumps(file_uri).replace("<", "\\u003c")
    return page("Fixture Security", """
<p>Inert navigation policy check; no programs or external network access.</p>
<button type="button" id="marker">Test inert marker</button>
<button type="button" id="file">Test nonexistent file</button>
<button type="button" id="popup">Test inert popup</button>
<button type="button" id="verify">Verify fixture still open</button>
<button type="button" id="permission">Test local permission denial</button>
<button type="button" id="blob">Open neutral opaque document</button>
<script>
"use strict";
const marker = "chromerust-marker:ignored";
const missingFile = """ + file_literal + """;
const id = Array.from(crypto.getRandomValues(new Uint8Array(16)),
  b => b.toString(16).padStart(2, "0")).join("");
function emit(kind, stage, trusted, activated) {
  const params = new URLSearchParams({page:id, kind, stage,
    trusted:String(Number(trusted)), activated:String(Number(activated))});
  fetch("/security-proof-event?" + params, {cache:"no-store", keepalive:true}).catch(()=>{});
}
for (const kind of ["marker","file","popup","verify","blob","permission"]) {
  document.getElementById(kind).addEventListener("click", async event => {
    const trusted = !!event.isTrusted;
    const activated = !!navigator.userActivation.isActive;
    emit(kind, "attempt", trusted, activated);
    if (!trusted || !activated) return;
    if (kind === "permission") {
      // A local Notification permission prompt only. Do not send a notification,
      // access a device/location, or inspect any personal browser data.
      let denied = false;
      try { denied = (await Notification.requestPermission()) === "denied"; }
      catch (ignored) {}
      emit(kind, denied ? "denied" : "not-denied", trusted, activated);
      return;
    }
    try {
      if (kind === "marker") location.assign(marker);
      else if (kind === "file") location.assign(missingFile);
      else if (kind === "popup") window.open(marker, "_blank", "noopener");
      else if (kind === "blob") {
        const local = URL.createObjectURL(new Blob(["<!doctype html><title>Fixture Opaque</title><p>Neutral local renderer document</p>"], {type:"text/html"}));
        location.assign(local);
      }
    } catch (ignored) {}
    // This receipt proves the original document is still executing, not that
    // an arbitrary external application would be safe.
    setTimeout(() => emit(kind, "after", trusted, activated), 500);
  });
}
emit("ready","ready",false,false);
</script>""")


def parse_event(query):
    try:
        values = parse_qs(query, keep_blank_values=True, max_num_fields=len(FIELDS))
    except ValueError:
        return None
    if set(values) != FIELDS or any(len(v) != 1 for v in values.values()):
        return None
    v = {field: value[0] for field, value in values.items()}
    if not re.fullmatch(r"[a-f0-9]{32}", v["page"]) or v["kind"] not in KINDS:
        return None
    if v["trusted"] not in {"0", "1"} or v["activated"] not in {"0", "1"}:
        return None
    if v["kind"] == "ready":
        if v["stage"] != "ready" or v["trusted"] != "0" or v["activated"] != "0":
            return None
    elif v["kind"] == "permission":
        if v["stage"] not in {"attempt", "denied", "not-denied"} or v["trusted"] != "1" or v["activated"] != "1":
            return None
    elif v["stage"] not in {"attempt", "after"}:
        return None
    return {"page_id": v["page"], "kind": v["kind"], "stage": v["stage"],
            "trusted": v["trusted"] == "1", "activated": v["activated"] == "1"}


class SecurityFixtureServer(FixtureServer):
    def __init__(self, directory, port=0, log_path=None):
        self.marker_file = marker_file_uri(directory)
        self.document = proof_page(self.marker_file)
        super().__init__(port, log_path)
        self.RequestHandlerClass = SecurityHandler

    def info(self):
        result = manifest(self.base_url)
        result["security_proof"] = {"page_url": self.base_url + PAGE_ROUTE,
                                    "marker_uri": MARKER_URI,
                                    "file_uri": self.marker_file,
                                    "event_route": EVENT_ROUTE}
        return result


class SecurityHandler(Handler):
    def respond(self, head):
        parsed = urlsplit(self.path)
        if parsed.path not in {PAGE_ROUTE, EVENT_ROUTE}:
            return super().respond(head)
        body, status = b"", 400
        if parsed.path == PAGE_ROUTE and not parsed.query:
            body, status = self.server.document, 200
        elif parsed.path == EVENT_ROUTE and not head:
            event = parse_event(parsed.query)
            if event is not None:
                self.server.record(route=EVENT_ROUTE, **event)
                status = 204
        self.server.record(route=parsed.path, method=self.command, status=status,
                           bytes_planned=len(body))
        sent = 0
        try:
            self.send_response(status)
            if parsed.path == PAGE_ROUTE:
                self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            if not head:
                self.wfile.write(body)
                self.wfile.flush()
                sent = len(body)
            self.server.record(route=parsed.path, method=self.command, status=status,
                               sent=sent, completed=True)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError):
            self.server.record(route=parsed.path, method=self.command, status=status,
                               sent=sent, completed=False)
        self.close_connection = True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--ready-file", type=Path, required=True)
    parser.add_argument("--log", type=Path, required=True)
    args = parser.parse_args()
    root = args.ready_file.parent.resolve(strict=True)
    if not re.fullmatch(r"ChromeRust-QA-[a-f0-9]{32}", root.name):
        parser.error("security fixture requires the owned smoke QA directory")
    if args.log.parent.resolve(strict=True) != root:
        parser.error("expected log within the same QA directory")
    with SecurityFixtureServer(root, args.port, args.log) as server:
        info = server.info()
        tmp = args.ready_file.with_suffix(".tmp")
        tmp.write_text(json.dumps(info, indent=2), encoding="utf-8")
        tmp.replace(args.ready_file)
        print(json.dumps(info), flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
