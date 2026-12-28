"""Pair the #102 private-desktop samples by locale, theme, viewport and task."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

from PIL import Image
from shell_material import ratio
from shell_window import require


def measure(folder, shot, step, scale):
    path = folder / shot["file"]
    require(sha256(path.read_bytes()).hexdigest() == shot["sha256"], "Changed " + path.name)
    with Image.open(path) as raw:
        image = raw.convert("RGB")
    pane, = [node for node in step["uia"] if node["role"] == "ControlType.Pane"]
    require(image.size == (pane["width"], pane["height"]), "UIA and image disagree")
    ids = {node["id"]: node for node in step["uia"] if node["id"]}
    focus, = [key for key, node in ids.items() if node["focused"]]
    colors = "18212b e7edf3 a3afbd 82c0ff" if "-dark-" in path.name else "ffffff 24303a 5c6b76 1f6cb0"
    sheet, ink, secondary, blue = [tuple(bytes.fromhex(c)) for c in colors.split()]

    def area(key):
        node = ids[key]
        left = node["left"] - pane["left"]
        top = round(node["y"] - node["height"] / 2 - pane["y"] + image.height / 2)
        return left, top, left + node["width"], top + node["height"]

    def sample(key, color, minimum, ring=False):
        box = area(key)
        region = image.crop(box)
        counts = {rgb: n for n, rgb in region.getcolors(region.width * region.height)}
        backing = max(counts, key=counts.get)
        require(counts.get(color, 0) >= 4, f"{path.name}: no {key} ink")
        if ring:
            # The selected item's marker on the left cannot satisfy the top edge.
            edge = [region.getpixel((x, 0)) for x in range(region.width)]
            require(edge.count(color) > len(edge) / 2, f"{path.name}: missing focus edge")
        contrast = ratio(color, backing)
        require(contrast >= minimum, f"{path.name}: {key} contrast {contrast}")
        return dict(id=key, bounds_px=box, ink=color, backing=backing, contrast=round(contrast, 3))

    caption = round(48 * scale)
    middle = image.width // 2
    start = next(y for y in range(caption, image.height) if image.getpixel((middle, y)) == sheet)
    sidebar = round((56 if image.width <= 760 * scale else 232) * scale)
    require(start > caption and "page" in ids, "Cannot identify page header")
    roles = [sample("page", ink, 4.5), sample(focus, blue, 3., True)]
    roles.append(sample("records-header" if "records-table" in ids else "language", secondary, 4.5))
    result = dict(sha256=shot["sha256"], client_px=image.size, header_px=start - caption,
                  shell_px=dict(caption_end=caption, sidebar_end=sidebar, sheet_top=start),
                  backdrop=shot["dwm_backdrop"], samples=roles,
                  lowest_sample=min(s["contrast"] for s in roles))
    if "records-table" in ids:
        if "complete" in step:
            require(step["complete"] >= 6 and shot["columns_px"], "Default records failed")
            result.update(complete=step["complete"], columns=shot["columns_px"])
        else:
            result.update(expanded=True, complete=shot["complete_rows"])
    return result


def read(folder):
    data = json.loads((folder / "receipt.json").read_bytes())
    require(data["passed"] and data["case"] == "matrix", "Need the completed default matrix")
    frames = {shot["file"]: measure(folder, shot, data["steps"][shot["step_count"] - 1], data["dpi"] / 96)
              for shot in data["images"] if not shot["file"].startswith("startup-")}
    require(len(frames) == 28, "Need all 12 records, 12 settings and 4 expanded frames")
    return data, frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    reference, old = read(args.before)
    candidate, new = read(args.after)
    require(old.keys() == new.keys() and all(reference[key] == candidate[key] for key in (
        "windows", "dpi", "lane", "input_sha256", "stressed_sha256")), "Unmatched samples")
    result = dict(lane="private-desktop", before=reference["exe_sha256"], after=candidate["exe_sha256"],
                  pairs={file: dict(before=old[file], after=new[file]) for file in old})
    with args.out.open("x", encoding="utf8") as out:
        json.dump(result, out, indent=2)
    print("Paired", len(old), "private-desktop scenes, lowest sampled contrast",
          min(frame["lowest_sample"] for frame in new.values()))


if __name__ == "__main__":
    main()
