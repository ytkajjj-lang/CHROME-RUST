"""Linux-only black-box smoke: drive the actual Views window via X11. No JS bridge."""
import argparse
import collections
import http.server
import json
import os
from pathlib import Path
import signal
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
def sandbox_status(root):
    for p in children(root):
        try:
            cmd=Path(f"/proc/{p}/cmdline").read_bytes().split(b"\0")
            if b"--type=renderer" not in cmd: continue
            status,broker=fields(p),fields(root)
            if "--no-sandbox" in [s.decode(errors="ignore") for s in cmd]:raise RuntimeError("unsandboxed renderer switch")
            added=int(status["Seccomp_filters"])>int(broker["Seccomp_filters"])
            if int(status["Seccomp"])==2 and int(status["NoNewPrivs"])==1 and added:
                return {"renderer_seccomp":2,"renderer_no_new_privs":1,"renderer_filters":int(status["Seccomp_filters"]),"browser_filters":int(broker["Seccomp_filters"])}
        except (FileNotFoundError,ProcessLookupError): continue
    return None

result={"target":"Linux x86_64/X11","binary":binary.name,"passed":[]}
with tempfile.TemporaryDirectory(prefix="chrome-rust-native-") as tmp:
    root=Path(tmp); runtime=root/"runtime"; runtime.mkdir(mode=0o700)
    # Whitelist only X11, locale and executable lookup from the caller.
    # No inherited session bus, proxy credentials, CEF_PATH, LD_LIBRARY_PATH,
    # preload, user browser, personal profile or host XDG runtime state.
    env={k:os.environ[k] for k in ("DISPLAY","XAUTHORITY","PATH","LANG","LC_ALL","TZ") if k in os.environ}
    env.update(XDG_DATA_HOME=str(root/"data"),XDG_CACHE_HOME=str(root/"cache"),
               XDG_CONFIG_HOME=str(root/"config"),XDG_RUNTIME_DIR=str(runtime),HOME=tmp)
    plain=http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture)
    https=http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture)
    subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-nodes","-keyout",str(root/"key.pem"),"-out",str(root/"cert.pem"),"-days","1","-subj","/CN=localhost","-addext","subjectAltName=IP:127.0.0.1"],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER);ctx.load_cert_chain(root/"cert.pem",root/"key.pem")
    https.socket=ctx.wrap_socket(https.socket,server_side=True)
    for server in (plain,https):threading.Thread(target=server.serve_forever,daemon=True).start()
    base="http://127.0.0.1:"+str(plain.server_address[1])
    proc=None;log=None;wid=None
    def start():
        global proc,log,wid
        log=(a.evidence/"browser.log").open("a")
        proc=subprocess.Popen([str(binary)],cwd=tmp,env=env,stdout=log,stderr=log,start_new_session=True)
        def window():
            if proc.poll() is not None: raise RuntimeError(f"browser exited early: {proc.returncode}")
            # Dedicated test display; constrain to this shell's real window.
            ids=capture("xdotool","search","--onlyvisible","--name","Chrome-Rust.*Linux preview",check=False).splitlines()
            return ids[-1] if ids else None
        wid=wait(window,"no native preview window")
        capture("xdotool","windowfocus","--sync",wid)
    def key(seq):capture("xdotool","key","--clearmodifiers",seq)
    def navigate(url):
        key("ctrl+l");capture("xdotool","type","--clearmodifiers","--delay","2",url);key("Return")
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
        navigate(base+"/redirect");wait(lambda:seen("one") and title("Fixture one"),"redirect or renderer JS failed")
        result["sandbox"]=wait(lambda:sandbox_status(proc.pid),"renderer did not positively demonstrate additional sandbox filters")
        result["passed"] += ["visible own window","HTTP redirect + rendered JS","sandbox evidence from own renderer"]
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
        key("ctrl+l");capture("xdotool","type","--clearmodifiers","--delay","2",base+"/blocked-submit")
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
    finally:
        if proc is not None and proc.poll() is None:
            os.killpg(proc.pid,signal.SIGTERM)
            try: proc.wait(timeout=3)
            except subprocess.TimeoutExpired: os.killpg(proc.pid,signal.SIGKILL)
        if log is not None:log.close()
        plain.shutdown();https.shutdown()
        (a.evidence/"smoke.json").write_text(json.dumps(result,indent=2)+"\n")
print(json.dumps(result,indent=2))
