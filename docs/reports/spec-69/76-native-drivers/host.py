"""Open one isolated, PID-verified Windows Tauri/WebView2 using the archived #69 probe."""
from contextlib import contextmanager, ExitStack
import argparse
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

import psutil
from playwright.sync_api import sync_playwright


def arguments(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("mode", choices=("baseline", "candidate", "interaction"))
    for option in ("package", "database", "host", "dist", "output"):
        parser.add_argument("--" + option, type=Path, required=True)
    parser.add_argument("--oracle", type=Path, help="directory with session-oracle.json for the 96-event interaction")
    return parser.parse_args()


@contextmanager
def open_host(args):
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="llmusage-76-") as scratch, ExitStack() as stack:
        drivers = args.package.resolve() / "drivers"
        sys.path.insert(0, str(drivers))
        sys.dont_write_bytecode = True
        os.environ["LLMUSAGE_BENCH_OUTPUT"] = scratch
        os.environ["LLMUSAGE_BENCH_FIXTURE"] = str(args.database.resolve())
        from common import backup, digest, FLAGS, isolate, save, stop, wait_url
        from native_rect import window_info
        env = isolate("native-" + args.mode)
        home = Path(env["LLMUSAGE_HOME"])
        for folder in ("Documents", "Desktop", "Downloads", "Favorites", "Links", "Pictures"):
            (Path(env["USERPROFILE"]) / folder).mkdir(exist_ok=True)
        known = subprocess.check_output([sys.executable, str(drivers / "knownfolders.py"), "--child"], env=env, text=True)
        assert all(str(Path(env[key])) in known for key in ("USERPROFILE", "APPDATA", "LOCALAPPDATA"))
        backup(args.database, home / "llmusage.db")
        save(home / "desktop.json", {"theme":"dark", "locale":"en", "auto_refresh_ms":0, "window":"all",
             "range_preset":"all", "filter":{"timezone":"UTC"}})
        class Assets(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def handle(self):
                try:
                    super().handle()
                except ConnectionResetError:
                    pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 43173),
                functools.partial(Assets, directory=str(args.dist.resolve())))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.server_close)
        stack.callback(server.shutdown)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = f"--remote-debugging-port={port} --disable-background-networking"
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = 4  # SW_SHOWNOACTIVATE
        proc = subprocess.Popen([args.host.resolve()], cwd=home, env=env, creationflags=FLAGS, startupinfo=startup,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def cleanup():
            children = psutil.Process(proc.pid).children(recursive=True) if proc.poll() is None else []
            stop(proc)
            for child in children:
                try:
                    child.terminate()
                except psutil.NoSuchProcess:
                    pass
            psutil.wait_procs(children, timeout=5)
        stack.callback(cleanup)
        url = f"http://127.0.0.1:{port}"
        wait_url(url + "/json/version")
        pw = stack.enter_context(sync_playwright())
        browser = pw.chromium.connect_over_cdp(url)
        ctx = browser.contexts[0]
        page = ctx.pages[0]
        page.set_default_timeout(15000)
        page.wait_for_url("http://127.0.0.1:43173/**")
        cdp = ctx.new_cdp_session(page)
        cdp.send("Emulation.setTimezoneOverride", {"timezoneId":"UTC"})
        ctx.add_init_script(path=drivers / "probe.js")
        page.clock.set_fixed_time("2026-12-03T12:00:00Z")
        page.reload()
        page.wait_for_function("window.__bench?.requests.some(r => r.runtime?.root)")
        roots = page.evaluate("__bench.requests.flatMap(r=>r.runtime ? [r.runtime.root] : [])")
        assert roots and all(Path(r).resolve() == home.resolve() for r in roots)
        actual = next(w for w in window_info(proc.pid) if w["title"] == "llmusage")
        assert actual["client_px"] == [1600,1000] and actual["dpi"] == 120, actual
        runtime = page.evaluate("""({viewport:[innerWidth,innerHeight,devicePixelRatio], ua:navigator.userAgent,
                                   instant:new Date().toISOString(), zone:Intl.DateTimeFormat().resolvedOptions().timeZone})""")
        assert runtime["viewport"] == [1280,800,1.25] and runtime["zone"] == "UTC", runtime
        metadata = {**runtime, "client_px":actual["client_px"], "dpi":actual["dpi"], "host_sha256":digest(args.host),
                    "database_sha256":digest(args.database), "dist":{f.relative_to(args.dist).as_posix():digest(f)
                    for f in sorted(args.dist.rglob("*")) if f.is_file()}}
        yield page, env, proc, metadata


def settled(page):
    # The idle interval separates call batches. It is excluded from all reported timings.
    page.wait_for_function("""() => {
      const r = window.__bench.requests;
      return r.length && r.every(x => (Number.isFinite(x.bytes) && x.end != null) || x.failure)
        && performance.now() - Math.max(...r.map(x => x.end)) > 350;
    }""", timeout=30000)


def requests(page, start=0):
    return page.evaluate("""i => __bench.requests.slice(i).map(r => ({
      name:r.name, request_bytes:r.req_bytes, response_bytes:r.bytes,
      start_ms:r.start, end_ms:r.end, status:r.ipc_status || r.status, error:r.failure || undefined
    }))""", start)


def save_json(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf8")
