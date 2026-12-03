"""Review repairs through a PID-checked Windows Tauri and the real system Save As dialog."""
import argparse
import base64
import csv
import hashlib
import io
import json
from pathlib import Path
import sqlite3
import sys
from contextlib import closing
from temporal_checks import verify_times

parser = argparse.ArgumentParser(description=__doc__)
for key in ("repo","package","database","oracle","host","dist","output"):
    parser.add_argument("--"+key, type=Path, required=True)
parser.add_argument("--commit", required=True)
parser.add_argument("--web-all", type=Path, required=True)
parser.add_argument("--web-gpt5", type=Path, required=True)
args = parser.parse_args()
args.mode = "interaction"
sys.path.insert(0,str(args.repo / "docs/reports/spec-69/76-native-drivers"))
from host import open_host, requests, settled, save_json
from interaction import total, screenshot, keys, rows_equal

def sha(data):
    return hashlib.sha256(data).hexdigest()

def check(name, actual, expected):
    receipt["checks"][name] = {"actual":actual, "expected":expected, "pass":actual == expected}

def system_save(page,pid,env,tag):
    from edge_csv import save_dialog
    from native_rect import window_info
    import win32gui
    import win32con
    import win32process
    before = len(requests(page))
    dest = Path(env["USERPROFILE"]) / "Documents" / (tag + ".csv")
    assert not dest.exists()
    page.get_by_test_id("export-csv").click()
    page.wait_for_timeout(450)
    for win in window_info(pid):
        if win["title"] != "Location is not available" or win32gui.GetClassName(win["hwnd"]) != "#32770":
            continue
        button = win32gui.GetDlgItem(win["hwnd"],win32con.IDOK)
        assert win32gui.GetWindowText(button) == "OK" and win32process.GetWindowThreadProcessId(button)[1] == pid
        win32gui.PostMessage(button,win32con.BM_CLICK,0,0)
        page.wait_for_timeout(300)
    owner = save_dialog(pid,dest)
    for _ in range(100):
        if dest.is_file() and dest.stat().st_size:
            break
        page.wait_for_timeout(50)
    payload = dest.read_bytes()
    (args.output / (tag+".csv")).write_bytes(payload)
    settled(page)
    return payload, owner, [x["name"] for x in requests(page,before)]

def chart_signature(page):
    return page.evaluate("""() => {
       const c=document.querySelector('#record-chart');
       return {metric:c.querySelector('[data-metric][aria-pressed=true]')?.dataset.metric,
         split:c.querySelector('[data-split][aria-pressed=true]')?.dataset.split,
         focus:document.activeElement?.closest('[data-rank]')?.querySelector('span')?.textContent??null};
    }""")

def exercise(page,env,proc):
    total(page,3028)
    settled(page)
    golden = json.loads((args.package/"edge-csv.json").read_text("utf8"))
    full = base64.b64decode(golden["golden_base64"]).replace(b"Sessions,66\r\n",b"Sessions,63\r\n")
    web = {"all":args.web_all.read_bytes(), "gpt5":args.web_gpt5.read_bytes()}
    assert full == web["all"]
    annotated=(args.oracle/"session-oracle.json").read_bytes()
    original=json.loads(annotated)["all"]
    assert original["summary"]["event_count"]==96 and original["summary"]["total_tokens"]==3028
    receipt["session_oracle_sha256"]=sha(annotated)
    with closing(sqlite3.connect(args.database.resolve().as_uri()+"?mode=ro",uri=True)) as original_db:
        members=original_db.execute("SELECT event_key,model FROM usage_event ORDER BY julianday(event_at) DESC,event_key DESC").fetchall()
    model_events=[key for key,model in members if model=="gpt-5"]
    assert len(model_events)==6
    expected_global = {"all":[96,3028],"gpt5":[6,139]}
    chart = page.locator("#record-chart")
    def subtotal(tokens,events):
        page.wait_for_function("a=>JSON.stringify([...document.querySelectorAll('.record-subtotals dd')].slice(0,2).map(e=>e.textContent))===JSON.stringify(a)",arg=[f"{tokens:,}",str(events)])
    def csv_here(tag,scope,selection):
        settled(page)
        payload, dialog, calls = system_save(page,proc.pid,env,tag)
        parsed = list(csv.reader(io.StringIO(payload.decode("utf-8-sig"))))
        metrics = dict(row for row in parsed[2:8] if len(row)==2)
        receipt["csv"][tag] = {"displayed_selection":selection,"global_scope":scope,"bytes":len(payload),
             "sha256":sha(payload),"web_bytes":len(web[scope]),"web_sha256":sha(web[scope]),
             "system_dialog":dialog,"commands":calls,"summary":metrics}
        check(tag+"_data", [int(metrics["Requests"]),int(metrics["Token usage"])], expected_global[scope])
        check(tag+"_same_bytes",payload==web[scope],True)
        check(tag+"_bom_crlf",payload.count(b"\xef\xbb\xbf")==1 and b"\n" not in payload.replace(b"\r\n",b""),True)
    def rank(name):
        return chart.locator("[data-rank]").filter(has_text=name)
    def setchoice(type_,value):
        control=chart.locator(f'[data-{type_}="{value}"]')
        if control.get_attribute("aria-pressed")!="true":
            control.press("Enter")
        chart.locator("[data-rank]").first.wait_for()
        settled(page)
    def undo():
        chart.locator("[data-undo]").press("Enter")
        chart.locator("[data-rank]").first.wait_for()
        settled(page)
    # The identities are independently preannotated. Every transient scope must be visible before saving.
    page.get_by_test_id("nav-records").press("Enter")
    subtotal(3028,96)
    setchoice("metric","tokens")
    setchoice("split","model")
    rank("gpt-5").press("Enter")
    subtotal(139,6)
    rows_equal(page,model_events)
    csv_here("model","all",{"model":"gpt-5","records":6,"tokens":139,"event_keys":keys(page)})
    setchoice("metric","cost")
    setchoice("split","source")
    receipt["before_undo"]=chart_signature(page)
    undo()
    subtotal(3028,96)
    check("restore_parent_controls_and_focus",chart_signature(page),{"metric":"tokens","split":"model","focus":"gpt-5"})
    screenshot(page,args,"review-undo")
    setchoice("metric","tokens")
    setchoice("split","source")
    rank("omp").press("Enter")
    subtotal(9,1)
    rows_equal(page,["omp:with-path"])
    csv_here("source","all",{"source":"omp","records":1,"tokens":9,"event_keys":keys(page)})
    undo()
    # 96-event full global selection -> UTC date -> a single hour.
    page.locator('#heatmap [data-date="2026-11-02"]').press("Enter")
    subtotal(14,4)
    csv_here("date","all",{"date":"2026-11-02","tokens":14,"records":4})
    choices = chart.locator("[data-period]").evaluate_all("els=>els.map(e=>e.getAttribute('aria-label'))")
    hourly = next((i,s) for i,s in enumerate(choices) if "06:00" in s or " 06 " in s or "06:00" in s.replace("T"," "))
    chart.locator(f'[data-period="{hourly[0]}"]').press("Enter")
    subtotal(12,2)
    rows_equal(page,["codex:boundary:3","codex:boundary:2"])
    csv_here("hour","all",{"hour":hourly[1],"event_keys":keys(page),"tokens":12,"records":2})
    undo()
    undo()
    subtotal(3028,96)
    first=keys(page)
    page.get_by_test_id("logs-next").press("Enter")
    page.wait_for_function("k=>document.querySelector('[data-event-key]')?.dataset.eventKey!==k",arg=first[0])
    second=keys(page)
    assert first==[key for key,_ in members[:20]] and second==[key for key,_ in members[20:40]]
    csv_here("records-page-two","all",{"page":2,"first_key":second[0]})
    page.get_by_test_id("nav-sessions").press("Enter")
    page.locator("[data-recent-next]").press("Enter")
    page.wait_for_function("document.activeElement?.hasAttribute('data-recent-id')")
    second=keys(page,"[data-recent-id]","recentId")
    csv_here("recent-page-two","all",{"page":2,"ids":second})
    row=page.locator('[data-recent-id="codex:tied-18"]')
    row.press("Enter")
    rows_equal(page,original["session"]["codex:tied-18"]["members"])
    csv_here("session","all",{"page":2,"canonical_session":"codex:tied-18","event":"codex:tied:18:00"})
    page.locator("[data-rank-back]").press("Enter")
    page.wait_for_function("document.activeElement?.dataset.recentId==='codex:tied-18'")
    check("session_page_restored",keys(page,"[data-recent-id]","recentId"),second)
    page.get_by_test_id("nav-overview").press("Enter")
    total(page,3028)
    page.locator('[data-stat-filter=model][data-value="gpt-5"]').press("Enter")
    total(page,139)
    csv_here("global-model","gpt5",{"model":"gpt-5"})
    page.get_by_test_id("nav-records").press("Enter")
    subtotal(139,6)
    page.locator('#heatmap [data-date="2026-11-02"]').press("Enter")
    subtotal(2,2)
    csv_here("global-model-with-date","gpt5",{"global_model":"gpt-5","records":2,"tokens":2})
    check("quota_calls",[r["name"] for r in requests(page) if "quota" in r["name"]],[])
    verify_times(page,env,receipt,check)

assert not (args.output/"native-review.json").exists(), "choose a fresh external output directory"
receipt={"commit":args.commit,"csv":{},"checks":{}}
with open_host(args) as (page,env,proc,metadata):
    receipt["runtime"]=metadata
    try:
        exercise(page,env,proc)
    finally:
        save_json(args.output/"native-review.json",receipt)
failures=[name for name,item in receipt["checks"].items() if not item["pass"]]
print(json.dumps({"failed_checks":failures,"checks":len(receipt["checks"]),"system_save_as":len(receipt["csv"])}))
sys.exit(1 if failures else 0)
