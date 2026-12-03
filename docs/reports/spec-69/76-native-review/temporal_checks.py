"""Native IPC checks against integer-nanosecond arithmetic on isolated legacy timestamps."""

from contextlib import closing
from datetime import datetime
from pathlib import Path
import re
import sqlite3

def instant(stamp):
    date, fraction, zone = re.fullmatch(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d+))?(Z|[+-]\d\d:\d\d)",stamp).groups()
    whole = datetime.fromisoformat(date + ("+00:00" if zone=="Z" else zone))
    return int(whole.timestamp())*10**9 + int((fraction or "").ljust(9,"0"))

def verify_times(page, env, receipt, check):
    seq=iter(range(550000,560000))
    def call(name, selection, **options):
        req={"filter":selection,"request_id":next(seq),**options}
        return page.evaluate("([name,request])=>window.__TAURI_INTERNALS__.invoke(name,{request})",[name,req])
    base = {"timezone":"UTC","range":"all"}
    ranked=call("top_sessions",{**base,"model":"gpt-5"},sort="tokens",limit=10,include_pricing=True)
    shared=next(row for row in ranked if row["session_id"]=="codex:shared")
    receipt["modern_codex_shared"]=shared
    check("modern_ranked_output",shared["output_tokens"],30)
    check("modern_codex_shared_members",[shared[k] for k in ("total_tokens","event_count","span_minutes","active_minutes")],[135,2,60,0])
    # Only the application's isolated SQLite backup is changed. Reuse 96 pre-existing synthetic rows.
    db=Path(env["LLMUSAGE_HOME"])/"llmusage.db"
    # Same persisted instant moves to the preceding civil day in its own -08:00 representation.
    with closing(sqlite3.connect(db)) as conn, conn:
        assert conn.execute("UPDATE usage_event SET event_at=? WHERE event_key=? AND event_at=?",
            ("2026-10-31T21:15:00-08:00","codex:exact","2026-11-01T05:15:00Z")).rowcount==1
    shared_filter={"timezone":"UTC","source":"codex","model":"gpt-5"}
    day_keys=["codex:second-hour","codex:exact","codex:cross:1","codex:cross:0"]
    day_cases={"today":{"range":"today","as_of":"2026-11-01T18:00:00Z"},
               "rolling":{"range":"rolling24h","as_of":"2026-11-02T00:00:00Z"},
               "exact":{"range":"all","start_at":"2026-11-01T00:00:00Z","end_at":"2026-11-02T00:00:00Z"}}
    for label,rule in day_cases.items():
        selection={**shared_filter,**rule}
        data=call("logs",selection,page_size=20)
        members=[row["event_key"] for row in data["records"]]
        check("same_day_"+label+"_members",members,day_keys)
        check("same_day_"+label+"_tokens",sum(row["total_tokens"] for row in data["records"]),137)
        if label!="exact":
            summary=call("statistics_summary",selection)
            check("same_day_"+label+"_summary",[summary["event_count"],summary["total_tokens"]],[4,137])
        distribution=call("statistics_distribution",selection,metric="tokens",split="model")
        positive={instant(period["start_at"]):[period["event_count"],period["total_tokens"]] for period in distribution["periods"] if period["event_count"]}
        expected_buckets={instant(f"2026-11-01T{hour:02}:00:00Z"):[1,tokens] for hour,tokens in ((3,1),(4,1),(5,130),(6,5))}
        if label in ("today","rolling"):
            check("same_day_"+label+"_hourly_buckets",list(positive.items()),list(expected_buckets.items()))
        receipt.setdefault("same_utc_day",{})[label]={"selection":selection,"members":members,
                      "positive_buckets":[{k:row[k] for k in ("unit","start_at","end_at","event_count","total_tokens")} for row in distribution["periods"] if row["event_count"]]}
    stamps={
      "rank-a":["2026-10-20T05:00:00.100000001+01:00","2026-10-20T04:30:59.100000001Z","2026-10-20T05:01:59.100000001Z","2026-10-20T05:02:59.100000001Z"],
      "rank-b":["2026-10-20T04:00:00Z","2026-10-20T04:20:00Z","2026-10-20T04:31:00Z"],
      "older":["2026-10-20T08:59:59.999999999+02:00","2026-10-20T07:00:00.000000001Z"],
      "newer":["2026-10-20T08:00:00.000000002+01:00","2026-10-20T07:00:00.000000001Z"],
    }
    events=[]
    with closing(sqlite3.connect(db)) as conn, conn:
        slots = iter(row[0] for row in conn.execute("SELECT event_key FROM usage_event WHERE session_id LIKE 'tied-%' ORDER BY event_key").fetchall())
        for ident,items in stamps.items():
            for stamp in items:
                key=next(slots)
                events.append((key,ident,stamp))
                assert conn.execute("UPDATE usage_event SET event_at=?,session_id=?,model='native-time-facts',project_hash='native-time-project' WHERE event_key=?",(stamp,ident,key)).rowcount==1
        # Pad the log-only project so two near-equal UTC instants straddle the native 20-row cursor.
        for i in range(18):
            key=next(slots)
            stamp="2026-10-20T10:01:00+03:00"
            events.append((key,"padding",stamp))
            assert conn.execute("UPDATE usage_event SET event_at=?,model='native-time-padding',project_hash='native-time-project' WHERE event_key=?",(stamp,key)).rowcount==1
    scope={**base,"model":"native-time-facts","project_hash":"native-time-project"}
    actual=call("top_sessions",scope,sort="duration",limit=10,include_pricing=True)
    minute=60*10**9
    expected={}
    for ident,items in stamps.items():
        order=sorted(instant(s) for s in items)
        gaps=[(b-a)//minute for a,b in zip(order,order[1:])]
        expected["codex:"+ident]=[sum(v for v in gaps if 0<v<=30),(order[-1]-order[0])//minute,order[0],order[-1]]
    receipt["legacy_stored_instants"]=stamps
    receipt["legacy_duration_rows"]=actual
    observed={row["session_id"]:[row["active_minutes"],row["span_minutes"],instant(row["first_event_at"]),instant(row["last_event_at"])] for row in actual}
    check("duration_span_first_last",observed,expected)
    check("duration_tie_and_order",[r["session_id"] for r in actual],sorted(expected,key=lambda key:(-expected[key][0],key)))
    cursor={}; recent=[]
    for index in range(len(stamps)+1):
        row_page=call("recent_sessions",scope,page_size=1,**cursor)
        recent.extend(row_page["rows"])
        if not row_page["next_cursor"]: break
        cursor={"cursor":row_page["next_cursor"]}
    receipt["legacy_recent_rows"]=recent
    expected_recent=sorted(sorted(expected),key=lambda key:-expected[key][-1])
    check("historical_recent_keyset",[[row["session_id"],instant(row["last_event_at"])] for row in recent],
                                       [[key,expected[key][-1]] for key in expected_recent])
    def walk_logs(selection):
        ordered, cursor = [], {}
        for index in range(len(events)+1):
            part=call("logs",selection,page_size=20,**cursor)
            ordered.extend(row["event_key"] for row in part["records"])
            if not part.get("next_cursor"): break
            cursor={"cursor":part["next_cursor"]}
        return ordered
    sorted_events=sorted(events,key=lambda event:(instant(event[2]),event[0]),reverse=True)
    log_scope={**base,"project_hash":"native-time-project"}
    check("legacy_log_order_at_twenty_rows_per_page",walk_logs(log_scope),[key for key,_,_ in sorted_events])
    start="2026-10-20T07:00:00.000000001Z"
    end="2026-10-20T08:00:00.000000002+01:00"
    check("legacy_hour_drill_half_open_nanosecond_edge",walk_logs({**log_scope,"start_at":start,"end_at":end}),
            [key for key,_,stamp in sorted_events if instant(start)<=instant(stamp)<instant(end)])
    empty={**scope,"range":"custom","since":"2026-10-01","until":"2026-10-01"}
    cases={"empty_date":(empty,max(v[-1] for v in expected.values())),"matched_range":(scope,None),"empty_model":({**empty,"model":"absent-native-time-model"},None)}
    for label,(query,at) in cases.items():
        summary=call("statistics_summary",query)
        result=summary.get("latest_matching_event_at")
        receipt.setdefault("history",{})[label]={"event_count":summary["event_count"],"latest_matching_event_at":result}
        check("history_"+label,instant(result) if result else None,at)
