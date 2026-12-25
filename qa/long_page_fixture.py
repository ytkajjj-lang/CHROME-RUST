#!/usr/bin/env python3
"""Deterministic, loopback-only long-page/form/viewport regression fixture."""
import argparse
import json
import re
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from fixture_server import FixtureServer, Handler, manifest

ROUTES = {"/long-page-a": "a", "/long-page-b": "b"}
EVENT = "/long-page-state"
FIELDS = {"page", "which", "seq", "width", "height", "scroll", "mark", "visible", "trusted"}


def article(which):
    if which not in ROUTES.values():
        raise ValueError("fixture page identity")
    sections = "".join(f'<section id="section-{n}"><h2>Section {n:03}</h2><p>Local article: a controlled length, readable wrapping and stable vertical position. No remote resources.</p></section>' for n in range(160))
    return ('''<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Fixture Long ''' + which.upper() + '''</title>
<style>body{margin:0;color:#152435;background:#f4f6fb;font:18px system-ui}header{position:fixed;top:0;left:0;right:0;height:60px;background:#fff;border-bottom:1px solid #999;padding:8px;box-sizing:border-box;z-index:1}main{padding-top:76px;margin:0 12px}section{height:112px;overflow:hidden;border-bottom:1px solid #ccc;box-sizing:border-box}h2,p{margin:4px 0}input{width:125px}</style>
<header><label for="marker">Fixture form marker</label> <input id="marker" type="text" aria-label="Fixture A_OR_B form marker" autocomplete="off" value=""> <button id="go" type="button" aria-label="Scroll fixture article A_OR_B">Scroll fixture article</button></header><main>''' + sections + '''</main>
<script>
"use strict";
const which = "''' + which + '''";
const id = Array.from(crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,"0")).join("");
const field = document.getElementById("marker");
let seq=0, trusted=false;
function report(){
  if(document.visibilityState!=="visible") return;
  const mark=field.value==="fixture-mark-"+which?"set":field.value===""?"empty":"other";
  const state=new URLSearchParams({page:id,which,seq:String(++seq),width:String(Math.round(innerWidth*devicePixelRatio)),height:String(Math.round(innerHeight*devicePixelRatio)),scroll:String(Math.round(scrollY)),mark,visible:"1",trusted:String(Number(trusted))});
  fetch("/long-page-state?"+state,{cache:"no-store",keepalive:true}).catch(()=>{});
}
document.getElementById("go").addEventListener("click",event=>{
  trusted=event.isTrusted;
  if(trusted) window.scrollTo(0,document.getElementById(which==="a"?"section-70":"section-95").offsetTop-76);
  report();
});
field.addEventListener("input",report);
window.addEventListener("resize",report);
document.addEventListener("visibilitychange",report);
setInterval(report,1000);report();
</script></html>''').replace("A_OR_B", which.upper()).encode("utf-8")


def parse_event(query):
    try:
        fields = parse_qs(query, keep_blank_values=True, max_num_fields=len(FIELDS))
    except ValueError:
        return None
    if set(fields) != FIELDS or any(len(v) != 1 for v in fields.values()):
        return None
    v = {k: vals[0] for k, vals in fields.items()}
    if (not re.fullmatch(r"[a-f0-9]{32}", v["page"]) or v["which"] not in ROUTES.values()
            or v["mark"] not in {"set", "empty", "other"} or v["visible"] != "1" or v["trusted"] not in {"0", "1"}):
        return None
    nums = {}
    for key, lo, hi in [("seq", 1, 100000), ("width", 0, 16384), ("height", 0, 16384), ("scroll", 0, 30000)]:
        if not re.fullmatch(r"[0-9]{1,6}", v[key]) or not lo <= int(v[key]) <= hi:
            return None
        nums[key] = int(v[key])
    return {"page_id": v["page"], "which": v["which"], "mark": v["mark"], "trusted": v["trusted"] == "1", **nums}


class LongPageServer(FixtureServer):
    def __init__(self, port=0, log_path=None):
        super().__init__(port, log_path)
        self.RequestHandlerClass = LongPageHandler
        self.documents = {route: article(which) for route, which in ROUTES.items()}

    def info(self):
        info = manifest(self.base_url)
        info["long_page"] = {"a": self.base_url + "/long-page-a", "b": self.base_url + "/long-page-b", "event": EVENT}
        return info


class LongPageHandler(Handler):
    def respond(self, head):
        q = urlsplit(self.path)
        if q.path not in {*ROUTES, EVENT}:
            return super().respond(head)
        body, status, event = b"", 400, None
        if q.path in ROUTES and not q.query:
            body, status = self.server.documents[q.path], 200
        elif q.path == EVENT and not head:
            event = parse_event(q.query)
            if event is not None:
                status = 204
        sent = 0
        try:
            self.send_response(status)
            if q.path in ROUTES:
                self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            if not head:
                self.wfile.write(body)
                self.wfile.flush()
                sent = len(body)
            # Never log arbitrary queries/form content. Receipt only after response.
            self.server.record(route=q.path, method=self.command, status=status, sent=sent,
                               completed=True, **(event or {}))
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError):
            self.server.record(route=q.path, method=self.command, status=status, sent=sent, completed=False)
        self.close_connection = True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--ready-file", type=Path, required=True)
    parser.add_argument("--log", type=Path, required=True)
    args = parser.parse_args()
    root = args.ready_file.parent.resolve(strict=True)
    if not re.fullmatch(r"ChromeRust-QA-[a-f0-9]{32}", root.name) or args.log.parent.resolve(strict=True) != root:
        parser.error("requires the isolated smoke QA directory")
    with LongPageServer(args.port, args.log) as server:
        info = server.info()
        tmp = args.ready_file.with_suffix(".tmp")
        tmp.write_text(json.dumps(info, indent=2), encoding="utf-8")
        tmp.replace(args.ready_file)
        print(json.dumps(info), flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()
