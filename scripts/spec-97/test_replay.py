"""Real release acceptance. Usage: python -B test_replay.py FIXTURES PROBE_EXE NEW_DIR."""
import sys
from pathlib import Path


def check(root, exe, output):
    from fixtures import PROFILES, verify
    from measure import replay
    from scenarios import READS
    manifest = verify(root)
    expected = manifest["expected"]
    assert expected["edge"]["all"]["priced"] == 3
    assert expected["wide"]["all"]["priced"] == 11520
    assert expected["stress"]["all"]["sessions"] == 14400
    assert expected["main"]["facts"]["duration"][0][0] == "claude:range-0-1"
    assert expected["stress"]["facts"]["pages"][0] != expected["stress"]["facts"]["pages"][1]
    rows = replay(root, output, exe, rounds=1)
    assert len(rows) == len(READS) * len(PROFILES)
    assert all(r["ok"] and r["metrics"]["query_ms"] > 0 for r in rows)
    print(f"{len(rows)} public Rust entry points and fixture oracles checked")


if __name__ == "__main__":
    check(*(Path(a).resolve() for a in sys.argv[1:]))
