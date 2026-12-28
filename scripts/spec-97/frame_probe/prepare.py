"""Create a separate source tree for the bilateral diagnostic build. Never edit the frozen checkout."""

import argparse
import json
import shutil
import subprocess
import sys
import tarfile
import tomllib
from hashlib import sha256
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import probe_app

BASE = "22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9"


def patch(path, before, after):
    s = path.read_text("utf8")
    if s.count(before) != 1:
        raise ValueError("missing or ambiguous " + path.name + " hook " + before[:40])
    path.write_text(s.replace(before, after, 1), encoding="utf8", newline="\n")


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def prepare(repo, revision, registry, stage):
    if not (len(revision) == 40 and all(c in "0123456789abcdef" for c in revision)):
        raise ValueError("full commit required")
    repo, stage = repo.resolve(strict=True), stage.resolve()
    if (
        stage.is_relative_to(repo)
        or (stage / ".git").exists()
        or any((p / ".git").exists() for p in stage.parents)
    ):
        raise ValueError("need a fresh unversioned external directory")
    if (repo / "Cargo.toml").is_file() is False:
        raise ValueError("not llmusage root")
    subprocess.run(
        ["git", "-C", repo, "merge-base", "--is-ancestor", BASE, revision], check=True
    )
    stage.mkdir(parents=True, exist_ok=False)
    tree = stage / "tree"
    with subprocess.Popen(
        ["git", "-C", repo, "archive", "--format=tar", revision], stdout=subprocess.PIPE
    ) as git:
        with tarfile.open(fileobj=git.stdout, mode="r|") as archive:
            for member in archive:
                if member.isreg():
                    archive.extract(member, tree, filter="data")
        if git.wait():
            raise ValueError("source archive failed")
    build = tree / "desktop/native"
    versions = tomllib.loads((build / "Cargo.lock").read_text("utf8"))["package"]
    deps = {}
    for name in ("gpui", "gpui_renderer_d3d11", "gpui_platform_windows"):
        (entry,) = [p for p in versions if p["name"] == name]
        if entry["version"] != "0.3.0":
            raise ValueError("unreviewed dependency")
        d = name + "-" + entry["version"]
        package = registry.parent.parent / "cache" / registry.name / (d + ".crate")
        if digest(package) != entry["checksum"]:
            raise ValueError("wrong crate checksum")
        with tarfile.open(package, mode="r:gz") as archive:
            for member in archive:
                if member.isreg() and member.name.startswith(d + "/"):
                    archive.extract(member, stage / "deps", filter="data")
        deps[name] = stage / "deps" / d
    gp = deps["gpui"] / "src"
    platform = deps["gpui_platform_windows"] / "src/platform.rs"
    # Accelerators consume Backspace before the window subclass sees WM_KEYDOWN.
    pump = "while GetMessageW(&mut msg, None, 0, 0).as_bool() {"
    patch(
        platform,
        pump,
        pump
        + """
                let _scope97 = if msg.message == WM_KEYDOWN && gpui::spec97::enabled() {
                    let id = gpui::spec97::enter(gpui::spec97::request());
                    gpui::spec97::mark("input.accelerator");
                    Some(id)
                } else { None };""",
    )
    dx = deps["gpui_renderer_d3d11"] / "src/directx_renderer.rs"
    shutil.copyfile(HERE / "trace.rs", gp / "spec97.rs")
    patch(
        gp / "gpui.rs",
        "pub mod colors;",
        "/// Diagnostic build hooks.\npub mod spec97;\npub mod colors;",
    )
    for anchor, code in [
        (
            "let mut root_element = self.root.as_ref().unwrap().clone().into_any_element();",
            "crate::spec97::next_frame();",
        ),
        (
            "self.invalidator.set_phase(DrawPhase::Paint);",
            'crate::spec97::mark("paint.begin");',
        ),
        (
            '#[cfg(feature = "profiler")]\n        self.window_profiler\n            .record_draw_phases(',
            'crate::spec97::mark("paint.end");',
        ),
        (
            "self.platform_window.draw(&self.rendered_frame.scene);",
            'crate::spec97::mark("renderer.draw");',
        ),
    ]:
        patch(gp / "window.rs", anchor, code + "\n        " + anchor)
    patch(
        dx,
        "fn present(&mut self) -> Result<()> {",
        'fn present(&mut self) -> Result<()> {\n        gpui::spec97::mark("dxgi.submit");',
    )
    statement = 'result.ok().context("Presenting swap chain failed")'
    patch(
        dx,
        statement,
        """if gpui::spec97::enabled() {
            gpui::spec97::metric("dxgi.return", result.0 as i64,0,0,0);
            if result.0==0 { spec97_observe(&self.resources.as_ref().unwrap().swap_chain); }
        }
        """
        + statement,
    )
    with dx.open("a", encoding="utf8", newline="\n") as f:
        f.write("\n" + (HERE / "swap.rs").read_text("utf8"))
    app = probe_app.apply(tree)
    main = build / "src/main.rs"
    anchor = "fn main() -> std::process::ExitCode {"
    patch(main, anchor, anchor + "\n    let _measurement = gpui::spec97::start();")
    (stage / "overrides.toml").write_text(
        "paths = " + json.dumps([d.as_posix() for d in deps.values()]) + "\n",
        encoding="utf8",
    )
    summary = {
        "revision": revision,
        "locks": {
            str(p.relative_to(tree)): digest(p)
            for p in [tree / "Cargo.lock", build / "Cargo.lock"]
        },
        "api": app,
        "hooks": {
            str(p.relative_to(stage)): digest(p)
            for p in [
                main,
                dx,
                platform,
                gp / "gpui.rs",
                gp / "spec97.rs",
                gp / "window.rs",
            ]
        },
        "driver": {
            str(p.relative_to(HERE.parent)): digest(p)
            for p in [
                HERE / "trace.rs",
                HERE / "swap.rs",
                Path(__file__).resolve(),
                *sorted((HERE.parent / "probe_app").glob("*.py")),
            ]
        },
    }
    (stage / "inputs.json").write_text(json.dumps(summary, indent=2), encoding="utf8")
    print("prepared separate measurement sources for", revision)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("repo", type=Path)
    p.add_argument("revision")
    p.add_argument("registry", type=Path)
    p.add_argument("stage", type=Path)
    prepare(**vars(p.parse_args()))
