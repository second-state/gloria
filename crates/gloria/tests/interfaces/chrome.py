#!/usr/bin/env python3
"""Writes the survey of `survey.js` in headless Chrome to `chrome.txt`.

Usage: chrome.py [DIRECTORY]. With a directory, it gets the full text of each survey too. The pages come from a server of this script on 127.0.0.1, and they post their lines to that
server. The script uses no other network. `http://localhost` is a secure context, and `http://plain.test` is not.

`chrome.txt` is short: an interface that `accepted.txt` names as missing has only its name (the line `(names)`), and
the surveys `worker` and `plain` have only the lines that differ from the lines of `page` (`(same)` has the other names).
To implement a missing interface, remove its name from `accepted.txt` and run this script.
"""
import http.server
import pathlib
import subprocess
import sys
import tempfile
import threading

CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
HERE = pathlib.Path(__file__).parent
WORKER = "survey.js"
PAGE = """<!doctype html><meta charset=utf-8><body><script src=/survey.js></script><script>
onload = async () => {
    const post = (name, body) => fetch('/' + name, { method: 'POST', body });
    if (!isSecureContext) {
        await post('plain', surveyInterfaces());
        await post('end', '');
        return;
    }
    await post('page', surveyInterfaces());
    await post('elements', surveyElements());
    const worker = new Worker('/worker.js');
    worker.onmessage = async (e) => { await post('worker', e.data); location = 'http://plain.test:' + location.port + '/'; };
};
</script>"""
found = {}
ready = threading.Event()


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        survey = (HERE / "survey.js").read_text()
        files = {"/": ("text/html", PAGE), "/survey.js": ("text/javascript", survey),
                 "/worker.js": ("text/javascript", survey + "\npostMessage(surveyInterfaces());")}
        kind, text = files.get(self.path, ("text/plain", ""))
        self.send_response(200 if self.path in files else 404)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(text.encode())))
        self.end_headers()
        self.wfile.write(text.encode())

    def do_POST(self):
        found[self.path[1:]] = self.rfile.read(int(self.headers["Content-Length"])).decode()
        self.send_response(204)
        self.end_headers()
        if self.path == "/end":
            ready.set()

    def log_message(self, *args):
        pass


def short():
    """The text of `chrome.txt`."""
    accepted = (HERE / "accepted.txt").read_text().split("\n")
    missing = [n for line in accepted if line.startswith("missing ") for n in line.split()[1:]]
    out, page = [], {}
    for survey in ("page", "worker", "plain", "elements"):
        out.append(f"[{survey}]")
        names, same = [], []
        for line in found[survey].split("\n"):
            name = line.split(" |")[0].replace(" ", "-") if line.startswith("(") else line.split(" ")[0]
            if survey != "elements" and any(name == m or m.endswith("*") and name.startswith(m[:-1]) for m in missing):
                names.append(name)
            elif survey in ("worker", "plain") and page.get(name) == line:
                same.append(name)
            else:
                out.append(line)
                if survey == "page":
                    page[name] = line
        out += [f"({key}) | {' '.join(list)}" for key, list in (("names", names), ("same", same)) if list]
    return "\n".join(out) + "\n"


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://localhost:{server.server_port}/"
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        args = [CHROME, "--headless", "--disable-gpu", "--no-first-run", f"--user-data-dir={profile}",
                "--host-resolver-rules=MAP plain.test 127.0.0.1", url]
        chrome = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ok = ready.wait(90)
        chrome.terminate()
        chrome.wait(10)
    if not ok:
        sys.exit(f"the survey did not end; it has {sorted(found)}")
    if len(sys.argv) > 1:
        for name in found:
            (pathlib.Path(sys.argv[1]) / f"{name}.txt").write_text(found[name] + "\n")
    (HERE / "chrome.txt").write_text(short())


if __name__ == "__main__":
    main()
