#!/usr/bin/env python3
"""Writes the expected output of the pages in this directory with headless Chrome.

Usage: CHROME=/path/to/chrome python3 crates/gloria-ref/tests/chrome/chrome.py [NAME.html ...]

Each page has a script that writes lines of text (`lib.js`). `NAME.txt` has the lines of Chrome, and
`chrome_pages.rs` compares the lines of Gloria with them.

`anchor-2.html` waits for real frames, and the virtual time of this script gives it none: open the page in Chrome and
copy its lines.
"""
import glob, html, os, re, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CHROME = os.environ.get('CHROME', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome')


def lines_of(page):
    # The frame of the window takes 87 px: the viewport is 800 by 600, as in `chrome_pages.rs`.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        dom = subprocess.run([CHROME, '--headless', '--disable-gpu', '--no-first-run', '--allow-file-access-from-files',
                              '--user-data-dir=' + profile, '--window-size=800,687', '--virtual-time-budget=5000',
                              '--dump-dom', 'file://' + page], capture_output=True, text=True, timeout=120).stdout
    found = re.search(r'<pre id="out">(.*?)</pre>', dom, re.S)
    return html.unescape(found[1]) if found else 'no output: ' + dom[:500]


def main():
    pages = [p for p in sorted(glob.glob(os.path.join(HERE, '*.html'))) if not p.endswith('anchor-2.html')]
    for page in sys.argv[1:] or pages:
        page = os.path.abspath(page)
        with open(page[:-5] + '.txt', 'w') as f:
            f.write(lines_of(page) + '\n')


if __name__ == '__main__':
    main()
