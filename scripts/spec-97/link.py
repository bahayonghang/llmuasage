"""Link the independent reader to artifacts from one locked cargo Release invocation."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess

from fixtures import HERE, REVISION, digest, require, save


def script_digest(path):
    return sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def link(checkout, build_log, destination, revision):
    actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
    require(actual == revision, "checkout revision changed")
    require(not subprocess.check_output(["git", "status", "--porcelain"], cwd=checkout), "dirty checkout")
    require(not destination.exists(), "choose a fresh executable path")
    rlibs, native = {}, set()
    for line in build_log.read_bytes().splitlines():
        if not line.startswith(b"{"):
            continue
        event = json.loads(line)
        if event.get("reason") == "build-script-executed":
            native.update(event["linked_paths"])
        if event.get("reason") != "compiler-artifact" or event["profile"]["opt_level"] != "3":
            continue
        name = event["target"]["name"]
        if name not in ("rusqlite", "llmusage", "serde_json"):
            continue
        for filename in event["filenames"]:
            if filename.endswith(".rlib"):
                if name == "llmusage":
                    require(Path(event["manifest_path"]).resolve() == checkout / "Cargo.toml", "wrong source")
                rlibs[name] = Path(filename).resolve(strict=True)
    require(set(rlibs) == {"llmusage", "serde_json", "rusqlite"}, "missing release artifacts")
    args = ["rustc", "+1.97.0", "--edition=2024", "-Copt-level=3", "-Dwarnings", HERE / "probe.rs",
            "-o", destination, "-L", "dependency=" + str(rlibs["rusqlite"].parent)]
    for name, path in rlibs.items():
        args.extend(["--extern", f"{name}={path}"])
    for path in sorted(native):
        args.extend(["-L", path])
    subprocess.run(args, cwd=checkout, check=True)
    save(destination.with_suffix(".json"), {
        "revision": revision, "profile": "release", "rustc": subprocess.check_output(
            ["rustc", "+1.97.0", "--version"], text=True).strip(),
        "sha256": digest(destination), "lock": digest(checkout / "Cargo.lock"),
        "inputs": {name: digest(path) for name, path in rlibs.items()},
        "sources": {p.name: script_digest(p) for p in HERE.glob("*.rs")},
    })


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("cargo_json", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--revision", default=REVISION)
    args = parser.parse_args()
    link(args.checkout.resolve(), args.cargo_json, args.output.resolve(), args.revision)
