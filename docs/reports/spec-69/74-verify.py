"""Exercise the local Sessions page and real transports against the independent #69 session oracle."""
import argparse
import base64
import csv
import hashlib
import io
import sqlite3
from contextlib import closing, ExitStack
import functools
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
from urllib.parse import urlencode
from urllib.request import urlopen

import psutil
from playwright.sync_api import sync_playwright

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("mode", choices=("web", "native"))
for option in ("baseline", "fixture", "bin", "dist", "output"):
    parser.add_argument("--" + option, type=Path, required=True)
args = parser.parse_args()
native = args.mode == "native"
args.output.mkdir(parents=True, exist_ok=True)
drivers = args.baseline.resolve() / "drivers"
workspace = tempfile.TemporaryDirectory(prefix="llmusage-74-" + args.mode + "-")
os.environ["LLMUSAGE_BENCH_OUTPUT"] = workspace.name
fixture = args.fixture.resolve()
os.environ["LLMUSAGE_BENCH_FIXTURE"] = str(fixture / "edge/llmusage.db")
sys.path.insert(0, str(drivers))
sys.dont_write_bytecode = True
from common import backup, FLAGS, isolate, save, stop, wait_url
from native_rect import window_info

oracle = json.loads((fixture / "session-oracle.json").read_text("utf8"))
edge = Path(os.environ["PROGRAMFILES(X86)"]) / "Microsoft/Edge/Application/msedge.exe"

def verify(call):
    totals = {}
    for name, expected in oracle.items():
        selection = expected["query"]
        data = call("session_analysis", selection)
        summary = {key:data["summary"][key] for key in expected["summary"]}
        assert summary == expected["summary"], (name, summary)
        assert {d["day"]: [d[k] for k in ("event_count","session_count","total_tokens")] for d in data["days"]} == {
            day: [values[k] for k in ("event_count","session_count","total_tokens")] for day, values in expected["days"].items()}
        for axis in ("projects", "models"):
            groups = {v["key"] or "": (v["event_count"], v["total_tokens"]) for v in data[axis]}
            assert groups == {k:(v["event_count"],v["total_tokens"]) for k,v in expected[axis].items()}, (name,axis)
        cells = call("hour_of_week", selection)
        observed = {f"{c['dow']}/{c['hour']:02d}": (c["event_count"],c["total_tokens"]) for c in cells if c["event_count"]}
        assert observed == {k:(v["event_count"],v["total_tokens"]) for k,v in expected["weekday_hours"].items()}, (name,observed)
        for sort, ordered in expected["rank"].items():
            result = call("top_sessions", selection, sort=sort, limit=10, include_pricing=True)
            rows = result if native else result["rows"]
            assert [r["session_id"] for r in rows] == ordered[:10], (name,sort,rows)
            for row in rows:
                session = expected["session"][row["session_id"]]
                assert all(row[k] == session[k] for k in ("active_minutes","total_tokens","event_count","priced_records"))
                assert row["cost_usd"] == (session["cost_usd"] or 0)
        all_keys = []
        for session, detail in expected["session"].items():
            keys, token_sum, cursor = [], 0, {}
            while True:
                logs = call("logs", {**selection,"canonical_session":session}, page_size=20, **cursor)
                keys.extend(r["event_key"] for r in logs["records"])
                token_sum += sum(r["total_tokens"] for r in logs["records"])
                if not logs.get("next_cursor"): break
                cursor = {"cursor":logs["next_cursor"]}
            assert keys == detail["members"] and token_sum == detail["total_tokens"], (name,session)
            all_keys.extend(keys)
        assert len(set(all_keys)) == len(all_keys) == summary["event_count"]
        totals[name] = {**summary,"daily_counts": [d["session_count"] for d in data["days"]],"members_checked":len(all_keys)}
    return totals

def exercise(page, url):
    if not native:
        page.goto(url + "/?range=all&timezone=America%2FNew_York&as_of=2026-11-02T17%3A00%3A00Z")
    page.wait_for_function("document.querySelector('#overview-total')?.textContent === '3,028'")
    page.locator("[data-stat-trend]").wait_for()
    startup = page.evaluate("window.__bench.requests.map(r=>r.name)")
    assert all("top_sessions" not in name and "sessions" not in name and "quota" not in name for name in startup),startup
    page.locator('[href="#sessions"]').first.click()
    root = page.locator("#session-analysis")
    root.locator("[data-session-kpi=tokens] dd").wait_for()
    nums = root.locator("[data-session-kpi] dd").all_text_contents()
    assert nums == ["63","3,028","$0.375","42"],nums
    wide = root.locator(".session-groups section").evaluate_all("els=>els.map(e=>[e.offsetLeft,e.offsetTop,e.offsetWidth])")
    assert wide[0][0] < wide[1][0] and wide[0][1] == wide[1][1],wide
    for metric in ("event_count","session_count","total_tokens"):
        root.locator(f"[data-session-metric={metric}]").press("Enter")
        assert root.locator(f"[data-session-metric={metric}]").get_attribute("aria-pressed") == "true"
        assert len(root.locator("[data-session-day]").all()) == 3
        root.locator("[data-session-day='1']").focus()
        assert str(oracle["all"]["days"]["2026-11-01"][metric]) in root.locator("[data-day-readout]").inner_text().replace(",","")
    root.scroll_into_view_if_needed()
    page.screenshot(path=args.output / f"74-{args.mode}.png")
    narrow = None
    if not native:
        page.set_viewport_size({"width":390,"height":844})
        narrow = root.locator(".session-groups section").evaluate_all("els=>els.map(e=>[e.offsetLeft,e.offsetTop,e.offsetWidth])")
        assert narrow[0][0] == narrow[1][0] and narrow[0][1] < narrow[1][1],narrow
        assert page.evaluate("document.documentElement.scrollWidth<=innerWidth")
        root.evaluate("e=>{e.scrollIntoView({block:'start'});window.scrollBy(0,-80)}")
        page.screenshot(path=args.output / "74-web-narrow.png")
    sort = lambda order: page.locator(f"[data-testid=session-sort-{order}]" if native else f"[data-session-sort={order}]")
    for order in ("cost","duration"):
        sort(order).press("Enter")
        first_id = oracle["all"]["rank"][order][0]
        page.wait_for_function("v=>document.querySelector('[data-session-id]')?.dataset.sessionId===v",arg=first_id)
    row = page.locator('[data-session-id="codex:cross"]')
    row.press("Enter")
    keys = page.locator("[data-event-key]" if native else "[data-log-key]")
    keys.first.wait_for()
    members = keys.evaluate_all("els=>els.map(e=>e.dataset.eventKey||e.dataset.logKey)")
    assert members == oracle["all"]["session"]["codex:cross"]["members"],members
    assert "codex:cross" not in page.locator(".logs-session-filter").inner_text()
    page.locator("[data-rank-back]").press("Enter")
    page.wait_for_function("document.activeElement?.dataset.sessionId==='codex:cross'")
    assert sort("duration").get_attribute("aria-pressed") == "true"
    calls = page.evaluate("window.__bench.requests.map(r=>r.name)")
    assert not any("quota" in name for name in calls),calls
    return {"startup":startup, "calls":calls, "kpis":nums,"wide_positions":wide,"narrow_positions":narrow,
            "drilled_keys":members,"focus_after_return":"codex:cross","sort_after_return":"duration"}

def native_filtered_return(page):
    prefs = {"theme":"dark","locale":"en","auto_refresh_ms":0,"window":"day","range_preset":"custom",
             "filter":{"timezone":"America/New_York","source":"codex","model":"gpt-5","host_id":"local",
                       "project_hash":"north","since":"2026-11-01","until":"2026-11-01"}}
    page.evaluate("prefs=>window.__TAURI_INTERNALS__.invoke('save_prefs',{prefs})",prefs)
    page.reload()
    rank = page.get_by_test_id("session-sort-cost")
    rank.click()
    row = page.locator('[data-session-id="codex:shared"]')
    row.wait_for()
    row.press("Enter")
    page.locator("[data-event-key]").first.wait_for()
    keys=page.locator("[data-event-key]").evaluate_all("els=>els.map(e=>e.dataset.eventKey)")
    assert keys==["codex:second-hour","codex:exact"],keys
    page.locator("[data-rank-back]").press("Enter")
    page.wait_for_function("document.activeElement?.dataset.sessionId==='codex:shared'")
    assert rank.get_attribute("aria-pressed")=="true"
    controls=page.locator("#session-analysis .record-coverage").first.inner_text()
    for key in ("codex","gpt-5","local","north","2026-11-01"): assert key in controls,(key,controls)
    return {"record_keys":keys,"applied":controls,"sort":"cost","focus":"codex:shared"}

def native_exports(page, env, proc):
    prefs = {"theme":"dark","locale":"en","auto_refresh_ms":0,"window":"all","range_preset":"all","filter":{"timezone":"UTC"}}
    page.evaluate("prefs=>window.__TAURI_INTERNALS__.invoke('save_prefs',{prefs})",prefs)
    page.get_by_test_id("nav-overview").click()
    page.reload()
    page.wait_for_function("document.querySelector('#overview-total')?.textContent==='3,028'")
    output = Path(env["USERPROFILE"]) / "Documents"
    output.mkdir(exist_ok=True)
    for directory in ("Desktop", "Downloads", "Favorites", "Links", "Pictures"):
        (Path(env["USERPROFILE"])/directory).mkdir(exist_ok=True)
    def export(name):
        dest = output / (name + ".csv")
        page.get_by_test_id("export-csv").click()
        page.wait_for_timeout(350)
        # Windows can warn about an unavailable Recent location left by a previous isolated home.
        # Dismiss only the test process's identified, single-action notification.
        import win32con
        import win32gui
        import win32process
        for win in window_info(proc.pid):
            hwnd = win["hwnd"]
            if win["title"] != "Location is not available" or win32gui.GetClassName(hwnd) != "#32770":
                continue
            ok = win32gui.GetDlgItem(hwnd,win32con.IDOK)
            assert ok and win32process.GetWindowThreadProcessId(ok)[1] == proc.pid
            assert win32gui.GetWindowText(ok) == "OK"
            win32gui.PostMessage(ok,win32con.BM_CLICK,0,0)
            page.wait_for_timeout(400)
        subprocess.run([sys.executable,"-B","-c","from edge_csv import save_dialog; from pathlib import Path; import sys; save_dialog(int(sys.argv[1]),Path(sys.argv[2]))",
                        str(proc.pid),str(dest)],cwd=drivers,check=True,timeout=20)
        for _ in range(100):
            if dest.exists() and dest.stat().st_size: return dest.read_bytes()
            page.wait_for_timeout(50)
        raise AssertionError("Native save did not produce " + name)
    golden = json.loads((args.baseline/"edge-csv.json").read_text("utf8"))
    expected = base64.b64decode(golden["golden_base64"]).replace(b"Sessions,66\r\n", b"Sessions,63\r\n")
    assert export("baseline")==expected
    with closing(sqlite3.connect(Path(env["LLMUSAGE_HOME"])/"llmusage.db")) as connection, connection:
        assert connection.execute("UPDATE usage_event SET pricing_status='future-unsupported',cost_with_cache_usd=9.99,cost_without_cache_usd=9.99 WHERE event_key='codex:tied:00:00'").rowcount==1
        assert connection.execute("UPDATE usage_bucket_30m SET pricing_status='mixed',cost_with_cache_usd=9.99,cost_without_cache_usd=9.99 WHERE model='ties'").rowcount==1
    page.reload()
    hashes = {}
    for view,selector in (("overview","#overview-total"),("records","[data-event-key]"),("sessions","[data-session-id]")):
        page.get_by_test_id("nav-"+view).click()
        page.locator(selector).first.wait_for()
        contents=export(view)
        hashes[view]=hashlib.sha256(contents).hexdigest()
        rows=list(csv.reader(io.StringIO(contents.decode("utf-8-sig"))))
        assert any("1375" in row and "9.99" in row for row in rows), (view,rows[-12:])
    assert len(set(hashes.values()))==1,hashes
    return {"baseline_bytes":len(expected),"legacy_cost_three_pages":hashes}

def run(visit=None, source=None):
    env = isolate("native-" + args.mode)
    paths = Path(env["LLMUSAGE_HOME"])
    known = subprocess.check_output([sys.executable,str(drivers/"knownfolders.py"),"--child"],env=env,text=True)
    assert all(str(Path(env[key])) in known for key in ("USERPROFILE","APPDATA","LOCALAPPDATA")),known
    database = paths/"llmusage.db"
    backup(source or fixture/"edge/llmusage.db", database)
    def fingerprint():
        with closing(sqlite3.connect(database)) as conn:
            rows = conn.execute("SELECT * FROM usage_event ORDER BY event_key")
            digest = hashlib.sha256()
            for row in rows:
                digest.update(json.dumps(row, ensure_ascii=False).encode("utf8"))
            return digest.digest()
    before = fingerprint()
    subprocess.run([args.bin.resolve()/"llmusage.exe","init"], env=env, cwd=paths, creationflags=FLAGS, capture_output=True, check=True)
    assert before == fingerprint(), "migration changed the synthetic usage facts"
    save(paths/"desktop.json", {"theme":"dark","locale":"en","auto_refresh_ms":0,
         "filter":{"timezone":"America/New_York"},"window":"all","range_preset":"all"})
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    with ExitStack() as stack:
        if native:
            class Quiet(http.server.SimpleHTTPRequestHandler):
                def log_message(self,*args): pass
                def handle(self):
                    try: super().handle()
                    except ConnectionResetError: pass
            server=http.server.ThreadingHTTPServer(("127.0.0.1",43173),functools.partial(Quiet,directory=str(args.dist.resolve())))
            threading.Thread(target=server.serve_forever,daemon=True).start()
            stack.callback(server.server_close)
            stack.callback(server.shutdown)
            env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]=f"--remote-debugging-port={port} --disable-background-networking"
            command=[args.bin.resolve()/"llmusage-desktop.exe"]
        else:
            command=[args.bin.resolve()/"llmusage.exe","serve","--no-open","--port",str(port)]
        startup=subprocess.STARTUPINFO()
        startup.dwFlags|=subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow=4
        proc=subprocess.Popen(command,env=env,cwd=paths,creationflags=FLAGS,startupinfo=startup,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def cleanup():
            children=psutil.Process(proc.pid).children(recursive=True) if proc.poll() is None else []
            stop(proc)
            for child in children:
                try: child.terminate()
                except psutil.NoSuchProcess: pass
            psutil.wait_procs(children,timeout=4)
        stack.callback(cleanup)
        wait_url(url+("/json/version" if native else "/api/health"))
        pw = stack.enter_context(sync_playwright())
        if native:
            browser=pw.chromium.connect_over_cdp(url)
            ctx=browser.contexts[0]
            page=ctx.pages[0]
            page.wait_for_url("http://127.0.0.1:43173/**")
            ctx.add_init_script(path=drivers/"probe.js")
            page.reload()
            page.wait_for_function("!!window.__TAURI_INTERNALS__")
            assert Path(page.evaluate("async()=>(await window.__TAURI_INTERNALS__.invoke('runtime_info')).root_dir")).resolve()==paths.resolve()
        else:
            browser=pw.chromium.launch(executable_path=str(edge),headless=True)
            stack.callback(browser.close)
            ctx=browser.new_context(viewport={"width":1440,"height":900},locale="en-US",timezone_id="America/New_York")
            ctx.add_init_script("localStorage.setItem('llmusage:locale','en');localStorage.setItem('llmusage:theme','light')")
            ctx.add_init_script(path=drivers/"probe.js")
            page=ctx.new_page()
        seq=100000
        def call(cmd, selection, **options):
            nonlocal seq
            if native:
                seq+=1
                return page.evaluate("([cmd,request])=>window.__TAURI_INTERNALS__.invoke(cmd,{request})",[cmd,{"request_id":seq,"filter":selection,**options}])
            endpoint={"session_analysis":"statistics/sessions","top_sessions":"sessions","hour_of_week":"hour_of_week",
                      "recent_sessions":"statistics/recent-sessions","logs":"logs"}[cmd]
            params={**selection,**options}
            if "include_pricing" in params: params["include_pricing"]="true"
            with closing(urlopen(url+"/api/"+endpoint+"?"+urlencode(params),timeout=15)) as response:
                return json.load(response)
        page.set_default_timeout(8000)
        if visit:
            return visit(page,url,call,database,window_info(proc.pid) if native else None)
        try:
            ui=exercise(page,url)
        except Exception:
            print("page",page.url,page.locator("main").inner_text()[:2400],flush=True)
            if native:
                print("ipc",page.evaluate("async()=>{try {return (await window.__TAURI_INTERNALS__.invoke('session_analysis',{request:{filter:{},request_id:900000}})).summary} catch(e){return String(e)}}"),flush=True)
            raise
        result={"mode":args.mode,"window":window_info(proc.pid) if native else None,"interaction":ui,"oracle":verify(call)}
        if native:
            result["filtered_return"] = native_filtered_return(page)
            try:
                result["csv"] = native_exports(page,env,proc)
            except Exception:
                print("CSV failure view",page.url,page.locator("body").inner_text()[:1400],page.evaluate("window.__bench.requests.slice(-8)"),flush=True)
                raise
        save(args.output/f"74-{args.mode}.json",result)
        print(args.mode, "verified", list(result["oracle"]))

if __name__=="__main__":
    with workspace: run()
