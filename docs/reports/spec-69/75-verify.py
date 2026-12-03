"""Verify Recent activity through local HTTP and a real Windows WebView2. Uses the #74 isolated runner."""
from contextlib import closing
from datetime import datetime
import json
import os
from pathlib import Path
import runpy
import sqlite3

base = runpy.run_path(str(Path(__file__).with_name("74-verify.py")))
args, native, oracle = (base[k] for k in ("args","native","oracle"))
large = os.environ.get("LLMUSAGE_RECENT_REPRESENTATIVE")

def visit(page, url, call, database, window):
    all_sessions = oracle["all"]["session"]
    endpoint = "recent_sessions" if native else "api/statistics/recent-sessions"
    def directory_calls():
        return page.evaluate("name=>window.__bench.requests.filter(r=>r.name===name)", endpoint)
    def complete(n):
        page.wait_for_function("([name,n])=>window.__bench.requests.filter(r=>r.name===name && r.bytes>0).length>=n",arg=[endpoint,n])
    def ids():
        return page.locator("[data-recent-id]").evaluate_all("els=>els.map(e=>e.dataset.recentId)")
    if not native:
        page.goto(url + "/?range=all&timezone=America%2FNew_York&as_of=2026-11-02T17%3A00%3A00Z")
    page.locator("#overview-total").wait_for()
    assert not directory_calls()
    navigation_start=page.evaluate("window.__bench.requests.length")
    page.locator('[href="#sessions"]').first.click()
    root = page.locator("#recent-sessions")
    root.locator("[data-recent-id]").first.wait_for()
    first = ids()
    complete(1)
    assert len(first) == 20 and len(directory_calls()) == 1
    planned = ["session_analysis","top_sessions","hour_of_week","source_options"] if native else ["api/statistics/sessions","api/sessions","api/hour_of_week"]
    page.wait_for_function("names=>names.every(name=>window.__bench.requests.some(r=>r.name===name && r.bytes>0))",arg=planned)
    first_calls=page.evaluate("n=>window.__bench.requests.slice(n).map(r=>r.name)",navigation_start)
    before = page.evaluate("window.__bench.requests.length")
    root.locator("[data-recent-next]").press("Enter")
    page.wait_for_function("id=>document.activeElement?.dataset.recentId && document.activeElement.dataset.recentId!==id",arg=first[0])
    second = ids()
    complete(2)
    assert len(second) == 20 and set(first).isdisjoint(second) and len(directory_calls()) == 2
    traffic = [{"rows":len(keys), "bytes":req["bytes"], "ms": round(req["end"]-req["start"],2)}
               for keys,req in zip((first,second),directory_calls())]
    later = page.evaluate("n=>window.__bench.requests.slice(n).map(r=>r.name)",before)
    assert later.count(endpoint)==1 and all(n not in ("quota","fetch_quota","logs","top_sessions","api/sessions") for n in later)
    receipt = {"window":window,"first_two_pages":traffic,"first_page_calls":first_calls,"next_page_calls":later}
    assert later == [endpoint],later
    if large: return receipt
    root.evaluate("e=>{e.scrollIntoView({block:'start'});window.scrollBy(0,-35)}")
    mask_path = '[data-testid="root-dir"]{font-size:0!important}[data-testid="root-dir"] strong,[data-testid="root-dir"]::after{font-size:.78rem}[data-testid="root-dir"]::after{content:"Isolated test directory"}'
    page.screenshot(path=args.output/f"75-{args.mode}.png",style=mask_path if native else None)
    if not native:
        page.set_viewport_size({"width":390,"height":844})
        assert page.evaluate("document.documentElement.scrollWidth<=innerWidth")
        assert root.locator(".recent-scroll").evaluate("e=>e.scrollWidth>e.clientWidth")
        root.evaluate("e=>{e.scrollIntoView({block:'start'});window.scrollBy(0,-82)}")
        page.screenshot(path=args.output/"75-web-narrow.png")
    outside = next(key for key in second if key not in oracle["all"]["rank"]["tokens"][:10])
    log_selector = "[data-event-key]" if native else "[data-log-key]"
    for back in ("button","history","navigation"):
        root.locator(f'[data-recent-id="{outside}"]').press("Enter")
        try:
            page.locator(log_selector).first.wait_for()
        except Exception:
            print("Drill failed",back,page.url,page.locator("main").inner_text()[:900],page.evaluate("window.__bench.requests.slice(-8)" ),flush=True)
            raise
        keys=page.locator(log_selector).evaluate_all("els=>els.map(e=>e.dataset.eventKey||e.dataset.logKey)")
        assert keys == all_sessions[outside]["members"],keys
        if back == "button": page.locator("[data-rank-back]").press("Enter")
        elif back == "history": page.go_back()
        else: page.locator('[href="#sessions"]').first.click()
        page.wait_for_function("id=>document.activeElement?.dataset.recentId===id",arg=outside)
        assert ids() == second
    receipt["returns"] = {"key":outside,"records":keys,"page":2,"methods":["button","history","navigation"]}
    # A real automatic tick revalidates this page, then an independent committed edit expires the same cursor.
    page.clock.install()
    refresh = page.locator('[data-testid="auto-refresh-30000"]' if native else '[data-refresh-interval="30000"]')
    refresh.click()
    root.locator('[data-recent-next]').focus()
    count=len(directory_calls())
    page.clock.fast_forward(30100)
    complete(count+1)
    page.wait_for_function("document.activeElement?.hasAttribute('data-recent-next')")
    assert ids()==second
    with closing(sqlite3.connect(database)) as db, db:
        db.execute("UPDATE usage_event SET session_label='Changed by sync' WHERE event_key='codex:cross:0'")
    page.clock.fast_forward(30100)
    root.locator("[data-recent-retry]").wait_for()
    assert not ids() and "changed" in root.inner_text().lower()
    root.locator("[data-recent-retry]").focus()
    page.clock.fast_forward(30100)
    page.wait_for_function("document.activeElement?.hasAttribute('data-recent-retry')")
    root.locator("[data-recent-retry]").press("Enter")
    page.wait_for_function("id=>document.activeElement?.dataset.recentId===id",arg=first[0])
    assert ids()==first
    receipt["auto_refresh"]={"unchanged_page":2,"change":"same-count event label update","reloaded_page":1}
    counts={}
    for name, selected in oracle.items():
        sessions = selected["session"]
        expected = sorted(sorted(sessions), key=lambda k:datetime.fromisoformat(sessions[k]["last"]), reverse=True)
        seen=[]; cursor=None; sizes=[]
        while True:
            options={"page_size":13}
            if cursor: options["cursor"]=cursor
            result=call("recent_sessions",selected["query"],**options)
            sizes.append(len(result["rows"]))
            for row in result["rows"]:
                key=row["session_id"]
                seen.append(key)
                s=sessions[key]
                assert all(row[k]==s[k] for k in ("event_count","priced_records","total_tokens"))
                assert row["cost_usd"]==(s["cost_usd"] or 0) and datetime.fromisoformat(row["last_event_at"])==datetime.fromisoformat(s["last"])
            cursor=result["next_cursor"]
            if not cursor: break
        assert seen==expected and len(seen)==selected["summary"]["session_count"],name
        counts[name]=sizes
    receipt["enumerated"]=counts
    refresh_off=page.locator('[data-testid="auto-refresh-0"]' if native else '[data-refresh-interval="0"]')
    refresh_off.click()
    root.locator("[data-recent-next]").press("Enter")
    root.locator(f'[data-recent-id="{outside}"]').press("Enter")
    page.locator(log_selector).first.wait_for()
    if native: page.locator("#source-filter").select_option("codex")
    else:
        page.locator('[data-filter="source"]').select_option("codex")
        page.locator("#filters-apply").click()
        page.wait_for_function("new URL(location.href).searchParams.get('source')==='codex'")
    page.locator('[href="#sessions"]').first.click()
    root.locator("[data-recent-id]").first.wait_for()
    assert root.locator("[data-recent-prev]").is_disabled() and all(k.startswith("codex:") for k in ids())
    receipt["changed_filter_return"] = {"source":"codex","page":1}
    if native:
        page.clock.set_system_time(datetime.fromisoformat("2026-11-02T08:00:00Z"))
        page.get_by_test_id("range-rolling24h").click()
        root.locator("[data-recent-next]").press("Enter")
        root.locator(f'[data-recent-id="{outside}"]').press("Enter")
        page.locator(log_selector).first.wait_for()
        page.clock.set_system_time(datetime.fromisoformat("2026-11-02T09:00:00Z"))
        page.get_by_test_id("refresh-stats").click()
        page.locator('[href="#sessions"]').first.click()
        root.locator("[data-recent-id]").first.wait_for()
        applied=directory_calls()[-1]["filter"]
        assert applied["as_of"].startswith("2026-11-02T09:00:") and root.locator("[data-recent-prev]").is_disabled(),applied
        receipt["rolling_refresh_return"]={"from":"08:00Z","current":"09:00Z","page":1}
    assert not page.evaluate("window.__bench.requests.some(r=>r.name.includes('quota'))")
    return receipt

if __name__ == "__main__":
    with base["workspace"]:
        receipt=base["run"](visit, source=Path(large) if large else None)
    suffix="-representative" if large else ""
    (args.output/f"75-{args.mode}{suffix}.json").write_text(json.dumps(receipt,indent=2)+"\n",encoding="utf8")
    print(args.mode, receipt)
