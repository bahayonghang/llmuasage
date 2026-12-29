"""Rebuild #98 synthetic profiles using the locked #77 generators."""
import argparse
from contextlib import closing
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import shutil
import sqlite3
import sys

HERE = Path(__file__).resolve().parent
sys.path.append(str(HERE.parent / "spec-77"))
import workload  # noqa: E402

REVISION = "22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9"
PROFILES = ("edge", "main", "stress", "wide")
CLOCK = workload.CLOCK
DB = workload.DB
digest, save, require = workload.digest, workload.save, workload.require


def wide_rows():
    """One UTC hour per session, two priced zeroes and six source costs each."""
    start = datetime(2026, 10, 5, tzinfo=timezone.utc)
    for index in range(1440):
        hour = start + timedelta(hours=index)
        suffix = f"{index:04d}-" + "中英文长名称-LongModelName-" * 5
        for minute in range(16):
            when = (hour + timedelta(minutes=minute)).strftime("%Y-%m-%dT%H:%M:%SZ")
            status = "source_reported" if minute < 6 else "snapshot" if minute < 8 else "unpriced"
            usd = 0.125 if minute < 6 else 0
            tokens = 9007199254740993 if (index, minute) == (1439, 15) else 10 + minute
            yield dict(
                event_key=f"omp:wide:{index}:{minute}", source="omp", host_id="local",
                event_at=when, created_at=when, hour_start=hour.strftime("%Y-%m-%dT%H:%M:%SZ"),
                project_hash=f"project-{index:04d}", project_label="project-" + suffix,
                project_ref=f"synthetic-{index:04d}", model="model-" + suffix,
                session_id=f"session-{index:04d}", session_label="session-" + suffix,
                path_hash="wide", provider_label="", input_tokens=tokens - 5,
                cache_read_tokens=1, cache_creation_tokens=1, output_tokens=3,
                reasoning_output_tokens=1, total_tokens=tokens, cost_with_cache_usd=usd,
                cost_without_cache_usd=usd, pricing_status=status,
                pricing_source={"source_reported": "source-reported", "snapshot": "fixture",
                                "unpriced": None}[status],
            )


def verify(root):
    manifest = json.loads((root / "manifest.json").read_bytes())
    require(manifest.get("revision") == REVISION and manifest["as_of"] == CLOCK, "fixture revision")
    require(set(manifest["expected"]) == set(PROFILES), "missing profile")
    require(workload.fingerprint(root) == manifest["sha256"], "fixture files changed")
    for profile, (events, tokens) in zip(
            PROFILES, [(96, 3028), (23040, 528240), (230400, 5282400), (23040, 9007199255144168)],
            strict=True):
        totals = manifest["expected"][profile]["all"]
        require((totals["events"], totals["tokens"]) == (events, tokens), "wrong scale")
        require(profile + "/" + DB in manifest["sha256"], "missing fixture")
    return manifest


def create_wide(main, path):
    path.parent.mkdir()
    shutil.copyfile(main, path)
    names = list(next(wide_rows()))
    placeholders = ",".join(":" + name for name in names)
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("DELETE FROM usage_event")
        db.execute("DELETE FROM usage_bucket_30m")
        db.executemany(f"INSERT INTO usage_event ({','.join(names)}) VALUES ({placeholders})", wide_rows())
        db.execute("""
          INSERT INTO usage_bucket_30m (
            host_id,source,provider_label,model,hour_start,project_hash,project_label,project_ref,
            input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,cost_with_cache_usd,cost_without_cache_usd,pricing_status,pricing_source,
            event_count,updated_at)
          SELECT host_id,source,provider_label,model,hour_start,project_hash,project_label,project_ref,
            SUM(input_tokens),SUM(cache_read_tokens),SUM(cache_creation_tokens),SUM(output_tokens),
            SUM(reasoning_output_tokens),SUM(total_tokens),SUM(cost_with_cache_usd),
            SUM(cost_without_cache_usd),'mixed','source-reported',COUNT(*),MAX(created_at)
          FROM usage_event GROUP BY host_id,source,provider_label,model,hour_start,project_hash""")
        require(db.execute("PRAGMA integrity_check").fetchone() == ("ok",), "wide integrity")


def reference(root, profile):
    # Only facts enter the oracle, never a Rust projection under test.
    edge = profile == "edge"
    with closing(sqlite3.connect((root / profile / DB).as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        require(db.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone() == ("25",),
                "expected locked schema v25")
        counts = db.execute("""
          SELECT COUNT(*), SUM(total_tokens), COUNT(DISTINCT session_id),
            SUM(pricing_status != 'unpriced'), SUM(cost_with_cache_usd) FILTER(WHERE pricing_status != 'unpriced'),
            SUM(input_tokens),SUM(cache_read_tokens),SUM(cache_creation_tokens),SUM(output_tokens),
            SUM(reasoning_output_tokens),SUM(pricing_status='source_reported') FROM usage_event""").fetchone()
        require(db.execute("SELECT SUM(event_count),SUM(total_tokens) FROM usage_bucket_30m").fetchone()
                == counts[:2], "inconsistent bucket totals")
        totals = dict(zip(("events", "tokens", "sessions", "priced", "cost"), counts[:5]))
        channels = dict(zip(("input_tokens", "cache_read_tokens", "cache_creation_tokens",
                             "output_tokens", "reasoning_output_tokens", "source_reported_records"), counts[5:]))
        cutoff = db.execute("SELECT COUNT(*), SUM(total_tokens) FROM usage_event WHERE event_at < '2026-11-15'").fetchone()
        sizes = db.execute("SELECT COUNT(DISTINCT model), COUNT(DISTINCT NULLIF(project_hash,'')), "
                           "COUNT(DISTINCT source) FROM usage_event").fetchone()
        pages = [r[0] for r in db.execute(
            "SELECT event_key FROM usage_event ORDER BY event_at DESC, event_key DESC LIMIT 40")]
        costs = db.execute("""
          SELECT source, model, SUM(total_tokens), COUNT(*), SUM(pricing_status != 'unpriced'),
                 SUM(cost_with_cache_usd) FILTER(WHERE pricing_status != 'unpriced')
          FROM usage_event GROUP BY source, model ORDER BY 3 DESC, 1, 2 LIMIT 6""").fetchall()
        if edge:
            oracle = json.loads((root / profile / "expected.json").read_bytes())["all"]
            totals["sessions"] = oracle["sessions"]
            rows = sorted(oracle["recent"], key=lambda row: (-row["active_minutes"], row["key"]))
            duration = [[row["key"], row["active_minutes"], row["tokens"]] for row in rows[:10]]
        else:
            # Each session spans sixteen consecutive minutes, no idle gaps.
            duration = db.execute("""
              SELECT source||':'||session_id,15,SUM(total_tokens) FROM usage_event
              GROUP BY source,session_id ORDER BY 1 LIMIT 10""").fetchall()
        needle = "model-1439" if profile == "wide" else "gpt-5"
        require(db.execute("SELECT COUNT(DISTINCT model) FROM usage_event WHERE instr(model,?)>0",
                           (needle,)).fetchone() == (1,), "unique model search")
        facts = {"pages": [pages[:20], pages[20:]], "models": sizes[0], "projects": sizes[1],
                 "sources": sizes[2], "needle": needle, "duration": duration, "costs": costs}
        return {"all": totals, "channels": channels, "facts": facts,
                "before_sync": {"events": cutoff[0], "tokens": cutoff[1], "until": "2026-11-14"}}


def kimi_inputs(root):
    """Edge has legacy Claude rows. Keep those untouched and import fresh Kimi data."""
    start = int(datetime(2026, 11, 15, tzinfo=timezone.utc).timestamp() * 1000)
    for index in range(workload.FILES):
        directory = root / "sessions" / "workspace" / f"session-{index}" / "agents" / "main"
        directory.mkdir(parents=True)
        with (directory / "wire.jsonl").open("xb") as stream:
            for row in range(workload.ROWS):
                record = {"type": "usage.record", "model": "kimi-code/k3", "usageScope": "turn",
                          "usage": {"inputOther": 10, "output": 3, "inputCacheRead": 0,
                                    "inputCacheCreation": 0},
                          "time": start + (index * workload.ROWS + row) * 1000}
                stream.write((json.dumps(record, separators=(",", ":")) + "\n").encode())


def stage_sync(root, directory, profile):
    require(profile in PROFILES, "unknown synthetic profile")
    env = workload.stage(root, directory, profile, sync=profile != "edge")
    kimi = Path(env["HOME"]) / ".kimi-code"
    env["KIMI_CODE_HOME"] = str(kimi)
    if profile == "edge":
        shutil.copytree(root / "kimi", kimi)
    return env


def build(example, root):
    from scenarios import first_migration, windows_for
    workload.build(example, root)
    legacy = json.loads((root / "manifest.json").read_bytes())
    create_wide(root / "main" / DB, root / "wide" / DB)
    kimi_inputs(root / "kimi")
    expected = {p: reference(root, p) for p in PROFILES}
    manifest = dict(legacy, revision=REVISION, ranges=legacy["expected"], expected=expected,
                    sha256=workload.fingerprint(root),
                    window={p: windows_for(p, expected[p]) for p in PROFILES})
    manifest["window"]["fresh"] = first_migration()
    save(root / "manifest.json", manifest)
    verify(root)
    print(json.dumps({p: expected[p]["all"] for p in PROFILES}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("example", type=Path)
    parser.add_argument("new_directory", type=Path)
    args = parser.parse_args()
    build(args.example.resolve(strict=True), args.new_directory.resolve())
