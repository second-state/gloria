#!/usr/bin/env python3
"""Runs the cases of `cases.js` in headless Chrome and prints the lines for `cases.txt`.

Usage: chrome.py [case ...]. The page comes from a server of this script on 127.0.0.1, and it posts its lines
to that server. The script uses no other network.
"""
import http.server
import pathlib
import subprocess
import sys
import tempfile
import threading

CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
HERE = pathlib.Path(__file__).parent
RUN = (
    "(async () => { let text = ''; for (const name of Object.keys(cases)) text += await runCase(name); "
    "await fetch('/lines', { method: 'POST', body: text }); })();"
)
lines = []
ready = threading.Event()


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        code = "\n".join((HERE / name).read_text() for name in ("cases.js", "driver.js")) + RUN
        body = f"<!doctype html><meta charset=utf-8><script>{code}</script>".encode()
        self.send_response(200 if self.path == "/" else 404)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        lines.append(self.rfile.read(int(self.headers["Content-Length"])).decode())
        self.send_response(204)
        self.end_headers()
        ready.set()

    def log_message(self, *args):
        pass


def main():
    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}/"
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        args = [CHROME, "--headless", "--disable-gpu", "--no-first-run", f"--user-data-dir={profile}", url]
        chrome = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ok = ready.wait(90)
        chrome.terminate()
        chrome.wait(10)
    if not ok:
        sys.exit("the cases did not end")
    for part in lines[0].split("## ")[1:]:
        if len(sys.argv) < 2 or part.split("\n")[0] in sys.argv[1:]:
            print("## " + part, end="")


main()
