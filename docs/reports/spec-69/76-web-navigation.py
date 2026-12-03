"""Measure new-service cold load and trusted-click page visits using independent SQL identities."""

import argparse
import json
import runpy
import sqlite3
from collections import Counter
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from time import perf_counter_ns
from urllib.request import urlopen

from playwright.sync_api import sync_playwright

common = runpy.run_path(str(Path(__file__).with_name("76-web-ranges.py")))
BASE, CLOCK = common["BASE"], common["CLOCK"]
SELECT = {
    "overview": "#overview-total",
    "records": "[data-log-key]",
    "directory": "[data-recent-id]",
    "sessions": "[data-session-kpi=sessions] dd",
}

# Observe the first correct *visible* value after the actual trusted input, including cache hits.
WATCH = """() => {
  window.__watch = {};
  document.addEventListener('click', e => {
    if (!window.__watch.selector || window.__watch.click != null) return;
    window.__watch.click = performance.now();
    window.__watch.trusted = e.isTrusted;
  }, true);
  const check = () => {
    const w = window.__watch;
    if (w.click == null || w.at != null) return;
    const el = [...document.querySelectorAll(w.selector)].find(n => n.getClientRects().length);
    if (!el || w.hash !== location.hash) return;
    const value = w.attribute ? el.getAttribute(w.attribute) : el.textContent.replace(/[^0-9]/g,'');
    if (value === w.value) {w.at = performance.now();w.observed = value;}
  };
  new MutationObserver(check).observe(document,{attributes:true,childList:true,subtree:true,characterData:true});
  addEventListener('hashchange',check);
}"""


def settle(page):
    page.wait_for_function(
        """() => {
      const r=window.__bench?.requests;
      return r?.length && r.every(x=>x.end!=null && (x.bytes!=null || x.failure)) &&
        performance.now()-Math.max(...r.map(x=>x.end))>400;
    }""",
        timeout=30000,
    )


def workload(requests):
    return {
        "requests": len(requests),
        "bytes": sum(r.get("bytes") or 0 for r in requests),
        "by_endpoint": dict(Counter(r["name"] for r in requests)),
        "trace": requests,
    }


def sample_sections(origin, cold, visits):
    """Warm each URL emitted by the UI, then time five complete JSON transfers."""
    sections = {"overview": cold["trace"]}
    for visit in visits:
        if visit["action"] in (
            "first-records",
            "first-sessions",
            "recent-next",
            "return-to-page-two",
        ):
            sections[visit["action"]] = visit["trace"]
    rank = next(
        row for row in sections["first-sessions"] if row["name"] == "api/sessions"
    )
    assert "sort=tokens" in rank["query"]
    for order in ("duration", "cost"):
        sections[f"rank-{order}"] = [
            {**rank, "query": rank["query"].replace("sort=tokens", f"sort={order}")}
        ]
    timings = []
    for section, rows in sections.items():
        for row in rows:
            url = f"{origin}/{row['name']}{row['query']}"
            samples = []
            for i in range(6):
                start = perf_counter_ns()
                with urlopen(url, timeout=15) as response:
                    body = response.read()
                    duration = (perf_counter_ns() - start) / 1_000_000
                    assert response.status == 200
                json.loads(body)
                if i:
                    samples.append({"ms": round(duration, 2), "bytes": len(body)})
            timings.append(
                {
                    "section": section,
                    "endpoint": row["name"],
                    "samples": samples,
                    "p95_ms": common["percentile"]([s["ms"] for s in samples]),
                    "max_bytes": max(s["bytes"] for s in samples),
                }
            )
    return timings


def run(args):
    with closing(
        sqlite3.connect(args.fixture.resolve().as_uri() + "?mode=ro", uri=True)
    ) as db:
        count, tokens = db.execute(
            "SELECT COUNT(*),SUM(total_tokens) FROM usage_event"
        ).fetchone()
        assert (count, tokens) == (23040, 528240)
        first = db.execute(
            "SELECT event_key FROM usage_event ORDER BY event_at DESC,event_key DESC LIMIT 1"
        ).fetchone()[0]
        entries = {
            source + ":" + sid: {"records": n, "tokens": t}
            for source, sid, n, t in db.execute(
                "SELECT source,session_id,COUNT(*),SUM(total_tokens) FROM usage_event GROUP BY source,session_id"
            )
        }
        assert len(entries) == 1440

        def first_member(key):
            source, sid = key.split(":", 1)
            return db.execute(
                "SELECT event_key FROM usage_event WHERE source=? AND session_id=? ORDER BY event_at DESC,event_key DESC LIMIT 1",
                (source, sid),
            ).fetchone()[0]

        with (
            TemporaryDirectory(prefix="llmusage-web-nav-") as tmp,
            common["service"](args.cli, args.fixture, Path(tmp)) as (origin, _),
            sync_playwright() as pw,
        ):
            browser = pw.chromium.launch(executable_path=args.edge, headless=True)
            try:
                page = browser.new_page(
                    viewport={"width": 1440, "height": 900},
                    timezone_id="UTC",
                    locale="en-US",
                )
                page.add_init_script((BASE / "drivers/probe.js").read_text("utf8"))
                page.add_init_script("(" + WATCH + ")()")
                page.add_init_script(
                    "localStorage.setItem('llmusage:locale','en'); localStorage.setItem('llmusage:autoRefreshMs','0')"
                )
                page.goto(
                    origin
                    + "/?range=all&window=all&timezone=UTC&as_of="
                    + CLOCK
                    + "#overview"
                )
                page.wait_for_function(
                    "window.__bench.totals.some(x=>x.number===528240)"
                )
                settle(page)
                read = lambda: page.evaluate("window.__bench.requests")
                cold = workload(read())
                cold["correct_dom_ms"] = page.evaluate(
                    "window.__bench.totals.find(x=>x.number===528240).at"
                )
                assert all(
                    key not in cold["by_endpoint"]
                    for key in (
                        "api/logs",
                        "api/sessions",
                        "api/statistics/recent-sessions",
                    )
                )
                actions = []

                def act(name, selector, area, value, target, attribute=None):
                    before = len(read())
                    page.evaluate(
                        "settings=>window.__watch=settings",
                        {
                            "selector": SELECT[area],
                            "value": str(value),
                            "hash": target,
                            "attribute": attribute,
                        },
                    )
                    page.locator(selector).first.click()
                    try:
                        page.wait_for_function("__watch.at != null", timeout=10000)
                    except Exception:
                        print(
                            name,
                            page.evaluate("""() => ({watch:__watch,hash:location.hash,
                          elements:[...document.querySelectorAll(__watch.selector)].slice(0,3).map(e=>[e.textContent,e.getClientRects().length]),
                          recent:__bench.requests.slice(-5).map(r=>[r.name,r.status,r.failure])})"""),
                            flush=True,
                        )
                        raise
                    settle(page)
                    timing = page.evaluate("window.__watch")
                    assert timing["trusted"] and timing["observed"] == str(value)
                    delta = workload(read()[before:])
                    actions.append(
                        {
                            "action": name,
                            "correct_dom_ms": round(timing["at"] - timing["click"], 2),
                            "value": str(value),
                            **delta,
                        }
                    )

                nav = lambda k: f'aside nav a[data-target="{k}"]'
                act(
                    "first-records",
                    nav("records"),
                    "records",
                    first,
                    "#records",
                    "data-log-key",
                )
                act(
                    "first-return-overview",
                    nav("overview"),
                    "overview",
                    tokens,
                    "#overview",
                )
                act(
                    "hot-records",
                    nav("records"),
                    "records",
                    first,
                    "#records",
                    "data-log-key",
                )
                act("hot-overview", nav("overview"), "overview", tokens, "#overview")
                act(
                    "first-sessions",
                    nav("sessions"),
                    "sessions",
                    len(entries),
                    "#sessions",
                )
                top = page.locator("[data-session-id]").first.get_attribute(
                    "data-session-id"
                )
                act(
                    "ranked-session",
                    f'[data-session-id="{top}"]',
                    "records",
                    first_member(top),
                    "#logs",
                    "data-log-key",
                )
                act(
                    "return-from-rank",
                    "[data-rank-back]",
                    "sessions",
                    len(entries),
                    "#sessions",
                )
                directory = page.locator("[data-recent-id]").first.get_attribute(
                    "data-recent-id"
                )
                ordered = [
                    source + ":" + sid
                    for source, sid in db.execute(
                        "SELECT source,session_id FROM usage_event GROUP BY source,session_id ORDER BY MAX(event_at) DESC, source||':'||session_id ASC"
                    )
                ]
                assert directory == ordered[0]
                act(
                    "recent-next",
                    "[data-recent-next]",
                    "directory",
                    ordered[20],
                    "#sessions",
                    "data-recent-id",
                )
                ranked = set(
                    page.locator("[data-session-id]").evaluate_all(
                        "(rows)=>rows.map(e=>e.dataset.sessionId)"
                    )
                )
                outside = next(k for k in ordered[20:40] if k not in ranked)
                act(
                    "outside-session",
                    f'[data-recent-id="{outside}"]',
                    "records",
                    first_member(outside),
                    "#logs",
                    "data-log-key",
                )
                act(
                    "return-to-page-two",
                    "[data-rank-back]",
                    "directory",
                    ordered[20],
                    "#sessions",
                    "data-recent-id",
                )
                assert page.locator(f'[data-recent-id="{outside}"]').evaluate(
                    "el=>el===document.activeElement"
                )
                assert not any("quota" in r["name"] for r in read())
                output = {
                    "product": args.revision,
                    "cli_sha256": common["digest"](args.cli),
                    "fixture_sha256": common["digest"](args.fixture),
                    "clock": CLOCK,
                    "cold": cold,
                    "visits": actions,
                    "outside_rank": outside,
                    "outside_facts": entries[outside],
                    "user_agent": page.evaluate("navigator.userAgent"),
                }
                output["warm_sections"] = sample_sections(origin, cold, actions)
                common["save"](args.output, output)
                assert all(
                    s["max_bytes"] <= 131072 and s["p95_ms"] <= 400
                    for s in output["warm_sections"]
                )
                print("cold", cold["requests"], cold["bytes"], cold["correct_dom_ms"])
                for action in actions:
                    print(
                        action["action"],
                        action["requests"],
                        action["bytes"],
                        action["correct_dom_ms"],
                    )
                for action in actions:
                    if action["action"] in ("hot-records", "hot-overview"):
                        assert action["requests"] == 0, (
                            action["action"],
                            action["by_endpoint"],
                        )
                    if action["action"] in ("return-from-rank", "return-to-page-two"):
                        assert action["by_endpoint"] == {
                            "api/statistics/recent-sessions": 1
                        }
                        assert action["bytes"] == 4
            finally:
                browser.close()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for flag in ("cli", "fixture", "edge", "output"):
        p.add_argument("--" + flag, type=Path, required=True)
    p.add_argument(
        "--revision", required=True, help="Source commit of the supplied binary"
    )
    run(p.parse_args())
