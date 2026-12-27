"""Exercise the built bilingual docs and the three browser modes against the #69 edge fixture.

Run with a loopback VitePress preview and a disposable output directory. The CLI's
--public mode briefly serves synthetic aggregates on all interfaces. No real profile
or database is used. Requires the same Windows Edge/Playwright setup as #76.
"""
import argparse
import base64
from contextlib import closing
import json
import os
from pathlib import Path
import runpy
import sqlite3
import sys
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright


PREVIOUS = Path(__file__).resolve().parents[1] / "spec-69"
BASELINE = PREVIOUS / "baseline-receipt"


def docs_navigation(browser, origin, output):
    page = browser.new_page(viewport={"width": 1440, "height": 900})
    problems = []
    page.on("pageerror", lambda exc: problems.append(str(exc)))
    page.on("requestfailed", lambda req: problems.append(urlsplit(req.url).path))
    page.on("response", lambda res: problems.append(res.status) if res.status >= 400 else None)
    page.on("request", lambda req: problems.append("third-party request")
            if not req.url.startswith(origin + "/") else None)
    pages = {}
    for prefix, lang, title in (("/", "en", "Getting started"), ("/zh/", "zh-CN", "快速开始")):
        page.goto(origin + prefix, wait_until="networkidle")
        expect(page.locator("html")).to_have_attribute("lang", lang)
        guide = prefix + "guide/getting-started"
        page.locator(f'.VPHero a[href="{guide}"]').click()
        expect(page.locator("main h1")).to_contain_text(title)
        expect(page).to_have_url(origin + guide)
        dashboard = prefix + "dashboard/"
        page.locator(f'.VPNavBarMenu a[href="{dashboard}"]').click()
        expect(page).to_have_url(origin + dashboard)
        expect(page.locator("main h1")).to_contain_text("Dashboard")
        expect(page.locator("main")).to_contain_text("llmusage serve")
        page.wait_for_load_state("networkidle")
        expect(page.locator("html")).to_have_attribute("lang", lang)
        page.screenshot(path=output / f"docs-{lang}.png")
        pages[lang] = [prefix, guide, dashboard]
    page.close()
    assert not problems, problems
    return {"routes": pages, "errors": problems}


def run(args, work):
    sys.dont_write_bytecode = True
    os.environ["LLMUSAGE_BENCH_OUTPUT"] = str(work)
    db = args.edge / "llmusage.db"
    os.environ["LLMUSAGE_BENCH_FIXTURE"] = str(db)
    sys.path.insert(0, str(BASELINE / "drivers"))
    import common

    checks = runpy.run_path(str(PREVIOUS / "76-compatibility.py"))
    expected = checks["read_json"](args.edge / "expected.json")["all"]
    env = common.isolate("browser")
    copy = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro&immutable=1", uri=True)) as source, \
            closing(sqlite3.connect(copy)) as dest:
        source.backup(dest)
    fixture = checks["check_fixture"](copy, expected)
    site = work / "snapshot"
    checks["export_site"](args.cli, env, common.FLAGS, site)
    raw = {"marker": checks["RAW"], "path": checks["RAW_PATH"]}
    with closing(sqlite3.connect(copy)) as con, con:
        con.execute("INSERT OR REPLACE INTO usage_event_raw(event_key, raw_json, created_at) VALUES(?,?,?)",
                    ("codex:exact", json.dumps(raw), "2026-11-01T05:15:00Z"))
    describe = runpy.run_path(str(BASELINE / "verify_edge_csv.py"))["describe"]
    reference = checks["read_json"](BASELINE / "edge-csv.json")
    golden = base64.b64decode(reference["golden_base64"], validate=True)
    assert describe(golden) == reference["csv"]
    receipt = {"fixture": fixture, "cli_sha256": common.digest(args.cli),
               "docs_lock_sha256": common.digest(PREVIOUS.parents[1] / "package-lock.json")}
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True, args=["--disable-background-networking"])
        try:
            receipt["edge"] = browser.version
            receipt["docs"] = docs_navigation(browser, args.docs, args.out)
            print("Bilingual routes:", receipt["docs"], flush=True)
            with checks["serve"](args.cli, env, common) as origin:
                status, data = checks["fetch"](origin, "/api/logs?" + checks["QUERY"] + "&event_key=codex%3Aexact")
                assert status == 200 and json.loads(json.loads(data)["records"][0]["raw_json"]) == raw
                receipt["local"] = checks["csv_downloads"](browser, origin, work, False, describe, golden)
                print("Local CSV:", {k: v["format"]["sha256"] for k, v in receipt["local"].items()}, flush=True)
            with checks["serve"](args.cli, env, common, public=True) as origin:
                receipt["public"] = checks["public_check"](browser, origin)
                print("Private endpoints denied:", len(receipt["public"]["closed_routes"]), flush=True)
            receipt["offline"] = checks["offline"](browser, site, legacy=False)
            print("Offline views:", checks["VIEWS"], flush=True)
        finally:
            browser.close()
    common.save(args.out / "receipt.json", receipt)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--docs", required=True, help="Loopback preview origin, e.g. http://127.0.0.1:4173")
    for name in ("cli", "edge", "out"):
        parser.add_argument("--" + name, required=True, type=lambda p: Path(p).resolve())
    options = parser.parse_args()
    url = urlsplit(options.docs)
    if url.scheme != "http" or url.hostname != "127.0.0.1" or url.path or not url.port:
        parser.error("Use a loopback HTTP origin without a trailing slash.")
    options.out.mkdir(parents=True, exist_ok=False)
    with TemporaryDirectory(prefix="llmusage-80-") as folder:
        run(options, Path(folder))
