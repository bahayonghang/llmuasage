"""Apply #98 desktop probes to a disposable, unversioned Windows source copy."""

import stat
from hashlib import sha256
from pathlib import Path

from .points import instrument


def _check(path: Path, directory=False):
    info = path.lstat()
    if getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError("probe paths cannot include a reparse point")
    if directory:
        if not stat.S_ISDIR(info.st_mode):
            raise ValueError("expected isolated source directory")
    elif not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ValueError("expected private source copy")


def _read(root: Path, file: str):
    path = root
    for part in Path(file).parts[:-1]:
        path /= part
        _check(path, directory=True)
    path = root / file
    _check(path)
    return path.read_bytes()


def apply(root: Path) -> dict:
    """Preflight every edit, save original bytes, and reject drift on a second pass."""
    root = root.absolute()
    _check(root, directory=True)
    if (root / ".git").exists():
        raise ValueError("use an isolated archive without .git")
    source = "desktop/native/src/"
    backup = root / source / ".spec97-originals"
    repeated = backup.exists()
    if repeated:
        _check(backup, directory=True)
    original, current, result, points = {}, {}, {}, {}

    def patch(file, before, after, *names):
        if file not in original:
            current[file] = _read(root, source + file)
            original[file] = _read(backup, file) if repeated else current[file]
            text = original[file].decode("utf-8")
            if "gpui::spec97::" in text:
                raise ValueError(f"{file} already contains untracked probe edits")
            result[file] = text.replace("\r\n", "\n")
            points[file] = []
        if result[file].count(before) != 1:
            raise ValueError(f"{file} expected one anchor for {names[0]}")
        result[file] = result[file].replace(before, after, 1)
        points[file].extend(names)

    instrument(patch)
    output = {}
    manifest = {}
    for file, text in result.items():
        if b"\r\n" in original[file]:
            text = text.replace("\n", "\r\n")
        output[file] = text.encode("utf-8")
        if repeated and current[file] != output[file]:
            raise ValueError(f"{file} differs from the verified overlay")
        manifest[source + file] = {
            "original_sha256": sha256(original[file]).hexdigest(),
            "probed_sha256": sha256(output[file]).hexdigest(),
            "points": points[file],
            "count": len(points[file]),
        }
    if not repeated:
        backup.mkdir()
        for file, data in original.items():
            target = backup / file
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(data)
        for file, data in output.items():
            if _read(root, source + file) != original[file]:
                raise ValueError(f"{file} changed during staging")
            (root / source / file).write_bytes(data)
    return manifest
