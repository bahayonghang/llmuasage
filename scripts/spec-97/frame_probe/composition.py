"""Additional composition checks for system prompts outside normal HWND z-order."""

from hashlib import sha256
from io import BytesIO
from time import perf_counter_ns

from fixtures import require
from window_evidence import evidence_file

BASELINES = {
    "f21021b89eac6559194d1f1ac75efc13a65114fc0c4cdd6d4a3de09e21a65944",
    "60bce8bc11d2b89f3ed7a5ee0e9c89aef8953c0173326e60f79c4d13e6a1d9f8",
}
ANCHOR = (1401, 22)
OVERLAY = ((645, 258), (717, 251), (800, 742), (1040, 250))


def check_frame(image, exe):
    require(image.size == (1600, 1000) and image.mode == "RGB", "unverified composition size")
    require(not all(image.getpixel(point) == (32, 32, 32) for point in OVERLAY),
            "composed client obscured")
    if exe in BASELINES:
        # Frozen dark shell, outside the data and focus regions. A system prompt
        # dims both surfaces even if Win32 still reports an active foreground HWND.
        require(image.getpixel((90, 703)) == (19, 26, 34)
                and image.getpixel(ANCHOR) == (24, 33, 43), "composed client obscured")


def sample(win):
    import win32gui as gui

    point = gui.ClientToScreen(win.hwnd, ANCHOR)
    dc = gui.GetDC(0)
    try:
        return [perf_counter_ns(), gui.GetPixel(dc, *point)]
    finally:
        gui.ReleaseDC(0, dc)


def check_idle(idle, anchor):
    records = idle["composition"]
    start, end = idle["start_qpc_ns"], idle["end_qpc_ns"]
    red, green, blue = anchor
    expected = red | green << 8 | blue << 16
    require(records and start <= records[0][0] < start + 10**9
            and end <= records[-1][0] < end + 10**9
            and all(0 < b[0] - a[0] <= 1_500_000_000 for a, b in zip(records, records[1:]))
            and all(value == expected for _, value in records), "composed client obscured")


def verify_images(folder, receipt):
    from PIL import Image

    images = receipt["composed_sha256"]
    require(set(images) == {a["id"] for a in receipt["actions"] if a.get("observed")},
            "incomplete composed client archive")
    for step, seal in images.items():
        data = evidence_file(folder, step + ".png").read_bytes()
        require(sha256(data).hexdigest() == seal, "wrong composed client digest")
        with Image.open(BytesIO(data)) as image:
            check_frame(image, receipt["exe_sha256"])
            if step == "cold.overview" and receipt["scenario"] == "idle":
                check_idle(receipt["idle"], image.getpixel(ANCHOR))
