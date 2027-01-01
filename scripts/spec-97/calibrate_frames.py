"""Check saved UIA labels against independent synthetic facts, without granting timing credit."""

import argparse
import json
import re
import sqlite3
from contextlib import closing
from itertools import pairwise
from pathlib import Path

from fixtures import DB, PROFILES, digest, require, save, verify
from link import script_digest


def money(usd):
    if usd is None:
        return "未计价"
    return f"${usd:.2f}" if round(usd, 2) == usd else f"${usd:g}"


def qualified_cost(usd, priced, events):
    return money(usd) + (" · 部分计价" if 0 < priced < events else "")


def coverage(totals):
    return f"{totals['priced']:,} / {totals['events']:,}"


def amount(totals):
    return qualified_cost(totals["cost"], totals["priced"], totals["events"])


def empty_range(names, total):
    return "没有符合筛选条件的记录。" in names and not any(
        "全部时间" in name or total in name for name in names
    )


def usage_ready(names, totals):
    triple = ("总计 · 归因费用 · USD", amount(totals), "记录 · 已计价 " + coverage(totals))
    return triple in zip(names, names[1:], names[2:])


def overview_ready(names, totals, channels):
    expected = {
        ("Token 总量", f"{totals['tokens']:,}"),
        ("已知费用 · USD", amount(totals)),
        ("已计价记录", coverage(totals)),
        ("记录", f"{totals['events']:,}"),
        ("会话", f"{totals['sessions']:,}"),
        ("非缓存输入 · Token", f"{channels['input_tokens']:,}"),
        ("输出 · Token", f"{channels['output_tokens']:,}"),
    }
    return expected <= set(pairwise(names)) and {"全部时间", "时区 · UTC"} <= set(names)


def trend_ready(names, db, current=False, narrow=False):
    """All-time UTC fixtures with the first period selected.

    Sealed releases read every month and compare three bars. `current` expects the
    hourly periods of #127, the stacked parts of #128 and the order of #129, where a wide
    chart reads the selected period between the two ends of its axis."""
    if "Token 趋势" not in names:
        return False
    start, step = ("'%Y-%m-%d %H:00'", "'+1 hour'") if current else ("'%Y-%m-01 00:00'", "'+1 month'")
    periods = db.execute(f"""
        SELECT strftime({start}, event_at), strftime('%Y-%m-%d %H:%M', strftime({start}, event_at), {step}),
               SUM(total_tokens), SUM(input_tokens), SUM(output_tokens)
        FROM usage_event GROUP BY 1 ORDER BY 1""").fetchall()
    # Adjacent periods without records share one gap.
    bands = len(periods) + sum(left[1] != right[0] for left, right in pairwise(periods))
    start, end, tokens, inputs, outputs = periods[0]
    reading = f"Token · {tokens:,}   非缓存输入 · {inputs:,}   输出 · {outputs:,}"
    key, note = ["总量"], []
    peak = max(max(row[2:]) for row in periods)
    if current:
        key = ["自下而上", "缓存及其他"]
        peak = max(max(row[2], row[3] + row[4]) for row in periods)
        reading = reading.replace("   ", f"   缓存及其他 · {max(0, tokens - inputs - outputs):,}   ", 1)
        if inputs + outputs > tokens:
            reading += f"   分量超出总量 · {inputs + outputs - tokens:,}"
        if above := sum(row[3] + row[4] > row[2] for row in periods):
            note = [f"{above} 个时段的输入与输出之和超出记录总量，柱高按两项之和绘制。"]
    axis, selected = [start, periods[-1][1]], [start, end]
    axis, selected = ([f"{time} +00:00" for time in times] for times in (axis, selected))
    count = f"1 / {bands}"
    if not current:
        times = [count, *axis, *selected]
    elif narrow:
        times = [*axis, count, *selected]
    else:
        times = [axis[0], count, *selected, axis[1]]
    chart = [
        "Token 趋势",
        *key,
        "非缓存输入",
        "输出",
        *(["短横线：无记录"] if bands > len(periods) else []),
        *note,
        f"{peak:,} Token",
        *times,
        reading,
    ]
    ranks = []
    for column, title in (("source", "来源"), ("model", "模型")):
        entries = db.execute(
            f"SELECT {column}, SUM(total_tokens) FROM usage_event GROUP BY {column} ORDER BY 2 DESC, 1"
        ).fetchall()
        ranks.append(title)
        for name, value in entries[:5]:
            ranks.extend([f"筛选{title} · {name}", name, f"{value:,}"])
        if len(entries) > 5:
            ranks.extend(["其余" + title, f"{sum(row[1] for row in entries[5:]):,}"])
    # The selected reading may also appear as the chart's accessible group label.
    visible = names[names.index("Token 趋势") :]
    return visible in (chart + ranks, chart + [reading] + ranks)


def costs_ready(names, costs):
    triples = set(zip(names, names[1:], names[2:]))
    for source, model, tokens, events, priced, usd in costs:
        cost = qualified_cost(usd, priced, events)
        row = (
            f"{source} · {model}",
            f"{tokens:,} Token · {events} 条记录",
            f"{cost} · 已计价 {priced}/{events}",
        )
        if row not in triples:
            return False
    return True


def records_ready(names, events, offset):
    wanted = []
    for index, (_, source, model, tokens, price, cost) in enumerate(events, 1 + offset):
        usd = None if price == "unpriced" else cost
        wanted.append(f"展开记录 {index} · {source} · {model} · {tokens:,} Token · {money(usd)}")
    return [s for s in names if s.startswith("展开记录 ")] == wanted


def duration_rows(db_path, ranking):
    """Read fixture facts by exact identity. Edge includes blank and fallback session IDs."""
    edge = db_path.with_name("expected.json")
    by_key = {}
    if edge.is_file():
        recent = json.loads(edge.read_bytes())["all"]["recent"]
        by_key = {key: row["key"] for row in recent for key in row["members"]}
    groups = {session: [] for session, _, _ in ranking}
    require(len(groups) == len(ranking) == 10, "expected ten distinct ranked sessions")
    query = """SELECT source, session_id, session_label, project_label, event_key,
                      event_at, total_tokens, pricing_status, cost_with_cache_usd FROM usage_event"""
    params = []
    if not by_key:
        params = [identity.partition(":")[2] for identity in groups]
        query += " WHERE session_id IN (" + ",".join("?" for _ in params) + ")"
    with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.row_factory = sqlite3.Row
        for row in db.execute(query + " ORDER BY event_at DESC, event_key DESC", params):
            key = by_key[row["event_key"]] if by_key else f"{row['source']}:{row['session_id']}"
            if key in groups:
                groups[key].append(row)
    for session, _, tokens in ranking:
        group = groups[session]
        require(group and sum(r["total_tokens"] for r in group) == tokens, "wrong session facts")
    return groups


def duration_labels(db_path, ranking):
    groups = duration_rows(db_path, ranking)
    labels = []
    for rank, (session, minutes, tokens) in enumerate(ranking, 1):
        members = groups[session]
        first = members[-1]
        title = first["session_label"] or first["project_label"] or first["event_at"]
        prices = [r["cost_with_cache_usd"] for r in members if r["pricing_status"] != "unpriced"]
        amount = qualified_cost(sum(prices) if prices else None, len(prices), len(members))
        labels.append(
            f"打开会话 {rank} · {first['source']} · {title} · {tokens:,} Token · "
            f"{minutes:,} 分钟 · {amount} · 已计价 {len(prices):,}/{len(members):,}"
        )
    return labels


def duration_members(db_path, ranking):
    groups = duration_rows(db_path, ranking)
    return [[row["event_key"] for row in rows[:20]] for rows in groups.values()]


def sessions_ready(names, labels):
    return len(labels) == 10 and [s for s in names if s.startswith("打开会话 ")] == labels


def members_ready(names, keys):
    # A UIA group and its child may repeat the same event. Only remove adjacent
    # duplicates. A bare substring would mistake an original for its "-1" copy.
    found = []
    for name in names:
        match = re.search(r"(?:^| · )\d{4}-\d\d-\d\dT[^ ]+ · (\S+)$", name)
        if match and (not found or found[-1] != match[1]):
            found.append(match[1])
    return bool(keys) and found == keys


def session_identity(directory, labels, members):
    """A rank number distinguishes UI controls, never the session behind them."""
    ties = {}
    verified, failed, captures = [], [], {}
    for rank, (label, keys) in enumerate(zip(labels, members, strict=True), 1):
        ties.setdefault(label.partition(" · ")[2], []).append(rank)
        path = directory / f"sessions.member.{rank}.uia.json"
        if path.is_file():
            names = [node["name"] for node in json.loads(path.read_bytes())]
            captures[path.name] = digest(path)
            if members_ready(names, keys):
                verified.append(rank)
            else:
                failed.append(rank)
    tied = [ranks for ranks in ties.values() if len(ranks) > 1]
    unresolved = [ranks for ranks in tied if set(ranks).difference(verified)]
    status = "verified" if len(verified) == len(labels) else "limited"
    return {
        "status": "failed" if failed else status,
        "member_ranks": verified,
        "failed_ranks": failed,
        "identical_label_groups": tied,
        "unresolved_ties": unresolved,
        "member_sha256": captures,
    }


def rust_identities(rows, expected):
    return [[r["session_id"], r["active_minutes"], r["total_tokens"]] for r in rows] == expected


def readback(directory, db_path, expected):
    totals, facts = expected["all"], expected["facts"]
    checks = {}

    def check(name, predicate):
        path = directory / f"{name}.uia.json"
        if not path.is_file():
            checks[name] = {"ok": False, "reason": "no capture"}
            return
        names = [node["name"] for node in json.loads(path.read_bytes())]
        checks[name] = {"ok": predicate(names), "sha256": digest(path)}

    def overview(names):
        return overview_ready(names, totals, expected["channels"])

    check("cold.overview", overview)
    check("range.prepare", lambda names: empty_range(names, f"{totals['tokens']:,}"))
    check("range.burst", overview)
    with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        check("overview.trend", lambda names: overview(names) and trend_ready(names, db))
        models = {r[0] for r in db.execute("SELECT DISTINCT model FROM usage_event")}
        events = db.execute("""
          SELECT event_key, source, model, total_tokens, pricing_status, cost_with_cache_usd
          FROM usage_event ORDER BY event_at DESC, event_key DESC LIMIT 40""").fetchall()

    def options(names, wanted=models):
        if "返回" not in names:
            return False
        observed = names[names.index("返回") + 1 :]
        return len(observed) == len(wanted) and set(observed) == wanted

    check("filter.open", options)
    check("filter.type", lambda names: options(names, {m for m in models if facts["needle"] in m}))
    check("filter.clear", options)
    require([e[0] for e in events] == facts["pages"][0] + facts["pages"][1], "fixture order changed")
    check("records.prev", lambda names: records_ready(names, events[:20], 0))
    check("records.next", lambda names: records_ready(names, events[20:], 20))
    labels = duration_labels(db_path, facts["duration"])
    check("sessions.duration", lambda names: sessions_ready(names, labels))
    duration = checks["sessions.duration"]
    duration["scope"] = "full labels and first-page member identities in rank order"
    duration["labels_ok"] = duration["ok"]
    identity = session_identity(directory, labels, duration_members(db_path, facts["duration"]))
    duration["identity"] = identity
    if identity["status"] != "verified" or identity["unresolved_ties"]:
        duration["ok"] = False
    check("status.costs", lambda names: costs_ready(names, facts["costs"]))
    check("behavior.activity", lambda names: any("缺少回合记录" in s for s in names))
    check("usage.explorer", lambda names: usage_ready(names, totals))
    check("quota.offline", lambda names: "未找到凭据。" in names)
    return checks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("directories", type=Path, nargs="+")
    parser.add_argument("--rust-base", type=Path, help="separate baseline Rust run directory")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh output path")
    fixtures = args.fixtures.resolve()
    manifest = verify(fixtures)
    proof = {}
    direct = {}
    for directory in args.directories:
        receipt = directory / "receipt.json"
        run = json.loads(receipt.read_bytes())
        profile = run["profile"]
        require(profile in PROFILES and run["scenario"] == "explore", "expected synthetic explore run")
        require(directory.name not in proof, "duplicate capture directory")
        checks = readback(directory, fixtures / profile / DB, manifest["expected"][profile])
        proof[directory.name] = {
            "profile": profile,
            "lane": run["lane"],
            "receipt": digest(receipt),
            "complete": run["semantic_path_complete"],
            "checks": checks,
        }
        if args.rust_base:
            plan = args.rust_base / profile / "base" / "plans.json"
            rows = next(
                item["output"]
                for item in json.loads(plan.read_bytes())
                if item["scenario"] == "rust.duration"
            )
            expected = manifest["expected"][profile]["facts"]["duration"]
            direct[profile] = {
                "ok": rust_identities(rows, expected),
                "sha256": digest(plan),
                "canonical_ids": [row["session_id"] for row in rows],
            }
        identity = checks["sessions.duration"]["identity"]
        print(
            directory.name,
            "failed checks",
            [name for name, result in checks.items() if not result["ok"]],
            "UIA member identity",
            identity["status"],
            "ranks",
            identity["member_ranks"],
            "unresolved ties",
            identity["unresolved_ties"],
        )
    save(
        args.output,
        {"script_sha256_lf": script_digest(Path(__file__)), "checks": proof, "rust_duration": direct},
    )
    require(all(r["ok"] for r in direct.values()), "Rust session identity mismatch")
    require(
        all(
            result["complete"] and all(c["ok"] for c in result["checks"].values())
            for result in proof.values()
        ),
        "incomplete UIA content",
    )


if __name__ == "__main__":
    main()
