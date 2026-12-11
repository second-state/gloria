#!/usr/bin/env python3
"""Saves a web page and its subresources for the acceptance run.

    scripts/save-page.py NAME URL [--store DIR] [--rounds N] [--gloria-ref FILE] [--more]

The page goes into DIR/NAME/: `manifest.tsv` and the bodies of the responses in `files/`.
`crates/gloria-ref/src/replay.rs` gives the format of the manifest.

The script finds the subresources in the HTML and in the style sheets. A script of the page can ask for more
files. Thus, with `--rounds N`, the script loads the saved page in `gloria-ref --replay` N times and downloads
each GET request that the manifest does not have. `--more` keeps a page that the store has and only does these
rounds: use it after a change of the engine, because a script that runs further asks for more files.

The script uses only the standard library and `curl`. It sends no cookies and no credentials, and it sends only
GET requests. The downloaded files are data: the script does not run them. Do not commit them.
"""

import argparse
import concurrent.futures
import html.parser
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.parse

USER_AGENT = (
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)
MAX_FILES = 600
MAX_BYTES = 20 * 1024 * 1024
DEFAULT_STORE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "acceptance-pages")

EXTENSIONS = {
    "text/html": ".html", "text/css": ".css", "text/javascript": ".js", "application/javascript": ".js",
    "application/x-javascript": ".js", "application/json": ".json", "image/png": ".png", "image/jpeg": ".jpg",
    "image/gif": ".gif", "image/webp": ".webp", "image/svg+xml": ".svg", "image/x-icon": ".ico",
    "image/vnd.microsoft.icon": ".ico", "font/woff2": ".woff2", "font/woff": ".woff", "image/avif": ".avif",
}


def clean(field):
    """A field of the manifest has no tab and no line break."""
    return re.sub(r"[\t\r\n]", " ", field)


class Store:
    def __init__(self, directory):
        self.directory = directory
        self.entries = {}  # URL -> (file, status, content type, final URL)
        self.page_url = None
        # The replay starts its clock at this time, so that it makes the same URLs in each run.
        self.time = int(time.time())
        os.makedirs(os.path.join(directory, "files"), exist_ok=True)

    def read(self):
        path = os.path.join(self.directory, "manifest.tsv")
        with open(path, encoding="utf-8") as manifest:
            for line in manifest:
                fields = line.rstrip("\n").split("\t")
                if fields[0] == "page":
                    self.page_url = fields[1]
                elif fields[0] == "time":
                    self.time = int(fields[1])
                elif fields[0] == "url":
                    self.entries[fields[1]] = tuple(fields[2:6])

    def write(self):
        path = os.path.join(self.directory, "manifest.tsv")
        with open(path, "w", encoding="utf-8") as manifest:
            manifest.write("# A page that scripts/save-page.py saved. Do not commit this directory.\n")
            manifest.write("page\t%s\n" % self.page_url)
            manifest.write("time\t%d\n" % self.time)
            for url, entry in self.entries.items():
                manifest.write("url\t%s\t%s\n" % (url, "\t".join(entry)))

    def fetch(self, url):
        """Downloads one URL. Returns (file, status, content type, final URL); the status is "0" for no response."""
        temporary = os.path.join(self.directory, "files", "tmp-%d-%d" % (os.getpid(), abs(hash(url))))
        command = [
            "curl", "--silent", "--show-error", "--location", "--compressed", "--max-redirs", "8",
            "--max-time", "40", "--max-filesize", str(MAX_BYTES), "--proto", "=http,https",
            "--user-agent", USER_AGENT, "--header", "Accept-Language: zh-CN,zh;q=0.9,en;q=0.8",
            "--output", temporary, "--write-out", "%{http_code}\t%{content_type}\t%{url_effective}", "--", url,
        ]
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=60)
        except subprocess.TimeoutExpired:
            result = None
        fields = result.stdout.split("\t") if result else []
        if result is None or result.returncode != 0 or len(fields) != 3 or not os.path.exists(temporary):
            if os.path.exists(temporary):
                os.remove(temporary)
            return ("-", "0", "", url)
        status, content_type, final_url = fields
        return (temporary, status, clean(content_type), clean(final_url) or url)

    def add(self, urls):
        """Downloads the URLs that the manifest does not have. Returns the new URLs."""
        new = []
        for url in urls:
            url = url.split("#")[0]
            if url.startswith(("http://", "https://")) and url not in self.entries and url not in new and not re.search(r"[\t\r\n ]", url):
                new.append(url)
        new = new[: max(0, MAX_FILES - len(self.entries))]
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            results = list(pool.map(self.fetch, new))
        for url, (temporary, status, content_type, final_url) in zip(new, results):
            file = "-"
            if temporary != "-":
                mime = content_type.split(";")[0].strip().lower()
                extension = EXTENSIONS.get(mime, ".bin")
                file = "files/%04d%s" % (len(self.entries), extension)
                os.replace(temporary, os.path.join(self.directory, file))
            self.entries[url] = (file, status, content_type, final_url)
        return new

    def body(self, url):
        file = self.entries[url][0]
        if file == "-":
            return b""
        with open(os.path.join(self.directory, file), "rb") as body:
            return body.read()


class Links(html.parser.HTMLParser):
    """Collects the URLs of the subresources of a document."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.urls = []
        self.styles = []
        self.base = None
        self.in_style = False

    def handle_starttag(self, tag, attributes):
        a = {name: value or "" for name, value in attributes}
        if tag == "base" and a.get("href") and self.base is None:
            self.base = a["href"]
        elif tag == "link":
            rel = a.get("rel", "").lower().split()
            wanted = "stylesheet" in rel or "icon" in rel or "modulepreload" in rel
            if "preload" in rel and a.get("as", "").lower() in ("script", "style", "font", "image"):
                wanted = True
            if wanted and a.get("href"):
                self.urls.append(a["href"])
        elif tag in ("script", "img", "input", "source", "embed") and a.get("src"):
            self.urls.append(a["src"])
        if tag in ("img", "source") and a.get("srcset"):
            for candidate in a["srcset"].split(","):
                parts = candidate.split()
                if parts:
                    self.urls.append(parts[0])
        if tag == "video" and a.get("poster"):
            self.urls.append(a["poster"])
        if a.get("style"):
            self.styles.append(a["style"])
        self.in_style = tag == "style"

    def handle_endtag(self, tag):
        self.in_style = False

    def handle_data(self, data):
        if self.in_style:
            self.styles.append(data)


def css_urls(text):
    urls = re.findall(r"url\(\s*['\"]?([^'\")\s]+)['\"]?\s*\)", text)
    urls += re.findall(r"@import\s+['\"]([^'\"]+)['\"]", text)
    return [u for u in urls if not u.startswith(("data:", "#", "about:", "blob:"))]


def decode(body):
    return body.decode("utf-8", errors="replace")


def save(store, url):
    store.add([url])
    file, status, content_type, final_url = store.entries[url]
    if status == "0":
        return "the fetch failed"
    store.page_url = final_url
    if final_url != url:
        store.entries[final_url] = (file, status, content_type, final_url)
    links = Links()
    try:
        links.feed(decode(store.body(url)))
    except Exception as error:  # The parser of the standard library can fail on a bad document.
        print("  the link parser stopped: %s" % error)
    base = urllib.parse.urljoin(final_url, links.base) if links.base else final_url
    found = [urllib.parse.urljoin(base, u.strip()) for u in links.urls]
    for style in links.styles:
        found += [urllib.parse.urljoin(base, u) for u in css_urls(style)]
    pending = store.add(found)
    # Style sheets name more files: imports, images, and fonts.
    for _ in range(4):
        found = []
        for sheet in pending:
            entry = store.entries[sheet]
            if entry[2].lower().startswith("text/css"):
                found += [urllib.parse.urljoin(entry[3], u) for u in css_urls(decode(store.body(sheet)))]
        pending = store.add(found)
        if not pending:
            break
    return None if status.startswith("2") else "the status of the document is %s" % status


def replay_missing(store, gloria_ref):
    """Loads the saved page in gloria-ref and returns the GET requests that the manifest does not have."""
    missing = []
    for width in ("480", "1280"):
        command = [gloria_ref, "--replay", store.directory, "--width", width, "--height", "800",
                   "--settle", "3000", "--time-limit", "60", "--events"]
        try:
            result = subprocess.run(command, capture_output=True, timeout=120)
        except subprocess.TimeoutExpired as error:
            result = error
        for line in decode(result.stdout or b"").splitlines():
            fields = line.split("\t")
            if fields[0] == "@missing" and len(fields) == 3 and fields[1] == "GET":
                missing.append(fields[2])
    return missing


def main():
    parser = argparse.ArgumentParser(description="Saves a web page and its subresources for the acceptance run.")
    parser.add_argument("name")
    parser.add_argument("url")
    parser.add_argument("--store", default=DEFAULT_STORE)
    parser.add_argument("--rounds", type=int, default=0, help="the number of replays that look for more requests")
    parser.add_argument("--gloria-ref", default="target/release/gloria-ref")
    parser.add_argument("--more", action="store_true", help="keep the saved page and only look for more requests")
    arguments = parser.parse_args()
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", arguments.name):
        sys.exit("the name has only lower-case letters, digits, and `-`")
    directory = os.path.join(arguments.store, arguments.name)
    saved = os.path.exists(os.path.join(directory, "manifest.tsv"))
    if saved and not arguments.more:
        shutil.rmtree(directory)
    store = Store(directory)
    if saved and arguments.more:
        store.read()
    else:
        problem = save(store, arguments.url)
        store.write()
        if problem:
            print("%s: %s" % (arguments.name, problem))
            sys.exit(1)
    for _ in range(arguments.rounds):
        new = store.add(replay_missing(store, arguments.gloria_ref))
        store.write()
        if not new:
            break
    failed = sum(1 for entry in store.entries.values() if entry[1] == "0")
    print("%s: %d URLs, %d without a response, page %s" % (arguments.name, len(store.entries), failed, store.page_url))


if __name__ == "__main__":
    main()
