#!/usr/bin/env python3
"""Writes the expected output of the pages in this directory with headless Chrome.

Usage: CHROME=/path/to/chrome python3 crates/gloria-ref/tests/chrome/chrome.py [NAME.html ...]

Each page has a script that writes lines of text (`lib.js`). `NAME.txt` has the lines of Chrome, and
`chrome_pages.rs` compares the lines of Gloria with them.

`anchor-2.html`, `cookie-store.html`, `metrics.html`, `navigation.html`, `reporting.html`, and `trusted-types.html` need real frames or real time, and this script has a virtual time:
open the page in Chrome and copy its lines. Headless Chrome loads each `loading="lazy"` element at once, so `lazy.html` needs
a window of Chrome too.
"""
import functools, glob, html, http.server, os, re, subprocess, sys, tempfile, threading

HERE = os.path.dirname(os.path.abspath(__file__))
CHROME = os.environ.get('CHROME', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome')

# The pages that need an HTTP URL. `HTTP` of `chrome_pages.rs` has the same names.
HTTP = ['cookie-store', 'lazy', 'navigation', 'reporting', 'trusted-types']


class Files(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def lines_of(page, port):
    name = os.path.basename(page)
    url = f'http://localhost:{port}/tests/chrome/{name}' if name[:-5] in HTTP else 'file://' + page
    # The frame of the window takes 87 px: the viewport is 800 by 600, as in `chrome_pages.rs`.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        dom = subprocess.run([CHROME, '--headless', '--disable-gpu', '--no-first-run', '--allow-file-access-from-files',
                              '--user-data-dir=' + profile, '--window-size=800,687', '--virtual-time-budget=5000',
                              '--dump-dom', url], capture_output=True, text=True, timeout=120).stdout
    found = re.search(r'<pre id="out">(.*?)</pre>', dom, re.S)
    return html.unescape(found[1]) if found else 'no output: ' + dom[:500]


def main():
    pages = [p for p in sorted(glob.glob(os.path.join(HERE, '*.html'))) if not p.endswith(('anchor-2.html', 'cookie-store.html', 'lazy.html', 'metrics.html', 'navigation.html', 'reporting.html', 'trusted-types.html'))]
    server = http.server.ThreadingHTTPServer(('localhost', 0), functools.partial(Files, directory=os.path.dirname(os.path.dirname(HERE))))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    for page in sys.argv[1:] or pages:
        page = os.path.abspath(page)
        with open(page[:-5] + '.txt', 'w') as f:
            f.write(lines_of(page, server.server_port) + '\n')


if __name__ == '__main__':
    main()
