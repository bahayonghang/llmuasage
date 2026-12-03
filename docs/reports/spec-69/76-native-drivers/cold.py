"""Pair real UTC process launches before and after, with the same fixture facts and civil clock."""
import argparse
import json
from math import ceil
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

from host import save_json


def run(args):
    inputs = {"baseline":(args.old_db,args.old_host,args.old_dist,"#overview .kpi-value"),
              "candidate":(args.new_db,args.new_host,args.new_dist,"#overview-total")}
    results = {name:[] for name in inputs}
    # Only Date changes. IPC, requestAnimationFrame and monotonic clocks keep real elapsed time.
    fixed = """<script>{const NativeDate = Date; const instant=NativeDate.parse('2026-12-03T12:00:00Z');
    class ClockDate extends NativeDate { constructor(...args){super(...(args.length?args:[instant]));}
    static now(){return instant;} } window.Date=ClockDate;}</script>"""
    # The archived probe timestamps a DOM mutation. Record the next frame with visible layout separately.
    frame_probe = """<script>{function observeFrame() {
      const el = document.querySelector(SELECTOR);
      const rect = el?.getBoundingClientRect();
      const value = el?.textContent.trim().replace(/ Token$/, '');
      if (value === '528,240' && rect.width > 0 && rect.height > 0 && rect.bottom > 0 &&
          rect.top < innerHeight && rect.left < innerWidth && rect.right > 0 &&
          getComputedStyle(el).visibility === 'visible') {
        window.__bench.first_correct_frame = {at:performance.now(),x:rect.x,y:rect.y,
          width:rect.width,height:rect.height,value};
      } else { requestAnimationFrame(observeFrame); }
    } requestAnimationFrame(observeFrame);}</script>"""
    with TemporaryDirectory(prefix="llmusage-76-cold-",dir=args.output) as scratch:
        temporary = Path(scratch)
        for name, (_, _, dist, selector) in inputs.items():
            assets = temporary / (name+"-dist")
            shutil.copytree(dist,assets)
            document = assets / "index.html"
            source = document.read_text("utf8")
            assert source.count("<head>") == 1
            document.write_text(source.replace("<head>","<head>"+fixed+frame_probe.replace("SELECTOR",json.dumps(selector))),encoding="utf8")
        for index in range(1,6):
            for name in (list(inputs) if index % 2 else list(reversed(inputs))):
                db, host, dist, selector = inputs[name]
                tag = ("a" if name=="baseline" else "b") + str(index)
                env = {**os.environ,"LLMUSAGE_BENCH_OUTPUT":str(temporary),"LLMUSAGE_BENCH_FIXTURE":str(db.resolve())}
                subprocess.run([sys.executable, "-B", str(args.package/"drivers"/"native_utc_cold.py"),
                                "--tag",tag,"--host",str(host),"--dist",str(temporary/(name+"-dist")),
                                "--total-selector",selector],env=env,check=True,stdout=subprocess.DEVNULL)
                data = json.loads((temporary/(tag+"-native-cold")/"result.json").read_text("utf8"))
                assert data["viewport"] == [1280,800,1.25] and data["timezone"] == "UTC"
                trace = data["trace"]
                assert trace["totals"][0]["number"] == 528240
                requests = [{"name":r["name"],"start_ms":r["start"],"end_ms":r["end"],
                            "request_bytes":r["req_bytes"],"response_bytes":r["bytes"],"status":r.get("ipc_status")}
                            for r in trace["requests"]]
                if name=="candidate":
                    assert not {"logs","recent_sessions","fetch_quota","top_sessions"}.intersection(r["name"] for r in requests)
                frame = trace["first_correct_frame"]
                data["launch_to_correct_frame_ms"] = round(trace["start"] + frame["at"] - data["launch_epoch_ms"], 2)
                data["first_byte_to_correct_frame_ms"] = round(frame["at"] - data["responseStart"], 2)
                results[name].append({key:data[key] for key in ("launch_to_correct_ms","first_byte_to_correct_ms",
                    "launch_to_correct_frame_ms","first_byte_to_correct_frame_ms","html_timezone_gate_ms","fixture","finished")} | {"frame":frame,"round":index, "correct_tokens":528240, "ipc":requests})
    report = {"as_of":"2026-12-03T12:00:00Z","timezone":"UTC","viewport":[1280,800,1.25],"samples":results,"summaries":{}}
    for name, samples in results.items():
        calls = [r for sample in samples for r in sample["ipc"]]
        def p95(numbers):
            return round(sorted(numbers)[ceil(.95*len(numbers))-1],2)
        report["summaries"][name] = {"n":len(samples),"launch_to_correct_p95_ms":p95([s["launch_to_correct_ms"] for s in samples]),
                    "first_byte_to_correct_p95_ms":p95([s["first_byte_to_correct_ms"] for s in samples]),
                    "launch_to_correct_frame_p95_ms":p95([s["launch_to_correct_frame_ms"] for s in samples]),
                    "first_byte_to_correct_frame_p95_ms":p95([s["first_byte_to_correct_frame_ms"] for s in samples]),
                    "ipc_p95_ms":p95([r["end_ms"]-r["start_ms"] for r in calls]),
                    "ipc_count":len(calls),"request_bytes":sum(r["request_bytes"] for r in calls),
                    "response_bytes":sum(r["response_bytes"] for r in calls)}
    save_json(args.output/"76-native-cold.json",report)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("package","output","old-db","old-host","old-dist","new-db","new-host","new-dist"):
        parser.add_argument("--"+option,type=Path,required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True,parents=True)
    run(args)
