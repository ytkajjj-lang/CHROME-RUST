"""Linux-only black-box smoke: drive the actual Views window via X11. No JS bridge."""
import argparse
import collections
import http.server
import json
import os
import re
from pathlib import Path
import signal
import shutil
import ssl
import struct
import subprocess
import tempfile
import threading
import time
import urllib.parse
import uuid

ap=argparse.ArgumentParser()
ap.add_argument("binary",type=Path)
ap.add_argument("--evidence",required=True,type=Path)
a=ap.parse_args()
binary=a.binary.resolve(strict=True)
a.evidence.mkdir(exist_ok=True,parents=True)
if os.geteuid()==0 or not os.environ.get("DISPLAY"):
    raise SystemExit("need a non-root session with its own X11 display")
token=uuid.uuid4().hex
requests=collections.Counter()
received=threading.Lock()
class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self,*_): pass
    def do_GET(self):
        path=urllib.parse.urlsplit(self.path).path
        with received: requests[path]+=1
        if path=="/redirect":
            self.send_response(302);self.send_header("Location","/one");self.end_headers();return
        if path in ("/one","/two","/guard","/invalid","/opaque","/churn"):
            label=path[1:]
            body=(f"<!doctype html><title>Fixture {label}</title><main id='page' style='font: bold 28px sans-serif; margin:48px; width:240px; padding:12px; background:#1A4779; color:#fff'>{label}</main>"
                  f"<script>if(document.getElementById('page').textContent==='{label}')fetch('/rendered/{label}/{token}')</script>").encode()
            if label=="one":
                # Only test-specific, trusted F9 or Ctrl+L. Never collect
                # arbitrary input or text; the fixture is loopback-only.
                body+=("<script>document.addEventListener('click',e=>{if(e.isTrusted)fetch('/rendered/page-gesture/"+token+"')});"
                       "document.addEventListener('keydown',e=>{if(!e.isTrusted)return;"
                       "if(e.code==='F9')fetch('/rendered/key-probe/"+token+"');"
                       "if(e.ctrlKey&&e.code==='KeyL')fetch('/rendered/shortcut-leaked/"+token+"')});</script>").encode()
            if label=="churn":
                # Ordinary renderer title callbacks on the same live tab,
                # including duplicates. The native tab controls must survive.
                body+=("<script>setTimeout(()=>{let n=0;const t=setInterval(()=>{"
                       "document.title='Fixture churn '+Math.floor(n/2);"
                       "if(++n===32){clearInterval(t);fetch('/rendered/churn-done/"+token+"');}},80);},500)</script>").encode()
            if label=="guard":
                body+=("<script>document.addEventListener('click',()=>{window.onbeforeunload=e=>{e.preventDefault();e.returnValue='';};fetch('/rendered/gesture/"+token+"');},{once:true})</script>").encode()
            if label=="opaque":
                blob=f"<title>OPAQUE_{token}</title><script>fetch('http://127.0.0.1:{self.server.server_address[1]}/rendered/transient/{token}')</script>"
                js="document.addEventListener('click',()=>location.href=URL.createObjectURL(new Blob(["+json.dumps(blob).replace("</script>","<\\/script>")+"],{type:'text/html'})),{once:true})"
                body+=("<script>"+js+"</script>").encode()
        elif path.startswith("/rendered/"): body=b"ok"
        else: self.send_error(404);return
        self.send_response(200);self.send_header("Content-Type","text/html");self.send_header("Cache-Control","no-store")
        self.send_header("Content-Length",str(len(body)));self.end_headers();self.wfile.write(body)
def wait(fn,msg,timeout=25):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        val=fn()
        if val:return val
        time.sleep(.10)
    raise RuntimeError(msg)
def capture(*args,check=True):
    return subprocess.run(args,capture_output=True,text=True,check=check,timeout=8).stdout.strip()
def parse_client_geometry(raw):
    labels=("Absolute upper-left X","Absolute upper-left Y","Width","Height")
    values=[]
    for label in labels:
        match=re.search(r"^\s*"+re.escape(label)+r":\s*(-?\d+)\s*$",raw,re.M)
        if not match:
            raise RuntimeError("xwininfo omitted "+label)
        values.append(int(match.group(1)))
    return tuple(values)
def rect_inside(inner,outer):
    x,y,w,h=inner
    ox,oy,ow,oh=outer
    return w>0 and h>0 and ow>0 and oh>0 and ox<=x and oy<=y and x+w<=ox+ow and y+h<=oy+oh
def xwd_rgb(image,x,y):
    # Xvfb uses a 24-bit TrueColor visual. XWD's 25-field header is big
    # endian; pixel byte order, stride and color-table length are explicit.
    # Reject unexpected formats rather than guessing that a page is painted.
    if len(image)<100:raise ValueError("truncated XWD header")
    h=struct.unpack(">25I",image[:100])
    if not (h[1]==7 and h[2]==2 and h[3]==24 and h[11] in (24,32)
            and h[7] in (0,1) and h[14:17]==(0xff0000,0xff00,0xff)
            and 100<=h[0]<=len(image) and h[20:22]==h[4:6]):
        raise ValueError("unexpected XWD pixel format")
    if not (0<=x<h[4] and 0<=y<h[5]):raise ValueError("pixel outside owned XWD viewport")
    size=h[11]//8
    offset=h[0]+12*h[19]+y*h[12]+x*size
    if h[12]<h[4]*size or offset+size>len(image):raise ValueError("truncated XWD pixels")
    pixel=int.from_bytes(image[offset:offset+size],"little" if h[7]==0 else "big")
    return ((pixel>>16)&255,(pixel>>8)&255,pixel&255)
def children(pid):
    todo=[pid];found=set()
    while todo:
        p=todo.pop()
        try:
            for task in Path(f"/proc/{p}/task").iterdir():
                for word in (task/"children").read_text().split():
                    child=int(word)
                    if child not in found:
                        found.add(child);todo.append(child)
        except (FileNotFoundError,PermissionError,ProcessLookupError):pass
    return found
def fields(pid):
    return dict(line.split(":",1) for line in Path(f"/proc/{pid}/status").read_text().splitlines() if ":" in line)
def process_role(pid):
    argv=Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    comm=Path(f"/proc/{pid}/comm").read_text().strip()
    # Forked zygote children may retain the zygote argv in procfs. The pinned
    # Chromium 158.0.8127.108 renderer_main.cc:202 names its own main thread
    # CrRendererMain. Require this exact engine marker or renderer argv, and
    # still require the real kernel seccomp/NoNewPrivs checks below.
    renderer=b"--type=renderer" in argv or comm=="CrRendererMain"
    if not renderer:
        # Some native thread names are visible via task/comm, even when a
        # forked zygote child retains the original process name.
        for task in Path(f"/proc/{pid}/task").iterdir():
            try:
                if (task/"comm").read_text().strip()=="CrRendererMain":
                    renderer=True
                    comm="CrRendererMain"
                    break
            except (FileNotFoundError,PermissionError,ProcessLookupError):pass
    return argv,comm,renderer
def renderer_contexts(log):
    # Only an exact, native CEF RenderProcessHandler event for a main-frame
    # V8 context is eligible; page JavaScript never produces this marker.
    latest={}
    for pid,browser in re.findall(r"^preview-renderer-context pid=(\d+) browser=(\d+)$",log,re.M):
        if int(pid)>0 and int(browser)>0:
            latest[int(browser)]=int(pid)
    return latest
def unique_renderer_mapping(contexts,descendants):
    if not contexts:return None
    mapped={}
    for browser,ns_pid in contexts.items():
        matches=[]
        for host_pid,status in descendants.items():
            try:ids=tuple(map(int,status["NSpid"].split()))
            except (KeyError,ValueError):continue
            if ids and ids[0]==host_pid and ids[-1]==ns_pid:
                matches.append((host_pid,ids))
        # Never choose arbitrarily between identical inner PIDs in distinct
        # namespaces, or between a vanished context and another OS process.
        if len(matches)!=1:return None
        host_pid,ids=matches[0]
        if host_pid not in mapped:
            mapped[host_pid]={"nspid":ids,"browsers":[]}
        mapped[host_pid]["browsers"].append(browser)
    return mapped
def sandbox_status(root,contexts):
    descendants={}
    for p in children(root):
        try:descendants[p]=fields(p)
        except (FileNotFoundError,PermissionError,ProcessLookupError):continue
    mapping=unique_renderer_mapping(contexts,descendants)
    if mapping is None:return None
    broker=fields(root)
    verified=[]
    for p,identity in mapping.items():
        try:
            cmd=Path(f"/proc/{p}/cmdline").read_bytes().split(b"\0")
            status=descendants[p]
            if b"--no-sandbox" in cmd:raise RuntimeError("unsandboxed renderer switch")
            added=int(status["Seccomp_filters"])>int(broker["Seccomp_filters"])
            if int(status["Seccomp"])!=2 or int(status["NoNewPrivs"])!=1 or not added:
                return None
            verified.append({"renderer_identity":"CEF native main-frame context + unique descendant NSpid",
                             "host_pid":p,"nspid":identity["nspid"],"browser_ids":identity["browsers"],
                             "renderer_seccomp":2,"renderer_no_new_privs":1,
                             "renderer_filters":int(status["Seccomp_filters"]),"browser_filters":int(broker["Seccomp_filters"])})
        except (FileNotFoundError,PermissionError,ProcessLookupError,KeyError,ValueError):return None
    return {"verified_renderers":verified} if verified else None

result={"target":"Linux x86_64/X11","binary":binary.name,"passed":[],
        "shortcut_passed":[],"shortcut_failures":{},"required_gate_failures":[],"mouse_fallbacks":[]}
with tempfile.TemporaryDirectory(prefix="chrome-rust-native-") as tmp:
    root=Path(tmp); runtime=root/"runtime"; runtime.mkdir(mode=0o700)
    # Whitelist only X11, locale and executable lookup from the caller.
    # No inherited session bus, proxy credentials, CEF_PATH, LD_LIBRARY_PATH,
    # preload, user browser, personal profile or host XDG runtime state.
    env={k:os.environ[k] for k in ("DISPLAY","XAUTHORITY","PATH","LANG","LC_ALL","TZ") if k in os.environ}
    env.update(XDG_DATA_HOME=str(root/"data"),XDG_CACHE_HOME=str(root/"cache"),
               XDG_CONFIG_HOME=str(root/"config"),XDG_RUNTIME_DIR=str(runtime),HOME=tmp,
               CHROME_RUST_PREVIEW_TRACE="1",CHROME_RUST_PREVIEW_TRACE_SHORTCUT_PROBE="1")
    plain=http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture)
    https=http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture)
    subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-nodes","-keyout",str(root/"key.pem"),"-out",str(root/"cert.pem"),"-days","1","-subj","/CN=localhost","-addext","subjectAltName=IP:127.0.0.1"],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER);ctx.load_cert_chain(root/"cert.pem",root/"key.pem")
    https.socket=ctx.wrap_socket(https.socket,server_side=True)
    for server in (plain,https):threading.Thread(target=server.serve_forever,daemon=True).start()
    base="http://127.0.0.1:"+str(plain.server_address[1])
    proc=None;log=None;wid=None;log_offset=0
    def current_log():
        with (a.evidence/"browser.log").open("rb") as source:
            source.seek(log_offset)
            return source.read().decode(errors="replace")
    def trace_count(event):
        try:return (a.evidence/"browser.log").read_text(errors="replace").count("preview-event "+event+"\n")
        except FileNotFoundError:return 0
    def start():
        global proc,log,wid,log_offset
        log=(a.evidence/"browser.log").open("a")
        log_offset=(a.evidence/"browser.log").stat().st_size
        before=trace_count("browser-created")
        activation_before=trace_count("window-activated")
        proc=subprocess.Popen([str(binary)],cwd=tmp,env=env,stdout=log,stderr=log,start_new_session=True)
        def window():
            if proc.poll() is not None: raise RuntimeError(f"browser exited early: {proc.returncode}")
            # Dedicated test display; constrain to this shell's real window.
            ids=capture("xdotool","search","--onlyvisible","--name","Chrome-Rust.*Linux preview",check=False).splitlines()
            return ids[-1] if ids else None
        wid=wait(window,"no native preview window")
        wm=shutil.which("xprop") and "window id #" in capture("xprop","-root","_NET_SUPPORTING_WM_CHECK",check=False)
        if wm:
            capture("xdotool","windowactivate","--sync",wid)
            wait(lambda:capture("xdotool","getactivewindow",check=False)==wid,"window manager did not activate owned window")
            wait(lambda:trace_count("window-activated")>activation_before,"CEF did not observe native window manager activation")
        else:
            capture("xdotool","windowfocus","--sync",wid)
        wait(lambda:trace_count("browser-created")>before,"native window mapped but first BrowserView never completed creation")
    def key(seq):capture("xdotool","key","--clearmodifiers",seq)
    def client_rect():
        raw=subprocess.run(["xwininfo","-id",wid],capture_output=True,text=True,
                           check=True,timeout=8,env={**os.environ,"LC_ALL":"C"}).stdout
        return parse_client_geometry(raw)
    def pointer_position():
        raw=capture("xdotool","getmouselocation","--shell")
        coords=dict(v.split("=",1) for v in raw.splitlines() if "=" in v)
        return int(coords["X"]),int(coords["Y"])
    def real_click(x,y):
        # xdotool --sync waits for a movement event, which never comes if
        # a restored page has the same center as the previous page. Move
        # only when needed and independently query the actual X11 pointer
        # position before sending a fresh real button press every time.
        target=(x,y)
        if pointer_position()!=target:
            capture("xdotool","mousemove",str(x),str(y))
            wait(lambda:pointer_position()==target,"X11 pointer did not move to checked target",4)
        assert pointer_position()==target,"X11 pointer left checked target before click"
        capture("xdotool","click","1")
    def click_local(rect):
        ox,oy,ow,oh=client_rect()
        x,y,w,h=rect
        absolute=(ox+x,oy+y,w,h)
        assert rect_inside(absolute,(ox,oy,ow,oh)),f"native control outside owned client: {rect}"
        real_click(ox+x+w//2,oy+y+h//2)
    def controls():
        bounds={}
        for line in current_log().splitlines():
            if line=="preview-event tabs-reset":
                bounds={k:v for k,v in bounds.items() if k[0] not in (0,10,11)}
            m=re.fullmatch(r"preview-control-bounds (\d+) (\d+) (-?\d+) (-?\d+) (\d+) (\d+)",line)
            if m:
                cmd,tab,x,y,w,h=map(int,m.groups())
                bounds[(cmd,tab)]=(x,y,w,h)
        return bounds
    def click_button(command):
        rect=wait(lambda:controls().get((command,0)),f"missing laid-out native button {command}",8)
        click_local(rect)
    def side_controls():
        bounds={}
        for line in current_log().splitlines():
            if line in ("preview-event sidebar-reset","preview-event sidebar-closed"):
                bounds.clear()
            m=re.fullmatch(r"preview-sidebar-bounds (\d+) (\d+) (-?\d+) (-?\d+) (\d+) (\d+)",line)
            if m:
                cmd,arg,x,y,w,h=map(int,m.groups())
                bounds[(cmd,arg)]=(x,y,w,h)
        return bounds
    def click_side(command,arg=0):
        def rect():
            r=side_controls().get((command,arg))
            return r if r and rect_inside(r,client_rect()) else None
        x,y,w,h=wait(rect,f"missing or clipped native sidebar control {command}/{arg}",8)
        real_click(x+w//2,y+h//2)
    def open_side_fallback(command,control=None):
        expected=control or {14:18,15:32,16:26}[command]
        if not side_controls():
            click_button(13)
            wait(lambda:side_controls(),"native Menu did not open")
        if (expected,0) not in side_controls():
            click_side(command)
    def open_side(command,combo,control):
        before=trace_count("sidebar-rendered")
        drive(combo,lambda:trace_count("sidebar-rendered")>before and (control,0) in side_controls(),
              lambda:open_side_fallback(command,control),"native sidebar section")
    def close_side():
        before=trace_count("sidebar-closed")
        click_side(17)
        wait(lambda:trace_count("sidebar-closed")>before,"native sidebar did not close")
    def click_tab(index):
        def rect():
            tabs=sorted((r for (cmd,tab),r in controls().items() if cmd==0 and tab),key=lambda r:r[0])
            return tabs[index-1] if len(tabs)>=index else None
        click_local(wait(rect,f"missing laid-out native tab {index}",8))
    def page_rect():
        rows=re.findall(r"^preview-page-bounds (\d+) (-?\d+) (-?\d+) (\d+) (\d+) drawn=1 focusable=\d+ focus=\d+$",current_log(),re.M)
        return tuple(map(int,rows[-1][1:])) if rows else None
    def click_page(evidence=None):
        area=wait(page_rect,"BrowserView has no positively sized drawn native area",8)
        x,y,w,h=area
        ox,oy,ow,oh=client_rect()
        assert rect_inside((ox+x,oy+y,w,h),(ox,oy,ow,oh)),"BrowserView outside actual X11 client"
        assert w>240 and h>110,"BrowserView too small to display fixture's test marker"
        # Main DOM/JS and title can finish before the compositor presents.
        # Wait for the own fixture's visible CSS fill at its known in-page
        # position, not a sleep, injected address, or browser debugging hook.
        # Sample the solid part of the marker away from text/edges.
        def painted():
            shot=subprocess.run(["xwd","-id",wid,"-screen","-silent"],capture_output=True,check=True,timeout=8).stdout
            if xwd_rgb(shot,x+220,y+70)!=(26,71,121):
                return False
            if evidence:
                (a.evidence/evidence).write_bytes(shot)
            return True
        wait(painted,"fixture JavaScript completed but its own visible XWD color marker was not painted",12)
        result["painted_fixture_clicks"]=result.get("painted_fixture_clicks",0)+1
        click_local(area)
    def home_color(expected,evidence=None):
        # Check the real generated local home background near the viewport
        # edge, away from text. No external search request or DOM test bridge.
        area=wait(page_rect,"home has no drawn native area",8)
        x,y,w,h=area
        ox,oy,ow,oh=client_rect()
        assert rect_inside((ox+x,oy+y,w,h),(ox,oy,ow,oh))
        def actual():
            shot=subprocess.run(["xwd","-id",wid,"-screen","-silent"],capture_output=True,check=True,timeout=8).stdout
            if xwd_rgb(shot,x+12,y+12)!=expected:return False
            if evidence:(a.evidence/evidence).write_bytes(shot)
            return True
        wait(actual,"new opaque palette did not paint the local home",12)
    def close_window():
        # EWMH/WM_DELETE_WINDOW on only the owned window, never windowkill.
        capture("xdotool","windowclose",wid)
    def record_shortcut_failure(combo,error):
        result["shortcut_failures"].setdefault(combo,str(error))
    def record_shortcut_pass(combo):
        if combo not in result["shortcut_passed"]:result["shortcut_passed"].append(combo)
    def drive(combo,test,mouse,msg):
        # A required shortcut must itself cause the measured transition. If
        # it fails, run the real mouse equivalent to continue core coverage,
        # record the failure, and still fail the complete acceptance at end.
        if combo not in result["shortcut_failures"]:
            key(combo)
            try:
                value=wait(test,msg+" via "+combo,6)
                record_shortcut_pass(combo)
                return value
            except RuntimeError as err:
                record_shortcut_failure(combo,err)
        result["mouse_fallbacks"].append(combo)
        mouse()
        return wait(test,msg+" via native mouse control")
    def address_rect():
        matches=re.findall(r"^preview-address-bounds (-?\d+) (-?\d+) (\d+) (\d+)$",
                           (a.evidence/"browser.log").read_text(errors="replace"),re.M)
        return tuple(map(int,matches[-1])) if matches else None
    def address_focused():
        record=(a.evidence/"browser.log").read_text(errors="replace")
        ready=record.rfind("preview-event address-ready\n")
        return ready>=0 and ready>record.rfind("preview-event address-blur\n")
    def focus_address_mouse():
        # Actual CEF native control bounds in screen DIPs; CI fixes Xvfb DPI
        # at 96 (scale 1). Confirm the center lies inside our own X11 client
        # window before sending the real pointer event.
        def matched_geometry():
            field=address_rect()
            if field is None:return None
            # xdotool getwindowgeometry under a reparenting WM can count
            # frame offsets twice. xwininfo reports the X client absolute
            # upper-left root coordinate independently of its frame.
            raw=subprocess.run(["xwininfo","-id",wid],capture_output=True,text=True,
                               check=True,timeout=8,env={**os.environ,"LC_ALL":"C"}).stdout
            client=parse_client_geometry(raw)
            result["address_bounds"]=field
            result["client_bounds"]=client
            result["client_geometry_source"]="xwininfo absolute upper-left"
            # Check the ENTIRE field, not just its center. A pre-reparenting
            # CEF trace may briefly be stale; wait for stable overlap before
            # sending any input. The test never clicks outside its client.
            return field if rect_inside(field,client) else None
        x,y,w,h=wait(matched_geometry,"native address geometry outside actual X11 client (xwininfo)",8)
        cx,cy=x+w//2,y+h//2
        real_click(cx,cy)
        wait(address_focused,"mouse click did not focus the laid-out native address field",8)
        key("ctrl+a")
    def focus_address_shortcut():
        before=trace_count("address-ready")
        routed=trace_count("address-shortcut")
        key("ctrl+l")
        wait(lambda:trace_count("address-shortcut")>routed,"Ctrl+L did not reach any native/browser shortcut callback",8)
        wait(lambda:trace_count("address-ready")>before,"Ctrl+L routed but did not focus the native address field",8)
    def edit_address(url,mouse=False):
        if mouse or "ctrl+l" in result["shortcut_failures"]:
            focus_address_mouse()
        else:
            try:focus_address_shortcut()
            except RuntimeError as exc:
                record_shortcut_failure("ctrl+l",exc)
                focus_address_mouse()
        # Real XTEST key events, not direct setting of a CEF field.
        capture("xdotool","type","--clearmodifiers","--delay","15",url)
        time.sleep(.15)
    def navigate(url,mouse=False):
        edit_address(url,mouse)
        before=trace_count("address-submit")
        key("Return")
        wait(lambda:trace_count("address-submit")>before,"Return did not reach native address submission",8)
    def title(expected):return expected in capture("xdotool","getwindowname",wid)
    def seen(page):return requests[f"/rendered/{page}/{token}"]
    def quit(combo="ctrl+q"):
        global proc,log
        pids=children(proc.pid)
        fallback={"ctrl+q":close_window,"ctrl+w":lambda:click_button(9),"ctrl+Return":lambda:click_button(11)}[combo]
        drive(combo,lambda:proc.poll() is not None,fallback,"normal process exit")
        assert proc.returncode==0
        wait(lambda:not any(Path(f"/proc/{p}").exists() and fields(p).get("State","").strip()[:1]!="Z" for p in pids),"CEF children did not exit",8)
        log.close();proc=log=None
    try:
        start(); wait(lambda:title("1/1"),"home tab missing")
        result["passed"].append("visible own window + first BrowserView created")
        navigate(base+"/redirect",mouse=True)
        result["passed"].append("actual native address mouse focus + Return dispatch")
        wait(lambda:requests["/redirect"]>0,"submitted address never reached loopback HTTP")
        wait(lambda:requests["/one"]>0,"loopback redirect was not followed")
        wait(lambda:seen("one"),"redirect arrived but renderer JS did not execute")
        wait(lambda:title("Fixture one"),"renderer JS ran but title did not commit to native window")
        result["passed"].append("HTTP redirect + rendered JS + native title")
        # Independent acceptance: mouse navigation cannot masquerade as a
        # passed Ctrl+L. Require the exact shortcut to route AND focus.
        try:
            click_page("rendered-fixture.xwd")
            wait(lambda:seen("page-gesture"),"real mouse click did not reach fixture page",8)
            result["passed"].append("trusted mouse gesture reached renderer content")
            key("F9")
            wait(lambda:seen("key-probe"),"trusted F9 did not reach focused fixture renderer",8)
            result["passed"].append("trusted non-chrome F9 reached renderer content")
        except RuntimeError as exc:
            result["required_gate_failures"].append(str(exc))
        try:
            focus_address_shortcut()
            record_shortcut_pass("ctrl+l")
            result["passed"].append("Ctrl+L independently routed and focused native address")
        except RuntimeError as exc:
            record_shortcut_failure("ctrl+l",exc)
        result["ctrl_l_reached_page"]=bool(seen("shortcut-leaked"))
        try:
            result["sandbox"]=wait(lambda:sandbox_status(proc.pid,renderer_contexts(current_log())),
                                   "no unambiguous own CEF renderer NSpid with additional sandbox filters",15)
            result["passed"].append("sandbox evidence from own renderer")
        except RuntimeError as exc:
            result["required_gate_failures"].append(str(exc))
            result["renderer_contexts"]=renderer_contexts(current_log())
            # Continue only this own loopback fixture, with unchanged browser
            # sandbox settings. The required proof remains a blocking failure.

        drive("ctrl+t",lambda:title("2/2"),lambda:click_button(4),"new second tab missing")
        navigate(base+"/two");wait(lambda:seen("two") and title("Fixture two"),"second renderer page missing")
        drive("ctrl+shift+Tab",lambda:title("1/2") and title("Fixture one"),lambda:click_tab(1),"first tab not retained")
        drive("ctrl+Tab",lambda:title("2/2") and title("Fixture two"),lambda:click_tab(2),"second tab selection failed")
        navigate(base+"/one");wait(lambda:title("Fixture one"),"in-tab navigation failed")
        drive("alt+Left",lambda:title("Fixture two"),lambda:click_button(1),"engine Back failed")
        drive("alt+Right",lambda:title("Fixture one"),lambda:click_button(2),"engine Forward failed")
        old=seen("one");drive("ctrl+r",lambda:seen("one")>old,lambda:click_button(3),"reload did not repeat JS")
        result["passed"] += ["2 live tabs","back/forward/reload"]
        # Additional third tab is a real HTTPS connection to an untrusted
        # local server. Confirm TLS reached the local listener, but no HTTP/JS.
        drive("ctrl+t",lambda:title("3/3"),lambda:click_button(4),"TLS fixture tab missing")
        attempts=[]
        def notice(_sock,_name,_ctx): attempts.append(True)
        ctx.set_servername_callback(notice)
        navigate(f"https://127.0.0.1:{https.server_address[1]}/invalid");wait(lambda:attempts,"TLS endpoint not contacted")
        time.sleep(2)
        assert not requests["/invalid"] and not seen("invalid")
        drive("ctrl+w",lambda:title("2/2") and title("Fixture one"),lambda:click_button(9),"closing the TLS tab affected another tab or window")
        result["passed"].append("untrusted loopback TLS rejected")
        navigate(base+"/two");wait(lambda:title("Fixture two"),"second fixture unavailable before restart")
        quit()
        session_file=root/"data/chrome-rust-preview/session.json"
        session=json.loads(session_file.read_text())
        assert [t["url"] for t in session["tabs"]]==[base+"/one",base+"/two"] and session["active"]==1
        old=seen("two")
        start();wait(lambda:title("2/2") and seen("two")>old,"two-tab session failed to restore")
        # Make both restored views genuinely live, not just model entries.
        old_one=seen("one")
        drive("ctrl+shift+Tab",lambda:title("Fixture one") and seen("one")>old_one,lambda:click_tab(1),"restored first view not live")
        drive("ctrl+Tab",lambda:title("Fixture two"),lambda:click_tab(2),"restored second view not selectable")
        navigate(base+"/guard");wait(lambda:title("Fixture guard") and seen("guard"),"guard fixture missing")
        click_page()
        wait(lambda:seen("gesture"),"beforeunload lacked an actual trusted input gesture")

        # A foreground guard must cancel before another CEF view is requested
        # to close. An unsubmitted address and Return must not navigate/accept.
        one_before,guard_before=seen("one"),seen("guard")
        probe_before=requests["/blocked-submit"]
        edit_address(base+"/blocked-submit")
        drive("ctrl+q",lambda:title("Подтвердите выход"),close_window,"quit skipped the foreground beforeunload guard")
        key("Return");key("ctrl+t");key("ctrl+Tab");click_button(4)
        time.sleep(.5)
        assert title("Подтвердите выход") and requests["/blocked-submit"]==probe_before
        drive("Escape",lambda:title("2/2") and title("Fixture guard"),lambda:click_button(10),"quit cancellation did not retain active view")
        drive("ctrl+shift+Tab",lambda:title("1/2") and title("Fixture one"),lambda:click_tab(1),"other live view was lost on cancel")
        drive("ctrl+Tab",lambda:title("2/2") and title("Fixture guard"),lambda:click_tab(2),"guard no longer selectable after cancel")
        assert seen("guard")==guard_before and seen("one")==one_before

        # A later (background) guard must stop the serial exit too. CEF already
        # retired the unguarded view, so that preserved session entry reopens
        # from its URL instead of being stranded in ready-to-close.
        drive("ctrl+shift+Tab",lambda:title("Fixture one"),lambda:click_tab(1),"first view not selectable")
        drive("ctrl+q",lambda:title("Подтвердите выход") and title("Fixture guard"),close_window,"background beforeunload not routed")
        drive("Escape",lambda:title("2/2") and title("Fixture guard"),lambda:click_button(10),"background cancel did not reveal its view")
        assert seen("guard")==guard_before
        drive("ctrl+shift+Tab",lambda:title("Fixture one") and seen("one")>one_before,lambda:click_tab(1),"earlier retired view could not reopen")
        drive("ctrl+Tab",lambda:title("Fixture guard"),lambda:click_tab(2),"background guard was lost")
        drive("ctrl+q",lambda:title("Подтвердите выход"),close_window,"explicit quit confirmation missing")
        quit("ctrl+Return")
        session=json.loads(session_file.read_text())
        assert [t["url"] for t in session["tabs"]]==[base+"/one",base+"/guard"] and session["active"]==1
        result["passed"] += ["foreground quit guard cancel retained both live views",
                             "address and chrome shortcuts blocked during prompt",
                             "background quit guard cancel restored earlier retired view",
                             "explicit serial quit preserved full session"]
        old_guard,old_gesture=seen("guard"),seen("gesture")
        start();wait(lambda:title("2/2") and seen("guard")>old_guard and title("Fixture guard"),"full session not restored after explicit quit")
        click_page()
        wait(lambda:seen("gesture")>old_gesture,"restarted guard lacked trusted input")
        guard_before=seen("guard")
        drive("ctrl+w",lambda:title("Подтвердите закрытие вкладки"),lambda:click_button(9),"missing native beforeunload prompt")
        drive("Escape",lambda:title("2/2") and title("Fixture guard"),lambda:click_button(10),"cancel removed or reloaded the tab")
        assert seen("guard")==guard_before
        drive("ctrl+w",lambda:title("Подтвердите закрытие вкладки"),lambda:click_button(9),"second confirmation not shown")
        drive("ctrl+Return",lambda:title("1/1") and title("Fixture one"),lambda:click_button(11),"approved close did not preserve the first tab")
        wait(lambda:[t["url"] for t in json.loads(session_file.read_text())["tabs"]]==[base+"/one"],"background save did not persist the one surviving tab")
        quit("ctrl+w") # last tab follows the regular window close path
        old=seen("one");start()
        wait(lambda:title("1/1") and seen("one")>old,"closed tab reappeared after restart")
        result["passed"] += ["normal exit + subprocess cleanup","two-tab session restart","beforeunload cancel + explicit accept","only surviving tab saved/restored","last tab closes window normally"]
        drive("ctrl+t",lambda:title("2/2"),lambda:click_button(4),"transient fixture tab missing")
        navigate(base+"/opaque");wait(lambda:title("Fixture opaque") and seen("opaque"),"opaque fixture missing")
        click_page()
        wait(lambda:seen("transient"),"same-origin blob fixture not rendered")
        time.sleep(.8)
        assert not title("OPAQUE_"+token)
        quit()
        session=session_file.read_text()
        assert "OPAQUE_"+token not in session
        assert json.loads(session)["tabs"][-1]["url"]=="about:blank"
        result["passed"].append("temporary blob document title not disclosed or saved")

        # Beta.6 parity: use the same installed native binary, still with
        # isolated XDG profile and only loopback pages. No provider is queried.
        history_file=root/"data/chrome-rust-preview/history.json"
        def saved():
            try:return json.loads(session_file.read_text())
            except (OSError,ValueError):return {}
        def prefs():return saved().get("prefs",{})
        def history():
            try:return json.loads(history_file.read_text())
            except (OSError,ValueError):return {}
        def history_urls():return [row["url"] for row in history().get("entries",[])]
        def bookmarks():return [row["url"] for row in saved().get("bookmarks",[])]
        def acked(event,before):
            wait(lambda:trace_count(event)>before,"native action missing: "+event)
        assert not history_file.exists() and not prefs()["history_enabled"]
        result["passed"].append("Linux history default-off creates no history file")
        start();wait(lambda:title("2/2"),"preview session missing before beta6 checks")
        # The prior opaque tab restored only as safe offline home.
        open_side(16,"ctrl+comma",26)
        home_color((23,26,30))
        before=trace_count("profile-save-ack")
        click_side(28);acked("profile-save-ack",before)
        wait(lambda:prefs().get("search_provider")=="duck_duck_go","selected provider not durable")
        # Native template field: invalid scheme is rejected without changing
        # stored provider. Valid custom HTTPS template is saved, never queried.
        click_side(37);key("ctrl+a")
        capture("xdotool","type","--clearmodifiers","--delay","8","file:///private?q={query}")
        before=trace_count("search-template-rejected");key("Return");acked("search-template-rejected",before)
        assert prefs()["search_provider"]=="duck_duck_go"
        click_side(37);key("ctrl+a")
        custom="https://search.example.org/find?q={query}&lang=ru"
        capture("xdotool","type","--clearmodifiers","--delay","8",custom)
        before=trace_count("profile-save-ack");click_side(29);acked("profile-save-ack",before)
        wait(lambda:prefs().get("search_provider")=={"custom":custom},"custom search not persisted")
        result["passed"].append("native search preset/custom validation and durable selection, no search sent")
        click_side(25);wait(lambda:(31,0) in side_controls(),"theme section missing")
        before=trace_count("profile-save-ack");click_side(31);acked("profile-save-ack",before)
        wait(lambda:prefs().get("theme",{}).get("colors",{}).get("background")=="#F5F7FA","opaque light palette not durable")
        home_color((245,247,250),"beta6-light-home-settings.xwd")
        result["passed"].append("actual opaque shared light palette rendered on offline home")
        close_side()

        # Bookmark current page with credential-named query: shared
        # canonicalization removes the fixture token, keeps ordinary data.
        navigate(base+"/one?keep=1&access_token=LOCAL_FIXTURE_ONLY")
        wait(lambda:title("Fixture one"),"bookmark fixture one not loaded")
        before=trace_count("bookmark-added")
        def add_bookmark_fallback():
            open_side_fallback(14)
            click_side(18)
        drive("ctrl+d",lambda:trace_count("bookmark-added")>before,add_bookmark_fallback,"bookmark toggle")
        wait(lambda:bookmarks()==[base+"/one?keep=1"],"sanitized bookmark not persisted")
        old=seen("two");sidebar_before=trace_count("sidebar-rendered")
        navigate(base+"/two?keep=2");wait(lambda:seen("two")>old and title("Fixture two"),"second bookmark page missing")
        wait(lambda:trace_count("sidebar-rendered")>sidebar_before,"bookmarks panel not refreshed on committed address")
        click_side(18)
        wait(lambda:bookmarks()==[base+"/one?keep=1",base+"/two?keep=2"],"second native bookmark not persisted")
        old=seen("one")
        click_side(19,1);wait(lambda:seen("one")>old and title("Fixture one"),"actual first bookmarked URL did not load")
        click_side(20,1);wait(lambda:bookmarks()==[base+"/two?keep=2"],"exact bookmark deletion affected another row")
        result["passed"].append("native bookmark add/open/remove exact sanitized stored URL")
        close_side()

        # Background title churn should not recreate the native tab strip.
        drive("ctrl+t",lambda:title("3/3"),lambda:click_button(4),"title churn tab missing")
        old_churn=seen("churn");old_done=seen("churn-done")
        navigate(base+"/churn");wait(lambda:seen("churn")>old_churn,"churn fixture missing")
        drive("ctrl+shift+Tab",lambda:title("2/3"),lambda:click_tab(2),"background tab selection")
        edit_address(base+"/two?churn_focus=1")
        strip_before=trace_count("tabs-reset");title_before=trace_count("title-changed")
        # Chromium deliberately throttles hidden-page JS timers. All 32
        # ticks and the real renderer receipt are mandatory even at 1 Hz.
        wait(lambda:seen("churn-done")>old_done,"background title fixture did not finish",timeout=60)
        assert trace_count("title-changed")>title_before and trace_count("tabs-reset")==strip_before
        assert address_focused(),"background title churn stole focus from native address draft"
        old_two=seen("two");before=trace_count("address-submit");key("Return")
        wait(lambda:trace_count("address-submit")>before and seen("two")>old_two,"background title churn lost typed address draft")
        drive("ctrl+Tab",lambda:title("3/3") and title("Fixture churn"),lambda:click_tab(3),"churn view lost")
        result["passed"].append("background title churn preserves native tab buttons and focused address draft")
        drive("ctrl+w",lambda:title("2/2"),lambda:click_button(9),"close churn tab")
        old_churn=seen("churn")
        key("ctrl+shift+t")
        wait(lambda:title("3/3") and seen("churn")>old_churn,"reopen closed tab shortcut failed")
        record_shortcut_pass("ctrl+shift+t")
        old_churn=seen("churn");key("F5")
        wait(lambda:seen("churn")>old_churn,"F5 reload did not reload fixture")
        record_shortcut_pass("F5")
        before=trace_count("address-ready");key("F6")
        acked("address-ready",before)
        before=trace_count("page-view-focus");key("F6")
        acked("page-view-focus",before)
        record_shortcut_pass("F6")
        drive("ctrl+w",lambda:title("2/2"),lambda:click_button(9),"close reopened fixture")
        result["passed"].append("closed-tab reopen, F5 reload and F6 native focus traversal")

        # No history from any prior fixtures before explicit UI opt-in.
        assert not history_file.exists() and not prefs()["history_enabled"]
        open_side(15,"ctrl+h",32)
        before=trace_count("history-enable-ack");click_side(32);acked("history-enable-ack",before)
        wait(lambda:prefs().get("history_enabled") and history().get("enabled") and history_urls()==[],
             "history opt-in should begin empty and be durably acknowledged")
        navigate(base+"/one?query=HISTORY_FIXTURE_PRIVATE");wait(lambda:history_urls()==[base+"/one"],
             "successful main frame not recorded or query retained")
        navigate(base+"/two#PRIVATE_FRAGMENT");wait(lambda:history_urls()==[base+"/two",base+"/one"],
             "history successful second main frame not recorded or fragment retained")
        old=requests["/missing"]
        navigate(base+"/missing");wait(lambda:requests["/missing"]>old,"404 fixture not requested")
        # Wait until CEF displays its actual server error page before asserting
        # that error/title/queries have not been retained in local history.
        wait(lambda:title("Error response"),"ordinary 404 error title did not commit")
        assert history_urls()==[base+"/two",base+"/one"]
        assert "HISTORY_FIXTURE_PRIVATE" not in history_file.read_text() and "PRIVATE_FRAGMENT" not in history_file.read_text()
        old=seen("two");click_side(21,1)
        wait(lambda:seen("two")>old and title("Fixture two"),"actual local history URL not loaded")
        result["passed"].append("opt-in local history records only successful main pages, strips query/fragment, opens owned URL")
        before=trace_count("history-clear-ack");click_side(33);acked("history-clear-ack",before)
        assert history().get("enabled") is True and history_urls()==[] and prefs().get("history_enabled") is True
        navigate(base+"/one");wait(lambda:history_urls()==[base+"/one"],"history did not remain enabled after clear")
        before=trace_count("history-disable-ack");click_side(32);acked("history-disable-ack",before)
        assert history().get("enabled") is False and history_urls()==[] and prefs().get("history_enabled") is False
        navigate(base+"/two");wait(lambda:title("Fixture two"),"disabled history fixture missing")
        assert history_urls()==[]
        quit()
        assert bookmarks()==[base+"/two?keep=2"] and prefs()["search_provider"]=={"custom":custom}
        assert prefs()["theme"]["colors"]["background"]=="#F5F7FA" and not prefs()["history_enabled"]
        start();wait(lambda:title("2/2") and title("Fixture two"),"beta6 settings session missing after restart")
        open_side(14,"ctrl+b",18)
        old=seen("two");click_side(19,1)
        wait(lambda:seen("two")>old and title("Fixture two"),"durable bookmark failed after restart")
        assert history().get("enabled") is False and history_urls()==[]
        result["passed"] += ["history clear preserves opt-in; disable durably clears and cannot revive after restart",
                             "bookmarks/search/theme persist across native restart"]
        # Take an own ordinary rendered fixture picture only after real URL and UI.
        click_page("beta6-bookmarks.xwd")
        quit()
        # A failed keyboard or sandbox probe is never silently downgraded by
        # the successful mouse route or by subsequent core checks.
        if result["shortcut_failures"] or result["required_gate_failures"]:
            raise RuntimeError("required keyboard/sandbox/content-focus gates failed; core mouse results are reported separately")
    except BaseException as exc:
        # Everything below is limited to this test's own Xvfb window, temporary
        # XDG profile, loopback fixture and child processes. No full argv dumps,
        # secrets, user profile or unrelated display capture.
        failure={"kind":type(exc).__name__,"message":str(exc)}
        if wid is not None:
            try:
                failure["window_title"]=capture("xdotool","getwindowname",wid,check=False)[:200]
                failure["geometry"]=capture("xdotool","getwindowgeometry",wid,check=False)
                failure["focus_window"]=capture("xdotool","getwindowfocus",check=False)
                if shutil.which("import"):
                    subprocess.run(["import","-window",wid,str(a.evidence/"failed-window.png")],
                                   check=False,timeout=8,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
                elif shutil.which("xwd"):
                    subprocess.run(["xwd","-id",wid,"-screen","-silent","-out",str(a.evidence/"failed-window.xwd")],
                                   check=False,timeout=8,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
            except (OSError,subprocess.SubprocessError):pass
        if proc is not None:
            failure["exit_code_before_cleanup"]=proc.poll()
            child_states=[]
            for pid in children(proc.pid):
                try:
                    argv,comm,renderer=process_role(pid)
                    role=next((x.decode(errors="replace") for x in argv if x.startswith(b"--type=")),"child")
                    info=fields(pid)
                    child_states.append({"role":role,"comm":comm,"renderer_identity":renderer,**{k:info.get(k,"").strip() for k in ("State","Seccomp","Seccomp_filters","NoNewPrivs","NSpid")}})
                except (OSError,ProcessLookupError):pass
            failure["child_states"]=child_states
        try:
            session=json.loads((root/"data/chrome-rust-preview/session.json").read_text())
            failure["saved_session"]={"active":session.get("active"),"tabs":[
                {"url":t["url"] if t["url"].startswith(base+"/") or t["url"]=="about:blank" else "(other URL)",
                 "has_title":bool(t.get("title"))} for t in session["tabs"]]}
        except (OSError,KeyError,ValueError):pass
        result["failure"]=failure
        raise
    finally:
        with received:
            result["loopback_requests"]={k.replace(token,"{fixture-token}"):v for k,v in requests.items()}
        if proc is not None and proc.poll() is None:
            os.killpg(proc.pid,signal.SIGTERM)
            try: proc.wait(timeout=3)
            except subprocess.TimeoutExpired: os.killpg(proc.pid,signal.SIGKILL)
        if log is not None:log.close()
        plain.shutdown();https.shutdown()
        (a.evidence/"smoke.json").write_text(json.dumps(result,indent=2)+"\n")
print(json.dumps(result,indent=2))
