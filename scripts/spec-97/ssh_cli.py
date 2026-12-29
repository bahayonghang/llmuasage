"""Exercise CLI registration and policy against the #111 isolated SSH stand-in."""
import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
from tempfile import TemporaryDirectory


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def prepare(base, cli, ssh, env):
    """Both clients run beside the fake binary, with no fallback PATH entry."""
    base.mkdir(exist_ok=True)
    shutil.copyfile(ssh, base / "ssh.exe")
    shutil.copyfile(cli, base / "llmusage.exe")
    env.update(SSH_FIXTURE=str(base), PATH=str(base))
    (base / "calls").write_text("")
    (base / "mode").write_text("ok")
    stream = [
        dict(kind="header", shard_protocol=2, llmusage_version="2.2.0", schema_version=25,
             emitted_at="2026-05-06T00:00:00Z", source_accounting_versions={"codex": 3}),
        dict(kind="trailer", sources=[], parse_issues=dict(malformed_lines=0, oversized_lines=0,
                                                          samples=[])),
    ]
    (base / "shards").write_text("".join(json.dumps(row) + "\n" for row in stream))
    return env


def invoke(env, *args, success=True, stderr=False):
    root = Path(env["SSH_FIXTURE"])
    output = subprocess.run([root / "llmusage.exe", "--home", env["LLMUSAGE_HOME"], *args],
                            env=env, cwd=root, stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=35, creationflags=subprocess.CREATE_NO_WINDOW)
    require((output.returncode == 0) == success, f"{args[0:2]} returned {output.returncode}")
    for term in (b"PRIVATE_STDERR", b"denied.invalid", b"/private/key"):
        require(term not in output.stderr + output.stdout, "SSH error exposes private diagnostics")
    return (output.stderr if stderr else output.stdout).decode("utf-8", "replace")


def calls(env):
    return (Path(env["SSH_FIXTURE"]) / "calls").read_text().splitlines()


def diagnostics(root, env):
    """Select one language at the CLI and keep stored failures language independent."""
    (root / "mode").write_text("deny")
    db = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
    issues = []
    saved = []
    cases = [
        (["add", " lab", "denied.invalid"], "Invalid SSH label", "主机标识无效"),
        (["add", "bad", "bad target.invalid"], "SSH alias", "SSH 别名"),
        (["add", "probe", "denied.invalid"], "Check SSH trust", "请检查 SSH 信任"),
        (["sync", "--host", "lab"], "Check SSH trust", "请检查 SSH 信任"),
    ]
    for lang in ("zh", "en"):
        invoke(env, "lang", lang)
        for args, en, zh in cases:
            message = invoke(env, "remote", *args, success=False, stderr=True)
            expected, forbidden = (en, zh) if lang == "en" else (zh, en)
            if expected not in message or forbidden in message:
                issues.append((lang, args[0], en))
        with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
            saved.append(con.execute("select last_error from host where host_id='lab'").fetchone()[0])
    if not saved[0] or saved[0] != saved[1] or not saved[0].isascii():
        issues.append("last_error")
    require(not issues, f"SSH diagnostics language mismatch {issues}")
    print("localized SSH rejection and language-independent contact failure verified")


def pricing_and_replay(root, env):
    """Use the same wire key on two hosts. Pricing must come from the local catalog."""
    stream = root / "shards"
    header, trailer = map(json.loads, stream.read_text().splitlines())
    at = "2026-05-06T00:00:00Z"
    tokens = dict(input_tokens=100_000, cache_read_tokens=20_000, cache_creation_tokens=0,
                  output_tokens=50_000, reasoning_output_tokens=0, total_tokens=150_000)
    event = dict(source="codex", model="gpt-5", event_key="codex:probe:1", tokens=tokens,
                 event_at=at, hour_start=at, cost_with_cache_usd=999, pricing_source="remote")
    shard = dict(kind="shard", shard=dict(source="codex", events=[event]))
    trailer["sources"] = [dict(source="codex", files_processed=1, changed_files=1,
                               bytes_scanned=1, events_seen=1, events_replayed=0,
                               events_inserted=1, parse_ms=0, write_ms=0, lock_wait_ms=0)]
    stream.write_text("".join(json.dumps(row) + "\n" for row in (header, shard, trailer)))
    invoke(env, "remote", "add", "second", "second.invalid")
    for _ in range(2):
        invoke(env, "remote", "sync")
    db = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        def rows():
            return con.execute("""select host_id, total_tokens, pricing_source,
                cost_with_cache_usd, cost_without_cache_usd from usage_event order by host_id""").fetchall()
        facts = rows()
        require([row[0] for row in facts] == ["lab", "second"], "Host isolation or replay failed")
        for _, total, source, cached, uncached in facts:
            require(total == 150_000 and source == "static-v3" and 0 < cached < uncached < 999,
                    "Imported cost is not computed locally")
        require(facts[0][1:] == facts[1][1:], "Host pricing mismatch")
        invoke(env, "remote", "remove", "lab")
        for lang in ("zh", "en"):
            invoke(env, "lang", lang)
            message = invoke(env, "remote", "add", "lab", "new.invalid", success=False, stderr=True)
            require(("retained history" in message) == (lang == "en")
                    and ("保留的历史" in message) == (lang == "zh"), "History diagnostic language")
        require(rows() == facts, "History changed on removal")
        invoke(env, "remote", "add", "lab", "hidden@target.invalid")
        invoke(env, "remote", "sync", "--host", "lab")
        require(rows() == facts, "Re-attaching the same destination duplicated history")
        print("isolated history and local pricing verified", facts)
        # Destructive removal is explicit here, never on a user-owned database.
        invoke(env, "remote", "remove", "lab", "--delete-usage", "--yes")
        require(rows() == facts[1:], "Explicit removal touched another host")
        invoke(env, "remote", "add", "lab", "new.invalid")
        complete = stream.read_text()
        stream.write_text("".join(complete.splitlines(keepends=True)[:-1]))
        invoke(env, "remote", "sync", "--host", "lab", success=False)
        require(rows() == facts, "Expected one committed partial shard")
        stream.write_text(complete)
        invoke(env, "remote", "sync", "--host", "lab", success=False)
        watermark, = con.execute("select import_watermark from host where host_id='lab'").fetchone()
        require(rows() == facts and watermark is None, "New host inherited old accounting trust")
        print("partial shard remains uncertified after a destination change")

    # A legacy client may register, import and remove B without ever calling
    # the new registration code. An empty retirement of A must leave no proof.
    for name, purge in (("empty", False), ("purged", True)):
        invoke(env, "remote", "add", name, "a.invalid")
        if purge:
            invoke(env, "remote", "sync", "--host", name)
        flags = ("--delete-usage", "--yes") if purge else ()
        invoke(env, "remote", "remove", name, *flags)
        with closing(sqlite3.connect(db)) as con, con:
            con.execute("""insert into host(host_id, label, transport, ssh_target, command, added_at)
                values (?, ?, 'ssh', 'b.invalid', 'llmusage', '2026-05-06T00:00:00Z')""", (name, name))
        invoke(env, "remote", "sync", "--host", name)
        with closing(sqlite3.connect(db)) as con, con:
            count, = con.execute("select count(*) from usage_event where host_id=?", (name,)).fetchone()
            require(count == 1, "Missing replacement history")
            con.execute("delete from host where host_id=?", (name,))
        before = calls(env)
        invoke(env, "remote", "add", name, "a.invalid", success=False)
        require(calls(env) == before, "An empty retirement authorized a different host's data")
        print("old-client replacement cannot reuse a retired proof", name)

    # Simulate the pre-policy client on the disposable v25 database. The old
    # explicit purge removed usage and registration but left meta untouched.
    invoke(env, "remote", "add", "legacy", "old.invalid")
    invoke(env, "remote", "sync", "--host", "legacy")
    with closing(sqlite3.connect(db)) as con, con:
        for table in ("usage_tool_call", "usage_turn", "usage_event", "usage_bucket_30m",
                      "source_cursor", "source_sync_status", "source_file", "host"):
            con.execute(f"delete from {table} where host_id='legacy'")
        require(con.execute("select value from meta where key="
                            "'token_accounting_version.legacy.codex'").fetchone(),
                "missing legacy marker")
    invoke(env, "remote", "add", "legacy", "different.invalid")
    stream.write_text("".join(complete.splitlines(keepends=True)[:-1]))
    invoke(env, "remote", "sync", "--host", "legacy", success=False)
    stream.write_text(complete)
    invoke(env, "remote", "sync", "--host", "legacy", success=False)
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        count, = con.execute("select count(*) from usage_event where host_id='legacy'").fetchone()
        watermark, = con.execute("select import_watermark from host where host_id='legacy'").fetchone()
        require(count == 1 and watermark is None, "Legacy purge certified a partial import")
    print("no stale certification after legacy purge and first partial import")

    invoke(env, "remote", "add", "reuse", "first.invalid")
    invoke(env, "remote", "remove", "reuse")
    invoke(env, "remote", "add", "reuse", "next.invalid")
    invoke(env, "remote", "sync", "--host", "reuse")
    with closing(sqlite3.connect(db)) as con, con:
        con.execute("delete from host where host_id='reuse'")
    before = calls(env)
    invoke(env, "remote", "add", "reuse", "first.invalid", success=False)
    require(calls(env) == before, "Stale proof allowed original destination")
    print("no cross-host takeover after old-client registration removal")


def trial(args):
    with TemporaryDirectory(dir=args.out) as tmp:
        root = Path(tmp)
        home = root / "runtime"
        home.mkdir()
        env = {key: os.environ[key] for key in ("SYSTEMROOT", "WINDIR")}
        env.update({k: str(root) for k in ("USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA",
                                           "XDG_CONFIG_HOME", "XDG_DATA_HOME", "TEMP", "TMP")})
        env.update(LLMUSAGE_HOME=str(home), LLMUSAGE_PRICING_REFRESH="off", LLMUSAGE_LOG="error")
        prepare(root, args.cli, args.ssh, env)
        policy = home / "sync-policy.json"
        policy.write_text('{"version":1,"sources":{"enabled":[]},"ssh":{"hosts":{}}}')
        if args.banner:
            (root / "mode").write_text("banner")
        added = invoke(env, "remote", "add", "lab", "hidden@target.invalid")
        (root / "mode").write_text("ok")
        listing = invoke(env, "remote", "list")
        require("hidden@target.invalid" not in added + listing, "registration output exposes target")
        require("enabled=true" in listing or "启用=true" in listing, "missing active status")
        if args.banner:
            require((root / "banner-size").read_text() == "4096", "missing 4096-byte login banner")
            print("handshake after a 4096-byte banner verified")
        require(calls(env) == ["llmusage --version", "llmusage remote handshake"], "add probes")
        saved = policy.read_text()
        policy.write_text('{"version":1,"sources":{"enabled":[]},"ssh":{"hosts":{}}}')
        invoke(env, "remote", "sync")
        require(len(calls(env)) == 2, "disabled host contacted by bulk SSH")
        listing = invoke(env, "remote", "list")
        require("enabled=false" in listing or "启用=false" in listing, "missing disabled status")
        print("bulk skipped disabled host")
        before = policy.read_text()
        invoke(env, "remote", "sync", "--host", "lab")
        require(calls(env)[2:] == ["llmusage sync --emit-shards"] and policy.read_text() == before,
                "explicit host did not override exactly once")
        print("single host override left policy unchanged")
        policy.write_text(saved)
        invoke(env, "remote", "sync")
        require(len(calls(env)) == 4, "registration did not persist its own opt-in")
        print("new registration enabled via shared policy")
        for label, target in [
            ("local", "hidden@target.invalid"),
            ("antigravity-ide", "hidden@target.invalid"),
            ("codex", "hidden@target.invalid"),
            ("Lab", "hidden@target.invalid"),
            ("  ", "hidden@target.invalid"),
            ("desk", "bad target.invalid"),
            ("desk", "secret:password@host.invalid"),
        ]:
            invoke(env, "remote", "add", label, target, success=False)
            require(len(calls(env)) == 4, "invalid registration contacted a remote")
        print("invalid labels and targets made no calls")
        (root / "mode").write_text("deny")
        invoke(env, "remote", "add", "denied", "hidden@denied.invalid", success=False)
        invoke(env, "remote", "sync", "--host", "lab", success=False)
        rejected = invoke(env, "remote", "list")
        require("denied" not in rejected, "Failed registration became visible")
        for log in (home / "logs").glob("*"):
            if log.is_file():
                require(all(term not in log.read_bytes() for term in
                            [b"PRIVATE_STDERR", b"hidden@", b"/private/key"]), "Private log details")
        print("SSH diagnostics redacted")
        diagnostics(root, env)

        # Removing a disabled registration must not carry its choice or watermark
        # into the next opt-in. A restored, previously enabled map is stale too.
        (root / "mode").write_text("ok")
        policy.write_text(before)
        invoke(env, "remote", "remove", "lab")
        invoke(env, "remote", "add", "lab", "hidden@target.invalid")
        enabled = policy.read_text()
        require(saved != enabled, "Restored registration reused old identity")
        n = len(calls(env))
        policy.write_text(saved)
        invoke(env, "sync", "--json-events")
        invoke(env, "remote", "sync")
        require(len(calls(env)) == n, "Stale grant authorized a new registration")
        policy.write_text(enabled)
        invoke(env, "remote", "sync")
        require(calls(env)[n:] == ["llmusage sync --emit-shards"], "New host inherited a watermark")
        print("re-added host uses only its fresh grant and starts with no watermark")
        pricing_and_replay(root, env)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--banner", action="store_true", help="test a long SSH login banner")
    for flag in ("--cli", "--ssh", "--out"):
        parser.add_argument(flag, type=Path, required=True)
    trial(parser.parse_args())
