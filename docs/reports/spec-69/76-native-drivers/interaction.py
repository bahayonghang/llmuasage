"""Reconcile the three actual Windows views, native Save As, keyboard navigation and recovery."""
import base64
import csv
from collections import Counter
from contextlib import closing
import hashlib
import io
import json
import re
from pathlib import Path
import sqlite3
import time

from host import arguments, open_host, requests, save_json, settled


def total(page, tokens):
    page.wait_for_function("v=>document.querySelector('#overview-total')?.textContent === v", arg=f"{tokens:,}")


def keys(page, selector="[data-event-key]", prop="eventKey"):
    return page.locator(selector).evaluate_all("(els,p)=>els.map(e=>e.dataset[p])", prop)


def rows_equal(page, wanted):
    page.wait_for_function("""v=>JSON.stringify([...document.querySelectorAll('[data-event-key]')].map(e=>e.dataset.eventKey))
                                === JSON.stringify(v)""", arg=wanted)


def screenshot(page, args, name):
    # Mask only the synthetic runtime-directory value to keep personal path segments out of screenshots.
    page.screenshot(path=args.output/f"76-native-{name}.jpg", quality=93,
            style='[data-testid="root-dir"]{font-size:0!important}[data-testid="root-dir"] strong{font-size:.78rem}')


def contrast(page, locator, property_name="color"):
    from PIL import Image
    item = locator.evaluate("""(el,property) => {
      const range=document.createRange(); range.selectNodeContents(el);
      const r=range.getBoundingClientRect();
      return {ink:getComputedStyle(el)[property], x:Math.min(innerWidth-2,Math.ceil(r.right)+5),
              y:Math.floor((r.top+r.bottom)/2)};
    }""",property_name)
    channel = [int(n) for n in re.findall(r"\d+",item["ink"])[:3]]
    assert len(channel)==3
    with Image.open(io.BytesIO(page.screenshot(scale="css"))) as canvas:
        background = canvas.convert("RGB").getpixel((item["x"],item["y"]))
    def luminance(value):
        def linear(n):
            n /= 255
            return n/12.92 if n <= .04045 else ((n+.055)/1.055)**2.4
        return sum(w*linear(n) for w,n in zip((.2126,.7152,.0722),value))
    a,b=sorted([luminance(channel),luminance(background)])
    return {"ink_rgb":channel,"adjacent_background_rgb":list(background),"ratio":round((b+.05)/(a+.05),2)}


def export_csv(page, args, pid, env, view):
    from edge_csv import save_dialog
    from native_rect import window_info
    import win32gui
    import win32con
    import win32process
    before = len(requests(page))
    dest = Path(env["USERPROFILE"]) / "Documents" / f"statistics-{view}.csv"
    assert not dest.exists()
    page.get_by_test_id("export-csv").click()
    page.wait_for_timeout(450)
    for w in window_info(pid):
        if w["title"] != "Location is not available" or win32gui.GetClassName(w["hwnd"]) != "#32770":
            continue
        button = win32gui.GetDlgItem(w["hwnd"],win32con.IDOK)
        assert win32gui.GetWindowText(button) == "OK" and win32process.GetWindowThreadProcessId(button)[1] == pid
        win32gui.PostMessage(button,win32con.BM_CLICK,0,0)
        page.wait_for_timeout(350)
    dialog = save_dialog(pid, dest)
    for _ in range(100):
        if dest.exists() and dest.stat().st_size:
            break
        page.wait_for_timeout(50)
    payload = dest.read_bytes()
    golden = json.loads((args.package / "edge-csv.json").read_text("utf8"))
    old = base64.b64decode(golden["golden_base64"], validate=True)
    assert old.count(b"Sessions,66\r\n") == 1
    assert payload == old.replace(b"Sessions,66\r\n", b"Sessions,63\r\n")
    assert payload.startswith(b"\xef\xbb\xbf") and payload.count(b"\xef\xbb\xbf") == 1
    assert b"\n" not in payload.replace(b"\r\n", b"") and b"\r" not in payload.replace(b"\r\n", b"")
    lines = list(csv.reader(io.StringIO(payload.decode("utf-8-sig"), newline="")))
    assert ["'=synthetic,\"routed\"", "9", "0.25"] in lines
    settled(page)
    commands = [r["name"] for r in requests(page,before)]
    assert commands.count("dashboard_usage") == commands.count("trends_daily") == commands.count("top_sessions") == 1, commands
    assert commands.count("statistics_summary") == (0 if view == "overview" else 1), commands
    return {"bytes":len(payload), "sha256":hashlib.sha256(payload).hexdigest(), "crlf":payload.count(b"\r\n"),
            "formula_cell":lines[next(i for i,r in enumerate(lines) if r and r[0].startswith("'="))][0],
            "save_as":dialog, "selected_filename":dest.name, "commands":commands}


def run(args,page,env,proc,metadata):
    oracle = json.loads((args.oracle / "session-oracle.json").read_text("utf8"))["all"]
    summary = oracle["summary"]
    db = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro",uri=True)) as conn:
        records = conn.execute("SELECT event_key,model,total_tokens FROM usage_event ORDER BY julianday(event_at) DESC,event_key DESC").fetchall()
    assert len(records) == summary["event_count"] == 96 and sum(r[2] for r in records) == summary["total_tokens"] == 3028
    result = {"runtime":metadata, "steps":{}, "csv":{}}
    mark = 0
    def record(name):
        nonlocal mark
        settled(page)
        batch = requests(page, mark)
        mark += len(batch)
        commands = dict(Counter(r["name"] for r in batch))
        assert not any("quota" in x for x in commands), name
        result["steps"][name] = commands
        return commands

    total(page,3028)
    page.locator("[data-stat-trend]").wait_for()
    first = record("overview")
    assert not {"logs","recent_sessions","top_sessions","dashboard_usage","trends_daily"}.intersection(first)
    assert page.locator("[data-stat-metric=event_count] b").inner_text() == "96"
    assert page.locator("[data-stat-metric=session_count] b").inner_text() == "63"
    assert "3" in page.locator("[data-stat-metric=cost_usd]").inner_text()
    screenshot(page,args,"overview")
    result["contrast"] = {"dark_scope":contrast(page,page.locator(".applied-scope")),
        "dark_metric_label":contrast(page,page.locator("[data-stat-metric=event_count] dt"))}
    legend = page.locator(".stat-legend").inner_text()
    assert "┄" in legend and "···" in legend
    slider = page.locator("[data-stat-period]")
    if not slider.count():
        page.get_by_test_id("range-custom").click()
        page.locator("#since-input").fill("2026-11-01")
        page.locator("#until-input").fill("2026-11-02")
        slider.wait_for()
    old_read = page.locator("[data-stat-readout]").inner_text()
    slider.press("ArrowRight")
    assert page.locator("[data-stat-readout]").inner_text() != old_read
    page.get_by_test_id("range-all").click()
    total(page,3028)
    settled(page)
    result["legend"] = legend
    record("keyboard-range-and-reset")
    result["csv"]["overview"] = export_csv(page,args,proc.pid,env,"overview")
    record("overview-explicit-export")

    model = "gpt-5"
    expected = [k for k,m,_ in records if m == model]
    assert len(expected) == 6
    page.locator(f'[data-stat-filter=model][data-value="{model}"]').press("Enter")
    total(page,139)
    page.get_by_test_id("nav-records").press("Enter")
    rows_equal(page,expected)
    assert page.locator(".record-subtotals dd").all_inner_texts()[:2] == ["139","6"]
    page.locator("#logs").scroll_into_view_if_needed()
    screenshot(page,args,"model-records")
    result["overview_model_drill"] = {"model":model, "tokens":139, "event_keys":expected}
    record("model-drill")
    page.get_by_test_id("nav-overview").press("Enter")
    total(page,139)
    page.locator('[data-stat-filter=model][data-value=""]').press("Enter")
    total(page,3028)
    record("model-return")
    page.get_by_test_id("nav-records").click()
    rows_equal(page,[r[0] for r in records[:20]])
    settled(page)
    assert "dashboard_usage" not in record("records-first-page")
    result["csv"]["records"] = export_csv(page,args,proc.pid,env,"records")
    record("records-explicit-export")
    local_scroll = page.locator(".logs-table-wrap").evaluate("""e => {
      const before = window.scrollY;
      e.scrollTop = e.scrollHeight;
      const facts = {height:e.clientHeight, content:e.scrollHeight, top:e.scrollTop, outer_moved:window.scrollY !== before};
      e.scrollTop = 0;
      return facts;
    }""")
    assert local_scroll["top"] > 0 and not local_scroll["outer_moved"], local_scroll
    result["local_scroll"] = local_scroll
    # Scope a ranked chart selection to its single priced event. Undo returns all 96.
    chart = page.locator("#record-chart")
    rank = chart.locator("[data-rank]").filter(has_text='=synthetic,"routed"')
    rank.press("Enter")
    target = [k for k,m,_ in records if m == '=synthetic,"routed"']
    rows_equal(page,target)
    page.wait_for_function("document.querySelector('.record-subtotals dd')?.textContent==='9'")
    assert page.locator(".record-subtotals dd").all_inner_texts()[:2] == ["9","1"]
    screenshot(page,args,"chart-drill")
    chart.locator("[data-undo]").press("Enter")
    rows_equal(page,[r[0] for r in records[:20]])
    page.wait_for_function("document.activeElement?.matches('[data-rank]') && document.activeElement.textContent.includes('=synthetic')",timeout=2500)
    result["record_chart"] = {"returned_keyboard_model":rank.inner_text(), "scope_rows":96,"target_keys":target,"tokens":9,"restored_rows":96}
    record("chart-and-undo")
    day = "2026-11-02"
    cell = page.locator(f'#heatmap [data-date="{day}"]')
    cell.press("Enter")
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro",uri=True)) as conn:
        wanted = [r[0] for r in conn.execute("SELECT event_key FROM usage_event WHERE date(event_at)=? ORDER BY julianday(event_at) DESC,event_key DESC",(day,))]
    rows_equal(page,wanted)
    page.locator(".record-drill button").last.press("Enter")
    rows_equal(page,[r[0] for r in records[:20]])
    page.wait_for_function("d=>document.activeElement?.dataset.date===d",arg=day)
    result["calendar_return"] = {"day":day,"events":wanted,"focus":day}
    record("calendar-and-undo")
    # Inspect an actual long model and verify the table's scroll container, numeric alignment and the available details.
    full_keys = []
    page_sizes = []
    while True:
        current = keys(page)
        page_sizes.append(len(current))
        full_keys.extend(current)
        if "single-event-fallback" in current:
            row = page.locator('[data-event-key="single-event-fallback"]')
            row.focus()
            details = row.evaluate("""row => {
              const wrap = row.closest('.logs-table-wrap'), cell=row.cells[2];
              wrap.scrollLeft = wrap.scrollWidth;
              return {model:cell.textContent, table_width:wrap.clientWidth, content_width:wrap.scrollWidth,
                scroll_left:wrap.scrollLeft, page_width:document.documentElement.scrollWidth,
                number_alignment:getComputedStyle(row.cells[4]).textAlign, digits:getComputedStyle(row.cells[4]).fontVariantNumeric,
                keyboard_outline:getComputedStyle(row).outlineStyle};
            }""")
            assert details["model"] == next(m for k,m,_ in records if k=="single-event-fallback")
            assert details["page_width"] <= 1280 and details["number_alignment"] in ("right","end")
            if details["content_width"] > details["table_width"]:
                assert details["scroll_left"] > 0
            result["long_model"] = details
            page.locator(".logs-table-wrap").evaluate("e=>e.scrollLeft=0")
        next_page = page.get_by_test_id("logs-next")
        if not next_page.count():
            break
        next_page.press("Enter")
        rows_equal(page,[r[0] for r in records[len(full_keys):len(full_keys)+20]])
    assert full_keys == [r[0] for r in records] and page_sizes == [20,20,20,20,16]
    result["record_pages"] = page_sizes
    record("all-record-pages")
    page.get_by_test_id("nav-sessions").press("Enter")
    session = page.locator("#session-analysis")
    page.locator("[data-recent-id]").first.wait_for()
    assert session.locator("[data-session-kpi] dd").all_text_contents() == ["63","3,028","$0.375","42"]
    record("sessions")
    result["csv"]["sessions"] = export_csv(page,args,proc.pid,env,"sessions")
    record("sessions-explicit-export")

    page.get_by_test_id("theme-toggle").click()
    page.get_by_test_id("locale-toggle").click()
    page.locator("[data-recent-next]").press("Enter")
    page.wait_for_function("document.activeElement?.hasAttribute('data-recent-id')")
    saved_page = keys(page,"[data-recent-id]","recentId")
    selected = next(k for k in saved_page if k not in oracle["rank"]["tokens"][:10])
    origin = page.locator(f'[data-recent-id="{selected}"]')
    origin.focus()
    screenshot(page,args,"recent-page2")
    origin.press("Enter")
    rows_equal(page,oracle["session"][selected]["members"])
    page.locator("#logs").scroll_into_view_if_needed()
    screenshot(page,args,"recent-records")
    page.locator("[data-rank-back]").press("Enter")
    page.wait_for_function("v=>document.activeElement?.dataset.recentId===v",arg=selected)
    assert keys(page,"[data-recent-id]","recentId") == saved_page
    screenshot(page,args,"recent-return")
    result["contrast"]["light_session_name"] = contrast(page,origin)
    result["contrast"]["light_focus"] = contrast(page,origin,"outlineColor")
    assert all(v["ratio"] >= (3 if "focus" in k else 4.5) for k,v in result["contrast"].items()), result["contrast"]
    result["recent_drill"] = {"origin_page":2,"origin_members":saved_page,"session":selected,
                 "top_ten":oracle["rank"]["tokens"][:10],"events":oracle["session"][selected]["members"],
                 "returned_focus":page.evaluate("document.activeElement.dataset.recentId"),
                 "outline":origin.evaluate("e=>getComputedStyle(e).outline"),"language":page.locator("html").get_attribute("lang")}
    record("recent-drill-and-return")

    page.get_by_test_id("nav-overview").click()
    page.get_by_test_id("range-today").click()
    total(page,0)
    record("empty-today")
    page.locator("[data-view-all]").press("Enter")
    total(page,3028)
    # Inject one client-side failure after the real Rust read. The subsequent retry reaches Rust again.
    page.evaluate("""() => {
      const original = window.fetch;
      window.fetch = async function(input,opts) {
        const url = new URL(input instanceof Request ? input.url : input, location.href);
        if (url.pathname !== '/statistics_distribution') return original.call(this,input,opts);
        window.fetch = original;
        const response = await original.call(this,input,opts);
        await response.text();
        return new Response(JSON.stringify({code:'test_unavailable',message:'Synthetic read failure'}), {
          status:200, headers:{'Content-Type':'application/json','Tauri-Response':'error'}
        });
      };
    }""")
    page.get_by_test_id("refresh-stats").click()
    retry = page.locator("[data-stat-retry]")
    retry.wait_for()
    retry.press("Enter")
    page.locator("[data-stat-trend]").wait_for()
    total(page,3028)
    record("failed-read-and-retry")
    # Deliver the previous all-range summary only after Today has painted its empty selection.
    page.evaluate("""() => {
      const original=window.fetch;
      window.fetch=async function(input,opts) {
        const url=new URL(input instanceof Request?input.url:input,location.href);
        if(url.pathname!=='/statistics_summary') return original.call(this,input,opts);
        window.fetch=original;
        const response=await original.call(this,input,opts);
        await new Promise(res => { window.__releasePrevious=res; });
        return response;
      };
    }""")
    page.get_by_test_id("refresh-stats").click()
    page.wait_for_function("typeof window.__releasePrevious === 'function'")
    page.get_by_test_id("range-today").click()
    total(page,0)
    page.evaluate("window.__releasePrevious()")
    settled(page)
    total(page,0)
    page.locator("[data-view-all]").click()
    total(page,3028)
    record("discard-late-all-range")
    # Restrict the real sync to the empty isolated Codex directory.
    page.locator("#source-filter").focus()
    page.locator("#source-filter").select_option("codex")
    total(page,3016)
    record("filter-codex")
    page.get_by_test_id("sync-button").first.click()
    page.wait_for_function("""i=>{const r=__bench.requests.slice(i).map(x=>x.name);return r.includes('job_snapshot')
                         && r.lastIndexOf('statistics_summary')>r.lastIndexOf('job_snapshot')}""",arg=mark,timeout=30000)
    total(page,3016)
    record("real-isolated-sync")
    cache = Path(env["LLMUSAGE_HOME"]) / "cache" / "subscription-usage.json"
    assert not cache.exists()
    cache.parent.mkdir(exist_ok=True)
    cache.write_text(json.dumps({"fetched_at":int(time.time()),"report":{"outputs":[],"diagnostics":[]}}),encoding="utf8")
    page.get_by_test_id("nav-quota").press("Enter")
    page.wait_for_function("__bench.requests.some(x=>x.name==='fetch_quota' && x.quota?.hit===true)")
    settled(page)
    result["explicit_quota"] = [r["name"] for r in requests(page,mark)]
    assert result["explicit_quota"].count("fetch_quota") == 1
    assert len({x["sha256"] for x in result["csv"].values()}) == 1
    return result


if __name__ == "__main__":
    args = arguments(__doc__)
    assert args.mode == "interaction" and args.oracle
    with open_host(args) as (page,env,proc,metadata):
        save_json(args.output/"76-native-interaction.json",run(args,page,env,proc,metadata))
