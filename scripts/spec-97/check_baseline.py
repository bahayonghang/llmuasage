"""Test the #98 tools against the preselected application, even from a newer checkout."""

import os
import shutil
import subprocess
import sys
import tarfile
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import REVISION

ROOT = Path(__file__).resolve().parents[2]
TOOLS = Path("scripts/spec-97")
PROTOCOL = Path("docs/reports/spec-97/98.json")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def main():
    sources = git(
        "archive", "--format=tar", REVISION, "desktop/native/src", "scripts/spec-77"
    )
    with TemporaryDirectory(prefix="spec97-") as directory:
        stage = Path(directory)
        with tarfile.open(fileobj=BytesIO(sources)) as archive:
            archive.extractall(stage, filter="data")
        files = git("ls-files", "-z", "--", TOOLS.as_posix()).decode().rstrip("\0")
        for relative in [PROTOCOL, *map(Path, files.split("\0"))]:
            target = stage / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / relative, target)
        # The verifier reads historical objects with git archive. No checkout or ref is changed.
        env = os.environ.copy()
        env["GIT_DIR"] = git("rev-parse", "--absolute-git-dir").decode().strip()
        env["GIT_WORK_TREE"] = str(stage)
        env.setdefault(
            "SPEC97_EVIDENCE", str(ROOT.parent / "llmusage-spec-97-evidence")
        )
        return subprocess.call(
            [sys.executable, "-B", "-m", "unittest", "discover", "-v", "-s", str(TOOLS)],
            cwd=stage,
            env=env,
        )


if __name__ == "__main__":
    raise SystemExit(main())
