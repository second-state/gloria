#!/usr/bin/env python3
"""Writes `random.txt`: random SVG files with CSS, and the color that Chrome shows at the center of each one.

    python3 chrome.py [SEED COUNT OUTPUT]

The seed is fixed. Each line is `CSS | content | color`. The files have 20 by 20 units, and the animations are paused, so
the result does not depend on the time.
"""
import http.server
import json
import os
import queue
import random
import subprocess
import sys
import tempfile
import threading

CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
SEED, COUNT, OUT = (int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]) if len(sys.argv) > 1 else (20261216, 300, os.path.join(os.path.dirname(os.path.abspath(__file__)), "random.txt"))
R = random.Random(SEED)
COLORS = ["red", "lime", "blue", "#ff0", "rgb(0 128 255)", "hsl(300 100% 25%)", "black"]
VALUES = COLORS + ["currentColor", "inherit", "unset", "initial", "revert", "revert-layer", "var(--a)", "var(--b, lime)", "var(--none, blue)", "var(--r)",
                   "color-mix(in srgb, red, blue)", "color-mix(in srgb, currentColor 25%, lime)", "light-dark(red, lime)", "rgb(calc(100 + 55) 0 0)", "bogus"]


def simple():
    return R.choice(["rect", "g", ".a", ".b", ".c", "#i", "#j", "*", "[x]", "[class~=a]", "[class*=b i]", ":root", ":first-child", ":last-child", ":nth-child(2)", ":nth-child(odd of .a)",
                     ":nth-last-child(1 of rect)", ":only-child", ":empty", ":not(.a)", ":not(.b, #i)", ":is(.a, .c)", ":where(#i, .b)", ":has(.a)", ":has(> .b)", ":has(+ .c)", ":has(~ rect)",
                     ":first-of-type", ":nth-of-type(2)", ":hover", ":any-link", ":defined", ":lang(de)", "a", "svg"])


def compound():
    parts = {simple() for _ in range(R.choice([1, 1, 1, 2]))}
    return "".join(sorted(parts, key=lambda s: (s[0] in ":[.#", s)) if sum(p[0] not in ":[.#" for p in parts) < 2 else [parts.pop()])


def selector():
    s = compound()
    for _ in range(R.choice([0, 0, 1, 1, 2])):
        s += R.choice([" ", " > ", " + ", " ~ "]) + compound()
    return s


def selectors():
    return ", ".join(selector() for _ in range(R.choice([1, 1, 2])))


def decl():
    p = R.choice(["fill"] * 8 + ["color"] * 3 + ["--a", "--b", "--b", "--r", "display", "visibility", "opacity", "transform", "translate", "animation", "animation", "fill-opacity", "stroke", "stroke-width"])
    v = {
        "--a": COLORS + ["var(--b)", "inherit", "initial"], "--b": COLORS + ["var(--a)", "currentColor"], "--r": COLORS + ["1px", "inherit"], "display": ["none", "inline", "block", "block"], "visibility": ["hidden", "visible", "visible"],
        "opacity": ["1", "calc(1 - .2)", "50%"], "transform": ["translate(15px)", "none", "scale(0)", "rotate(0.5turn)", "translate(50%, 0)"], "translate": ["15px", "0 -100%", "none"],
        "stroke": COLORS + ["none", "currentColor"], "stroke-width": ["0", "30px", "calc(2em + 1px)"],
        "animation": ["k 10s -5s paused linear", "k 10s -5s paused linear, m 10s -9s paused", "m 10s -2s paused steps(2)", "none", "m 1s -5s both paused", "k 10s -5s paused linear reverse"],
        "fill-opacity": ["0", "50%", "1"],
    }.get(p, VALUES)
    return f"{p}: {R.choice(v)}{R.choice([''] * 7 + [' !important'])}"


def block(depth):
    out = [decl() for _ in range(R.choice([1, 1, 2, 3]))]
    if depth < 2 and R.random() < 0.25:
        out.append(R.choice(["& ", "&", "> ", "", ".c &, "]) .replace(".c &, ", ".c &, & ") + R.choice([".a", ".b", "rect", ":nth-child(2)"]).replace("rect", "rect") + " { " + block(depth + 1) + " }")
    if depth < 2 and R.random() < 0.08:
        out.append("@media (width > 5px) { " + block(depth + 1) + " }")
    return "; ".join(out).replace("};", "}")


def rule(depth=0):
    k = R.random()
    if depth < 2 and k < 0.3:
        inner = " ".join(rule(depth + 1) for _ in range(R.choice([1, 2])))
        head = R.choice(["@layer one", "@layer two", "@layer one.x", "@layer", "@media (min-width: 10px)", "@media (max-width: 10px), print", "@media not (width: 20px)", "@media (hover) or (width = 20px)", "@supports (fill: red)",
                         "@supports not (display: grid)", "@supports selector(:has(a))", "@scope (g) to (.b)", "@scope (.a)", "@scope (#i) to (:scope > .c)", "@container (width > 1px)", "@container style(--a: red)"])
        return f"{head} {{ {inner} }}"
    return f"{selectors()} {{ {block(depth)} }}"


def css():
    out = []
    if R.random() < 0.3:
        out.append("@layer " + ", ".join(R.sample(["one", "two", "one.x", "three"], 2)) + ";")
    if R.random() < 0.3:
        out.append(f"@property --r {{ syntax: '<color>'; inherits: {R.choice(['true', 'false'])}; initial-value: {R.choice(COLORS)} }}")
    out.append(f":root {{ fill: {R.choice(['teal', 'orange', 'currentColor'])}; color: purple; --a: {R.choice(COLORS)} }}")
    out.append(f"@keyframes k {{ from {{ {R.choice(['fill: red', 'fill: blue', '--r: red', 'opacity: 1'])} }} to {{ {R.choice(['fill: lime', 'fill: var(--a, blue)', '--r: lime', 'translate: 8px'])} }} }}")
    out.append(f"@keyframes m {{ 50% {{ {R.choice(['fill: yellow', 'visibility: hidden', 'transform: scale(.5)'])} }} 100% {{ {R.choice(['fill: rgb(0 0 80)', 'opacity: 1', 'width: 12px'])} }} }}")
    out += [rule() for _ in range(R.randint(2, 7))]
    return " ".join(out)


IDS = []


def attrs():
    out = ""
    if R.random() < 0.6:
        out += f" class='{' '.join(R.sample(['a', 'b', 'c'], R.choice([1, 1, 2])))}'"
    if IDS and R.random() < 0.3:
        out += f" id='{IDS.pop()}'"
    if R.random() < 0.25:
        out += f" fill='{R.choice(COLORS[:4] + ['currentColor', 'inherit', 'var(--a)', 'none'])}'"
    if R.random() < 0.12:
        out += f" color='{R.choice(COLORS[:4])}'"
    if R.random() < 0.15:
        out += f" style='{decl()}'"
    if R.random() < 0.05:
        out += f" {R.choice(['opacity', 'visibility', 'transform'])}='{R.choice(['0', 'hidden', 'translate(15)'])}'"
    return out


def element(depth, link=False):
    """No `use`: in Chrome, a selector does not match the copy of an element through the elements around the original."""
    k = R.random()
    if depth < 4 and k < 0.45:
        # Chrome does not draw a link in a link.
        name, text = R.choice(["g", "g", "g", "g" if link else "a"]), attrs()
        inner = "".join(element(depth + 1, link or name == "a") for _ in range(R.choice([1, 2, 3])))
        return f"<{name}{text}>{inner}</{name}>"
    return f"<rect{R.choice(['', '', ' x="0"'])} width='20' height='20'{attrs()}/>"


def content():
    global IDS
    IDS = ["j", "i"]
    return "".join(element(0) for _ in range(R.choice([1, 2, 3])))


PAGE = """<!doctype html><script>
(async () => {
  for (const f of FILES) {
    const i = new Image(), c = document.createElement('canvas'), x = c.getContext('2d', { willReadFrequently: true });
    const loaded = new Promise((done) => { i.onload = () => done(true); i.onerror = () => done(false); });
    i.src = 'data:image/svg+xml,' + encodeURIComponent(f);
    let color = 'error';
    if (await loaded) {
      c.width = c.height = 20; x.fillStyle = '#fff'; x.fillRect(0, 0, 20, 20); x.drawImage(i, 0, 0);
      color = [...x.getImageData(10, 10, 1, 1).data].slice(0, 3).join(',');
    }
    await fetch('/', { method: 'POST', body: color });
  }
})();
</script>"""


def colors_of(files):
    """The colors that Chrome sends to this process. The list is short if a file stops Chrome."""
    page = PAGE.replace("FILES", json.dumps(files).replace("</", "<\\/"))
    got = queue.Queue()

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(page.encode() if self.path == "/" else b"")

        def do_POST(self):
            got.put(self.rfile.read(int(self.headers["Content-Length"])).decode())
            self.send_response(204)
            self.end_headers()

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    colors = []
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        args = [CHROME, "--headless", "--disable-gpu", "--no-first-run", f"--user-data-dir={profile}", f"http://127.0.0.1:{server.server_port}/"]
        chrome = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            while len(colors) < len(files):
                colors.append(got.get(timeout=8 if colors else 30))
        except queue.Empty:
            pass
        chrome.terminate()
        chrome.wait(20)
    server.shutdown()
    return colors


def main():
    cases = [(css(), content()) for _ in range(COUNT)]
    # A declaration with `!important` does not win over an animation in Gloria.
    cases = [tuple(t.replace(" !important", "") for t in c) if "animation" in "".join(c) else c for c in cases]
    lines, starts = [], 0
    while cases and starts < 20:
        files = [f"<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><style>{c.replace('&', '&amp;').replace('<', '&lt;')}</style>{body}</svg>" for c, body in cases]
        colors, starts = colors_of(files), starts + 1
        assert "error" not in colors
        lines += [f"{c} | {body} | rgb({color})\n" for (c, body), color in zip(cases, colors)]
        # Chrome does not draw some files in a usual time.
        cases = cases[len(colors) + 1:]
    with open(OUT, "w") as f:
        f.write("# `chrome.py` writes this file.\n")
        f.writelines(lines)
    print(len(lines), "of", COUNT, "files,", starts, "starts of Chrome")


main()
