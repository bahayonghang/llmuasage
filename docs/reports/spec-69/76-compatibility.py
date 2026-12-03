"""Exercise the real CLI, Edge downloads, public dashboard and static export packages on Windows.

Use with the #69 synthetic accounting fixture. All product writes use disposable SQLite backups.
Run --help for inputs. The only retained output is the portable JSON receipt.
"""
import argparse
import base64
import csv
import hashlib
import io
import json
import os
import re
import runpy
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
from collections import defaultdict
from contextlib import closing, contextmanager
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright


VIEWS = ("overview", "records", "sessions")
QUERY = "range=all&timezone=UTC&as_of=2026-11-04T12:00:00Z"
RAW = "SPEC76_PRIVATE_RAW_9EB"
RAW_PATH = "/fixture/private/retained-76.jsonl"
PRIVATE_ROUTES = (
    "statistics/recent-sessions", "statistics/sessions", "statistics/distribution", "overview",
    "trends", "trends_daily", "models", "sources", "projects", "costs", "activity", "tools",
    "explorer", "optimize", "compare/models", "compare", "home_overview", "source-summary",
    "heatmap", "sessions", "hour_of_week", "logs", "diagnostics", "jobs/receipt",
)
MESSAGES = {
    "distribution": "This snapshot does not contain a local record distribution.",
    "logs": "Event logs are available only in the live dashboard.",
    "analysis": "Daily session activity and project/model distributions are available in the local dashboard.",
    "recent": "The full session list is available in the live local dashboard.",
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def packed(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def check_fixture(path, expected):
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        rows = db.execute("SELECT * FROM usage_event ORDER BY event_key").fetchall()
        buckets = db.execute("SELECT * FROM usage_bucket_30m ORDER BY host_id, source, provider_label, model, hour_start, project_hash").fetchall()
        members = db.execute("SELECT event_key,source,session_id,source_path_hash,total_tokens FROM usage_event").fetchall()
    canonical = {key: item["key"] for item in expected["recent"] for key in item["members"]}
    assert set(canonical) == {r[0] for r in members}
    historical = defaultdict(set)
    for key, source, session, path_key, _ in members:
        historical[canonical[key]].add(source + ":" + (session or path_key or key))
    split_groups = {k: sorted(v) for k, v in sorted(historical.items()) if len(v) > 1}
    legacy_count = len(set.union(*historical.values()))
    assert (len(rows), sum(r[4] for r in members), legacy_count, len(historical)) == (96, 3028, 66, 63)
    assert set(split_groups) == {"codex:shared", "codex:archive:run", "claude:archive:run"}
    return {"events": len(rows), "tokens": 3028, "buckets": len(buckets), "legacy_sessions": legacy_count,
            "canonical_sessions": len(historical), "legacy_keys_split_by_canonical_group": split_groups,
            "events_row_sha256": sha(packed(rows)), "buckets_row_sha256": sha(packed(buckets))}


@contextmanager
def static_site(site):
    class Static(SimpleHTTPRequestHandler):
        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", free_port()), partial(Static, directory=site)) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def free_port():
    while True:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        if port != 43173:
            return port


@contextmanager
def serve(cli, env, common, public=False):
    port = free_port()
    origin = f"http://127.0.0.1:{port}"
    cmd = [cli, "serve", "--no-open", "--port", str(port)]
    if public:
        cmd.append("--public")
    proc = subprocess.Popen(cmd, env=env, creationflags=common.FLAGS,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        common.wait_url(origin + "/api/health")
        assert proc.poll() is None
        yield origin
    finally:
        common.stop(proc)


def fetch(origin, path):
    try:
        with urlopen(origin + path, timeout=8) as response:
            return response.status, response.read()
    except HTTPError as error:
        return error.code, error.read()


class Visit:
    def __init__(self, browser, origin):
        self.page = browser.new_page(viewport={"width": 1440, "height": 900}, timezone_id="UTC",
                                     locale="en-US", accept_downloads=True)
        self.page.set_default_timeout(7500)
        self.page.add_init_script("localStorage.setItem('llmusage:locale','en'); localStorage.setItem('llmusage:autoRefreshMs','0');")
        self.requests = []
        self.status = []
        self.errors = []

        def path(url):
            if url.startswith(origin + "/"):
                parts = urlsplit(url)
                return parts.path + ("?" + parts.query if parts.query else "")
            return "<outside static or product origin>"

        self.page.on("request", lambda req: self.requests.append(path(req.url)))
        self.page.on("response", lambda res: self.status.append([path(res.url), res.status]))
        self.page.on("pageerror", lambda exc: self.errors.append(str(exc)))
        self.origin = origin

    def open(self, suffix):
        self.page.goto(self.origin + "/" + suffix, wait_until="networkidle")

    def settled(self):
        self.page.wait_for_load_state("networkidle")
        text = self.page.locator("body").inner_text()
        assert not re.search(r"Loading the core dashboard|Reading usage distribution…", text)
        assert not self.page.locator("#dashboard-load :is([data-phase=error],[data-phase=core],[data-phase=secondary]):visible").count()
        assert not self.errors and "<outside static or product origin>" not in self.requests
        return text

    def api(self):
        return [p for p in self.requests if p.startswith("/api/")]


def offline(browser, site, legacy, retry=False):
    answers = {}
    assets = {}
    snapshot = read_json(site / "snapshot.json")
    rank = [r["total_tokens"] for r in snapshot["top_sessions"]]
    assert rank[0] == 1375 and snapshot["overview"]["total_events"] == 96
    with static_site(site) as origin:
        for view in VIEWS:
            visit = Visit(browser, origin)
            visit.open("#" + view)
            text = visit.settled()
            assert visit.page.locator("body").get_attribute("data-mode") == "snapshot"
            assert not visit.api() and all(status < 400 for _, status in visit.status)
            assert visit.requests.count("/snapshot.json") == 1
            visible = [message for message in MESSAGES.values() if message in text]
            if legacy or view == "overview":
                assert "3,028" in text
            if view == "records" and not legacy:
                assert all(MESSAGES[k] in visible for k in ("distribution", "logs"))
            if view == "sessions" and not legacy:
                assert all(MESSAGES[k] in visible for k in ("analysis", "recent"))
            ranking = []
            if legacy or view == "sessions":
                cells = visit.page.locator(".top-session-value:visible").all_text_contents()
                ranking = [int(c.replace(",", "").strip()) for c in cells]
                assert ranking == rank[:len(ranking)] and len(ranking) == 10
            if not legacy:
                assert visit.page.locator(f'aside nav a[data-target="{view}"]').get_attribute("aria-current") == "location"
            answers[view] = {"requested_hash": view, "static_requests": len(visit.requests),
                             "resource_indices": [assets.setdefault(p, len(assets)) for p in visit.requests],
                             "snapshot_reads": 1, "api": visit.api(), "failed_statuses": [],
                             "page_errors": visit.errors, "pending_core_visible": False,
                             "visible_total_3028": "3,028" in text, "ranking_tokens": ranking,
                             "visible_fallbacks": visible}
            visit.page.close()
        if retry:
            visit = Visit(browser, origin)
            calls = []

            def intercept(route):
                calls.append(1)
                if len(calls) == 1:
                    route.fulfill(status=503, body="Synthetic snapshot read unavailable")
                else:
                    route.continue_()

            visit.page.route("**/snapshot.json", intercept)
            visit.open("#records")
            button = visit.page.locator("[data-dashboard-retry]:visible")
            expect(button).to_have_count(1)
            error = visit.page.locator("#dashboard-load").inner_text()
            button.click()
            expect(visit.page.locator("#dashboard-load")).to_have_text("")
            text = visit.settled()
            statuses = [status for path, status in visit.status if path == "/snapshot.json"]
            assert MESSAGES["distribution"] in text and len(calls) == 2 and statuses == [503, 200]
            assert not visit.api()
            answers["retry"] = {"snapshot_statuses": statuses, "before_click": error, "after_click": MESSAGES["distribution"],
                                "resource_indices": [assets.setdefault(p, len(assets)) for p in visit.requests],
                                "visible_error_after": False, "api": visit.api(), "page_errors": visit.errors}
            visit.page.close()
    return {"resource_paths": list(assets), **answers}


def asset_hash(site):
    manifest = {p.relative_to(site).as_posix(): sha(p.read_bytes()) for p in site.rglob("*")
                if p.is_file() and p.name != "snapshot.json"}
    return sha(packed(manifest))


def export_site(cli, env, flags, path):
    subprocess.run([cli, "export", "html", "--out", path], env=env, capture_output=True, check=True, creationflags=flags)
    assert (path / "index.html").is_file()


def csv_downloads(browser, origin, directory, old, describe, golden):
    answers = {}
    goal = golden if old else golden.replace(b"Sessions,66\r\n", b"Sessions,63\r\n")
    for view in ("overview",) if old else VIEWS:
        visit = Visit(browser, origin)
        visit.open("?" + QUERY + "#" + view)
        if view == "overview":
            expect(visit.page.locator("#overview-total")).to_have_text("3,028")
        elif view == "records":
            expect(visit.page.locator("[data-log-key]")).to_have_count(20)
        else:
            expect(visit.page.locator("[data-session-id]").first).to_be_visible()
        visit.settled()
        prior = visit.api()
        button = visit.page.locator("#btn-export")
        expect(button).to_be_enabled()
        with visit.page.expect_download() as download:
            button.click()
        file = download.value
        assert file.failure() is None and re.fullmatch(r"llmusage-analytics-\d{8}\.csv", file.suggested_filename)
        path = directory / file.suggested_filename
        file.save_as(path)
        data = path.read_bytes()
        after = visit.api()[len(prior):]
        assert not visit.errors and all(s < 400 for _, s in visit.status)
        assert data == goal
        rows = list(csv.reader(io.StringIO(data.decode("utf-8-sig"), newline="")))
        old_rows = list(csv.reader(io.StringIO(golden.decode("utf-8-sig"), newline="")))
        byte_diffs = [i for i, (l, r) in enumerate(zip(golden, data, strict=True)) if l != r]
        row_diffs = [{"line": i, "old": l, "new": r} for i, (l, r) in enumerate(zip(old_rows, rows, strict=True), 1) if l != r]
        if not old:
            assert len(byte_diffs) == 1 and row_diffs == [{"line": 3, "old": ["Sessions", "66"], "new": ["Sessions", "63"]}]
            legacy_rank = lambda p: urlsplit(p).path == "/api/sessions" and "include_pricing" not in parse_qs(urlsplit(p).query)
            assert not any(map(legacy_rank, prior)) and any(map(legacy_rank, after))
            assert not any(urlsplit(p).path == "/api/trends_daily" for p in prior)
            assert any(urlsplit(p).path == "/api/trends_daily" for p in after)
            assert not any(urlsplit(p).path in ("/api/logs", "/api/statistics/recent-sessions") for p in after)
        answers[view] = {"filename": file.suggested_filename, "destination": "browser download",
                         "before_click": prior, "after_click": after, "format": describe(data),
                         "differing_byte_offsets_from_old_zero_based": byte_diffs,
                         "different_rows_from_old": row_diffs, "total_rows_with_blanks": len(rows)}
        visit.page.close()
    return answers


def public_check(browser, origin):
    token_keys = set("input_tokens cache_creation_tokens cache_read_tokens output_tokens reasoning_output_tokens total_tokens".split())
    expected_fields = {
        "access": {"mode", "local_details_available"},
        "overview": set("generated_at total last_24h source_count bucket_count total_events last_24h_events total_cost_usd cache_efficiency last_sync_at last_export_at".split()),
        "trends": {"label", "total_tokens"},
        "models": token_keys | set("model event_count cost_with_cache_usd cost_without_cache_usd cache_savings_usd pricing_status".split()),
        "sources": set("source total_tokens last_event_at event_count".split()),
        "projects": set(),
        "costs": set("source model total_tokens estimated_cost_usd event_count".split()),
        "health": {"available"}, "diagnostics": {"available"},
    }
    base = "/api/dashboard?" + QUERY
    status, data = fetch(origin, base)
    payload = json.loads(data)
    assert status == 200 and set(payload) == set(expected_fields)
    for key, fields in expected_fields.items():
        entries = payload[key] if isinstance(payload[key], list) else [payload[key]]
        assert key == "projects" or entries, key
        assert all(set(row) == fields for row in entries), key
    for group in ("last_24h", "total"):
        assert set(payload["overview"][group]) == token_keys
    assert payload["access"] == {"local_details_available": False, "mode": "public_read_only"}
    assert payload["projects"] == [] and payload["health"] == payload["diagnostics"] == {"available": False}
    assert (payload["overview"]["total_events"], payload["overview"]["total"]["total_tokens"]) == (96, 3028)
    assert sum(r["total_tokens"] for r in payload["sources"]) == 3028
    private_values = ("North", "South", "lab", "codex:exact", "codex:tied-00", "Shared", "fixture-path",
                      "stable-path", "single-event-fallback", RAW, RAW_PATH)
    assert all(value.lower() not in data.decode().lower() for value in private_values if value != "lab")
    assert '"lab"' not in data.decode() and '"local"' not in data.decode()

    def aggregate_hash(result):
        # The generation timestamp may legitimately change between separate HTTP requests.
        result = json.loads(result)
        del result["overview"]["generated_at"]
        return sha(packed(result))

    probes = {}
    for key, values in {"project": ("north", "south", "absent"), "project_hash": ("north", "south", "absent"),
                        "host": ("local", "lab", "absent"), "host_id": ("local", "lab", "absent")}.items():
        for value in values:
            selector = urlencode({key: value})
            status, result = fetch(origin, base + "&" + selector)
            assert status == 200 and aggregate_hash(result) == aggregate_hash(data), selector
            probes[selector] = aggregate_hash(result)
    urls = ["/api/" + route for route in PRIVATE_ROUTES]
    urls.append("/api/logs?event_key=codex%3Aexact")
    blocked = {}
    for url in urls:
        status, body = fetch(origin, url)
        assert status in (404, 405) and RAW.encode() not in body
        blocked[url] = status
    status, body = fetch(origin, "/api/health")
    health = json.loads(body)
    assert status == 200 and health == {"status": "ok", "exposure": "public_read_only"}
    visits = {}
    for fragment in ("records", "sessions", "logs", "top-sessions"):
        visit = Visit(browser, origin)
        visit.open("?" + QUERY + "&project_hash=absent&host_id=lab#" + fragment)
        expect(visit.page.locator("#overview-total")).to_have_text("3,028")
        text = visit.settled()
        assert visit.page.locator("body").get_attribute("data-mode") == "public"
        assert visit.page.locator('aside nav a[data-target="overview"]').get_attribute("aria-current") == "location"
        assert not visit.page.locator('aside nav a[data-target="records"]:visible,aside nav a[data-target="sessions"]:visible').count()
        assert visit.api() and {urlsplit(p).path for p in visit.api()} <= {"/api/dashboard", "/api/health"}
        assert all(status < 400 for _, status in visit.status)
        assert not any(re.search(r"\b" + re.escape(word) + r"\b", text, flags=re.I) for word in private_values)
        visits[fragment] = {"visible_view": "overview", "visible_tokens": 3028, "private_navigation_visible": False,
                            "pending_core_visible": False,
                            "api": visit.api(), "page_errors": visit.errors}
        visit.page.close()
    return {"allowed_aggregate_fields": {k: sorted(v) for k, v in expected_fields.items()},
            "token_fields": sorted(token_keys), "permitted_response": payload, "health": health,
            "checked_private_values": list(private_values), "local_raw_positive_control": True,
            "aggregate_sha256_without_generated_at": aggregate_hash(data), "selection_probes": probes,
            "closed_routes": blocked, "private_deep_links": visits}


def public_loading_before_fix(browser, origin):
    visit = Visit(browser, origin)
    visit.open("?" + QUERY + "&project_hash=absent&host_id=lab#records")
    expect(visit.page.locator("#overview-total")).to_have_text("3,028")
    points = []
    for delay, total in ((0, 0), (2000, 2000), (4000, 6000)):
        visit.page.wait_for_timeout(delay)
        pending = visit.page.locator('#dashboard-load [data-phase="core"]:visible')
        expect(pending).to_have_count(1)
        points.append({"ms_after_networkidle": total, "visible_state": pending.inner_text()})
    assert len(visit.api()) == 1 and visit.api()[0].startswith("/api/dashboard?")
    visit.page.close()
    return {"fragment": "records", "visible_tokens": 3028, "api": visit.api(), "samples": points}


def run(args, work):
    sys.dont_write_bytecode = True
    os.environ["LLMUSAGE_BENCH_OUTPUT"] = str(work)
    os.environ["LLMUSAGE_BENCH_FIXTURE"] = str(args.fixture)
    sys.path.insert(0, str(args.baseline / "drivers"))
    import common

    describe = runpy.run_path(str(args.baseline / "verify_edge_csv.py"))["describe"]
    reference = read_json(args.baseline / "edge-csv.json")
    golden = base64.b64decode(reference["golden_base64"], validate=True)
    assert describe(golden) == reference["csv"]
    assert common.digest(args.old_cli) == read_json(args.baseline / "inputs.json")["sha256"]["cli"]
    expected = read_json(args.expected)["all"]
    inputs = {}
    profiles = {}
    event_sets = {}
    for name, db in (("old", args.old_fixture), ("candidate", args.fixture)):
        env = common.isolate(name)
        common.backup(db, Path(env["LLMUSAGE_HOME"]) / "llmusage.db")
        profiles[name] = env
        event_sets[name] = check_fixture(db, expected)
        inputs[name + "_db_sha256"] = common.digest(db)
    assert event_sets["old"] == event_sets["candidate"]
    old_build = work / "old-export"
    new = work / "candidate-export"
    export_site(args.old_cli, profiles["old"], common.FLAGS, old_build)
    export_site(args.cli, profiles["candidate"], common.FLAGS, new)
    old = args.old_site or old_build
    assert asset_hash(old) == asset_hash(old_build), "Baseline CLI must reproduce every packaged HTML/asset byte"
    for key in ("models", "sources", "projects", "top_sessions"):
        assert read_json(old / "snapshot.json")[key] == read_json(old_build / "snapshot.json")[key], key
    mixed = work / "candidate-with-old"
    shutil.copytree(new, mixed)
    shutil.copyfile(old / "snapshot.json", mixed / "snapshot.json")
    assert asset_hash(mixed) == asset_hash(new) != asset_hash(old)
    cases = {"old": old, "candidate": new, "candidate_with_old_json": mixed}
    receipt = {"suite": "#76 Web compatibility", "inputs": {
        **inputs, "expected_json_sha256": common.digest(args.expected), "old_cli_sha256": common.digest(args.old_cli),
        "candidate_cli_sha256": common.digest(args.cli), "legacy_commit": reference["baseline"],
        "candidate_commit": args.revision,
        "query": QUERY, "timezone": "UTC", "locale": "en", "fixture": event_sets["old"]},
               "static": {}, "csv": {}}
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True, args=["--disable-background-networking"])
        try:
            receipt["edge"] = browser.version
            for name, site in cases.items():
                receipt["static"][name] = {"shell_assets_sha256": asset_hash(site),
                                           "index_html_sha256": common.digest(site / "index.html"),
                                           "snapshot_sha256": common.digest(site / "snapshot.json"),
                                           "checks": offline(browser, site, legacy=name == "old", retry=name != "old")}
            for key, exe in (("old", args.old_cli), ("candidate", args.cli)):
                with serve(exe, profiles[key], common) as origin:
                    receipt["csv"][key] = csv_downloads(browser, origin, work, key == "old", describe, golden)
            env = common.isolate("public")
            public_copy = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
            common.backup(args.fixture, public_copy)
            with closing(sqlite3.connect(public_copy)) as db, db:
                db.execute("INSERT OR REPLACE INTO usage_event_raw(event_key,raw_json,created_at) VALUES(?,?,?)",
                           ("codex:exact", json.dumps({"marker": RAW, "path": RAW_PATH}), "2026-11-01T05:15:00Z"))
            with serve(args.cli, env, common) as origin:
                status, body = fetch(origin, "/api/logs?" + QUERY + "&event_key=codex%3Aexact")
                assert status == 200 and json.loads(json.loads(body)["records"][0]["raw_json"]) == {"marker": RAW, "path": RAW_PATH}
            with serve(args.cli, env, common, public=True) as origin:
                receipt["public"] = public_check(browser, origin)
            if args.previous_cli:
                with serve(args.previous_cli, env, common, public=True) as origin:
                    receipt["public_loading_before_fix"] = {
                        "cli_sha256": common.digest(args.previous_cli), **public_loading_before_fix(browser, origin)}
        finally:
            browser.close()
    args.out.write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, default=Path(__file__).resolve().parent / "baseline-receipt")
    parser.add_argument("--old-site", type=Path, help="Existing complete old CLI export. Defaults to a fresh old CLI export.")
    parser.add_argument("--revision", help="Source commit of the supplied candidate binary, recorded together with its SHA-256.")
    parser.add_argument("--previous-cli", type=Path, help="Also reproduce the pre-fix public loading banner on the intermediate candidate.")
    for arg in ("old-cli", "cli", "old-fixture", "fixture", "expected", "out"):
        parser.add_argument("--" + arg, type=Path, required=True)
    options = parser.parse_args()
    for arg, value in vars(options).items():
        if isinstance(value, Path):
            setattr(options, arg, value.resolve())
    if options.out.exists():
        parser.error("Choose a new output JSON path.")
    with tempfile.TemporaryDirectory(prefix="llmusage-compat76-") as temp:
        run(options, Path(temp))
