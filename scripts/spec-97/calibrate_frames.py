"""Check saved UIA labels against independent synthetic facts, without granting timing credit."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3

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
    return expected <= set(zip(names, names[1:])) and {"全部时间", "时区 · UTC"} <= set(names)


def costs_ready(names, costs):
    triples = set(zip(names, names[1:], names[2:]))
    for source, model, tokens, events, priced, usd in costs:
        cost = qualified_cost(usd, priced, events)
        row = (f"{source} · {model}", f"{tokens:,} Token · {events} 条记录",
               f"{cost} · 已计价 {priced}/{events}")
        if row not in triples:
            return False
    return True


def records_ready(names, events, offset):
    wanted = []
    for index, (_, source, model, tokens, price, cost) in enumerate(events, 1 + offset):
        usd = None if price == "unpriced" else cost
        wanted.append(f"展开记录 {index} · {source} · {model} · {tokens:,} Token · {money(usd)}")
    return [s for s in names if s.startswith("展开记录 ")] == wanted


def sessions_ready(names, ranking):
    rows = [s for s in names if s.startswith("打开会话 ")]
    if len(rows) != len(ranking):
        return False
    for index, (session, minutes, tokens) in enumerate(ranking):
        prefix = f"打开会话 {index + 1} · {session.split(':')[0]} · "
        if not rows[index].startswith(prefix) or f" · {tokens:,} Token · {minutes} 分钟" not in rows[index]:
            return False
    return True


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
    check("overview.trend", lambda names: overview(names) and {"Token 趋势", "来源", "模型"} <= set(names))
    check("range.burst", overview)
    with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        models = {r[0] for r in db.execute("SELECT DISTINCT model FROM usage_event")}
        events = db.execute("""
          SELECT event_key, source, model, total_tokens, pricing_status, cost_with_cache_usd
          FROM usage_event ORDER BY event_at DESC, event_key DESC LIMIT 40""").fetchall()

    def options(names, wanted=models):
        if "返回" not in names:
            return False
        observed = names[names.index("返回") + 1:]
        return len(observed) == len(wanted) and set(observed) == wanted

    check("filter.open", options)
    check("filter.type", lambda names: options(names, {m for m in models if facts["needle"] in m}))
    check("filter.clear", options)
    require([e[0] for e in events] == facts["pages"][0] + facts["pages"][1], "fixture order changed")
    check("records.prev", lambda names: records_ready(names, events[:20], 0))
    check("records.next", lambda names: records_ready(names, events[20:], 20))
    check("sessions.duration", lambda names: sessions_ready(names, facts["duration"]))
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
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh output path")
    fixtures = args.fixtures.resolve()
    manifest = verify(fixtures)
    proof = {}
    for directory in args.directories:
        receipt = directory / "receipt.json"
        run = json.loads(receipt.read_bytes())
        profile = run["profile"]
        require(profile in PROFILES and run["scenario"] == "explore", "expected synthetic explore run")
        require(directory.name not in proof, "duplicate capture directory")
        checks = readback(directory, fixtures / profile / DB, manifest["expected"][profile])
        proof[directory.name] = {"profile": profile, "lane": run["lane"], "receipt": digest(receipt),
                                 "complete": run["semantic_path_complete"], "checks": checks}
        print(directory.name, [name for name, result in checks.items() if not result["ok"]])
    save(args.output, {"script_sha256_lf": script_digest(Path(__file__)), "checks": proof})
    require(all(result["complete"] and all(c["ok"] for c in result["checks"].values())
                for result in proof.values()), "incomplete UIA content")


if __name__ == "__main__":
    main()
