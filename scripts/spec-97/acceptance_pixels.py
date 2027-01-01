"""Judge contrast and opacity from window pixels and the UIA bounds that came with them.

Every function takes a PIL image and boxes in image pixels. Nothing here opens a window,
so the rules are tested with drawn images and can be replayed on saved captures.
"""
from collections import Counter

from PIL import Image, ImageChops

from shell_material import ratio

# The design's colours, not read from Rust. Surfaces carry text, inks draw it.
INKS = {
    "light": dict(ink="24303a", secondary="52616b", chrome="2e3b46", input="1f6cb0", output="317a45",
                  on_primary="ebf5ff", edge="6c7a86"),
    "dark": dict(ink="e7edf3", secondary="a3afbd", chrome="cbd6e1", input="82c0ff", output="7cd18f",
                 on_primary="233242", edge="7e8a96"),
    "oled": dict(ink="f0f4f8", secondary="a3afbd", chrome="cbd6e1", input="82c0ff", output="7cd18f",
                 on_primary="162433", edge="7e8a96"),
}
FILLS = {
    "light": dict(cache="768a9d", input="1f6cb0", output="317a45"),
    "dark": dict(cache="71859a", input="82c0ff", output="7cd18f"),
    "oled": dict(cache="71859a", input="82c0ff", output="7cd18f"),
}


def rgb(code):
    return tuple(bytes.fromhex(code))


def near(one, two, limit):
    return max(abs(a - b) for a, b in zip(one, two)) <= limit


def histogram(image, box):
    left, top, right, bottom = [round(v) for v in box]
    left, top = max(0, left), max(0, top)
    right, bottom = min(image.width, right), min(image.height, bottom)
    if right - left < 2 or bottom - top < 2:
        return Counter()
    area = image.crop((left, top, right, bottom))
    return Counter({color: n for n, color in area.getcolors(area.width * area.height)})


def backing(colors):
    """The dominant colour and the slight variations a material adds to it."""
    total = sum(colors.values())
    mode = max(colors, key=colors.get)
    return [c for c, n in colors.items() if c == mode or near(c, mode, 8) and n >= max(4, total * .01)]


def worst(ink, surfaces):
    return min(ratio(ink, surface) for surface in surfaces)


def text(image, box, theme):
    """Contrast of the solid strokes in a box with its dominant background.

    Small or thin glyphs may have no pixel in the full ink colour. The strongest pixel
    is then the lower bound of the ink, so it can only make the result worse."""
    colors = histogram(image, box)
    if not colors:
        return None
    surfaces = backing(colors)
    inks = {name: rgb(code) for name, code in INKS[theme].items()}
    found = {name: colors[color] for name, color in inks.items()
             if colors[color] >= 4 and worst(color, surfaces) > 1.2}
    if found:
        name = max(found, key=found.get)
        color, solid = inks[name], found[name]
    else:
        name, solid = None, 0
        color = max(colors, key=lambda c: worst(c, surfaces))
    return dict(ink=color, role=name, solid_pixels=solid, background=max(surfaces, key=colors.get),
                shades=len(surfaces), ratio=round(worst(color, surfaces), 3))


def fills(image, box, theme):
    """Every chart colour against each surface behind the bars, including the selected period."""
    colors = histogram(image, box)
    if not colors:
        return {}
    total = sum(colors.values())
    marks = {name: rgb(code) for name, code in FILLS[theme].items()}
    used = {*marks.values(), *map(rgb, INKS[theme].values())}
    surfaces = backing(colors)
    # A selected period has its own, much smaller background.
    surfaces += [c for c, n in colors.items() if c not in used and c not in surfaces and n >= total * .004
                 and near(c, surfaces[0], 24)]
    return {name: dict(ink=color, solid_pixels=colors[color], surfaces=surfaces,
                       ratio=round(worst(color, surfaces), 3) if colors[color] >= 20 else 0)
            for name, color in marks.items()}


def median(pixels):
    pixels = list(pixels)
    return tuple(sorted(p[i] for p in pixels)[len(pixels) // 2] for i in range(3))


def outline(image, box, reach=4, spare=0):
    """The strongest line around a box, compared with both sides of it.

    Fractional scaling may blend a stroke with its surroundings or move it by a pixel, so
    look for the line near each edge. The weakest of the four edges is the result, after
    leaving out `spare` edges that something else may touch, such as a selection marker."""
    left, top, right, bottom = [round(v) for v in box]
    if right - left < 24 or bottom - top < 24:
        return None
    inset_x, inset_y = min(24, (right - left) // 4), min(14, (bottom - top) // 4)
    rows = range(left + inset_x, right - inset_x, max(1, (right - left) // 160))
    columns = range(top + inset_y, bottom - inset_y)

    def line(side, offset):
        if side in ("top", "bottom"):
            y = top + offset if side == "top" else bottom - 1 - offset
            points = [(x, y) for x in rows]
        else:
            x = left + offset if side == "left" else right - 1 - offset
            points = [(x, y) for y in columns]
        points = [p for p in points if 0 <= p[0] < image.width and 0 <= p[1] < image.height]
        return median(map(image.getpixel, points)) if len(points) > 4 else None

    edges = {}
    for side in ("top", "right", "bottom", "left"):
        outside, inside = line(side, -reach), line(side, reach + 1)
        inside = inside or outside
        outside = outside or inside
        if not inside:
            return None
        lines = [value for offset in range(-2, reach) if (value := line(side, offset))]
        edges[side] = max(((min(ratio(c, outside), ratio(c, inside)), c) for c in lines), default=(1., inside))
    side = sorted(edges, key=lambda key: edges[key][0])[spare]
    return dict(edge=side, ink=edges[side][1], ratio=round(edges[side][0], 3))


def inner_edge(image, box, theme):
    """A boundary drawn smaller than the control itself, such as a switch inside its row."""
    colors = histogram(image, box)
    if not colors:
        return None
    surfaces = backing(colors)
    marks = {name: rgb(INKS[theme][name]) for name in ("edge", "input")}
    name = max(marks, key=lambda key: colors[marks[key]])
    if colors[marks[name]] < 40:
        return None
    return dict(edge="inner", ink=marks[name], solid_pixels=colors[marks[name]],
                ratio=round(worst(marks[name], surfaces), 3))


def opacity(translucent, solid, panel, mask=()):
    """A panel is opaque when its fill is the same pixel for pixel over two backgrounds."""
    left, top, right, bottom = [round(v) for v in panel]
    box = left + 4, top + 4, right - 4, bottom - 4
    one, two = translucent.crop(box).convert("RGB"), solid.crop(box).convert("RGB")
    for hidden in mask:
        where = [round(v) - o for v, o in zip(hidden, (box[0], box[1]) * 2)]
        for image in (one, two):
            image.paste((0, 0, 0), where)
    counts = Counter({c: n for n, c in two.getcolors(two.width * two.height)})
    counts.pop((0, 0, 0), None)
    fill = max(counts, key=counts.get) if counts else (0, 0, 0)
    difference = ImageChops.difference(one, two)
    changed = difference.convert("L", (1, 1, 1, 0)).point(lambda v: 255 if v else 0)
    plain = Image.new("RGB", two.size, fill)
    is_fill = [ImageChops.difference(image, plain).convert("L", (1, 1, 1, 0)).point(lambda v: 0 if v else 255)
               for image in (one, two)]
    broken = ImageChops.logical_and(is_fill[0].convert("1"), is_fill[1].convert("1")).convert("L")
    either = ImageChops.lighter(*is_fill)
    return dict(fill=fill, pixels=two.width * two.height, fill_pixels=is_fill[1].histogram()[255],
                fill_changed=either.histogram()[255] - broken.histogram()[255],
                changed=changed.histogram()[255],
                largest_difference=max(high for _, high in difference.getextrema()))


def opaque(result):
    """Glyph edges may be rendered differently. The fill between them may not."""
    return (result["fill_pixels"] >= result["pixels"] * .3 and result["fill_changed"] == 0
            and result["changed"] <= result["pixels"] * .002)


def shows_material(translucent, solid, strip):
    """The same strip of window chrome, so an opaque panel is not proven by an opaque window."""
    one, two = (histogram(image, strip) for image in (translucent, solid))
    same = sum((one & two).values())
    return dict(shades=len(one), solid_shades=len(two), shared=round(same / max(1, sum(two.values())), 3))
