"""Check offset selections, chronological hourly buckets, and the last 1 ms touch drill.

Python 3.11+, Playwright, and installed Edge. Pass any candidate llmusage binary.
Run: py -3.14 narrow_offset_touch.py --exe <cli> --output <receipt.json>
Add --http-only to run just the two database regressions. A red run saves observed values
then exits nonzero. Only a new temporary home, populated here with synthetic events, is used.
"""
import argparse
from contextlib import closing, contextmanager
from datetime import datetime
from hashlib import file_digest
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import urlopen

CUTOFF = "2026-11-02T12:00:00.001Z"
GLOBAL = {"timezone": "UTC", "as_of": CUTOFF, "window":"day"}
# These event keys and RFC 3339 instants are hand-labelled independently of the product.
EVENTS = [
    ("offset-inside", "offset", "2026-10-31T22:20:00.000000001-08:00"),
    ("offset-outside", "offset", "2026-11-01T23:30:00-02:00"),
    ("offset-ordinary", "offset", "2026-11-01T08:00:00Z"),
    ("order-first", "chronology", "2026-11-01T10:00:00+02:00"),
    ("order-second", "chronology", "2026-11-01T09:00:00Z"),
    ("touch-start", "touch", "2026-11-01T12:00:00.001Z"),
    ("touch-middle", "touch", "2026-11-02T11:00:00Z"),
    ("touch-last", "touch", "2026-11-02T12:00:00Z"),
    ("touch-exclusive", "touch", CUTOFF),
]


def get(origin, endpoint, params):
    with urlopen(origin + endpoint + "?" + urlencode(params), timeout=7) as response:
        return json.load(response)


def data(origin, base):
    return get(origin, "/api/logs", base)["records"]


def event_keys(records):
    return sorted(row["event_key"] for row in records)


def isolated_env(root):
    env = {key: os.environ[key] for key in (
        "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "PROGRAMFILES", "PROGRAMFILES(X86)",
        "PROGRAMW6432", "SYSTEMDRIVE", "PROCESSOR_ARCHITECTURE", "NUMBER_OF_PROCESSORS",
        "PATH", "LANG") if key in os.environ}
    for key, folder in {"HOME":"profile", "USERPROFILE":"profile", "APPDATA":"appdata",
        "LOCALAPPDATA":"local", "LLMUSAGE_HOME":"runtime", "TEMP":"tmp", "TMP":"tmp",
        "XDG_CONFIG_HOME":"config","XDG_DATA_HOME":"data","XDG_CACHE_HOME":"cache"}.items():
        path = root / folder
        path.mkdir(exist_ok=True)
        env[key] = str(path)
    env.update(TZ="UTC", NO_PROXY="127.0.0.1,localhost", HTTP_PROXY="http://127.0.0.1:9",
               HTTPS_PROXY="http://127.0.0.1:9", ALL_PROXY="http://127.0.0.1:9")
    return env


@contextmanager
def serving(exe):
    with tempfile.TemporaryDirectory(prefix="llmusage-three-regressions-") as where:
        root = Path(where)
        env = isolated_env(root)
        options = dict(cwd=root, env=env, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        init = subprocess.run([str(exe), "init"], capture_output=True, timeout=30, **options)
        if init.returncode:
            raise RuntimeError(init.stderr.decode("utf8", errors="replace"))
        db_path = root / "runtime/llmusage.db"
        with closing(sqlite3.connect(db_path)) as conn, conn:
            for key, model, at in EVENTS:
                # hour_start is the persisted UTC half-hour beginning, independent of event spelling.
                utc = datetime.fromisoformat(at).astimezone(datetime.fromisoformat(CUTOFF).tzinfo)
                bucket = utc.replace(minute=utc.minute // 30*30, second=0, microsecond=0).isoformat()
                conn.execute("""INSERT INTO usage_event(event_key,source,model,event_at,hour_start,
                    input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,
                    reasoning_output_tokens,total_tokens,created_at,session_id)
                    VALUES (?,'codex',?,?,?,1,0,0,0,0,1,?,?)""",
                    (key,model,at,bucket,at,key))
            conn.execute("""INSERT INTO usage_bucket_30m
                (host_id,source,provider_label,model,hour_start,project_hash,input_tokens,
                 cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
                 total_tokens,cost_with_cache_usd,cost_without_cache_usd,pricing_status,
                 event_count,updated_at)
                SELECT host_id,source,provider_label,model,hour_start,'',SUM(input_tokens),
                    0,0,0,0,SUM(total_tokens),0,0,'unpriced',COUNT(*),MAX(created_at)
                FROM usage_event GROUP BY host_id,source,provider_label,model,hour_start""")
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        with (root/"service.log").open("w",encoding="utf8") as log:
            proc = subprocess.Popen([str(exe),"serve","--no-open","--port",str(port)],
                                    stdout=log,stderr=log,**options)
            try:
                for _ in range(100):
                    if proc.poll() is not None:
                        raise RuntimeError("service exited before health was available")
                    try:
                        get(origin,"/api/health",{})
                        break
                    except OSError:
                        time.sleep(.1)
                else:
                    raise RuntimeError("local HTTP service unavailable")
                yield origin
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()


def membership(origin):
    exact = dict(start_at="2026-11-01T06:00:00Z",end_at="2026-11-01T07:00:00Z")
    def check(base):
        return {"parent":event_keys(data(origin,base)), "child":event_keys(data(origin,base | exact)),
                "recent_sessions":sorted(row["session_id"] for row in
                  get(origin,"/api/statistics/recent-sessions",base)["rows"])}
    calendar = GLOBAL | dict(model="offset", since="2026-11-01",until="2026-11-01")
    rolling = GLOBAL | dict(model="offset",range="rolling24h",as_of="2026-11-02T00:00:00Z")
    observed = {"calendar":check(calendar),"rolling":check(rolling)}
    expected = {"parent":["offset-inside","offset-ordinary"],"child":["offset-inside"],
                "recent_sessions":["codex:offset-inside","codex:offset-ordinary"]}
    return {"expected":expected,"observed":observed,"passed":all(x == expected for x in observed.values())}


def chronology(origin):
    q = GLOBAL | dict(model="chronology",since="2026-11-01",until="2026-11-01",split="model")
    dist = get(origin,"/api/statistics/distribution",q)
    bounds = [datetime.fromisoformat(p["start_at"]).hour for p in dist["periods"]]
    members = [event_keys(data(origin,q | {"start_at":p["start_at"],"end_at":p["end_at"]}))
               for p in dist["periods"]]
    return {"hours_utc":bounds,"period_members":members,
            "passed":bounds==[8,9] and members==[["order-first"],["order-second"]]}


def touch(origin, channel, selector):
    from playwright.sync_api import sync_playwright
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel=channel, headless=True)
        try:
            page = browser.new_page(viewport={"width":390,"height":844},timezone_id="UTC",
                                    locale="en-US", reduced_motion="reduce")
            page.set_default_timeout(7000)
            page.add_init_script("localStorage.setItem('llmusage:locale','en');localStorage.setItem('llmusage:autoRefreshMs','0')")
            page.route("**/*",lambda route: route.continue_() if route.request.url.startswith(origin+"/") else route.abort())
            page.clock.set_fixed_time(datetime.fromisoformat(CUTOFF))
            hits = []
            def request(req):
                parts=urlsplit(req.url)
                if parts.path == "/api/logs":
                    hits.append(parse_qs(parts.query))
            page.on("request",request)
            q = GLOBAL | dict(range="rolling24h",model="touch")
            periods=get(origin,"/api/statistics/distribution",q)["periods"]
            final = periods[-1]
            wanted = len(periods)-1
            page.goto(origin+"/?"+urlencode(q)+"#records")
            where = page.locator((selector or "#record-chart button[data-period='{index}']").replace("{index}",str(wanted))).last
            where.wait_for(state="attached")
            page.wait_for_function("document.querySelectorAll('[data-log-key]').length===3")
            parent = sorted(page.locator("[data-log-key]").evaluate_all("els=>els.map(e=>e.dataset.logKey)"))
            measures = where.evaluate("""el=>{
                const p=document.querySelector('#record-chart'),rect=el.getBoundingClientRect();
                return {width:rect.width,height:rect.height,document:document.documentElement.scrollWidth,
                    viewport:innerWidth,target_name:el.getAttribute('aria-label') || el.innerText,
                    largest_internal_width:Math.max(...[p,...p.querySelectorAll('*')].map(x=>x.scrollWidth))};
            }""")
            # Move through the preceding actionable period with the actual Tab key.
            previous = page.locator("#record-chart button[data-period='%d']" % (wanted-1)).last
            previous.focus()
            page.keyboard.press("Tab")
            focus = where.evaluate("e=>document.activeElement===e")
            if not focus:
                where.focus()  # independently test Enter even when sequential navigation fails
            page.keyboard.press("Enter")
            page.wait_for_function("document.querySelectorAll('[data-log-key]').length===1 && document.querySelector('[data-log-key]').dataset.logKey==='touch-last'")
            members=sorted(page.locator("[data-log-key]").evaluate_all("els=>els.map(e=>e.dataset.logKey)"))
            query=next((h for h in reversed(hits) if h.get("end_at")), {})
            stamp=lambda text: datetime.fromisoformat(text).timestamp()
            expected_start=stamp("2026-11-02T12:00:00Z")
            expected_end=stamp(CUTOFF)
            exact=all(query.get(k) and stamp(query[k][0])==v
                      for k,v in (("start_at",expected_start),("end_at",expected_end)))
            # The 24-hour window intersects 25 hourly slots including the two partials.
            # Allow every slot a double-width target plus a whole viewport of slack.
            width_bound=25*88+390
            return {"edge_version":browser.version,"selection":q,"active_periods":len(periods),
                "final_period":final,"parent_keys":parent,"measurements":measures,"width_bound_px":width_bound,
                "tab_from_preceding_period":focus,"keyboard_drill_query":query,"keyboard_drill_keys":members,
                "passed":focus and bool(measures["target_name"]) and measures["width"]>=44 and measures["height"]>=44
                    and measures["largest_internal_width"]<=width_bound and measures["document"]==measures["viewport"]
                    and parent==["touch-last","touch-middle","touch-start"] and members==["touch-last"] and exact
                    and stamp(final["start_at"])==expected_start and stamp(final["end_at"])==expected_end}
        finally:
            browser.close()


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--exe",type=Path,required=True)
    p.add_argument("--output",type=Path,required=True)
    p.add_argument("--channel",default="msedge")
    p.add_argument("--last-period-selector",help="If a replacement control is used, its CSS selector; {index} expands to the final period index.")
    p.add_argument("--http-only",action="store_true")
    args=p.parse_args()
    exe=args.exe.resolve(strict=True)
    with exe.open("rb") as f:
        binary_sha=file_digest(f,"sha256").hexdigest()
    record={"cli_sha256":binary_sha,"cases":{}}
    with serving(exe) as origin:
        cases={"offset_membership":lambda:membership(origin),"chart_period_order":lambda:chronology(origin)}
        if not args.http_only:
            cases["partial_period_touch"]=lambda:touch(origin,args.channel,args.last_period_selector)
        for name,work in cases.items():
            try:
                record["cases"][name]=work()
            except Exception as e:
                record["cases"][name]={"passed":False,"error":str(e)}
    record["passed"]=all(test["passed"] for test in record["cases"].values())
    args.output.write_text(json.dumps(record,indent=2,ensure_ascii=False)+"\n",encoding="utf8")
    print(json.dumps({name:result["passed"] for name,result in record["cases"].items()}))
    return 0 if record["passed"] else 1

if __name__=="__main__":
    raise SystemExit(main())
