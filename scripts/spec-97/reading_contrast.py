"""Replay the #102 light enlarged journey against its recorded UIA frames."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

from PIL import Image

from shell_material import ratio, require

INK = (36, 48, 58)
BLUE = (31, 108, 176)
GREEN = (49, 122, 69)
CHARTS = {"big-trend", "big-cost", "big-rank-tokens", "big-rank-cost"}
BLUE_FOCUS_CONTENT = {"larger", "roomy", "zoom", "restart", "big-cost", "big-details",
                      "big-details-scrolled", "big-details-model-end", "big-change"}
ENLARGED = CHARTS | BLUE_FOCUS_CONTENT | {
    "big-records", "big-custom", "big-next", "big-rows", "big-row-focus", "big-reading",
    "big-result-focus", "big-font-focus", "big-search", "big-period-head", "big-period-tail",
}


def local_sample(image, box, ink, minimum, *, ring=False):
    """Sample only solid ink and adjacent support inside one UIA control."""
    left, top, right, bottom = box
    require(0 <= left < right <= image.width and 0 <= top < bottom <= image.height,
            f"{box} outside client")
    region = image.crop(box)
    width, height = region.size
    pixels = region.load()
    if ring:
        # Accommodate one pixel of UIA rounding. A side marker cannot pass.
        points = max(([(x, y) for x in range(width) if pixels[x, y] == ink]
                      for y in range(min(2, height))), key=len)
        require(len(points) > width / 2, f"{box} missing top focus edge")
    else:
        # Exclude focus borders and selection indicators along the edges.
        points = [(x, y) for y in range(5, height - 5) for x in range(5, width - 5)
                  if pixels[x, y] == ink]
    require(len(points) >= 4, f"{box} missing solid ink {ink}")

    def probe(point):
        x, y = point
        patch = region.crop((max(0, x - 7), max(0, y - 7),
                             min(width, x + 8), min(height, y + 8)))
        colors = patch.getcolors(225)
        count, backing = max(((n, c) for n, c in colors if c != ink), default=(0, None))
        require(count >= 4, f"{box} no adjacent backing at {point}")
        return ratio(pixels[x, y], backing), (left + x, top + y), backing

    # Evenly distributed probes, including the first and last solid pixels.
    count = min(len(points), 48)
    probes = (points[i * (len(points) - 1) // (count - 1)] for i in range(count))
    value, point, backing = min(map(probe, probes))
    require(value >= minimum, f"{box} contrast {value} < {minimum} at {point}")
    return dict(bounds_px=box, point_px=point, probes=count, ink=ink, backing=backing,
                contrast=value, minimum=minimum)


def samples(image, nodes, name):
    pane, = [node for node in nodes if node["role"] == "ControlType.Pane"]
    require(image.size == (pane["width"], pane["height"]), "UIA and image disagree")
    focus, = [node["id"] for node in nodes if node["focused"]]
    ids = {node["id"]: node for node in nodes if node["id"]}
    result = {}

    def check(key, ink, minimum=4.5, *, ring=False):
        node = ids[key]
        left = node["left"] - pane["left"]
        top = round(node["y"] - node["height"] / 2 - pane["y"] + image.height / 2)
        bottom = top + node["height"]
        if key == "record-period-1":
            # The enlarged November period spans two shots. Sample only the visible part of each.
            view = ids["record-breakdown"]
            start = round(view["y"] - view["height"] / 2 - pane["y"] + image.height / 2)
            top, bottom = max(start, top), min(start + view["height"], bottom)
        box = left, top, left + node["width"], bottom
        label = key + ("-focus" if ring else "")
        result[label] = local_sample(image, box, ink, minimum, ring=ring)

    check("page", INK)
    ring_target = "font-list" if focus.startswith("font-option-") else focus
    check(ring_target, BLUE, 3, ring=True)
    check(focus, BLUE if name in BLUE_FOCUS_CONTENT else INK,
          3 if focus in {"appearance", "reading", "nav-overview", "nav-records", "font-list"} else 4.5)
    if name == "big-period-tail":
        check("record-period-1", INK)
    if name in CHARTS:
        check("trend-tab", BLUE)
        selected = "metric-5" if name.endswith("cost") else "metric-3"
        if selected != focus:
            check(selected, BLUE)
        check("metric-6", BLUE)
        if name.startswith("big-rank"):
            check(focus + "-amount", INK)
        else:
            period, = [node for node in nodes if node["name"] == "Period · 2026-10"]
            ids["period"] = ids["series-marker"] = period
            check("period", INK)
            check("series-marker", GREEN, 3)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("journey", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    receipt = json.loads((args.journey / "receipt.json").read_bytes())
    require(receipt["passed"] and receipt["case"] == "journey", "Need completed journey")
    frames = {}
    for shot in receipt["images"]:
        step = receipt["steps"][shot["step_count"] - 1]
        name = step["step"]
        if name not in ENLARGED:
            continue
        path = args.journey / shot["file"]
        require(name not in frames and path.name.startswith(name + "-light-"), "Wrong shot")
        require(sha256(path.read_bytes()).hexdigest() == shot["sha256"], "Changed " + path.name)
        with Image.open(path) as raw:
            roles = samples(raw.convert("RGB"), step["uia"], name)
        frames[name] = dict(file=path.name, sha256=shot["sha256"], step=shot["step_count"],
                            samples=roles)
    require(frames.keys() == ENLARGED, "Incomplete enlarged journey")
    with args.out.open("x", encoding="utf8") as out:
        json.dump(dict(exe_sha256=receipt["exe_sha256"], frames=frames), out, indent=2)
    print("Replayed", len(frames), "enlarged frames")


if __name__ == "__main__":
    main()
