"""Independent session analysis from annotated member keys and persisted events."""
import argparse
from collections import defaultdict
from contextlib import closing
from datetime import datetime
import json
from pathlib import Path
import sqlite3
from zoneinfo import ZoneInfo

PRICED = {"static", "snapshot", "source_reported"}


def totals(members):
    priced = [row for row in members if row["pricing_status"] in PRICED]
    return {
        "event_count": len(members),
        "session_count": len({row["canonical"] for row in members}),
        "total_tokens": sum(row["total_tokens"] for row in members),
        "cache_read_tokens": sum(row["cache_read_tokens"] for row in members),
        "priced_records": len(priced),
        "cost_usd": sum(row["cost_with_cache_usd"] for row in priced) if priced else None,
    }


def drill_groups(members, axis):
    groups = defaultdict(list)
    for row in members:
        groups[row[axis]].append(row)
    return {name:totals(group) for name,group in sorted(groups.items())}


def oracle(directory, selections):
    annotated=json.loads((directory/"expected.json").read_text("utf8"))["all"]["recent"]
    canonical={k:r["key"] for r in annotated for k in r["members"]}
    with closing(sqlite3.connect((directory/"llmusage.db").resolve().as_uri()+"?mode=ro",uri=True)) as db:
        db.row_factory=sqlite3.Row
        rows={r["event_key"]:{**dict(r),"canonical":canonical[r["event_key"]]}
              for r in db.execute("SELECT event_key, event_at, model, source, host_id, project_hash, project_label, total_tokens, cache_read_tokens, pricing_status, cost_with_cache_usd FROM usage_event")}
    output={}
    for name, selection in selections.items():
        zone=ZoneInfo(selection["query"]["timezone"])
        members=[]
        sessions=defaultdict(list)
        for k in selection["keys"]:
            row=rows[k]
            instant=datetime.fromisoformat(row["event_at"])
            local=instant.astimezone(zone)
            item={**row,"instant":instant,"day":local.date().isoformat(),"hour":f"{local.weekday()}/{local.hour:02d}"}
            members.append(item)
            sessions[item["canonical"]].append(item)
        detail={}
        for key,group in sessions.items():
            ordered=sorted(group,key=lambda r:(r["instant"],r["event_key"]),reverse=True)
            times=sorted(r["instant"] for r in group)
            gaps=[(b-a).total_seconds()//60 for a,b in zip(times,times[1:])]
            detail[key]={
                **totals(group),
                "active_minutes":int(sum(gap for gap in gaps if 0<gap<=30)),
                "last":ordered[0]["event_at"],
                "members":[row["event_key"] for row in ordered],
            }
        orders={}
        for sort, field in [("tokens","total_tokens"),("cost","cost_usd"),("duration","active_minutes")]:
            orders[sort]=sorted(detail,key=lambda k:(-(detail[k][field] or 0), k))
        keys=sorted(detail)
        keys.sort(key=lambda k:datetime.fromisoformat(detail[k]["last"]),reverse=True)
        output[name]={"query":selection["query"],"summary":totals(members),"days":drill_groups(members,"day"),
                      "projects":drill_groups(members,"project_hash"),"models":drill_groups(members,"model"),
                      "weekday_hours":drill_groups(members,"hour"),"rank":orders,"recent":keys,"session":detail}
    return output


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("fixture",type=Path)
    p.add_argument("selections",type=Path)
    p.add_argument("output",type=Path)
    args=p.parse_args()
    data=oracle(args.fixture,json.loads(args.selections.read_text("utf8")))
    args.output.write_text(json.dumps(data,indent=2,ensure_ascii=False)+"\n",encoding="utf8")
    for name,s in data.items():
        print(name,s["summary"],"daily unique sum",sum(d["session_count"] for d in s["days"].values()))
    print("all duration",data["all"]["rank"]["duration"][:3],"project keys",list(data["all"]["projects"]))
