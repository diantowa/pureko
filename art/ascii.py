"""Draws the pleco in src/logo.rs from art/mark.svg, so the terminal and the site share one logo.

    uv run --with resvg-py --with pillow art/ascii.py

The mark is rendered three times, its sucker disc open, pursing and nearly shut, and sampled into
80x40 colour pixels: 40x20 terminal cells of 2x2 quadrant pixels, square on screen because a cell
is twice as tall as it is wide. A cell shows two colours at most, so a third merges into the one
nearest it in lightness. The result replaces the lines between the `art:` markers in logo.rs.
"""
import io, pathlib, re
import resvg_py
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
QUAD = " ▘▝▀▖▌▞▛▗▚▐▜▄▙▟█"
# . is the terminal's own background; the rest are the mark's cream, orange and dark orange
PAL = {".": (23, 23, 23), "d": (184, 64, 28), "o": (242, 90, 44), "c": (244, 235, 221)}
LUM = list(PAL)  # dark to light
W, H, N = 40, 20, 800
HOLE = '<path fill="#171717" d="M336 188'
FRAMES = {"OPEN": ("wide open", 1), "HALF": ("pursing", 0.62), "SHUT": ("nearly shut", 0.3)}


def source():
    svg = (ROOT / "art/mark.svg").read_text()
    svg = svg.replace('<circle cx="244" cy="264" r="222" fill="#171717"/>', "")  # the ink rim is the terminal
    svg = re.sub(r'\s*<ellipse [^>]*fill="#B8401C"/>', "", svg)  # papillae: a stray dot at this size
    assert HOLE in svg, "the mouth's opening moved in mark.svg"
    return svg


def render(svg, scale):
    svg = svg.replace(HOLE, f'<path transform="translate(337 239) scale({scale}) translate(-337 -239)" fill="#171717" d="M336 188')
    png = bytes(resvg_py.svg_to_bytes(svg_string=svg, width=N, height=N))
    im = Image.new("RGB", (N, N), PAL["."])
    fg = Image.open(io.BytesIO(png)).convert("RGBA")
    im.paste(fg, mask=fg)
    return im


def nearest(px):
    return min(PAL, key=lambda k: sum((a - b) ** 2 for a, b in zip(PAL[k], px)))


def pixels(im):
    sx, sy = N // (2 * W), N // (2 * H)
    grid = []
    for r in range(2 * H):
        row = ""
        for c in range(2 * W):
            counts = {}
            for px in im.crop((c * sx, r * sy, (c + 1) * sx, (r + 1) * sy)).get_flattened_data():
                k = nearest(px)
                counts[k] = counts.get(k, 0) + 1
            row += max(counts, key=counts.get)
        grid.append(row)
    return grid


def cells(grid):
    """Per row: the glyphs, then two letters a cell, the glyph's colour and the one behind it."""
    out = []
    for r in range(H):
        glyphs, colours = "", ""
        for c in range(W):
            sub = [grid[2 * r][2 * c], grid[2 * r][2 * c + 1], grid[2 * r + 1][2 * c], grid[2 * r + 1][2 * c + 1]]
            while len(set(sub)) > 2:
                rare, *rest = sorted(set(sub), key=lambda k: (sub.count(k), LUM.index(k)))
                to = min(rest, key=lambda k: abs(LUM.index(k) - LUM.index(rare)))
                sub = [to if s == rare else s for s in sub]
            kinds = sorted(set(sub), key=LUM.index)
            bg, fg = kinds[0], kinds[-1]
            bits = sum(1 << i for i, s in enumerate(sub) if s == fg) if fg != bg else 15
            if fg == ".":
                glyphs, colours = glyphs + " ", colours + ".."
            elif bits == 15:
                glyphs, colours = glyphs + "█", colours + fg + "."
            else:
                glyphs, colours = glyphs + QUAD[bits], colours + fg + bg
        out.append((glyphs, colours))
    return out


def rust():
    svg = source()
    lines = []
    for name, (what, scale) in FRAMES.items():
        lines.append(f"/// The sucker disc {what}.")
        lines.append(f"const {name}: Face = [")
        lines += [f'    ("{g}", "{c}"),' for g, c in cells(pixels(render(svg, scale)))]
        lines.append("];")
    return "\n".join(lines)


if __name__ == "__main__":
    path = ROOT / "src/logo.rs"
    text = path.read_text()
    begin, end = "// art: begin, made by art/ascii.py from art/mark.svg\n", "// art: end\n"
    assert begin in text and end in text, "logo.rs lost its art markers"
    head, rest = text.split(begin)
    _, tail = rest.split(end)
    path.write_text(head + begin + rust() + "\n" + end + tail)
    print("wrote", path.relative_to(ROOT))
