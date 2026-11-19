"""Measure serial identity-encoded GETs against an isolated copy, including server permit and compute times."""
import argparse
import http.client
import json
import os
import shutil
import socket
import statistics
import subprocess
import tempfile
import time
from pathlib import Path
from datetime import date, timedelta
from urllib.parse import urlencode


def run(exe, database, output, private, as_of=None):
    with tempfile.TemporaryDirectory(prefix="llmusage-query-measure-") as tmp:
        home = Path(tmp)
        shutil.copyfile(database, home / "llmusage.db")
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        proc = subprocess.Popen([exe, "--home", str(home), "serve", "--no-open", "--port", str(port)],
                                env=dict(os.environ, LLMUSAGE_LOG="debug", HOME=tmp, USERPROFILE=tmp),
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        samples = []
        try:
            for _ in range(200):
                if proc.poll() is not None:
                    raise RuntimeError("serve terminated during startup")
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=.2):
                        break
                except OSError:
                    time.sleep(.1)
            else:
                raise TimeoutError("serve did not open its port")
            for preset, window in [("1d","day"),("7d","week"),("all","all")]:
                for api in ["home_overview","activity","tools"]:
                    params = dict(range=preset, timezone="America/New_York", window=window)
                    if as_of and preset != "all":
                        days_before = 1 if preset == "1d" else 6
                        params.update(since=(as_of - timedelta(days=days_before)).isoformat(),
                                      until=as_of.isoformat())
                    if api == "home_overview":
                        params["compact"] = "true"
                    for n in range(6):
                        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
                        start = time.perf_counter()
                        conn.request("GET", "/api/"+api+"?"+urlencode(params), headers={"Accept-Encoding":"identity"})
                        response = conn.getresponse()
                        body = response.read()
                        wall = round(1000*(time.perf_counter()-start), 2)
                        conn.close()
                        assert response.status == 200, (api,response.status)
                        parsed = json.loads(body)
                        if private:
                            private.mkdir(exist_ok=True, parents=True)
                            (private / f"{preset}-{api}.json").write_bytes(body)
                        samples.append(dict(preset=preset, api=api, run=n, wall_ms=wall, size=len(body),
                                            status=response.status, support=parsed.get("support")))
            # The file writer may flush asynchronously.
            deadline = time.monotonic()+10
            while True:
                records = []
                for path in sorted((home / "logs").glob("*")):
                    if not path.is_file():
                        continue
                    for line in path.read_text(encoding="utf-8").splitlines():
                        row = json.loads(line)["fields"]
                        if row.get("event_code") == "web.mod.12":
                            records.append(row)
                if len(records) == len(samples):
                    break
                if time.monotonic() > deadline:
                    raise ValueError(f"expected {len(samples)} query log records, got {len(records)}")
                time.sleep(.1)
            for sample, log in zip(samples,records):
                assert sample["api"] in log["section"].replace("-","_"), log["section"]
                sample.update(query_ms=int(log["query_ms"]), permit_wait_ms=int(log["semaphore_wait_ms"]))
            rows={}
            for sample in samples:
                if sample["run"]:
                    rows.setdefault(sample["preset"]+"/"+sample["api"], []).append(sample)
            output.write_text(json.dumps(rows,indent=2)+"\n",encoding="utf-8")
            for key, group in rows.items():
                print(key, "query", statistics.median(s["query_ms"] for s in group), "wall",
                      statistics.median(s["wall_ms"] for s in group), "bytes", group[0]["size"])
        finally:
            proc.terminate()
            proc.wait(timeout=15)


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("exe","database","output"):
        p.add_argument(name, type=Path)
    p.add_argument("--private", type=Path, help="optional temporary response copies for equivalence checks")
    p.add_argument("--as-of", type=date.fromisoformat, help="pin range bounds to this New York date")
    args=p.parse_args()
    run(args.exe.resolve(), args.database, args.output, args.private, args.as_of)
