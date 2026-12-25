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
        if path in ("/one","/two","/guard","/invalid","/opaque"):
            label=path[1:]
            body=(f"<!doctype html><title>Fixture {label}</title><main id='page'>{label}</main>"
                  f"<script>if(document.getElementById('page').textContent==='{label}')fetch('/rendered/{label}/{token}')</script>").encode()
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
    return argv,comm,renderer
def sandbox_status(root):
    verified=[]
    for p in children(root):
        try:
            cmd,comm,renderer=process_role(p)
            if not renderer: continue
            status,broker=fields(p),fields(root)
            if b"--no-sandbox" in cmd:raise RuntimeError("unsandboxed renderer switch")
            added=int(status["Seccomp_filters"])>int(broker["Seccomp_filters"])
            if int(status["Seccomp"])!=2 or int(status["NoNewPrivs"])!=1 or not added:
                return None
            verified.append({"renderer_identity":"argv" if b"--type=renderer" in cmd else comm,
                             "renderer_seccomp":2,"renderer_no_new_privs":1,
                             "renderer_filters":int(status["Seccomp_filters"]),"browser_filters":int(broker["Seccomp_filters"])})
        except (FileNotFoundError,PermissionError,ProcessLookupError): continue
    return {"verified_renderers":verified} if verified else None

result={"target":"Linux x86_64/X11","binary":binary.name,"passed":[]}
with tempfile.TemporaryDirectory(prefix="chrome-rust-native-") as tmp:
    root=Path(tmp); runtime=root/"runtime"; runtime.mkdir(mode=0o700)
    # Whitelist only X11, locale and executable lookup from the caller.
    # No inherited session bus, proxy credentials, CEF_PATH, LD_LIBRARY_PATH,
    # preload, user browser, personal profile or host XDG runtime state.
    env={k:os.environ[k] for k in ("DISPLAY","XAUTHORITY","PATH","LANG","LC_ALL","TZ") if k in os.environ}
    env.update(XDG_DATA_HOME=str(root/"data"),XDG_CACHE_HOME=str(root/"cache"),
               XDG_CONFIG_HOME=str(root/"config"),XDG_RUNTIME_DIR=str(runtime),HOME=tmp,
               CHROME_RUST_PREVIEW_TRACE="1")
    plain=http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture)
    https=http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture)
    subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-nodes","-keyout",str(root/"key.pem"),"-out",str(root/"cert.pem"),"-days","1","-subj","/CN=localhost","-addext","subjectAltName=IP:127.0.0.1"],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER);ctx.load_cert_chain(root/"cert.pem",root/"key.pem")
    https.socket=ctx.wrap_socket(https.socket,server_side=True)
    for server in (plain,https):threading.Thread(target=server.serve_forever,daemon=True).start()
    base="http://127.0.0.1:"+str(plain.server_address[1])
    proc=None;log=None;wid=None
    def trace_count(event):
        try:return (a.evidence/"browser.log").read_text(errors="replace").count("preview-event "+event+"\n")
        except FileNotFoundError:return 0
    def start():
        global proc,log,wid
        log=(a.evidence/"browser.log").open("a")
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
        capture("xdotool","mousemove","--sync",str(cx),str(cy),"click","1")
        wait(address_focused,"mouse click did not focus the laid-out native address field",8)
        key("ctrl+a")
    def focus_address_shortcut():
        before=trace_count("address-ready")
        routed=trace_count("address-shortcut")
        key("ctrl+l")
        wait(lambda:trace_count("address-shortcut")>routed,"Ctrl+L did not reach any native/browser shortcut callback",8)
        wait(lambda:trace_count("address-ready")>before,"Ctrl+L routed but did not focus the native address field",8)
    def edit_address(url,mouse=False):
        if mouse:focus_address_mouse()
        else:focus_address_shortcut()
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
        key(combo);assert proc.wait(timeout=20)==0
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
        if shutil.which("xwd"):
            # Only the owned fixture window, after real rendering. Evidence
            # capture does not replace or satisfy any navigation assertion.
            try:
                subprocess.run(["xwd","-id",wid,"-silent","-out",str(a.evidence/"rendered-fixture.xwd")],
                               check=False,timeout=8,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
            except (OSError,subprocess.SubprocessError):pass
        # Independent acceptance: mouse navigation cannot masquerade as a
        # passed Ctrl+L. Require the exact shortcut to route AND focus.
        focus_address_shortcut()
        result["passed"].append("Ctrl+L independently routed and focused native address")
        result["sandbox"]=wait(lambda:sandbox_status(proc.pid),"renderer did not positively demonstrate additional sandbox filters")
        result["passed"].append("sandbox evidence from own renderer")
        key("ctrl+t");wait(lambda:title("2/2"),"new second tab missing")
        navigate(base+"/two");wait(lambda:seen("two") and title("Fixture two"),"second renderer page missing")
        key("ctrl+shift+Tab");wait(lambda:title("1/2") and title("Fixture one"),"first tab not retained")
        key("ctrl+Tab");wait(lambda:title("2/2") and title("Fixture two"),"second tab selection failed")
        navigate(base+"/one");wait(lambda:title("Fixture one"),"in-tab navigation failed")
        key("alt+Left");wait(lambda:title("Fixture two"),"engine Back failed")
        key("alt+Right");wait(lambda:title("Fixture one"),"engine Forward failed")
        old=seen("one");key("ctrl+r");wait(lambda:seen("one")>old,"reload did not repeat JS")
        result["passed"] += ["2 live tabs","back/forward/reload"]
        # Additional third tab is a real HTTPS connection to an untrusted
        # local server. Confirm TLS reached the local listener, but no HTTP/JS.
        key("ctrl+t");wait(lambda:title("3/3"),"TLS fixture tab missing")
        attempts=[]
        def notice(_sock,_name,_ctx): attempts.append(True)
        ctx.set_servername_callback(notice)
        navigate(f"https://127.0.0.1:{https.server_address[1]}/invalid");wait(lambda:attempts,"TLS endpoint not contacted")
        time.sleep(2)
        assert not requests["/invalid"] and not seen("invalid")
        key("ctrl+w");wait(lambda:title("2/2") and title("Fixture one"),"closing the TLS tab affected another tab or window")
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
        key("ctrl+shift+Tab");wait(lambda:title("Fixture one") and seen("one")>old_one,"restored first view not live")
        key("ctrl+Tab");wait(lambda:title("Fixture two"),"restored second view not selectable")
        navigate(base+"/guard");wait(lambda:title("Fixture guard") and seen("guard"),"guard fixture missing")
        capture("xdotool","mousemove","--window",wid,"420","320","click","1")
        wait(lambda:seen("gesture"),"beforeunload lacked an actual trusted input gesture")

        # A foreground guard must cancel before another CEF view is requested
        # to close. An unsubmitted address and Return must not navigate/accept.
        one_before,guard_before=seen("one"),seen("guard")
        probe_before=requests["/blocked-submit"]
        edit_address(base+"/blocked-submit")
        key("ctrl+q");wait(lambda:title("Подтвердите выход"),"quit skipped the foreground beforeunload guard")
        key("Return");key("ctrl+t");key("ctrl+Tab")
        time.sleep(.5)
        assert title("Подтвердите выход") and requests["/blocked-submit"]==probe_before
        key("Escape");wait(lambda:title("2/2") and title("Fixture guard"),"quit cancellation did not retain active view")
        key("ctrl+shift+Tab");wait(lambda:title("1/2") and title("Fixture one"),"other live view was lost on cancel")
        key("ctrl+Tab");wait(lambda:title("2/2") and title("Fixture guard"),"guard no longer selectable after cancel")
        assert seen("guard")==guard_before and seen("one")==one_before

        # A later (background) guard must stop the serial exit too. CEF already
        # retired the unguarded view, so that preserved session entry reopens
        # from its URL instead of being stranded in ready-to-close.
        key("ctrl+shift+Tab");wait(lambda:title("Fixture one"),"first view not selectable")
        key("ctrl+q");wait(lambda:title("Подтвердите выход") and title("Fixture guard"),"background beforeunload not routed")
        key("Escape");wait(lambda:title("2/2") and title("Fixture guard"),"background cancel did not reveal its view")
        assert seen("guard")==guard_before
        key("ctrl+shift+Tab");wait(lambda:title("Fixture one") and seen("one")>one_before,"earlier retired view could not reopen")
        key("ctrl+Tab");wait(lambda:title("Fixture guard"),"background guard was lost")
        key("ctrl+q");wait(lambda:title("Подтвердите выход"),"explicit quit confirmation missing")
        quit("ctrl+Return")
        session=json.loads(session_file.read_text())
        assert [t["url"] for t in session["tabs"]]==[base+"/one",base+"/guard"] and session["active"]==1
        result["passed"] += ["foreground quit guard cancel retained both live views",
                             "address and chrome shortcuts blocked during prompt",
                             "background quit guard cancel restored earlier retired view",
                             "explicit serial quit preserved full session"]
        old_guard,old_gesture=seen("guard"),seen("gesture")
        start();wait(lambda:title("2/2") and seen("guard")>old_guard and title("Fixture guard"),"full session not restored after explicit quit")
        capture("xdotool","mousemove","--window",wid,"420","320","click","1")
        wait(lambda:seen("gesture")>old_gesture,"restarted guard lacked trusted input")
        guard_before=seen("guard")
        key("ctrl+w");wait(lambda:title("Подтвердите закрытие вкладки"),"missing native beforeunload prompt")
        key("Escape");wait(lambda:title("2/2") and title("Fixture guard"),"cancel removed or reloaded the tab")
        assert seen("guard")==guard_before
        key("ctrl+w");wait(lambda:title("Подтвердите закрытие вкладки"),"second confirmation not shown")
        key("ctrl+Return");wait(lambda:title("1/1") and title("Fixture one"),"approved close did not preserve the first tab")
        wait(lambda:[t["url"] for t in json.loads(session_file.read_text())["tabs"]]==[base+"/one"],"background save did not persist the one surviving tab")
        quit("ctrl+w") # last tab follows the regular window close path
        old=seen("one");start()
        wait(lambda:title("1/1") and seen("one")>old,"closed tab reappeared after restart")
        result["passed"] += ["normal exit + subprocess cleanup","two-tab session restart","beforeunload cancel + explicit accept","only surviving tab saved/restored","last tab closes window normally"]
        key("ctrl+t");wait(lambda:title("2/2"),"transient fixture tab missing")
        navigate(base+"/opaque");wait(lambda:title("Fixture opaque") and seen("opaque"),"opaque fixture missing")
        capture("xdotool","mousemove","--window",wid,"420","320","click","1")
        wait(lambda:seen("transient"),"same-origin blob fixture not rendered")
        time.sleep(.8)
        assert not title("OPAQUE_"+token)
        quit()
        session=session_file.read_text()
        assert "OPAQUE_"+token not in session
        assert json.loads(session)["tabs"][-1]["url"]=="about:blank"
        result["passed"].append("temporary blob document title not disclosed or saved")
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
                    subprocess.run(["xwd","-id",wid,"-silent","-out",str(a.evidence/"failed-window.xwd")],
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
                    child_states.append({"role":role,"comm":comm,"renderer_identity":renderer,**{k:info.get(k,"").strip() for k in ("State","Seccomp","Seccomp_filters","NoNewPrivs")}})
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
