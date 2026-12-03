"""Exercise the embedded local dashboard with installed Edge and independent #69 fixture facts."""

import argparse
import hashlib
import json
import os
import re
import socket
import sqlite3
import subprocess
import tempfile
import time
from collections import Counter
from contextlib import closing, contextmanager
from datetime import datetime
from io import BytesIO
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import urlopen
from zoneinfo import ZoneInfo

from PIL import Image
from playwright.sync_api import expect, sync_playwright

AS_OF = "2026-11-02T06:07:13.000Z"
ZONE = "America/New_York"
QUERY = {"range": "all", "timezone": ZONE, "as_of": AS_OF}


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


@contextmanager
def serve(exe, db, directory):
    # The child has only the OS environment and an empty synthetic profile.
    env = {
        key: os.environ[key]
        for key in (
            "SYSTEMROOT",
            "WINDIR",
            "COMSPEC",
            "PATHEXT",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
            "PROGRAMW6432",
            "SYSTEMDRIVE",
            "PROCESSOR_ARCHITECTURE",
            "NUMBER_OF_PROCESSORS",
        )
        if key in os.environ
    }
    for key, name in {
        "HOME": "user",
        "USERPROFILE": "user",
        "APPDATA": "user/AppData/Roaming",
        "LOCALAPPDATA": "user/AppData/Local",
        "LLMUSAGE_HOME": "runtime",
        "XDG_CONFIG_HOME": "config",
        "XDG_DATA_HOME": "data",
        "XDG_CACHE_HOME": "cache",
        "TEMP": "temp",
        "TMP": "temp",
    }.items():
        folder = directory / name
        folder.mkdir(parents=True, exist_ok=True)
        env[key] = str(folder)
    env.update(
        TZ="UTC",
        NO_PROXY="127.0.0.1,localhost",
        HTTP_PROXY="http://127.0.0.1:9",
        HTTPS_PROXY="http://127.0.0.1:9",
        ALL_PROXY="http://127.0.0.1:9",
    )
    if "SYSTEMROOT" in env:
        env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    with (
        closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as source,
        closing(sqlite3.connect(directory / "runtime/llmusage.db")) as copy,
    ):
        source.backup(copy)
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    with (directory / "server.log").open("w", encoding="utf8") as log:
        process = subprocess.Popen(
            [str(exe), "serve", "--no-open", "--port", str(port)],
            env=env,
            cwd=directory,
            stdout=log,
            stderr=log,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        try:
            for _ in range(100):
                if process.poll() is not None:
                    raise RuntimeError("Test service exited before serving its health endpoint")
                try:
                    with urlopen(origin + "/api/health", timeout=0.3):
                        break
                except OSError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("Loopback health endpoint did not become ready")
            yield origin, env
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def navigate(page, target):
    link = page.locator(f'aside nav a[data-target="{target}"]')
    link.press("Enter")
    expect(link).to_have_attribute("aria-current", "location")


def screenshot(page, path):
    # The PNG viewport is encoded losslessly, without cropping, annotation or edits.
    Image.open(BytesIO(page.screenshot(animations="disabled"))).save(path, lossless=True, method=4)


def frame(locator, where="center"):
    locator.evaluate("(el, where) => el.scrollIntoView({block:where, behavior:'instant'})", where)
    locator.evaluate("el=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))")


def rgb(value):
    return tuple(map(int, re.fullmatch(r"rgb\((\d+), (\d+), (\d+)\)", value).groups()))


def luminance(color):
    srgb = [v / 255 for v in color]
    linear = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in srgb]
    return sum(x * y for x, y in zip(linear, (0.2126, 0.7152, 0.0722)))


def ratio(a, b):
    x, y = sorted((luminance(a), luminance(b)))
    return round((y + 0.05) / (x + 0.05), 2)


def contrast(page, selector, focus=False):
    node = page.locator(selector).first
    frame(node)
    data = node.evaluate(
        """(el, focus) => {
      const s = getComputedStyle(el), r = document.createRange();
      r.selectNodeContents(el);
      const box = focus ? el.getBoundingClientRect() : r.getClientRects()[0];
      const xs = [.25, .5, .75].map(f => Math.floor(box.x + f * box.width));
      const y = Math.floor(focus ? box.y - parseFloat(s.outlineOffset) - parseFloat(s.outlineWidth) - 1 :
                                  box.y - 1);
      return {fg:focus ? s.outlineColor : s.color, coords: xs.map(x => [x,y]),
              ringY:focus ? Math.floor(box.y - parseFloat(s.outlineOffset) - parseFloat(s.outlineWidth)/2) : null,
              style:focus ? s.outlineStyle + ' ' + s.outlineWidth : null,
              keyboard:focus ? el.matches(':focus-visible') : null};
    }""",
        focus,
    )
    # Take the actual adjacent glass background one pixel above the text range.
    # The focus samples sit one pixel outside the outline and its offset.
    rendered = Image.open(BytesIO(page.screenshot())).convert("RGB")
    backgrounds = []
    for x, y in data["coords"]:
        backgrounds.append(rendered.getpixel((x, y)))
    color = rgb(data["fg"])
    pairs = [(ratio(color, b), b) for b in backgrounds]
    worst, bg = min(pairs)
    if focus:
        assert data["keyboard"] and not data["style"].startswith("none"), data
        assert any(rendered.getpixel((x, data["ringY"])) == color for x, _ in data["coords"]), data
    return {
        "ink": color,
        "background": bg,
        "min_ratio": worst,
        **({"outline": data["style"]} if focus else {}),
    }


def keys(page, attr):
    return page.locator(f"[{attr}]").evaluate_all("(rows,a)=>rows.map(r=>r.getAttribute(a))", attr)


def touch_targets(page, selectors):
    for selector in selectors:
        bounds = page.locator(selector).evaluate_all(
            "els=>els.map(e=>[e.offsetWidth,e.offsetHeight])"
        )
        assert bounds and all(min(size) >= 44 for size in bounds), (selector, bounds)


def check_export_scope(page, lang, facts):
    with page.expect_download() as download:
        page.locator("#btn-export").press("Enter")
    summary = download.value.path().read_text(encoding="utf-8-sig").split("\n\n", 1)[0].splitlines()
    requests, tokens = ("请求数", "Token 用量") if lang == "zh" else ("Requests", "Token usage")
    assert f"{requests},{facts['events']}" in summary and f"{tokens},{facts['tokens']}" in summary


def overflow(page, selector):
    report = page.locator(selector).evaluate("""el => {
      const previous=el.scrollLeft;
      el.scrollLeft=el.scrollWidth;
      const result={viewport:innerWidth, document:document.documentElement.scrollWidth, table:el.scrollWidth,
                    region:el.clientWidth, travelled:el.scrollLeft, windowX:window.scrollX};
      el.scrollLeft=previous; return result;
    }""")
    assert report["document"] == report["viewport"] and report["windowX"] == 0, report
    if report["viewport"] == 390:
        assert report["table"] > report["region"] and report["travelled"] > 0, report
    return report


def experiment(browser, origin, width, lang, theme, out, view, sessions, db):
    page = browser.new_page(
        viewport={"width": width, "height": 900 if width == 1440 else 844},
        locale="en-US" if lang == "en" else "zh-CN",
        color_scheme=theme,
        timezone_id=ZONE,
        device_scale_factor=1,
        reduced_motion="reduce",
    )
    page.set_default_timeout(10000)
    page.add_init_script(
        f"localStorage.setItem('llmusage:locale','{lang}');"
        "localStorage.setItem('llmusage:autoRefreshMs','0');"
    )
    page.clock.set_fixed_time(datetime.fromisoformat(AS_OF))
    calls, errors, blocked = [], [], []
    page.on("pageerror", lambda err: errors.append(str(err)))

    def local_only(route):
        if route.request.url.startswith(origin + "/"):
            route.continue_()
        else:
            blocked.append(urlsplit(route.request.url).hostname)
            route.abort()

    page.route("**/*", local_only)

    def request(req):
        parts = urlsplit(req.url)
        if parts.path.startswith("/api/"):
            calls.append((parts.path, parse_qs(parts.query)))

    page.on("request", request)
    results = {"viewport": page.viewport_size, "locale": lang, "theme": theme, "contrast": {}}
    snap = lambda slug: screenshot(page, out / f"{width}-{slug}.webp")
    page.goto(origin + "/?" + urlencode(QUERY))
    total = page.locator("#overview-total")
    summary = view["summary"]
    expect(total).to_have_text(f"{summary['tokens']:,}")
    expect(page.locator("html")).to_have_attribute("data-theme", theme)
    expect(page.locator("html")).to_have_attribute("lang", re.compile("^" + lang))
    trend = page.locator("[data-stat-trend]")
    expect(trend).to_be_visible()
    page.wait_for_load_state("networkidle")
    results["overview_calls"] = dict(Counter(p for p, _ in calls))
    assert not {"/api/logs", "/api/sessions", "/api/statistics/recent-sessions"}.intersection(
        results["overview_calls"]
    )
    page.evaluate("window.scrollTo({top:0,behavior:'instant'})")
    results["first_viewport_total"] = total.evaluate(
        "e=>{const b=e.getBoundingClientRect();return {top:b.top,bottom:b.bottom,visible:b.top>=0&&b.bottom<=innerHeight}}"
    )
    snap("overview")
    if width == 390:
        touch_targets(page, [".stat-rank button", ".stat-details summary", "[data-stat-period]"])
    for k, source in {
        "event_count": "events",
        "session_count": "sessions",
        "active_days": "active_days",
        "input_tokens": "input",
        "output_tokens": "output",
        "cache_read_tokens": "cache_read",
        "cache_creation_tokens": "cache_write",
        "cost_usd": "known_usd",
    }.items():
        expect(page.locator(f'[data-stat-metric="{k}"] dd b')).to_have_text(f"{summary[source]:,}")
    price = page.locator('[data-stat-metric="cost_usd"] .stat-note').inner_text()
    assert f"{summary['priced']} / {summary['events']}" in price
    results["summary"] = {
        k: summary[k] for k in ("tokens", "events", "sessions", "active_days", "priced", "known_usd")
    }
    results["legend"] = page.locator(".stat-legend span").all_text_contents()
    styles = trend.locator(
        "svg .stat-line"
    ).evaluate_all("""els => Object.fromEntries(els.map(el=>[
      el.getAttribute('class').split(' ').at(-1), {stroke:getComputedStyle(el).stroke,dash:getComputedStyle(el).strokeDasharray}]))""")
    assert len({v["dash"] for v in styles.values()}) == 3
    results["series"] = styles
    graph, ranks = [x.bounding_box() for x in (trend, page.locator(".stat-rankings"))]
    assert (
        ranks["x"] >= graph["x"] + graph["width"] - 2
        if width == 1440
        else ranks["y"] >= graph["y"] + graph["height"] - 2
    )
    for name, selector in {
        "primary": "#overview-total",
        "metadata": "[data-stat-metric=cost_usd] .stat-note",
        "input": ".stat-legend span:nth-child(2)",
        "output": ".stat-legend span:nth-child(3)",
    }.items():
        results["contrast"][name] = contrast(page, selector)

    # Follow the overview model ranking, then the first month's bar inside Usage Records.
    model = "gpt-5"
    model_facts = next(row for row in view["model"] if row["model"] == model)
    page.locator(f'[data-stat-filter=model][data-value="{model}"]').press("Enter")
    expect(total).to_have_text(str(model_facts["tokens"]))
    navigate(page, "records")
    records = page.locator("[data-log-key]")
    expect(records).to_have_count(model_facts["events"])
    if width == 390:
        touch_targets(page, [".record-choices button", ".record-ranks button", "#record-chart button[data-period]"])
    full = keys(page, "data-log-key")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        rows = conn.execute("SELECT event_key, event_at FROM usage_event WHERE model=?", (model,)).fetchall()
        longest = conn.execute(
            "SELECT model FROM usage_event ORDER BY length(model) DESC LIMIT 1"
        ).fetchone()[0]
    assert full == [k for k in view["keys"] if k in {key for key, _ in rows}]
    day = "2026-10"
    expected = [
        k for k, ts in rows if datetime.fromisoformat(ts).astimezone(ZoneInfo(ZONE)).strftime("%Y-%m") == day
    ]
    bar = page.locator(f'.record-plot button[aria-label^="{day}"]')
    expect(bar).to_have_count(1)
    bar.focus()
    expect(page.locator(".record-readout")).to_contain_text(day)
    bar.press("Enter")
    expect(records).to_have_count(len(expected))
    assert keys(page, "data-log-key") == expected
    expect(page.locator("#logs")).to_be_focused()
    expect(page.locator("#logs-viewer .record-drill")).to_contain_text(day)
    check_export_scope(page, lang, model_facts)
    frame(page.locator("#logs-viewer"), "center")
    snap("chart-record")
    results["record_table"] = overflow(page, ".logs-table-wrap")
    results["numeric"] = page.locator(".logs-cell-tokens").first.evaluate(
        "e=>[getComputedStyle(e).textAlign,getComputedStyle(e).fontVariantNumeric]"
    )
    assert results["numeric"] == ["right", "tabular-nums"]
    params = next(q for p, q in reversed(calls) if p == "/api/logs" and "start_at" in q)
    assert params["model"] == [model] and params["timezone"] == [ZONE]
    page.locator("[data-clear-drill]").press("Enter")
    expect(records).to_have_count(model_facts["events"])
    expect(bar).to_be_focused()
    restored_focus = page.evaluate("""()=>{const el=document.activeElement;
        return {tag:el.tagName,id:el.id,period:el.dataset.period,role:el.getAttribute('role'),
                name:el.getAttribute('aria-label'), hash:location.hash};}""")
    expect(page.locator("#filter-model")).to_have_value(model)
    assert keys(page, "data-log-key") == full
    frame(page.locator("#record-chart"), "center")
    snap("chart-return")
    results["chart"] = {
        "date": day,
        "model": model,
        "drill": expected,
        "restored": full,
        "restored_focus": restored_focus,
        "utc_bounds": [params["start_at"][0], params["end_at"][0]],
    }
    navigate(page, "sessions")
    page.locator("#filter-model").fill("")
    page.locator("#filters-apply").click()
    directory = page.locator("[data-recent-id]")
    expect(directory).to_have_count(20)
    assert keys(page, "data-recent-id") == sessions["recent"][:20]
    rank = keys(page, "data-session-id")
    assert rank == sessions["rank"]["tokens"][: len(rank)] and len(rank) >= 10
    page.locator("[data-recent-next]").press("Enter")
    second = sessions["recent"][20:40]
    row_id = next(
        x for x in reversed(second) if x not in rank and len(sessions["session"][x]["members"]) == 1
    )
    selected = page.locator(f'[data-recent-id="{row_id}"]')
    expect(selected).to_be_visible()
    assert keys(page, "data-recent-id") == second
    selected.press("Enter")
    members = sessions["session"][row_id]["members"]
    expect(records).to_have_count(len(members))
    expect(page.locator("#logs")).to_be_focused()
    assert keys(page, "data-log-key") == members
    frame(page.locator("#logs-viewer"))
    snap("session-record")
    page.locator("[data-rank-back]").press("Enter")
    expect(selected).to_be_focused()
    expect(page.locator(".recent-controls [role=status]")).to_contain_text("2")
    assert keys(page, "data-recent-id") == second
    results["directory_table"] = overflow(page, ".recent-scroll")
    state = (
        selected.locator("xpath=ancestor::tr")
        .locator("td")
        .nth(3)
        .evaluate("e=>[getComputedStyle(e).textAlign,getComputedStyle(e).fontVariantNumeric]")
    )
    assert state[0] in ("end", "right") and state[1] == "tabular-nums"
    results["contrast"]["row_focus"] = contrast(page, f'[data-recent-id="{row_id}"]', focus=True)
    results["contrast"]["row_label"] = contrast(page, f'[data-recent-id="{row_id}"]')
    expect(selected).to_be_focused()
    snap("session-return")
    visible_rows = directory.evaluate_all("""buttons => {
        const top = innerWidth <= 720 ? document.querySelector('aside').getBoundingClientRect().bottom : 0;
        return buttons.filter(e => {const r=e.closest('tr').getBoundingClientRect(); return r.top>=top && r.bottom<=innerHeight;})
                      .map(e=>e.dataset.recentId);
    }""")
    results["directory"] = {
        "page": 2,
        "id": row_id,
        "members": members,
        "rank_size": len(rank),
        "first": second[0],
        "last": second[-1],
        "focus": selected.get_attribute("data-recent-id"),
        "visible_rows_at_return": visible_rows,
    }

    # Check the full list of series colours before returning to the cached overview.
    navigate(page, "records")
    expect(page.locator(".record-ranks .record-key")).to_have_count(6)
    results["record_palette"] = page.locator(".record-ranks .record-key").evaluate_all("""els=>els.map(e=>({
       label:e.nextElementSibling.textContent, color:getComputedStyle(e).backgroundColor
    }))""")
    # Enter a ranking and then a time bucket. Each browser Back must return to
    # the semantic source, even when the child view used a different split.
    parent = page.locator(".record-ranks button").filter(has_text=model)
    parent.press("Enter")
    expect(records).to_have_count(len(full))
    bar.press("Enter")
    expect(records).to_have_count(len(expected))
    page.go_back()
    expect(bar).to_be_focused()
    assert keys(page, "data-log-key") == full
    page.locator("[data-split=source]").press("Enter")
    expect(page.locator(".record-ranks button").first).to_contain_text("codex")
    page.go_back()
    expect(parent).to_be_focused()
    expect(page.locator("[data-split=model]")).to_have_attribute("aria-pressed", "true")
    expect(records).to_have_count(20)

    # Keep the return response pending while the reader moves to a toolbar field.
    parent.press("Enter")
    expect(records).to_have_count(len(full))
    # An explicit refresh invalidates cached parent data while retaining this drill.
    page.locator("#btn-refresh").press("Enter")
    page.wait_for_load_state("networkidle")
    expect(records).to_have_count(len(full))
    held = []
    route_pattern = "**/api/statistics/distribution?**"
    page.route(route_pattern, lambda route: held.append(route), times=1)
    page.locator("[data-clear-drill]").press("Enter")
    for _ in range(120):
        if held:
            break
        page.wait_for_timeout(25)
    assert len(held) == 1, "No pending return distribution"
    page.locator("#filter-model").focus()
    held.pop().continue_()
    expect(parent).to_be_visible()
    page.wait_for_load_state("networkidle")
    expect(page.locator("#filter-model")).to_be_focused()

    cell = page.locator('#calendar-heatmap [data-date="2026-10-31"]')
    cell.press("Enter")
    expect(records).to_have_count(1)
    page.locator("[data-clear-drill]").press("Enter")
    expect(cell).to_be_focused()
    expect(records).to_have_count(20)
    results["history_focus"] = {
        "two_back_steps": ["2026-10", "gpt-5"],
        "restored_split": "model",
        "moved_while_pending": "filter-model",
        "calendar": "2026-10-31",
    }
    parent.press("Enter")
    expect(records).to_have_count(len(full))
    saved_trail = page.evaluate("history.state.recordTrail")
    check_export_scope(page, lang, summary)
    navigate(page, "overview")
    page.locator('[data-stat-filter=model][data-value="ties"]').press("Enter")
    page.wait_for_url("**model=ties**")
    page.go_back()
    expect(records).to_have_count(len(full))
    assert keys(page, "data-log-key") == full and page.evaluate("history.state.recordTrail") == saved_trail
    expect(page.locator("[data-clear-drill]")).to_be_visible()
    page.go_forward()
    expect(page.locator("#filter-model")).to_have_value("ties")
    page.go_back()
    page.locator("[data-clear-drill]").press("Enter")
    expect(parent).to_be_focused()
    expect(records).to_have_count(20)
    navigate(page, "overview")
    expect(total).to_have_text(f"{summary['tokens']:,}")
    # The unchanged edge fixture already contains a long model. Fetch it using the visible filter.
    page.locator("#filter-model").fill(longest)
    page.locator("#filters-apply").click()
    long_row = page.locator(f'[data-stat-filter=model][data-value="{longest}"]')
    expect(long_row).to_be_visible()
    expect(long_row).to_contain_text(longest)
    long_row.focus()
    measurements = long_row.locator("span").evaluate("""el=>{
      const r=document.createRange(); r.selectNodeContents(el);
      const parent=el.parentElement.getBoundingClientRect();
      return {characters:el.textContent.length,lines:r.getClientRects().length,
              fits:[...r.getClientRects()].every(b=>b.left>=parent.left-1 && b.right<=parent.right+1),
              document:document.documentElement.scrollWidth};
    }""")
    assert measurements["fits"] and measurements["document"] == width and measurements["lines"] > 1
    results["long_model"] = measurements

    # Fail just the next auxiliary response, retry through the UI and then select an empty model.
    endpoint = "**/api/statistics/distribution?**"
    page.route(
        endpoint,
        lambda r: r.fulfill(status=503, content_type="application/json", body='{"error":"test outage"}'),
        times=1,
    )
    page.locator('[data-stat-filter=model][data-value=""]').press("Enter")
    retry = page.locator("[data-stat-retry]")
    expect(retry).to_be_visible()
    expect(total).to_have_text(f"{summary['tokens']:,}")
    retry.press("Enter")
    expect(trend).to_be_visible()
    page.locator("#filter-model").fill("spec-69-empty-model")
    page.locator("#filters-apply").click()
    expect(total).to_have_text("0")
    reason = page.locator("#statistics-distribution [role=status]").inner_text()
    expect(page.locator("#statistics-distribution [role=status]")).to_contain_text(
        "No usage records" if lang == "en" else "没有用量记录"
    )
    results["recovery"] = {"status": 503, "retry_restored": True, "empty": reason}
    results["calls"] = dict(Counter(path for path, _ in calls))
    assert not any("quota" in p for p, _ in calls) and not errors and not blocked, (errors, blocked)
    for role, measurement in results["contrast"].items():
        assert measurement["min_ratio"] >= (3 if role == "row_focus" else 4.5), (role, measurement)
    assert results["first_viewport_total"]["visible"], results["first_viewport_total"]
    page.close()
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "db", "views", "sessions", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(exist_ok=True, parents=True)
    views = json.loads(args.views.read_text(encoding="utf8"))["all"]
    sessions = json.loads(args.sessions.read_text(encoding="utf8"))["all"]
    receipt = {
        "as_of": AS_OF,
        "timezone": ZONE,
        "sha256": {k: sha(getattr(args, k)) for k in ("exe", "db", "views", "sessions")},
    }
    with (
        tempfile.TemporaryDirectory(prefix="llmusage-76-web-") as temp,
        serve(args.exe.resolve(), args.db.resolve(), Path(temp)) as (origin, env),
        sync_playwright() as pw,
    ):
        browser = pw.chromium.launch(
            channel="msedge", headless=True, env=env, args=["--disable-background-networking"]
        )
        try:
            receipt["edge_version"] = browser.version
            for width, lang, theme in ((1440, "en", "light"), (390, "zh", "dark")):
                receipt[str(width)] = experiment(
                    browser, origin, width, lang, theme, args.out, views, sessions, args.db.resolve()
                )
        finally:
            browser.close()
    (args.out / "trace.json").write_text(
        json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )


if __name__ == "__main__":
    main()
