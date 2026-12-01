"""Replay the two populated days in the spec #51 acceptance report."""

import json
import os
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


def write_rows(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as stream:
        for row in rows:
            print(json.dumps(row), file=stream)


def seed(user, today):
    def noon(days_ago):
        local = datetime.combine(today - timedelta(days=days_ago), time(12, 5))
        return local.astimezone(timezone.utc)

    for age, gross, cached, output in [(0, 1504, 500, 999), (1, 15761083, 0, 999999)]:
        usage = {
            "input_tokens": gross, "cached_input_tokens": cached,
            "output_tokens": output, "reasoning_output_tokens": 24,
            "total_tokens": gross + output,
        }
        write_rows(user / f".codex/sessions/demo/rollout-{age}.jsonl", [
            {"type": "session_meta", "payload": {"model": "gpt-5", "id": f"day-{age}"}},
            {"timestamp": noon(age).isoformat(), "payload": {
                "type": "token_count", "info": {"last_token_usage": usage, "total_token_usage": usage},
            }},
        ])

    write_rows(user / ".claude/projects/sample/demo.jsonl", [{
        "timestamp": noon(0).isoformat(), "message": {"model": "claude-sonnet-4", "usage": {
            "input_tokens": 1004, "cache_creation_input_tokens": 1000,
            "cache_read_input_tokens": 999, "output_tokens": 2000, "total_tokens": 5003,
        }},
    }])

    grok_usage = {
        "inputTokens": 1000, "cachedReadTokens": 400, "outputTokens": 50,
        "reasoningTokens": 20, "totalTokens": 1050, "modelUsage": {"grok-proof": {}},
    }
    millis = int(noon(0).timestamp() * 1000)
    turns = [{"params": {
        "update": {"sessionUpdate": "turn_completed", "prompt_id": f"turn-{i}", "usage": grok_usage},
        "_meta": {"agentTimestampMs": millis + i * 1000},
    }} for i in range(34)]
    write_rows(user / ".grok/sessions/workspace/sample/updates.jsonl", turns)


def replay(binary, root):
    user = root / "user"
    today = date.today()
    seed(user, today)
    # Pass only OS runtime and presentation settings to the child process.
    keys = ("PATH", "SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TZ", "TERM", "NO_COLOR")
    env = {key: os.environ[key] for key in keys if key in os.environ}
    env.update({
        "HOME": str(user), "USERPROFILE": str(user), "APPDATA": str(user / "roaming"),
        "LOCALAPPDATA": str(user / "local"), "OPENCODE_DB": str(user / "unused.db"),
        "LLMUSAGE_CINDY_SESSION_DIRS": str(user / "cindy"), "LLMUSAGE_PRICING_REFRESH": "off",
    })
    cli = [binary, "--home", str(root / "state")]
    for _ in range(2):
        subprocess.run(cli + ["sync"], cwd=user, env=env, check=True)
    window = ["--since", str(today - timedelta(days=6)), "--until", str(today)]
    for source in ["claude", "codex", "grok", "all"]:
        args = [] if source == "all" else ["--source", source]
        output = subprocess.check_output(cli + ["daily", "--json", *window, *args], cwd=user, env=env)
        data = json.loads(output)
        print(json.dumps({"source": source, "daily": data["daily"], "totals": data["totals"]}))


if __name__ == "__main__":
    with TemporaryDirectory(prefix="llmusage-spec51-") as directory:
        replay(Path(sys.argv[1]).resolve(strict=True), Path(directory))
