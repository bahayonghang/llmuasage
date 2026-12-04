"""Multi-launch Windows Native Records first-open, hot-switch, and Overview zero-detail harness."""

from collections import Counter
from contextlib import ExitStack, contextmanager
from math import ceil
from pathlib import Path
import argparse
import functools
import http.server
import json
import os
import socket
import statistics
import subprocess
import sys
import tempfile
import threading

import psutil
from playwright.sync_api import sync_playwright

FORBIDDEN_OVERVIEW_CMDS = {
    "logs",
    "recent_sessions",
    "top_sessions",
    "dashboard_usage",
    "trends_daily",
    "fetch_quota",
}


def p95(values):
    if not values:
        return None
    s = sorted(values)
    return round(s[ceil(0.95 * len(s)) - 1], 2)


def med(values):
    if not values:
        return None
    return round(statistics.median(values), 2)


@contextmanager
def open_host(
    package: Path, database: Path, host: Path, dist: Path, clock: str, mode: str
):
    with (
        tempfile.TemporaryDirectory(prefix="llmusage-perf-native-") as scratch,
        ExitStack() as stack,
    ):
        drivers = package.resolve() / "drivers"
        if str(drivers) not in sys.path:
            sys.path.insert(0, str(drivers))
        sys.dont_write_bytecode = True
        os.environ["LLMUSAGE_BENCH_OUTPUT"] = scratch
        os.environ["LLMUSAGE_BENCH_FIXTURE"] = str(database.resolve())
        from common import FLAGS, backup, digest, isolate, save, stop, wait_url
        from native_rect import window_info

        import common

        common.ROOT = Path(scratch)
        env = isolate("native-" + mode)
        home = Path(env["LLMUSAGE_HOME"])
        for folder in (
            "Documents",
            "Desktop",
            "Downloads",
            "Favorites",
            "Links",
            "Pictures",
        ):
            (Path(env["USERPROFILE"]) / folder).mkdir(exist_ok=True)
        known = subprocess.check_output(
            [sys.executable, str(drivers / "knownfolders.py"), "--child"],
            env=env,
            text=True,
        )
        assert all(
            str(Path(env[key])) in known
            for key in ("USERPROFILE", "APPDATA", "LOCALAPPDATA")
        )
        backup(database, home / "llmusage.db")
        save(
            home / "desktop.json",
            {
                "theme": "dark",
                "locale": "en",
                "auto_refresh_ms": 0,
                "window": "all",
                "range_preset": "all",
                "filter": {"timezone": "UTC"},
            },
        )

        class Assets(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def handle(self):
                try:
                    super().handle()
                except ConnectionResetError:
                    pass

        class ReusableHTTPServer(http.server.ThreadingHTTPServer):
            allow_reuse_address = True

        server = ReusableHTTPServer(
            ("127.0.0.1", 43173),
            functools.partial(Assets, directory=str(dist.resolve())),
        )
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.server_close)
        stack.callback(server.shutdown)

        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
            f"--remote-debugging-port={port} --disable-background-networking"
        )
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = 4  # SW_SHOWNOACTIVATE
        proc = subprocess.Popen(
            [host.resolve()],
            cwd=home,
            env=env,
            creationflags=FLAGS,
            startupinfo=startup,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )

        def cleanup():
            children = (
                psutil.Process(proc.pid).children(recursive=True)
                if proc.poll() is None
                else []
            )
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
        cdp.send("Emulation.setTimezoneOverride", {"timezoneId": "UTC"})
        ctx.add_init_script(path=drivers / "probe.js")
        page.clock.set_fixed_time(clock)
        page.reload()
        page.wait_for_function("window.__bench?.requests.some(r => r.runtime?.root)")
        roots = page.evaluate(
            "__bench.requests.flatMap(r=>r.runtime ? [r.runtime.root] : [])"
        )
        assert roots and all(Path(r).resolve() == home.resolve() for r in roots)
        actual = next(w for w in window_info(proc.pid) if w["title"] == "llmusage")
        assert actual["client_px"] == [1600, 1000] and actual["dpi"] == 120, actual
        runtime = page.evaluate(
            """({viewport:[innerWidth,innerHeight,devicePixelRatio], ua:navigator.userAgent,
                 instant:new Date().toISOString(), zone:Intl.DateTimeFormat().resolvedOptions().timeZone})"""
        )
        assert runtime["viewport"] == [1280, 800, 1.25] and runtime["zone"] == "UTC", (
            runtime
        )
        metadata = {
            **runtime,
            "client_px": actual["client_px"],
            "dpi": actual["dpi"],
            "host_sha256": digest(host),
            "database_sha256": digest(database),
            "dist": {
                f.relative_to(dist).as_posix(): digest(f)
                for f in sorted(dist.rglob("*"))
                if f.is_file()
            },
        }
        yield page, metadata


def settled(page):
    page.wait_for_function(
        """() => {
          const r = window.__bench.requests;
          return r.length && r.every(x => (Number.isFinite(x.bytes) && x.end != null) || x.failure)
            && performance.now() - Math.max(...r.map(x => x.end)) > 350;
        }""",
        timeout=30000,
    )


def get_requests(page, start=0):
    return page.evaluate(
        """i => __bench.requests.slice(i).map(r => ({
          name: r.name,
          request_bytes: r.req_bytes,
          response_bytes: r.bytes,
          start_ms: r.start,
          end_ms: r.end,
          duration_ms: (r.start != null && r.end != null) ? +(r.end - r.start).toFixed(2) : null,
          status: r.ipc_status || r.status,
          error: r.failure || undefined
        }))""",
        start,
    )


def measure_click(page, selector, expected, description):
    settled(page)
    index = len(get_requests(page))
    page.evaluate(
        """({selector, expected}) => {
          const result = window.__operation = {};
          const text = el => el?.textContent.trim().replace(/ Token$/, '');
          document.addEventListener('click', event => {
            const button = event.target.closest(selector);
            if (!button) throw new Error('unexpected click target');
            Object.assign(result, {click: performance.now(), trusted: event.isTrusted});
            function frame() {
              const now = performance.now();
              if (result.feedback_ms == null && (button.getAttribute('aria-pressed') === 'true'
                  || button.getAttribute('aria-current'))) {
                result.feedback_ms = +(now - result.click).toFixed(2);
              }
              const hashOk = !expected.hash || expected.hash === location.hash;
              const content = document.querySelector(expected.selector);
              const visible = content && content.getClientRects().length > 0 &&
                getComputedStyle(content).visibility !== 'hidden';
              const found = visible && (expected.attribute ? content.getAttribute(expected.attribute) : text(content));
              if (result.row_ready_ms == null && hashOk && found === expected.value) {
                result.row_ready_ms = +(now - result.click).toFixed(2);
              }
              const panel = expected.panel && document.querySelector(expected.panel);
              const panelVisible = panel && panel.getClientRects().length > 0 &&
                getComputedStyle(panel).visibility !== 'hidden';
              const panelOk = !expected.panel || (panelVisible && text(panel) === expected.panel_value);
              if (expected.panel && result.subtotal_ready_ms == null && hashOk && panelOk) {
                result.subtotal_ready_ms = +(now - result.click).toFixed(2);
              }
              const rect = (panel || content)?.getBoundingClientRect();
              if (result.ready_ms == null && hashOk && found === expected.value && panelOk &&
                  rect?.bottom > 0 && rect?.top < innerHeight) {
                result.ready_ms = +(now - result.click).toFixed(2);
                result.observed = found;
                result.visible = panel ? text(panel) : found;
              }
              if ((result.ready_ms == null || result.feedback_ms == null) && now - result.click < 20000)
                requestAnimationFrame(frame);
            }
            requestAnimationFrame(frame);
          }, {capture: true, once: true});
        }""",
        {"selector": selector, "expected": expected},
    )
    page.locator(selector).first.click()
    page.wait_for_function(
        "__operation.ready_ms != null && __operation.feedback_ms != null", timeout=20000
    )
    settled(page)
    result = page.evaluate("__operation")
    assert result["trusted"] and result["observed"] == expected["value"], result
    ipc = get_requests(page, index)
    click_t = result["click"]
    for c in ipc:
        if c["start_ms"] is not None:
            c["rel_start_ms"] = round(c["start_ms"] - click_t, 2)
        if c["end_ms"] is not None:
            c["rel_end_ms"] = round(c["end_ms"] - click_t, 2)
    return {
        "action": description,
        "expected": expected["value"],
        **result,
        "ipc_calls": len(ipc),
        "request_bytes": sum(c["request_bytes"] or 0 for c in ipc),
        "response_bytes": sum(c["response_bytes"] or 0 for c in ipc),
        "commands": dict(Counter(c["name"] for c in ipc)),
        "ipc": ipc,
    }


def summarize_phase(items):
    by_cmd = {}
    for item in items:
        for c in item["ipc"]:
            by_cmd.setdefault(c["name"], []).append(c)
    cmd_summary = {
        name: {
            "count": len(calls),
            "median_ms": med(
                [c["duration_ms"] for c in calls if c["duration_ms"] is not None]
            ),
            "p95_ms": p95(
                [c["duration_ms"] for c in calls if c["duration_ms"] is not None]
            ),
            "median_rel_start_ms": med(
                [c["rel_start_ms"] for c in calls if "rel_start_ms" in c]
            ),
            "median_rel_end_ms": med(
                [c["rel_end_ms"] for c in calls if "rel_end_ms" in c]
            ),
            "max_response_bytes": max((c["response_bytes"] or 0) for c in calls),
        }
        for name, calls in sorted(by_cmd.items())
    }
    return {
        "samples": len(items),
        "feedback_ms": {
            "raw": [x["feedback_ms"] for x in items],
            "median": med([x["feedback_ms"] for x in items]),
            "p95": p95([x["feedback_ms"] for x in items]),
        },
        "row_ready_ms": {
            "raw": [x.get("row_ready_ms") for x in items],
            "median": med(
                [x["row_ready_ms"] for x in items if x.get("row_ready_ms") is not None]
            ),
            "p95": p95(
                [x["row_ready_ms"] for x in items if x.get("row_ready_ms") is not None]
            ),
        },
        "subtotal_ready_ms": {
            "raw": [
                x.get("subtotal_ready_ms")
                for x in items
                if x.get("subtotal_ready_ms") is not None
            ],
            "median": med(
                [
                    x["subtotal_ready_ms"]
                    for x in items
                    if x.get("subtotal_ready_ms") is not None
                ]
            ),
            "p95": p95(
                [
                    x["subtotal_ready_ms"]
                    for x in items
                    if x.get("subtotal_ready_ms") is not None
                ]
            ),
        },
        "ready_ms": {
            "raw": [x["ready_ms"] for x in items],
            "median": med([x["ready_ms"] for x in items]),
            "p95": p95([x["ready_ms"] for x in items]),
        },
        "ipc_calls_per_action": [x["ipc_calls"] for x in items],
        "response_bytes_per_action": [x["response_bytes"] for x in items],
        "ipc_by_command": cmd_summary,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--label", required=True)
    ap.add_argument("--revision", required=True)
    ap.add_argument("--package", type=Path, required=True)
    ap.add_argument("--database", type=Path, required=True)
    ap.add_argument("--host", type=Path, required=True)
    ap.add_argument("--dist", type=Path, required=True)
    ap.add_argument("--output", type=Path, required=True)
    ap.add_argument("--launches", type=int, default=5)
    ap.add_argument("--clock", default="2026-12-04T12:00:00Z")
    args = ap.parse_args()

    records_expected = {
        "selector": '[data-testid^="logs-row-"]',
        "attribute": "data-testid",
        "value": "logs-row-opencode:range-fixture:59:23:15",
        "hash": "#records",
        "panel": ".record-subtotals dd",
        "panel_value": "528,240",
    }
    overview_expected = {
        "selector": "#overview-total",
        "value": "528,240",
        "hash": "#overview",
    }

    launches = []
    runtime_meta = None
    for i in range(1, args.launches + 1):
        with open_host(
            args.package, args.database, args.host, args.dist, args.clock, args.label
        ) as (page, metadata):
            runtime_meta = metadata
            page.wait_for_function(
                "document.querySelector('#overview-total')?.textContent.trim().replace(/ Token$/, '') === '528,240'"
            )
            settled(page)
            # Dwell 1.5s idle on Overview to prove zero background/idle detail or quota prefetch.
            page.wait_for_timeout(1500)
            cold_overview_ipc = get_requests(page, 0)
            cold_cmds = Counter(c["name"] for c in cold_overview_ipc)
            forbidden_seen = sorted(set(cold_cmds) & FORBIDDEN_OVERVIEW_CMDS)
            assert not forbidden_seen, (
                f"Forbidden Overview IPCs seen: {forbidden_seen} ({cold_cmds})"
            )
            assert not any("quota" in name for name in cold_cmds), (
                f"Quota IPC seen on Overview: {cold_cmds}"
            )

            first_records = measure_click(
                page, '[data-testid="nav-records"]', records_expected, "first-records"
            )
            assert not any("quota" in c["name"] for c in first_records["ipc"])

            return_overview = measure_click(
                page,
                '[data-testid="nav-overview"]',
                overview_expected,
                "return-overview",
            )
            hot_records = measure_click(
                page, '[data-testid="nav-records"]', records_expected, "hot-records"
            )

            launches.append(
                {
                    "launch": i,
                    "cold_overview": {
                        "dwell_ms": 1500,
                        "ipc_calls": len(cold_overview_ipc),
                        "response_bytes": sum(
                            c["response_bytes"] or 0 for c in cold_overview_ipc
                        ),
                        "commands": dict(cold_cmds),
                        "forbidden_detail_or_quota_calls": 0,
                        "ipc": cold_overview_ipc,
                    },
                    "first_records": first_records,
                    "return_overview": return_overview,
                    "hot_records": hot_records,
                }
            )
            print(
                f"[{args.label}] launch {i}/{args.launches}: "
                f"overview_ipcs={dict(cold_cmds)} | "
                f"first_records feedback={first_records['feedback_ms']}ms "
                f"row={first_records.get('row_ready_ms')}ms "
                f"subtotal={first_records.get('subtotal_ready_ms')}ms "
                f"ready={first_records['ready_ms']}ms ({first_records['ipc_calls']} IPCs, {first_records['response_bytes']} B) | "
                f"hot_records ready={hot_records['ready_ms']}ms ({hot_records['ipc_calls']} IPCs)",
                flush=True,
            )

    summary = {
        "cold_overview": {
            "launches": len(launches),
            "ipc_calls_per_launch": [x["cold_overview"]["ipc_calls"] for x in launches],
            "commands_per_launch": [x["cold_overview"]["commands"] for x in launches],
            "forbidden_detail_or_quota_calls_total": sum(
                x["cold_overview"]["forbidden_detail_or_quota_calls"] for x in launches
            ),
        },
        "first_records": summarize_phase([x["first_records"] for x in launches]),
        "return_overview": summarize_phase([x["return_overview"] for x in launches]),
        "hot_records": summarize_phase([x["hot_records"] for x in launches]),
    }
    out = {
        "label": args.label,
        "revision": args.revision,
        "clock": args.clock,
        "runtime": runtime_meta,
        "summary": summary,
        "launches": launches,
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(out, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )
    print(f"SAVED {args.output}")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
