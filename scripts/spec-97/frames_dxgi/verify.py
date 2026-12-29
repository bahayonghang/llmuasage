"""Verify the recorder exclusively on two concurrent invisible, synthetic swap chains."""

import argparse
import ctypes
import json
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
STARTUP = {
    "stdin": subprocess.PIPE,
    "stdout": subprocess.PIPE,
    "text": True,
    "creationflags": subprocess.CREATE_NO_WINDOW,
    "cwd": ROOT,
}


def read_to(proc, stop):
    lines = []
    for line in proc.stdout:
        lines.append(line.strip())
        if line.startswith(stop):
            return lines
    raise RuntimeError(f"early EOF before {stop}")


def send(proc, s):
    proc.stdin.write(s + "\n")
    proc.stdin.flush()


def stamp():
    t = ctypes.c_longlong()
    assert ctypes.windll.kernel32.QueryPerformanceCounter(ctypes.byref(t))
    return t.value


def probe(bin_dir, path, termination):
    path = path.resolve()
    assert not path.exists()
    with (
        subprocess.Popen([bin_dir / "synth.exe"], **STARTUP) as p,
        subprocess.Popen([bin_dir / "synth.exe"], **STARTUP) as other,
    ):
        rows = read_to(p, "SYNTHETIC_READY")
        tid = int(rows[-1].split("=")[-1])
        read_to(other, "SYNTHETIC_READY")
        with subprocess.Popen(
            [bin_dir / "present.exe", "--pid", str(p.pid), "--out", path], **STARTUP
        ) as recorder:
            assert recorder.stdout.readline().strip() == "READY"
            before = stamp()
            ns = time.perf_counter_ns()
            after = stamp()
            send(other, "start")
            send(p, "start")
            rows += read_to(p, "SYNTHETIC_DONE")
            other_rows = read_to(other, "SYNTHETIC_DONE")
            if termination == "target":
                send(p, "quit")
                assert p.wait(5) == 0
            elif termination == "eof":
                recorder.stdin.close()
            else:
                send(recorder, "stop")
            assert recorder.wait(15) == (4 if termination == "target" else 0)
        if termination != "target":
            send(p, "quit")
        send(other, "quit")
        assert p.wait(5) == 0 and other.wait(5) == 0
    result = json.loads(path.read_text())
    assert (
        result["pid"] == p.pid
        and result["source"] == "etw_dxgi"
        and result["trace_intact"] == (termination != "target")
    )
    assert result["target_ended"] == (termination == "target")
    for key in (
        "events_lost",
        "buffers_lost",
        "unmatched",
        "unsupported",
        "stop_result",
        "read_result",
        "close_result",
    ):
        assert result[key] == 0
    assert result["chain_count"] == 1 and result["rejected"] == 0
    assert before - 1 <= ns * result["qpc_hz"] // 1_000_000_000 <= after + 1
    calls = [x.split() for x in rows if x.startswith("call")]
    other_calls = [x.split() for x in other_rows if x.startswith("call")]
    frames = result["frames"]
    assert len(calls) == len(other_calls) == len(frames) == 12
    assert int(other_calls[0][1]) < int(calls[-1][2]) and int(calls[0][1]) < int(
        other_calls[-1][2]
    )
    for call, f in zip(calls, frames):
        assert "hr=00000000" in call and f["tid"] == tid
        assert f["chain"] == 1 and f["hresult"] == f["sync_interval"] == f["flags"] == 0
        assert (
            result["start_qpc"]
            <= int(call[1])
            <= f["start_qpc"]
            <= f["end_qpc"]
            <= int(call[2])
            <= result["end_qpc"]
        )
    idle0, idle1 = [int(x.split()[1]) for x in rows if x.startswith("idle")]
    assert not any(f["start_qpc"] < idle1 and f["end_qpc"] >= idle0 for f in frames)
    assert (idle1 - idle0) >= result["qpc_hz"] // 2
    print(
        f"PASS termination={termination} target={len(frames)} concurrent_other_excluded={len(other_calls)} idle={(idle1 - idle0) / result['qpc_hz']:.4f}s idle_calls=0 lost=0"
    )


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Verification requires Python assertions enabled")
    parser = argparse.ArgumentParser()
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("termination", choices=["stop", "eof", "target"])
    args = parser.parse_args()
    probe(args.bin_dir.resolve(), args.output, args.termination)
