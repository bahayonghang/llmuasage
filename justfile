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

# Start the Tauri desktop app in development mode.
desktop-dev:
    npm --prefix desktop run dev:tauri

alias tdev := desktop-dev

[windows]
_desktop-tsc:
    cmd.exe /c 'desktop\node_modules\.bin\tsc.cmd --noEmit -p desktop\tsconfig.json'

[unix]
_desktop-tsc:
    desktop/node_modules/.bin/tsc --noEmit -p desktop/tsconfig.json

# Run desktop tests, TypeScript checks, and the frontend build.
desktop-check:
    npm --prefix desktop test
    just _desktop-tsc
    npm --prefix desktop run build
    cargo test --locked --manifest-path desktop/src-tauri/Cargo.toml -- --test-threads=1

alias desktop-test := desktop-check

# Check the independent Windows GPUI candidate without changing the release path.
[windows]
native-check:
    cargo +1.100.1 fmt --manifest-path desktop/native/Cargo.toml -- --check
    cargo +1.100.1 clippy --locked --all-targets --manifest-path desktop/native/Cargo.toml -- -D warnings
    cargo +1.100.1 test --locked --manifest-path desktop/native/Cargo.toml -- --test-threads=1

# Build the standalone candidate. Does not install or launch it.
[windows]
native-build:
    cargo +1.100.1 build --release --locked --manifest-path desktop/native/Cargo.toml

# Package the native candidate only. Never install or launch it.
[windows]
native-package: native-build
    python -B scripts/spec-77/package.py

# Install one hash-pinned candidate in a disposable offline Windows guest only.
[windows]
[positional-arguments]
[script("powershell.exe", "-NoLogo", "-NoProfile", "-File")]
native-install confirmation setup sha256:
    $ErrorActionPreference = "Stop"
    python -B scripts/spec-77/package_guest.py @args
    exit $LASTEXITCODE

# Build the unsigned Windows NSIS installer.
desktop-build:
    npm --prefix desktop install
    cmd.exe /c 'set CI=true && desktop\node_modules\.bin\tauri.cmd build --ci --no-sign --bundles nsis'

# Build and run the unsigned Windows NSIS installer.
[script("powershell.exe", "-NoLogo", "-NoProfile", "-File")]
tinstall: desktop-build
    $ErrorActionPreference = "Stop"
    $nsisDir = "desktop\src-tauri\target\release\bundle\nsis"
    if (-not (Test-Path $nsisDir)) {
        throw "NSIS output directory not found: $nsisDir"
    }
    $installer = Get-ChildItem -Path $nsisDir -Filter *.exe |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1
    if (-not $installer) {
        throw "No NSIS installer found in $nsisDir"
    }
    $process = Start-Process -FilePath $installer.FullName -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "NSIS installer exited with code $($process.ExitCode)"
    }

# Build the release CLI and production docs.
build:
    cargo build --release --locked
    npm --prefix docs run docs:build

# Start the VitePress docs development server.
docs:
    npm --prefix docs run docs:dev

# Sync the crate version across Cargo files and docs (Windows).
[script("powershell.exe", "-NoLogo", "-NoProfile", "-File")]
version-sync version:
    $ErrorActionPreference = "Stop"
    $version = "{{version}}"
    $semverPattern = '\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?'
    if ($version -notmatch "^$semverPattern$") {
        throw "Invalid semantic version: $version"
    }

    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    $cargoTomlPath = "Cargo.toml"
    $cargoToml = [System.IO.File]::ReadAllText($cargoTomlPath)
    $cargoVersionPattern = '(?m)(?<=^version = ")' + $semverPattern + '(?=")'
    if (-not [regex]::IsMatch($cargoToml, $cargoVersionPattern)) {
        throw "Could not read package.version from Cargo.toml"
    }
    $cargoToml = [regex]::Replace($cargoToml, $cargoVersionPattern, $version, 1)
    [System.IO.File]::WriteAllText($cargoTomlPath, $cargoToml, $utf8NoBom)

    $targets = @(
        @{ Path = "README.md"; Prefix = '> Current crate version: `'; Suffix = '`.' },
        @{ Path = "README.zh-CN.md"; Prefix = '> 当前 crate 版本：`'; Suffix = '`。' },
        @{ Path = "docs/index.md"; Prefix = '- Version `'; Suffix = '`.' },
        @{ Path = "docs/zh/index.md"; Prefix = '- 版本：`'; Suffix = '`。' },
        @{ Path = "docs/reference/cli.md"; Prefix = 'for version `'; Suffix = '`.' },
        @{ Path = "docs/zh/reference/cli.md"; Prefix = '本页说明版本 `'; Suffix = '` 的' }
    )
    foreach ($target in $targets) {
        $content = [System.IO.File]::ReadAllText($target.Path)
        $pattern = '(?<=' + [regex]::Escape($target.Prefix) + ')' + $semverPattern + '(?=' + [regex]::Escape($target.Suffix) + ')'
        if (-not [regex]::IsMatch($content, $pattern)) {
            throw "Could not find version reference in $($target.Path)"
        }
        $content = [regex]::Replace($content, $pattern, $version, 1)
        [System.IO.File]::WriteAllText($target.Path, $content, $utf8NoBom)
    }

    cargo update --offline --package llmusage

# Run the full local CI checks.
ci:
    python scripts/check-ci-gate.py --self-test
    python scripts/check-ci-gate.py
    python scripts/ci-rust.py
    node scripts/ci-js.mjs
    just desktop-check
    npm --prefix docs run docs:build
