"""Compare the native app's real IPC and rendered overview against the independently annotated fixture."""
import argparse
import ctypes
import functools
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import threading
import time
import uuid

parser = argparse.ArgumentParser()
for option in ("baseline", "fixture", "host", "dist", "output"):
    parser.add_argument("--" + option, required=True, type=Path)
args = parser.parse_args()
sys.path.insert(0, str(args.baseline))
from common import backup, digest, FLAGS, isolate, save, stop, wait_url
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

def main():
    args.output.mkdir(parents=True,exist_ok=True)
    suite="ticket72-native-"+uuid.uuid4().hex[:6]
    env=isolate(suite)
    paths=Path(env["LLMUSAGE_HOME"])
    backup(args.fixture/"edge/llmusage.db",paths/"llmusage.db")
    save(paths/"desktop.json",{"theme":"dark","locale":"en","auto_refresh_ms":0,"filter":{"timezone":"America/New_York"},"window":"all","range_preset":"all"})
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port=sock.getsockname()[1]
    env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]=f"--remote-debugging-port={port} --disable-background-networking"
    class Assets(http.server.SimpleHTTPRequestHandler):
        def log_message(self,*args): pass
    server=http.server.ThreadingHTTPServer(("127.0.0.1",43173), functools.partial(Assets,directory=str(args.dist)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    proc=None
    result={"host_sha256":digest(args.host),"fixture_sha256":digest(args.fixture/"edge/llmusage.db")}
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
            ctx.add_init_script(path=args.baseline/"probe.js")
            page.reload()
            wait_total(page,3028)
            root=page.evaluate("async()=> (await window.__TAURI_INTERNALS__.invoke('runtime_info')).root_dir")
            assert Path(root).resolve()==paths.resolve()
            result["window"]=window_info(proc.pid)
            page.wait_for_timeout(200)
            calls=page.evaluate("window.__bench.requests.map(r=>({name:r.name,bytes:r.bytes}))")
            result["startup"]=calls
            names={r["name"] for r in calls}
            assert {"statistics_summary","statistics_distribution"}.issubset(names)
            assert not {"logs","top_sessions","fetch_quota","dashboard_usage","diagnostics","home_overview","source_options"}.intersection(names),names
            exercise(page,result)
            result["cases"]=verify_native(page,json.loads((args.fixture/"views-oracle.json").read_text(encoding="utf8")))
            result["pass"]=True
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
        save(args.output/"72-native.json",result)

if __name__=="__main__":
    main()
