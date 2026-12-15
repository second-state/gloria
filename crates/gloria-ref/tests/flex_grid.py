#!/usr/bin/env python3
"""Writes the expected rectangles of flex_grid_cases.txt with headless Chrome.

Usage: CHROME=/path/to/chrome python3 crates/gloria-ref/tests/flex_grid.py

The file has two lines for each case: the HTML of the case, and `= ` with the border boxes of its elements in
document order (x, y, width, height, relative to the container). `flex_grid.rs` compares Gloria with them.
To add a case, add its HTML line and run this script. `IMGwxh` is an image of the size w by h.
"""
import base64, html, json, os, re, subprocess, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CASES = os.path.join(HERE, 'flex_grid_cases.txt')
CHROME = os.environ.get('CHROME', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome')


def main():
    lines = open(CASES).read().splitlines()
    cases = [l for l in lines if l.startswith('<')]
    rust = open(os.path.join(HERE, 'flex_grid.rs')).read()
    # The style, the image, and the measurement of the test.
    style = re.search(r'const STYLE: &str = "(.*?)";', rust, re.S)[1].replace('\\\n', '')
    image = re.search(r'const IMAGE: &str = "(.*?)";', rust)[1]
    measure = re.search(r'const MEASURE: &str = "(.*?)";', rust, re.S)[1]
    font = base64.b64encode(open(os.path.join(HERE, '../pages/blocks.ttf'), 'rb').read()).decode()
    expand = lambda s: re.sub(r'IMG(\d+)x(\d+)', lambda m: image.replace('WW', m[1]).replace('HH', m[2]), s)
    body = ''.join('<div class=case>%s</div>' % expand(c) for c in cases)
    with tempfile.TemporaryDirectory() as tmp:
        page = os.path.join(tmp, 'page.html')
        with open(page, 'w') as f:
            f.write('<!doctype html><meta charset=utf-8><style>%s</style>%s<script>document.fonts.load("10px blocks").then(() => {'
                    'const t = %s; document.body.innerHTML = ""; document.body.textContent = "[[" + t + "]]"; });</script>'
                    % (style.replace('blocks.ttf', 'data:font/ttf;base64,' + font), body, measure))
        out = subprocess.run([CHROME, '--headless', '--disable-gpu', '--no-first-run', '--user-data-dir=' + os.path.join(tmp, 'profile'),
                              '--window-size=800,600', '--virtual-time-budget=5000', '--dump-dom', 'file://' + page],
                             capture_output=True, text=True, timeout=120).stdout
    results = html.unescape(re.search(r'\[\[(.*?)\]\]', out, re.S)[1]).split('|')
    assert len(results) == len(cases), (len(results), len(cases))
    with open(CASES, 'w') as f:
        for case, result in zip(cases, results):
            f.write('%s\n= %s\n' % (case, result))


main()
