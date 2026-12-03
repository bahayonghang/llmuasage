"""Compare the native app's real IPC and rendered overview against the independently annotated fixture."""
import argparse
import base64
from contextlib import closing
import functools
import http.server
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

parser = argparse.ArgumentParser()
for option in ("baseline", "fixture", "host", "dist", "output"):
    parser.add_argument("--" + option, required=True, type=Path)
args = parser.parse_args()
sys.dont_write_bytecode = True
args.baseline = args.baseline.resolve()
args.fixture = args.fixture.resolve()
args.host = args.host.resolve()
args.dist = args.dist.resolve()
drivers = args.baseline / "drivers"
workspace = tempfile.TemporaryDirectory(prefix="llmusage-72-native-")
os.environ["LLMUSAGE_BENCH_OUTPUT"] = workspace.name
os.environ["LLMUSAGE_BENCH_FIXTURE"] = str(args.fixture / "edge/llmusage.db")
sys.path.insert(0, str(drivers))
from common import backup, digest, FLAGS, isolate, save, stop
from native_rect import window_info
import psutil
from playwright.sync_api import sync_playwright

def wait_total(page, tokens):
    page.wait_for_function("v => document.querySelector('#overview-total')?.textContent.replaceAll(',', '') === String(v)", arg=tokens)
    page.locator("[data-stat-trend]").wait_for()

mapping = {"event_count":"events", "session_count":"sessions", "active_days":"active_days",
           "total_tokens":"tokens", "input_tokens":"input", "output_tokens":"output",
           "cache_read_tokens":"cache_read", "cache_creation_tokens":"cache_write",
           "reasoning_output_tokens":"reasoning", "unclassified_tokens":"unclassified", "excess_tokens":"excess",
           "priced_records":"priced", "cache_read_share":"cache_read_share"}

def verify_native(page, fixture):
    observed = {}
    for i, (name, item) in enumerate(fixture.items()):
        request = {"filter":item["query"],"request_id":80000+i*2}
        summary, dist = page.evaluate("""async r => {
          const call = window.__TAURI_INTERNALS__.invoke;
          return [await call('statistics_summary',{request:r}), await call('statistics_distribution',{request:{...r,request_id:r.request_id+1}})];
        }""", request)
        for actual, expected in mapping.items():
            assert summary[actual] == item["summary"][expected], (name,actual,summary[actual],item["summary"])
        assert summary["cost_usd"] == (item["summary"]["known_usd"] if item["summary"]["priced"] else None)
        for axis in ("periods","models","sources"):
            assert sum(r["total_tokens"] for r in dist[axis]) == item["summary"]["tokens"]
            assert sum(r["event_count"] for r in dist[axis]) == item["summary"]["events"]
            assert sum(r["priced_records"] for r in dist[axis]) == item["summary"]["priced"]
            assert sum(r["cost_usd"] or 0 for r in dist[axis]) == item["summary"]["known_usd"]
        for field,axis in (("model","models"),("source","sources")):
            expected=item[field]
            assert [r["name"] for r in dist[axis][:5]] == [r[field] for r in expected[:5]]
            if len(expected)>5:
                assert dist[axis][-1]["name"] is None
                assert dist[axis][-1]["total_tokens"] == sum(r["tokens"] for r in expected[5:])
        observed[name] = {"summary":summary,"periods":len(dist["periods"]),"sources":len(dist["sources"]),"models":len(dist["models"])}
    return observed

def exercise(page, result):
    wait_total(page,3028)
    summary = page.locator("#statistics-summary")
    expected={"event_count":"96","session_count":"63","active_days":"3","input_tokens":"2,945","output_tokens":"34","cache_read_tokens":"42","cache_creation_tokens":"6"}
    for key,value in expected.items():
        assert summary.locator(f"[data-stat-metric={key}] b").inner_text() == value
    assert "Partially priced" in summary.inner_text() and "0.375" in summary.inner_text()
    assert page.locator("[data-stat-filter=source][data-value=codex]").inner_text().endswith("3,016")
    view = page.evaluate("({width:innerWidth,height:innerHeight,dpr:devicePixelRatio,scroll:document.documentElement.scrollWidth})")
    for key in ["#overview-total",".applied-scope","[data-stat-trend]"]:
        bb=page.locator(key).bounding_box()
        assert bb and bb["y"] < view["height"],(key,bb,view)
    assert page.locator(".stat-rankings").bounding_box()["x"] > page.locator("[data-stat-trend]").bounding_box()["x"]
    result["viewport"]=view
    page.screenshot(path=args.output/"72-native-dark.png")
    page.locator(".stat-details summary").focus()
    page.keyboard.press("Enter")
    for key,value in (("reasoning_output_tokens","10"),("unclassified_tokens","2"),("excess_tokens","1")):
        assert summary.locator(f"[data-stat-metric={key}] b").inner_text()==value
    page.locator("[data-stat-period]").focus()
    previous=page.locator("[data-stat-readout]").inner_text()
    page.keyboard.press("ArrowRight")
    assert page.locator("[data-stat-readout]").inner_text()!=previous
    result["keyboard_bucket"]=page.locator("[data-stat-readout]").inner_text()
    for dimension, name, expected in [("source","omp",9),("model","ties",2860)]:
        rank=page.locator(f'[data-stat-filter="{dimension}"][data-value="{name}"]')
        rank.focus()
        page.keyboard.press("Enter")
        wait_total(page,expected)
        assert page.locator(f'[data-stat-filter="{dimension}"][aria-pressed=true]').is_visible()
        clear=page.locator(f'[data-stat-filter="{dimension}"][data-value=""]')
        clear.focus()
        page.keyboard.press("Enter")
        wait_total(page,3028)
    result["visible_summary"]=summary.inner_text()
    page.clock.set_fixed_time("2026-12-03T12:00:00Z")
    page.locator('[data-stat-filter="source"][data-value="codex"]').click()
    wait_total(page,3016)
    page.get_by_test_id("range-today").click()
    recovery=page.get_by_role("button",name="View all time")
    recovery.wait_for()
    assert page.locator("#overview-total").inner_text()=="0"
    latest=summary.get_by_text("Latest matching record",exact=False).inner_text()
    assert "2026-11-02" in latest, latest
    recovery.focus()
    page.keyboard.press("Enter")
    wait_total(page,3016)
    assert page.locator('[data-stat-filter="source"][data-value="codex"]').get_attribute("aria-pressed")=="true"
    result["empty_range_recovery"]={"latest":latest,"source":"codex","restored_tokens":3016}

def rendered_cases(page, fixtures):
    readings = {}
    for name, item in fixtures.items():
        q = item["query"]
        page.clock.set_fixed_time(q.get("as_of","2026-12-03T12:00:00Z"))
        prefs = {"theme":"dark","locale":"en","auto_refresh_ms":0,"window":"all","range_preset":q["range"],
                 "filter":{k:v for k,v in q.items() if k not in ("as_of","range")}}
        page.evaluate("prefs=>window.__TAURI_INTERNALS__.invoke('save_prefs',{prefs})",prefs)
        page.reload()
        expected=item["summary"]
        page.wait_for_function("v=>document.querySelector('#overview-total')?.textContent.replaceAll(',','')===String(v)",arg=expected["tokens"])
        panel=page.locator("#statistics-summary")
        panel.locator("summary").click()
        for key in ("event_count","session_count","active_days","input_tokens","output_tokens","cache_read_tokens","cache_creation_tokens","reasoning_output_tokens","unclassified_tokens","excess_tokens"):
            text=panel.locator(f"[data-stat-metric={key}] b").inner_text()
            assert int(text.replace(",",""))==expected[mapping[key]],(name,key,text)
        cost=panel.locator("[data-stat-metric=cost_usd]").inner_text()
        share=panel.locator("[data-stat-metric=cache_read_share]").inner_text()
        if name=="codex_130":
            assert "40%" in share
            page.screenshot(path=args.output/"72-native-codex.png")
        if name=="priced_zero": assert "0.00" in cost
        if not expected["priced"]: assert "No pricing" in cost
        readings[name]={"tokens":expected["tokens"],"sessions":expected["sessions"],"cost":cost,"cache_share":share}
    return readings

def check_csv(page, proc, env):
    # Reuse the baseline's PID/owner-checked native file-dialog driver.
    prefs={"theme":"dark","locale":"en","auto_refresh_ms":0,"window":"all","range_preset":"all","filter":{"timezone":"UTC"}}
    page.evaluate("prefs=>window.__TAURI_INTERNALS__.invoke('save_prefs',{prefs})",prefs)
    page.reload()
    wait_total(page,3028)
    destination=Path(env["USERPROFILE"])/"Documents"/"statistics-export.csv"
    destination.parent.mkdir(exist_ok=True)
    assert not destination.exists()
    page.get_by_test_id("export-csv").click()
    subprocess.run([sys.executable,"-B","-c","from edge_csv import save_dialog; from pathlib import Path; import sys; save_dialog(int(sys.argv[1]),Path(sys.argv[2]))",
        str(proc.pid),str(destination)],cwd=drivers,check=True,timeout=15)
    for _ in range(100):
        if destination.is_file() and destination.stat().st_size: break
        page.wait_for_timeout(50)
    golden=json.loads((args.baseline/"edge-csv.json").read_text(encoding="utf8"))
    previous=base64.b64decode(golden["golden_base64"],validate=True)
    assert previous.count(b"Sessions,66\r\n")==1
    assert destination.read_bytes()==previous.replace(b"Sessions,66\r\n",b"Sessions,63\r\n")
    return {"bytes":destination.stat().st_size,"sha256":digest(destination),"diff":"Sessions,66 -> Sessions,63"}

def verify_host(result, fixtures, singleton=False):
    args.output.mkdir(parents=True,exist_ok=True)
    env=isolate("ticket72-single-native" if singleton else "ticket72-native")
    known_paths=subprocess.check_output([sys.executable,str(drivers/"knownfolders.py"),"--child"],env=env,text=True)
    for key in ("USERPROFILE","APPDATA","LOCALAPPDATA"):
        assert str(Path(env[key])) in known_paths, (key,known_paths)
    paths=Path(env["LLMUSAGE_HOME"])
    backup(args.fixture/"edge/llmusage.db",paths/"llmusage.db")
    if singleton:
        with closing(sqlite3.connect(paths/"llmusage.db")) as db, db:
            db.execute("DELETE FROM usage_event WHERE event_key <> ?", ("codex:exact",))
            assert db.execute("SELECT event_key,total_tokens FROM usage_event").fetchall()==[("codex:exact",130)]
    save(paths/"desktop.json",{"theme":"dark","locale":"en","auto_refresh_ms":0,"filter":{"timezone":"America/New_York"},"window":"all","range_preset":"all"})
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port=sock.getsockname()[1]
    env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]=f"--remote-debugging-port={port} --disable-background-networking"
    class Assets(http.server.SimpleHTTPRequestHandler):
        def log_message(self,*args): pass
        def handle(self):
            try:
                super().handle()
            except ConnectionResetError:
                pass  # WebView2 can close an idle connection on reload.
    server=http.server.ThreadingHTTPServer(("127.0.0.1",43173), functools.partial(Assets,directory=str(args.dist)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    proc=None
    try:
        with sync_playwright() as pw:
            startup=subprocess.STARTUPINFO()
            startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
            startup.wShowWindow=4
            proc=subprocess.Popen([str(args.host)],env=env,cwd=paths,creationflags=FLAGS,startupinfo=startup)
            url=f"http://127.0.0.1:{port}"
            for _ in range(200):
                try:
                    import urllib.request
                    urllib.request.urlopen(url+"/json/version",timeout=.25).close()
                    break
                except OSError: time.sleep(.075)
            browser=pw.chromium.connect_over_cdp(url)
            ctx=browser.contexts[0]
            page=ctx.pages[0]
            page.set_default_timeout(8000)
            page.wait_for_url("http://127.0.0.1:43173/**")
            ctx.add_init_script(path=drivers/"probe.js")
            page.reload()
            wait_total(page,130 if singleton else 3028)
            root=page.evaluate("async()=> (await window.__TAURI_INTERNALS__.invoke('runtime_info')).root_dir")
            assert Path(root).resolve()==paths.resolve()
            if singleton:
                # A record drill belongs to Records. Use a second SQLite backup for its
                # exact event and the normal global date control on the native overview.
                item=fixtures["codex_130"]
                date_selection={**item, "query":{**item["query"], "range":"custom"}}
                sample=rendered_cases(page,{"codex_130":date_selection})["codex_130"]
                result["singleton_visible"]={"event_key":"codex:exact", "range":"custom", **sample}
                return
            result["window"]=window_info(proc.pid)
            page.wait_for_timeout(200)
            calls=page.evaluate("window.__bench.requests.map(r=>({name:r.name,bytes:r.bytes}))")
            result["startup"]=calls
            names={r["name"] for r in calls}
            assert {"statistics_summary","statistics_distribution"}.issubset(names)
            assert not {"logs","top_sessions","fetch_quota","dashboard_usage","diagnostics","home_overview","source_options"}.intersection(names),names
            exercise(page,result)
            result["cases"]=verify_native(page,fixtures)
            result["rendered_cases"]=rendered_cases(page,{name:item for name,item in fixtures.items() if name!="codex_130"})
            result["csv"]=check_csv(page,proc,env)
            page.get_by_test_id("nav-records").click()
            page.wait_for_function("document.querySelector('.record-subtotals dd')?.textContent==='3,028'")
            page.wait_for_function("document.querySelectorAll('[data-testid^=logs-row-]').length===20")
            page.locator('#record-chart [data-split="source"]').click()
            page.locator('#record-chart [data-rank]').filter(has_text="omp").press("Enter")
            page.wait_for_function("document.querySelector('.record-subtotals dd')?.textContent==='9'")
            page.wait_for_function("document.querySelectorAll('[data-testid^=logs-row-]').length===1")
            page.get_by_test_id("nav-overview").click()
            wait_total(page,3028)
            result["records_navigation"]={"full_tokens":3028,"first_page":20,"omp_tokens":9,"omp_rows":1,"returned_overview":3028}
    finally:
        server.shutdown()
        server.server_close()
        if proc:
            children=psutil.Process(proc.pid).children(recursive=True) if proc.poll() is None else []
            stop(proc)
            for child in children:
                try: child.terminate()
                except psutil.NoSuchProcess: pass
            psutil.wait_procs(children,timeout=3)
if __name__=="__main__":
    with workspace:
        fixtures=json.loads((args.fixture/"views-oracle.json").read_text(encoding="utf8"))
        result={"host_sha256":digest(args.host),"fixture_sha256":digest(args.fixture/"edge/llmusage.db")}
        try:
            verify_host(result,fixtures)
            verify_host(result,fixtures,singleton=True)
            result["pass"]=True
        finally:
            save(args.output/"72-native.json",result)
