#!/usr/bin/env python3
"""The sample screens of the demo on pureko.diantowa.com.

Each screen keeps the layout pureko's TUI draws at 100x24 (columns and rows measured from the
real binary), with sample numbers and made-up apps. After changing the TUI or the samples, run

    python3 site/demo.py

It rewrites what sits between <!-- demo:start --> and <!-- demo:end --> in public/index.html:
one set of screens per system (data-os="mac", data-os="win"), as each build of pureko draws them.
"""

import html
import pathlib
import re
import textwrap
import unicodedata

W, H = 100, 24
INDEX = pathlib.Path(__file__).parent / "public" / "index.html"
LOGO = pathlib.Path(__file__).parent.parent / "src" / "logo.rs"


def width(text):
    return sum(0 if c == "︎" else 2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in text)


def line(*parts, hl=False):
    """parts: (column, style, text); column "R" right-aligns the text to the screen's edge."""
    runs, col = [], 0
    for at, style, text in parts:
        start = W - width(text) if at == "R" else at
        if start < col:
            raise ValueError(f"overlap at column {start}: {text!r}")
        if start > col:
            runs.append(("", " " * (start - col), None))
        runs.append((style, text, None))
        col = start + width(text)
    if col > W:
        raise ValueError(f"line too wide ({col}): {parts!r}")
    return {"runs": runs, "hl": hl}


def field(name, text, size=20):
    """A right-aligned column the page's script rewrites while the demo 'scans'."""
    return {"runs": [], "field": (name, text, size)}


def plain(style, text):
    return line((0, style, text))


def rule(title):
    return line((0, "db", f" {title} "), (width(title) + 2, "d", "─" * (W - width(title) - 2)))


def header(extra=""):
    return line((0, "k", " pureko "), (8, "c", " プレコ"), (15, "d", "  ·  38.4 GB free" + extra))


def header_mode(label):
    return line((0, "k", " pureko "), (8, "c", " プレコ"), (15, "d", "  ·  38.4 GB free"), (32, "y", label))


def keys(*pairs):
    parts, col = [], 0
    for n, (key, what) in enumerate(pairs):
        k = (" " if n == 0 else "") + key
        parts.append((col, "b", k))
        col += width(k)
        w = f" {what}" + (" · " if n < len(pairs) - 1 else "")
        parts.append((col, "d", w))
        col += width(w)
    return line(*parts)


def screen(rows):
    out = [line() for _ in range(H)]
    for n, row in rows.items():
        out[n] = row
    return out


# ---- the menu ---------------------------------------------------------------------------------

def wrap(text):
    """Paragraph::wrap(trim) at the screen's width."""
    return textwrap.wrap(" ".join(text.split()), W)


# Per system, what the real binary says (src/menu.rs, src/model.rs, src/platform/*/mod.rs).
OS = {
    "mac": {"trash": "Trash", "os": "macOS", "files": "Finder", "sep": "/", "junk": "4.0 GB + Trash", "apps": True},
    "win": {"trash": "Recycle Bin", "os": "Windows", "files": "Explorer", "sep": "\\", "junk": "4.6 GB", "apps": False},
}


def entries(os):
    """The ways in: title, hint, the screen it opens, its scan result, what it is about."""
    t = OS[os]
    out = [
        ("Dev junk", "old build files from projects you left alone", "dev", "6.8 GB",
         "Compiled output inside projects nobody touched for 14 days: target, node_modules, .next and friends. "
         "Your code stays; the next build makes these again. Safe, so it is all selected."),
        ("Caches", f"app, system and browser leftovers, the {t['trash']}", "junk", t["junk"],
         "Download caches of your dev tools, app caches and logs, old temp files and crash reports, browser "
         f"leftovers, the {t['trash']} and old installers. All of it comes back by itself when needed. "
         "Installers are listed, but only go if you select them."),
        ("Uninstall", "remove apps and what they leave behind", "uninstall", None,
         "Pick apps to remove. Each goes together with its settings, caches and data in your Library, so nothing "
         f"is left behind. At the end you choose: to the {t['trash']}, or deleted for good."),
        ("Do it yourself", "browse your folders, mark what goes · your call", "diy", None,
         "Your folders, biggest first. Mark what you want gone: pureko warns you when a pick looks risky and "
         f"refuses what {t['os']} needs, but the call is yours. At the end you choose: to the {t['trash']}, or "
         "deleted for good."),
    ]
    return [e for e in out if t["apps"] or e[2] != "uninstall"]


def menu(os, cursor):
    ways = entries(os)
    rows = {0: header(), 2: plain("b", " What do you want to free up?")}
    for n, (title, hint, opens, size, _) in enumerate(ways):
        on = n == cursor
        parts = [(0, "", "› " if on else "  "), (2, "d", f"{n + 1} "), (4, "b", title), (22, "d", hint)]
        row = line(*parts, hl=on)
        if size:
            row["field"] = (opens, size, 20)
        rows[4 + 2 * n] = row | {"go": n}
        rows[5 + 2 * n] = line(hl=on) | {"go": n}
    at = 4 + 2 * len(ways)
    rows[at] = rule(ways[cursor][0])
    for n, text in enumerate(wrap(ways[cursor][4])):
        rows[at + 1 + n] = plain("", text)
    rows[23] = keys(("enter", "open"), ("↑ ↓", "move"), (f"1-{len(ways)}", "jump"), ("q", "quit"))
    return screen(rows)


# ---- the four screens -------------------------------------------------------------------------

def dev(os):
    sep = OS[os]["sep"]
    items = [
        (f"~{sep}Projects{sep}atlas{sep}target", "idle 41d", "3.2 GB"),
        (f"~{sep}Projects{sep}storefront{sep}node_modules", "idle 63d", "1.4 GB"),
        (f"~{sep}Projects{sep}storefront{sep}.next", "idle 63d", "912.0 MB"),
        (f"~{sep}Projects{sep}thesis-site{sep}node_modules", "idle 120d", "804.6 MB"),
        (f"~{sep}Code{sep}pong-rs{sep}target", "idle 17d", "512.3 MB"),
    ]
    rows = {
        0: header("  ·  scanned in 1.2s"),
        2: line((0, "", "› ▾ "), (4, "g", "●"), (5, "b", " Old build files"), (21, "d", "  from projects you left alone"),
                (56, "d", f"{len(items)} items"), ("R", "b", "6.8 GB"), hl=True),
    }
    for n, (path, idle, size) in enumerate(items):
        rows[3 + n] = line((6, "g", "●"), (8, "", path), (56, "d", idle), ("R", "", size))
    rows[15] = rule("Old build files")
    about = ("Folders that coding tools generate while building a project (target, node_modules, .next, ...). "
             "Only projects nobody touched for 14 days or more (--min-idle). Your code is never touched: the next "
             "build or install simply makes them again.")
    for n, text in enumerate(wrap(about)):
        rows[16 + n] = plain("", text)
    rows[22] = line((0, "b", " 5 items selected"), (17, "", " · frees 6.8 GB"), (32, "d", "   Nothing is deleted until you press enter, then y."))
    rows[23] = keys(("enter", "clean"), ("space", "select"), ("→", "show items"), ("?", "help"), ("q", "back"))
    return screen(rows)


def junk(os):
    if os == "mac":
        groups = [
            ("g", "●", "Download caches", "your dev tools fetch them again", "6 items", "2.9 GB"),
            ("g", "●", "App caches", "apps rebuild them", "14 items", "742.3 MB"),
            ("g", "●", "System leftovers", "temp files, crash reports", "9 items", "318.6 MB"),
            ("d", "○", "Browser update leftovers", "old browser copies", "2 items, all waiting", "≤1.2 GB"),
            ("g", "●", "Trash", "files you deleted", "1 item", "?"),
            ("d", "○", "Old installers", "you pick these", "4 items", "1.9 GB"),
        ]
        tail = " · frees 4.0 GB and empties the Trash"
    else:
        groups = [
            ("g", "●", "Download caches", "your dev tools fetch them again", "8 items", "2.7 GB"),
            ("g", "●", "App caches", "apps rebuild them", "6 items", "655.0 MB"),
            ("g", "●", "System leftovers", "temp files, crash reports", "11 items", "804.2 MB"),
            ("d", "○", "Browser caches", "pages browsers saved", "3 items, all waiting", "1.1 GB"),
            ("g", "●", "Recycle Bin", "files you deleted", "1 item", "412.8 MB"),
            ("d", "○", "Old installers", "you pick these", "5 items", "2.3 GB"),
        ]
        tail = " · frees 4.6 GB and empties the Recycle Bin"
    rows = {0: header("  ·  scanned in 2.6s")}
    for n, (dot_style, dot, title, hint, count, size) in enumerate(groups):
        on = n == 0
        rows[2 + n] = line((0, "", "› ▸ " if on else "  ▸ "), (4, dot_style, dot), (5, "b", f" {title}"),
                           (6 + len(title), "d", f"  {hint}"), (56, "d", count), ("R", "b", size), hl=on)
    rows[15] = rule("Download caches")
    about = ("Copies of libraries that package managers (npm, bun, pnpm, cargo, go, pip, Homebrew, Scoop, ...) keep "
             "after downloading them. Safe: they are downloaded again the next time a project needs them.")
    for n, text in enumerate(wrap(about)):
        rows[16 + n] = plain("", text)
    rows[22] = line((0, "b", " 30 items selected"), (18, "", tail))
    rows[23] = keys(("enter", "clean"), ("space", "select"), ("→", "show items"), ("?", "help"), ("q", "back"))
    return screen(rows)


def uninstall():
    apps = [
        ("Paperboat", 3, "2.1 GB", False),
        ("Lumen Studio", 0, "1.8 GB", False),
        ("Driftwood", 5, "1.2 GB", False),
        ("Tidepool", 2, "964.0 MB", True),
        ("Cobalt Mail", 0, "611.7 MB", False),
        ("Inkwell", 2, "402.9 MB", False),
        ("Fieldnotes", 0, "288.4 MB", False),
        ("Quill", 1, "196.0 MB", False),
    ]
    rows = {0: line((0, "k", " pureko "), (8, "c", " プレコ"), (15, "d", f"  ·  38.4 GB free  ·  Uninstall · {len(apps)} apps"))}
    for n, (name, left, size, running) in enumerate(apps):
        note = "no leftovers" if left == 0 else f"+ {left} leftover{'s' if left > 1 else ''} in Library"
        if running:
            parts = [(2, "d dim", "–"), (4, "dim", name), (62, "y dim", "open: quit it first"), ("R", "dim", size)]
        else:
            parts = [(2, "g" if left else "d", "●" if left else "○"), (4, "", name), (62, "d", note), ("R", "", size)]
        on = n == 0
        rows[2 + n] = line((0, "", "› " if on else "  "), *parts, hl=on)
    rows[14] = rule("Paperboat · app.paperboat")
    rows[15] = line((0, "d", "App:   "), (7, "", "/Applications/Paperboat.app"), (34, "d", "  1.6 GB"))
    rows[16] = line((0, "d", "Also:  "), (7, "", "~/Library/Application Support/Paperboat"), (46, "d", "  488.2 MB"))
    rows[17] = line((0, "d", "Also:  "), (7, "", "~/Library/Caches/app.paperboat"), (37, "d", "  38.0 MB"))
    rows[18] = line((0, "d", "Also:  "), (7, "", "~/Library/Preferences/app.paperboat.plist"), (48, "d", "  12.0 KB"))
    rows[22] = plain("d", " Select apps with space, then press enter. Nothing goes before you choose how.")
    rows[23] = keys(("space", "select"), ("enter", "remove"), ("q", "back"))
    return screen(rows)


def diy(os):
    if os == "mac":
        folders = [
            ("Projects/", False, 48.2), ("Library/", True, 41.7), ("Movies/", True, 22.9), ("Downloads/", False, 14.3),
            ("Documents/", True, 9.8), (".cargo/", False, 6.1), ("Pictures/", True, 4.4), (".npm/", False, 2.6),
        ]
    else:  # risky as src/platform/windows/mod.rs zone() says
        folders = [
            ("Projects/", False, 48.2), ("AppData/", True, 39.5), ("Videos/", True, 22.9), ("Downloads/", False, 14.3),
            ("Documents/", True, 9.8), (".cargo/", True, 6.1), ("scoop/", False, 5.2), ("Pictures/", True, 4.4),
        ]
    files = OS[os]["files"]
    home = "~" + OS[os]["sep"]
    rows = {0: header_mode("  ·  Do it yourself: you decide what goes"),
            2: line((0, "b", f" {home}"), (1 + len(home), "d", "  151.3 GB"))}
    top = folders[0][2]
    for n, (name, risky, gb) in enumerate(folders):
        on = n == 0
        bar = "█" * max(1, int(16 * gb / top))
        rows[4 + n] = line((0, "", "› " if on else "  "), (2, "d", "○"), (4, "y", "⚠︎ " if risky else "  "), (6, "b", name),
                           (72, "c", bar), ("R", "", f"{gb:.1f} GB"), hl=on)
    rows[16] = rule("Projects")
    rows[17] = plain("d", "Nothing here looks risky, but only you know if you still need it.")
    rows[18] = plain("d", f"→ opens it to see what is inside · o shows it in {files}")
    rows[22] = plain("d", " Mark what you want gone with space. Nothing goes before you choose how.")
    rows[23] = keys(("space", "mark"), ("→ ←", "in/out"), ("d", "done"), ("o", files), ("q", "back"))
    return screen(rows)


# ---- the intro --------------------------------------------------------------------------------
# The pleco's three faces come from src/logo.rs, so the site and the binary never drift apart.

QUAD = " ▘▝▀▖▌▞▛▗▚▐▜▄▙▟█"
TAGLINE = "eats the junk off your disk"


def faces():
    src = LOGO.read_text()
    out = {}
    for name in ("OPEN", "HALF", "SHUT"):
        body = re.search(rf"const {name}: Face = \[(.*?)\];", src, re.S)
        if not body:
            raise SystemExit(f"src/logo.rs has no {name} face")
        out[name.lower()] = re.findall(r'\("(.*?)", "(.*?)"\)', body.group(1))
    return out


# the colour letters of logo.rs; "." is the terminal's own background and is left empty
INK = {"c": "#f4ebdd", "o": "#f25a2c", "d": "#b8401c"}


def face_paths(rows):
    """Coloured quadrant cells to one SVG path per colour. A cell is 2 units wide and 4 tall (each
    quadrant 1 by 2), so the 40 by 20 cell face is a square 80 by 80 viewBox, whatever the font."""
    d = {k: [] for k in INK}
    for r, (glyphs, colours) in enumerate(rows):
        for half in (0, 1):
            px = []
            for c, ch in enumerate(glyphs):
                fg, bg = colours[2 * c], colours[2 * c + 1]
                bits = QUAD.index(ch)
                px += [fg if bits >> (2 * half + side) & 1 else bg for side in (0, 1)]
            x = 0
            while x < len(px):
                start, k = x, px[x]
                while x < len(px) and px[x] == k:
                    x += 1
                if k in d:
                    d[k].append(f"M{start} {4 * r + 2 * half}h{x - start}v2h-{x - start}z")
    return "".join(f'<path fill="{INK[k]}" d="{"".join(v)}"/>' for k, v in d.items() if v)


def intro():
    """At 100x24 the name sits beside the face, as pureko draws it on a short terminal."""
    x = (W - 40 - 3 - len(TAGLINE)) // 2
    rows = {
        11: line((x + 43, "ko name", " pureko "), (x + 51, "o name", " プレコ")),
        12: line((x + 43, "d name", TAGLINE)),
    }
    paths = "".join(f'<g class="m-{k}">{face_paths(v)}</g>' for k, v in faces().items())
    svg = (f'<svg class="face" viewBox="0 0 80 80" shape-rendering="crispEdges" '
           f'aria-hidden="true" data-m="shut">{paths}</svg>')
    return svg, screen(rows)


# ---- to HTML ----------------------------------------------------------------------------------

def cells(text):
    """Escapes text and boxes every non-ASCII character to one or two columns, so the grid holds
    whatever font ends up drawing the symbol."""
    out = []
    for c in text:
        if c == "︎":
            out[-1] = out[-1].replace("</i>", "︎</i>")
        elif ord(c) < 128:
            out.append(html.escape(c))
        else:
            out.append(f'<i class="w">{c}</i>' if width(c) == 2 else f"<i>{c}</i>")
    return "".join(out)


def render_line(row):
    inner = ""
    col = 0
    for style, text, _ in row["runs"]:
        body = cells(text)
        inner += f'<span class="{style}">{body}</span>' if style else body
        col += width(text)
    if "field" in row:
        name, text, size = row["field"]
        inner += " " * (W - size - col)
        inner += f'<span class="b" data-scan="{name}">{cells(text.rjust(size))}</span>'
    cls = "l hl" if row.get("hl") else "l"
    go = f' data-go="{row["go"]}"' if "go" in row else ""
    return f'<span class="{cls}"{go}>{inner}</span>'


def frames(os):
    out = [(f"menu-{n}", menu(os, n)) for n in range(len(entries(os)))]
    out += [("dev", dev(os)), ("junk", junk(os))]
    if OS[os]["apps"]:
        out.append(("uninstall", uninstall()))
    return out + [("diy", diy(os))]


FRAMES = [(os, name, rows) for os in OS for name, rows in frames(os)]


def build():
    svg, rows = intro()
    blocks = [f'<pre class="frame intro" data-frame="intro" hidden>{svg}' + "".join(render_line(r) for r in rows) + "</pre>"]
    for os, name, rows in FRAMES:  # without the script, the Mac's menu shows
        hidden = "" if (os, name) == ("mac", "menu-0") else " hidden"
        blocks.append(f'<pre class="frame" data-os="{os}" data-frame="{name}"{hidden}>'
                      + "".join(render_line(r) for r in rows) + "</pre>")
    return "\n".join(blocks)


if __name__ == "__main__":
    page = INDEX.read_text()
    new, n = re.subn(r"(<!-- demo:start -->\n).*?(<!-- demo:end -->)", lambda m: m.group(1) + build() + "\n" + m.group(2), page, flags=re.S)
    if n != 1:
        raise SystemExit("index.html needs one <!-- demo:start --> ... <!-- demo:end --> block")
    INDEX.write_text(new)
    print(f"{len(FRAMES)} screens written to {INDEX}")
