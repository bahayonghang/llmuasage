"""Offline #103 v25 round trip. Run only with the sealed #98 synthetic profiles."""
import argparse
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import subprocess

from fixtures import DB, PROFILES, digest, require, save, verify, workload


def run(cli, env, *args):
    result = subprocess.run([cli, *args], env=env, cwd=env["HOME"], capture_output=True,
                            stdin=subprocess.DEVNULL, timeout=100)
    require(result.returncode == 0, f"{cli.name} {args[0]} failed: {result.returncode}")
    return result.stdout


def seed(db):
    # Non-empty retention, behavioral facts and a committed synthetic watermark.
    # No remote host, SSH command, network source or account is configured.
    with closing(sqlite3.connect(db)) as conn, conn:
        require(conn.execute("SELECT host_id, transport FROM host").fetchall() == [("local", "local")],
                "unexpected host")
        conn.executescript("""
            UPDATE host SET import_watermark='synthetic-committed-42' WHERE host_id='local';
            INSERT INTO usage_event_raw(event_key,raw_json,created_at)
              SELECT event_key,'{"fixture":true}',created_at FROM usage_event LIMIT 1;
            INSERT INTO usage_turn(turn_key,host_id,source,session_id,primary_model,started_at,category,created_at)
              SELECT 'turn-fixture',host_id,source,session_id,model,event_at,'other',created_at
              FROM usage_event LIMIT 1;
            INSERT INTO usage_tool_call(tool_call_key,turn_key,event_key,host_id,source,occurred_at,
                                        tool_name,tool_kind,created_at)
              SELECT 'call-fixture','turn-fixture',event_key,host_id,source,event_at,'read','file',created_at
              FROM usage_event LIMIT 1;
        """)


def state(db):
    result = {}
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        require(conn.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "damaged copy")
        require(conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone() == ("25",),
                "version changed")
        for table in ("usage_revision", "usage_event", "usage_event_raw", "usage_bucket_30m",
                      "usage_turn", "usage_tool_call", "project_dim", "source_cursor", "source_file",
                      "source_sync_status", "host", "meta", "integration_install", "run_log"):
            h = sha256()
            count = 0
            for row in conn.execute(f"SELECT * FROM {table} ORDER BY rowid"):
                h.update(repr(row).encode("utf-8"))
                h.update(b"\n")
                count += 1
            result[table] = [count, h.hexdigest()]
        result["accounting"] = conn.execute(
            "SELECT key,value FROM meta WHERE key LIKE 'token_accounting_version.%' ORDER BY key").fetchall()
        result["config"] = conn.execute(
            "SELECT key,value FROM meta WHERE key='raw_archive_enabled' OR key LIKE 'source.%' ORDER BY key"
        ).fetchall()
        result["totals"] = conn.execute(
            "SELECT COUNT(*),SUM(total_tokens) FROM usage_event").fetchone()
        result["buckets"] = conn.execute(
            "SELECT SUM(event_count),SUM(total_tokens) FROM usage_bucket_30m").fetchone()
        result["channels"] = conn.execute(
            "SELECT SUM(input_tokens),SUM(output_tokens),SUM(cache_read_tokens),"
            "SUM(cache_creation_tokens),SUM(reasoning_output_tokens) FROM usage_event").fetchone()
        result["costs"] = conn.execute(
            "SELECT pricing_status,COUNT(*),SUM(cost_with_cache_usd) FROM usage_event "
            "GROUP BY pricing_status ORDER BY 1").fetchall()
        result["import"] = conn.execute(
            "SELECT COUNT(*),COUNT(DISTINCT event_key),COALESCE(SUM(total_tokens),0) "
            "FROM usage_event WHERE source='kimi_code'").fetchone()
        result["offset"] = conn.execute(
            "SELECT offset FROM source_cursor WHERE host_id='local' AND source='kimi_code'").fetchall()
        require(conn.execute("SELECT import_watermark FROM host WHERE host_id='local'").fetchone()
                == ("synthetic-committed-42",), "watermark changed")
    return result


def read_pair(old, new, env, expected):
    reports = []
    for exe in (old, new):
        data = json.loads(run(exe, env, "session", "--json", "--timezone", "UTC"))
        require(data["totals"]["totalTokens"] == expected["totals"][1], "CLI event total")
        imported = sum(row["totalTokens"] for row in data["session"]
                       if row["period"].startswith("kimi_code:"))
        require(imported == expected["import"][2], "CLI new source total")
        reports.append(data)
    require(reports[0] == reports[1], "CLI session discrepancy")
    return sha256(json.dumps(reports[0], sort_keys=True).encode()).hexdigest()


def exercise(root, old, new, profile, directory):
    env = workload.stage(root, directory, profile)
    home = Path(env["LLMUSAGE_HOME"])
    db = home / DB
    seed(db)
    data = (root / "kimi/sessions/workspace/session-0/agents/main/wire.jsonl").read_bytes()
    records = data.splitlines(keepends=True)
    kimi = Path(env["HOME"]) / ".kimi-code"
    env["KIMI_CODE_HOME"] = str(kimi)
    wire = kimi / "sessions/workspace/roundtrip/agents/main/wire.jsonl"
    wire.parent.mkdir(parents=True)
    wire.write_bytes(b"".join(records[:16]))
    before = state(db)
    require(before["import"][0] == 0, "unexpected old Kimi history")
    run(new, env, "sync", "--source", "kimi_code")
    written = state(db)
    require(written["import"] == (16, 16, 208) and written["offset"] == [(wire.stat().st_size,)],
            "candidate shard incomplete")
    report = read_pair(old, new, env, written)
    # Both CLI versions append the completed report command to the run log.
    readback = state(db)
    differences = {k for k in written if readback[k] != written[k]}
    require(differences == {"run_log"} and readback["run_log"][0] == written["run_log"][0] + 2,
            f"unexpected writes while reading: {differences}")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        require(conn.execute("SELECT command,status FROM run_log ORDER BY id DESC LIMIT 2").fetchall()
                == [("session", "success")] * 2, "missing read receipts")
    restored = directory / "restored"
    restored.mkdir()
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as src, \
            closing(sqlite3.connect(restored / DB)) as dst:
        src.backup(dst)
    env["LLMUSAGE_HOME"] = str(restored)
    require(state(restored / DB) == readback, "backup discrepancy")
    with wire.open("ab") as stream:
        stream.write(records[16])
    run(old, env, "sync", "--source", "kimi_code")
    after = state(restored / DB)
    require(after["import"] == (17, 17, 221) and after["offset"] == [(wire.stat().st_size,)],
            "old reader did not continue exactly once")
    for totals in ("totals", "buckets"):
        for n, expected in [(16, written), (17, after)]:
            count, tokens = before[totals]
            require(expected[totals] == (count + n, tokens + 13 * n), "aggregate delta " + totals)
    for key in ("usage_event_raw", "usage_turn", "usage_tool_call", "host", "integration_install"):
        require(before[key] == written[key] == after[key], key + " changed")
    require(set(before["accounting"]) <= set(after["accounting"]), "old accounting marker lost")
    require(before["config"] == after["config"], "configuration changed")
    run(new, env, "sync", "--source", "kimi_code")
    repeat = state(restored / DB)
    for key in ("usage_revision", "usage_event", "usage_bucket_30m", "import", "offset"):
        require(repeat[key] == after[key], key + " changed on repeat")
    return dict(before=before, written=written, readback=readback, restored=after, repeat=repeat,
                first_report=report, final_report=read_pair(old, new, env, repeat))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("fixtures", "baseline", "candidate", "output"):
        parser.add_argument(arg, type=Path)
    options = parser.parse_args()
    freeze = json.loads(Path("docs/reports/spec-97/98.json").read_bytes())
    require(digest(options.baseline) == freeze["release"]["cli"], "wrong original CLI")
    root = options.fixtures.resolve()
    verify(root)
    result = options.output.resolve()
    result.mkdir(parents=True)
    for group in PROFILES:
        receipt = exercise(root, options.baseline.resolve(), options.candidate.resolve(), group, result / group)
        save(result / f"{group}.json", receipt)
        print(group, receipt["written"]["totals"], receipt["restored"]["totals"], flush=True)
