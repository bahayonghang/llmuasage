"""Audit the candidate's first Settings visit using the fixed Chinese defaults."""

from io import BytesIO

from PIL import Image

from calibrate_frames import overview_ready
from fixtures import digest, require
from window_evidence import evidence_file, observed_action


def verify_defaults(folder, receipt, nodes, expected):
    require(receipt["scenario"] == "settings" and receipt["profile"] != "fresh"
            and list(nodes) == ["cold.overview", "settings.open"], "wrong settings launch")
    _, ready = observed_action(receipt, "cold.overview")
    posted, _ = observed_action(receipt, "settings.open")
    before = [n["name"] for n in nodes["cold.overview"] if not n["offscreen"]]
    require(ready <= posted and "设置" in before and "搜索设置" not in before
            and overview_ready(before, expected["all"], expected["channels"]),
            "wrong settings entry")
    controls = nodes["settings.open"]

    def unique(role, name):
        found = [n for n in controls if n["role"] == "ControlType." + role
                 and n["name"] == name and not n["offscreen"]]
        require(len(found) == 1, "missing or ambiguous settings control " + name)
        return found[0]

    width, height = receipt["launches"][0]["initial_client"]
    pane = unique("Pane", "llmusage")

    def visible(role, name):
        node = unique(role, name)
        require(abs(node["x"] - pane["x"]) < width / 2
                and abs(node["y"] - pane["y"]) < height / 2, "settings control out of view")
        return node

    require(visible("Button", "返回").get("focused") is True
            and visible("Edit", "搜索设置").get("enabled") is True
            and visible("TabItem", "常规").get("selected") is True, "wrong settings focus")
    language = visible("Button", "界面语言 · Ctrl+L · 简体中文")
    refresh = visible("Button", "统计刷新")
    off = visible("Text", "关")
    require(language["y"] < refresh["y"] and abs(refresh["y"] - off["y"]) <= 2
            and off["x"] > refresh["x"], "wrong refresh row")

    # The right-hand reading sheet must be Sky dark. Restrict the check to
    # the opaque sheet so the wallpaper behind the rail cannot affect it.
    png = evidence_file(folder, "settings.open.png")
    require(digest(png) == receipt["composed_sha256"]["settings.open"], "wrong settings image")
    with Image.open(BytesIO(png.read_bytes())) as image:
        require(image.mode == "RGB" and image.size == (width, height) == (1600, 1000),
                "wrong settings image geometry")
        sheet = image.crop((340, 170, 1500, 910))
        colors = sheet.getcolors(sheet.width * sheet.height)
        require(any(rgb == (24, 33, 43) and count > sheet.width * sheet.height // 2
                    for count, rgb in colors), "wrong settings theme")
    return ["zh", "dark", "refresh off"]
