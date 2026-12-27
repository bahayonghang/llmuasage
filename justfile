set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Show help when no recipe is specified.
default: help

# List available recipes and their descriptions.
help:
    @just --list

# Install the CLI locally from this checkout.
install:
    cargo +1.97.0 install --path . --locked --force

# Start the local web dashboard.
serve:
    cargo run -- serve

# Start the Windows GPUI desktop app in development mode.
[windows]
desktop-dev:
    cargo +1.100.1 run --locked --manifest-path desktop/native/Cargo.toml

[windows]
alias tdev := desktop-dev

# Check formatting, lint, and test the Windows desktop app.
[windows]
desktop-check:
    cargo +1.100.1 fmt --manifest-path desktop/native/Cargo.toml -- --check
    cargo +1.100.1 clippy --locked --all-targets --manifest-path desktop/native/Cargo.toml -- -D warnings
    cargo +1.100.1 test --locked --manifest-path desktop/native/Cargo.toml -- --test-threads=1

[windows]
alias desktop-test := desktop-check

[windows]
_desktop-release:
    cargo +1.100.1 build --release --locked --manifest-path desktop/native/Cargo.toml

# Build the unsigned Windows NSIS installer without running it.
[windows]
desktop-build: _desktop-release
    python -B scripts/spec-77/package.py

# Build and run the unsigned Windows NSIS installer.
[windows]
[script("powershell.exe", "-NoLogo", "-NoProfile", "-File")]
tinstall: _desktop-release
    $ErrorActionPreference = "Stop"
    python -B scripts/spec-77/package.py --install
    exit $LASTEXITCODE

# Build the release CLI and production docs.
build:
    cargo build --release --locked
    npm --prefix docs run docs:build

# Start the VitePress docs development server.
docs:
    npm --prefix docs run docs:dev

# Sync the CLI and desktop package versions, lockfiles, and release docs.
[positional-arguments]
[script("python", "-B")]
version-sync version:
    import re
    import subprocess
    import sys
    import tomllib
    from pathlib import Path

    version = sys.argv[1]
    semver = r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?"
    if not re.fullmatch(semver, version):
        sys.exit(f"Invalid semantic version: {version}")

    # Validate all references before writing. Preserve UTF-8 and checkout line endings.
    targets = {
        "Cargo.toml": r'^\[package\]\r?\nname = "llmusage"\r?\nversion = "',
        "desktop/native/Cargo.toml": r'^\[package\]\r?\nname = "llmusage-native"\r?\nversion = "',
        "README.md": r"^> Current crate version: `",
        "README.zh-CN.md": r"^> 当前 crate 版本：`",
        "docs/index.md": r"^- Version `",
        "docs/zh/index.md": r"^- 版本：`",
        "docs/reference/cli.md": r"for version `",
        "docs/zh/reference/cli.md": r"本页说明版本 `",
    }
    locks = [Path("Cargo.lock"), Path("desktop/native/Cargo.lock")]
    originals = {path: path.read_bytes() for path in locks}
    updates = {}
    for name, prefix in targets.items():
        path = Path(name)
        originals[path] = path.read_bytes()
        quote = '"' if path.suffix == ".toml" else "`"
        pattern = f"({prefix}){semver}(?={quote})"
        text, count = re.subn(pattern, r"\g<1>" + version, originals[path].decode(), flags=re.M)
        if count != 1:
            sys.exit(f"Expected one version reference in {path}, found {count}")
        updates[path] = text.encode()

    # Resolve changed local packages without asking Cargo to update registry edges.
    def registry(data):
        return [p for p in tomllib.loads(data.decode())["package"] if "source" in p]
    try:
        for path, content in updates.items():
            if content != originals[path]:
                path.write_bytes(content)
        for lock, channel in zip(locks, ["+1.97.0", "+1.100.1"]):
            subprocess.run(["cargo", channel, "tree", "--offline", "--depth", "0",
                            "--manifest-path", lock.with_suffix(".toml")], check=True)
            resolved = lock.read_bytes()
            if registry(resolved) != registry(originals[lock]):
                raise ValueError(f"Version sync would change dependencies in {lock}")
            if b"\r\n" in originals[lock] and b"\r\n" not in resolved:
                lock.write_bytes(resolved.replace(b"\n", b"\r\n"))
    except (OSError, ValueError, subprocess.CalledProcessError):
        for path, content in originals.items():
            if not path.exists() or path.read_bytes() != content:
                path.write_bytes(content)
        raise

# Run the full local CI checks.
ci:
    python scripts/check-ci-gate.py --self-test
    python scripts/check-ci-gate.py
    python scripts/ci-rust.py
    node scripts/ci-js.mjs
    just desktop-check
    npm --prefix docs run docs:build
