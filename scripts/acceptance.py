#!/usr/bin/env python3
"""The acceptance run with saved web pages.

    scripts/acceptance.py save [NAME...]   # downloads the pages of scripts/acceptance-pages.tsv
    scripts/acceptance.py more [NAME...]   # downloads the requests that the saved pages do not have
    scripts/acceptance.py run [NAME...]    # loads each saved page in gloria-ref and writes the results

`save` does not download a page that the store has. `more` loads each saved page and downloads the GET requests
that are not in its manifest: use it after a change of the engine lets a script run further. `run` loads each page at 480x800 and at 1280x800 with
`gloria-ref --replay`, which does not use the network. Each load is one process with a limit of real time: a
panic or a hang of one page does not stop the run. The results go into STORE/_results/: one PNG file for each
load, `results.tsv`, and `summary.md`.

Build the command first: `cargo build --release -p gloria-ref`.
"""

import argparse
import collections
import concurrent.futures
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WIDTHS = (480, 1280)
SETTLE_MS = 3000
SOFT_LIMIT_S = 60
HARD_LIMIT_S = 120


def pages():
    with open(os.path.join(ROOT, "scripts", "acceptance-pages.tsv"), encoding="utf-8") as listing:
        return [line.rstrip("\n").split("\t") for line in listing if line.strip() and not line.startswith("#")]


def unescape(field):
    return re.sub(r"\\(.)", lambda m: {"t": "\t", "n": " ", "r": " "}.get(m.group(1), m.group(1)), field)


def load(gloria_ref, directory, width, png):
    """Runs one load. Returns the facts of the load: a dictionary from the kind of a record line to its lines."""
    command = [gloria_ref, "--replay", directory, "--width", str(width), "--height", "800",
               "--settle", str(SETTLE_MS), "--time-limit", str(SOFT_LIMIT_S), "--events", "--out", png]
    facts = collections.defaultdict(list)
    try:
        result = subprocess.run(command, capture_output=True, timeout=HARD_LIMIT_S)
        stdout, stderr, code = result.stdout, result.stderr, result.returncode
    except subprocess.TimeoutExpired as error:
        stdout, stderr, code = error.stdout or b"", error.stderr or b"", None
        facts["hang"].append([])
    except OSError as error:
        # The system did not start the command.
        stdout, stderr, code = b"", str(error).encode(), -1
    for line in stdout.decode("utf-8", errors="replace").splitlines():
        if line.startswith("@"):
            fields = [unescape(field) for field in line[1:].split("\t")]
            # A page can repeat a line many thousand times. The facts do not keep a line that is the same as
            # one of the last 50 lines of its kind.
            if fields[1:] not in facts[fields[0]][-50:]:
                facts[fields[0]].append(fields[1:])
    if code not in (0, None):
        text = stderr.decode("utf-8", errors="replace")
        panic = re.search(r"panicked at ([^\n]*)\n([^\n]*)", text)
        message = "%s: %s" % (panic.group(1), panic.group(2)) if panic else "exit code %s: %s" % (code, text.strip()[-200:])
        facts["crash"].append([message.replace("\t", " ")])
    return facts


def unsupported(facts):
    """The console lines and the script errors that say that a feature is not implemented."""
    lines = [fields[1] for fields in facts["console"]] + [fields[0] for fields in facts["script-error"]]
    return sorted({line for line in lines if "not implemented" in line.lower() or "unsupported" in line.lower()})


def short(text, length=110):
    text = " ".join(text.split()).replace("|", "\\|")
    return text if len(text) <= length else text[: length - 3] + "..."


def state_of(facts):
    for key, name in (("crash", "crash"), ("hang", "hang"), ("time-limit", "time limit"), ("loaded", "yes")):
        if facts[key]:
            return name
    return "no"


def run(arguments):
    results = os.path.join(arguments.store, "_results")
    os.makedirs(results, exist_ok=True)
    rows = []
    for name, kind, url in pages():
        if arguments.names and name not in arguments.names:
            continue
        directory = os.path.join(arguments.store, name)
        if not os.path.exists(os.path.join(directory, "manifest.tsv")):
            continue
        for width in WIDTHS:
            png = os.path.join(results, "%s-%d.png" % (name, width))
            if os.path.exists(png):
                os.remove(png)
            facts = load(arguments.gloria_ref, directory, width, png)
            rows.append((name, kind, width, facts))
            print("%-24s %5d  %-10s errors %d" % (name, width, state_of(facts), len(facts["script-error"])), flush=True)
    suffix = "-part" if arguments.names else ""
    with open(os.path.join(results, "results%s.tsv" % suffix), "w", encoding="utf-8") as out:
        for name, kind, width, facts in rows:
            for key, lines in sorted(facts.items()):
                for fields in lines:
                    out.write("\t".join([name, str(width), key] + [f.replace("\t", " ") for f in fields]) + "\n")
    with open(os.path.join(results, "summary%s.md" % suffix), "w", encoding="utf-8") as out:
        out.write("| Page | Kind | Width | Loaded | Load ms | Heap peak MiB | Layout peak MiB | Images peak MiB | Script errors | Console errors | Not implemented | Missing requests | First error |\n")
        out.write("|---|---|---|---|---|---|---|---|---|---|---|---|---|\n")
        for name, kind, width, facts in rows:
            first = (facts["crash"] or facts["script-error"] or [[f[1]] for f in facts["console"] if f[0] == "Error"] or [[""]])[0][0]
            errors = sum(1 for f in facts["console"] if f[0] == "Error")
            # The largest number of bytes that the heap of the documents held (the line "heap" of the record).
            heap = "%.1f" % (int(facts["heap"][0][1]) / 2**20) if facts["heap"] else ""
            # The largest number of bytes of the results of the layout (the line "layout" of the record).
            layout = "%.1f" % (int(facts["layout"][0][1]) / 2**20) if facts["layout"] else ""
            # The same for the images (the line "images" of the record).
            images = "%.1f" % (int(facts["images"][0][1]) / 2**20) if facts["images"] else ""
            out.write("| %s | %s | %d | %s | %s | %s | %s | %s | %d | %d | %d | %d | %s |\n" % (
                name, kind, width, state_of(facts), facts["loaded"][0][0] if facts["loaded"] else "", heap, layout, images,
                len(facts["script-error"]), errors, len(unsupported(facts)), len(facts["missing"]), short(first)))
    print("the results are in %s" % results)
    # A crash or a hang is always a defect, or the command is not there.
    bad = sum(1 for row in rows if state_of(row[3]) in ("crash", "hang"))
    if bad:
        sys.exit("%d loads had a crash or a hang" % bad)


def save(arguments):
    commands = []
    for name, kind, url in pages():
        if arguments.names and name not in arguments.names:
            continue
        if os.path.exists(os.path.join(arguments.store, name, "manifest.tsv")) != (arguments.action == "more"):
            continue
        commands.append([sys.executable, "-I", os.path.join(ROOT, "scripts", "save-page.py"), name, url,
                         "--store", arguments.store, "--rounds", "3", "--gloria-ref", arguments.gloria_ref]
                        + (["--more"] if arguments.action == "more" else []))
    # The pages are on different sites, so some saves can run at the same time.
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        list(pool.map(subprocess.run, commands))


def main():
    parser = argparse.ArgumentParser(description="The acceptance run with saved web pages.")
    parser.add_argument("action", choices=["save", "more", "run"])
    parser.add_argument("names", nargs="*")
    parser.add_argument("--store", default=os.path.join(ROOT, "acceptance-pages"))
    parser.add_argument("--gloria-ref", default=os.path.join(ROOT, "target", "release", "gloria-ref"))
    arguments = parser.parse_args()
    # A copy of the program: another build, or a build cache, can remove the file while the pages load.
    with tempfile.TemporaryDirectory() as directory:
        arguments.gloria_ref = shutil.copy(arguments.gloria_ref, directory)
        {"save": save, "more": save, "run": run}[arguments.action](arguments)


if __name__ == "__main__":
    main()
