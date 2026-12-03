"""Capture the old Web download or Windows Save As using the isolated 96-row edge fixture."""
import argparse
import ctypes
from ctypes import wintypes
import functools
import http.server
import socket
import threading
from urllib.parse import urlsplit,unquote
import psutil
from playwright.sync_api import sync_playwright
from common import FLAGS, FIXTURE, Path, backup, closing, digest, fresh_workspace, input_path, isolate, json, save, sqlite3, stop, subprocess, time, wait_url


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        return sock.getsockname()[1]


def save_dialog(pid, path):
    u = ctypes.windll.user32
    callback = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    u.GetWindow.argtypes = [wintypes.HWND,wintypes.UINT]
    u.GetWindow.restype = wintypes.HWND
    u.GetDlgItem.argtypes = [wintypes.HWND,ctypes.c_int]
    u.GetDlgItem.restype = wintypes.HWND
    u.SendMessageTimeoutW.argtypes = [wintypes.HWND,wintypes.UINT,wintypes.WPARAM,wintypes.LPARAM,
                                      wintypes.UINT,wintypes.UINT,ctypes.POINTER(ctypes.c_size_t)]
    def classname(hwnd):
        text = ctypes.create_unicode_buffer(256)
        u.GetClassNameW(hwnd,text,len(text))
        return text.value
    def owner_pid(hwnd):
        owner = wintypes.DWORD()
        u.GetWindowThreadProcessId(hwnd,ctypes.byref(owner))
        return owner.value
    def find(parent,predicate):
        matches = []
        @callback
        def each(hwnd,_):
            if predicate(hwnd):
                matches.append(hwnd)
            return True
        if parent:
            u.EnumChildWindows(parent,each,0)
        else:
            u.EnumWindows(each,0)
        return matches
    for _ in range(150):
        dialogs = find(None,lambda h: classname(h)=="#32770" and owner_pid(h)==pid and u.IsWindowVisible(h))
        if dialogs: break
        time.sleep(.05)
    if len(dialogs)!=1: raise RuntimeError("Missing or ambiguous owned Save As dialog")
    [dialog] = dialogs
    owner = u.GetWindow(dialog,4)
    button = u.GetDlgItem(dialog,1)
    edits = find(dialog,lambda h: classname(h)=="Edit" and u.GetDlgCtrlID(h)==1001)
    if not owner or owner_pid(owner)!=pid or not button or len(edits)!=1:
        raise RuntimeError("Unexpected common file dialog; no input sent")
    name = ctypes.create_unicode_buffer(str(path.resolve()))
    result = ctypes.c_size_t()
    success = u.SendMessageTimeoutW(edits[0],0x000c,0,ctypes.addressof(name),2,3000,ctypes.byref(result))
    if not success or not result.value: raise RuntimeError("Could not enter fresh target filename")
    if not u.PostMessageW(button,0x00f5,0,0): raise RuntimeError("Save button failed")
    return {"dialog_class":"#32770","owner_matches_host":True,"filename_control_id":1001,"save_control_id":1}


class QuietAssets(http.server.SimpleHTTPRequestHandler):
    def log_message(self,*args): pass


def run(mode,tag):
    with closing(sqlite3.connect(FIXTURE.as_uri()+"?mode=ro&immutable=1",uri=True)) as db:
        if db.execute("SELECT count(*),sum(total_tokens) FROM usage_event").fetchone()!=(96,3028):
            raise ValueError("Expected edge fixture with 96 events and 3,028 Token")
    work = fresh_workspace(f"{tag}-{mode}")
    env = isolate(work.name)
    runtime = Path(env["LLMUSAGE_HOME"])
    backup(FIXTURE,runtime/"llmusage.db")
    dest = work/"download.csv"
    receipt = {"mode":mode,"fixture_sha256":digest(FIXTURE),"range":"all","timezone":"UTC","locale":"en"}
    port = free_port()
    origin = f"http://127.0.0.1:{port}"
    proc = server = None
    try:
        with (work/"process.log").open("w",encoding="utf8") as log, sync_playwright() as p:
            if mode=="web":
                proc=subprocess.Popen([input_path("CLI"),"serve","--no-open","--port",str(port)],env=env,cwd=work,
                                      creationflags=FLAGS,stdout=log,stderr=log)
                wait_url(origin)
                browser=p.chromium.launch(executable_path=input_path("EDGE"),headless=True,args=["--disable-background-networking"])
                try:
                    ctx=browser.new_context(timezone_id="UTC",locale="en-US",accept_downloads=True)
                    ctx.add_init_script("localStorage.setItem('llmusage:locale','en')")
                    page=ctx.new_page()
                    page.goto(origin+"/?range=all&window=all&timezone=UTC")
                    page.wait_for_function("document.querySelector('#overview-total')?.textContent==='3,028'")
                    page.locator("#btn-export:enabled").wait_for()
                    with page.expect_download() as download:
                        page.locator("#btn-export").click()
                    download.value.save_as(dest)
                    receipt["suggested_filename"]=download.value.suggested_filename
                finally: browser.close()
            else:
                if any((q.info["name"] or "").lower()=="llmusage-desktop.exe" for q in psutil.process_iter(["name"])):
                    raise RuntimeError("Another native llmusage instance is running")
                handler=functools.partial(QuietAssets,directory=str(input_path("DIST")))
                server=http.server.ThreadingHTTPServer(("127.0.0.1",43173),handler)
                threading.Thread(target=server.serve_forever,daemon=True).start()
                filters=dict.fromkeys(["source","model","since","until","project_hash","host_id","timezone"])
                save(runtime/"desktop.json",{"theme":"dark","locale":"en","auto_refresh_ms":0,"window":"all","range_preset":"all","filter":filters})
                (Path(env["USERPROFILE"])/"Documents").mkdir(exist_ok=True)
                env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]=f"--remote-debugging-port={port} --disable-background-networking"
                start=subprocess.STARTUPINFO()
                start.dwFlags|=subprocess.STARTF_USESHOWWINDOW
                start.wShowWindow=4
                proc=subprocess.Popen([input_path("HOST")],env=env,cwd=work,creationflags=FLAGS,startupinfo=start,stdout=log,stderr=log)
                wait_url(origin+"/json/version")
                browser=p.chromium.connect_over_cdp(origin)
                ctx=browser.contexts[0]
                page=ctx.pages[0]
                cdp=ctx.new_cdp_session(page)
                cdp.send("Emulation.setTimezoneOverride",{"timezoneId":"UTC"})
                page.wait_for_function("window.__TAURI_INTERNALS__ && document.readyState==='complete'")
                page.reload()
                page.wait_for_function("document.querySelector('#overview .kpi-value')?.textContent?.includes('3,028')")
                page.wait_for_function("""() => document.querySelector('[data-testid="summary-cards"][data-state="ready"]')
                  && document.querySelector('[data-session-id]') && document.querySelector('#trends-daily[data-state="ready"]')""")
                info=page.evaluate("() => __TAURI_INTERNALS__.invoke('runtime_info')")
                if Path(info["root_dir"]).resolve()!=runtime.resolve(): raise RuntimeError("Unexpected runtime root")
                commands=[]
                page.on("request",lambda req: commands.append(unquote(urlsplit(req.url).path).lstrip("/"))
                        if urlsplit(req.url).hostname=="ipc.localhost" else None)
                page.get_by_test_id("export-csv").click()
                receipt["dialog"]=save_dialog(proc.pid,dest)
                for _ in range(200):
                    if dest.is_file() and dest.stat().st_size: break
                    page.wait_for_timeout(50)
                receipt["ipc"]=[s for s in commands if s.startswith("plugin:")]
                receipt["schema"]=info["schema_version"]
            receipt.update(bytes=dest.stat().st_size,sha256=digest(dest))
            save(work/"transcript.json",receipt)
            print(json.dumps(receipt))
    finally:
        if server: server.shutdown(); server.server_close()
        children=psutil.Process(proc.pid).children(recursive=True) if proc and proc.poll() is None else []
        stop(proc)
        for child in reversed(children):
            try: child.terminate()
            except psutil.NoSuchProcess: pass
        psutil.wait_procs(children,timeout=4)


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode",choices=["web","native"])
    parser.add_argument("--tag",required=True)
    args=parser.parse_args()
    run(args.mode,args.tag)

