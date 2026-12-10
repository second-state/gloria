#!/usr/bin/env python3
"""Generate the Unicode property tables of the regular expression engine.

Usage: scripts/gen-regexp-tables.py [Test262 directory]

The data comes from `test/built-ins/RegExp/property-escapes/generated/` in Test262.
Each file there gives the exact code points of one property value, and all names of that value.
The script writes `crates/gloria-js/src/regexp/tables.rs` and `strings_tables.rs`.
"""
import json
import os
import re
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
T262 = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "vendor", "test262")
GEN = os.path.join(T262, "test", "built-ins", "RegExp", "property-escapes", "generated")
OUT = os.path.join(ROOT, "crates", "gloria-js", "src", "regexp")


def version(text):
    m = re.search(r"Unicode v([0-9.]+)", text)
    return m.group(1) if m else "?"


def code_points(text):
    """Read the first `buildString({...})` call: the code points that match."""
    m = re.search(r"buildString\(\{\s*loneCodePoints: \[(.*?)\],\s*ranges: \[(.*?)\]\s*\}\)", text, re.S)
    ranges = [(int(x, 16), int(x, 16)) for x in re.findall(r"0x([0-9A-Fa-f]+)", m.group(1))]
    ranges += [(int(a, 16), int(b, 16)) for a, b in re.findall(r"\[0x([0-9A-Fa-f]+), 0x([0-9A-Fa-f]+)\]", m.group(2))]
    ranges.sort()
    merged = []
    for lo, hi in ranges:
        if merged and lo <= merged[-1][1] + 1:
            merged[-1] = (merged[-1][0], max(hi, merged[-1][1]))
        else:
            merged.append((lo, hi))
    return tuple(merged)


def main():
    unicode_version = "?"
    tables = {}  # ranges -> index
    names = {}  # expression -> index
    for name in sorted(os.listdir(GEN)):
        if not name.endswith(".js"):
            continue
        text = open(os.path.join(GEN, name), encoding="utf-8").read()
        unicode_version = version(text)
        ranges = code_points(text)
        index = tables.setdefault(ranges, len(tables))
        for expr in set(re.findall(r"\\p\{([^}]*)\}", text)):
            assert names.get(expr, index) == index, expr
            names[expr] = index

    head = (
        "//! Tables of Unicode properties for `\\p{...}`: Unicode %s.\n//!\n"
        "//! `scripts/gen-regexp-tables.py` generates this file from the Test262 files in\n"
        "//! `test/built-ins/RegExp/property-escapes/generated/`. Do not edit it by hand.\n\n"
    )
    out = [head % unicode_version]
    out.append("/// The text between the braces of `\\p{...}`, and the code point ranges. Sorted by the text.\n")
    out.append("#[rustfmt::skip]\npub(super) static PROPERTIES: [(&str, &[(u32, u32)]); %d] = [\n" % len(names))
    for expr in sorted(names):
        out.append('    ("%s", &T%d),\n' % (expr, names[expr]))
    out.append("];\n")
    for ranges, index in sorted(tables.items(), key=lambda kv: kv[1]):
        out.append("\n#[rustfmt::skip]\nstatic T%d: [(u32, u32); %d] = [\n" % (index, len(ranges)))
        for i in range(0, len(ranges), 8):
            row = ", ".join("(0x%X, 0x%X)" % r for r in ranges[i : i + 8])
            out.append("    %s,\n" % row)
        out.append("];\n")
    open(os.path.join(OUT, "tables.rs"), "w", encoding="utf-8").write("".join(out))

    # Properties of strings (the v flag).
    sdir = os.path.join(GEN, "strings")
    props = []
    for name in sorted(os.listdir(sdir)):
        if "negative" in name or not name.endswith(".js"):
            continue
        text = open(os.path.join(sdir, name), encoding="utf-8").read()
        m = re.search(r"matchStrings: \[(.*?)\]", text, re.S)
        body = re.sub(r"\\u\{([0-9A-Fa-f]+)\}|\\x([0-9A-Fa-f]{2})", lambda h: chr(int(h.group(1) or h.group(2), 16)), m.group(1))
        strings = json.loads("[" + body + "]")
        exprs = set(re.findall(r"\\p\{([^}]*)\}", text))
        assert len(exprs) == 1
        props.append((exprs.pop(), sorted(set(strings))))
    out = [
        "//! Tables of Unicode properties of strings for `\\p{...}` with the v flag: Unicode %s.\n//!\n"
        "//! `scripts/gen-regexp-tables.py` generates this file from the Test262 files in\n"
        "//! `test/built-ins/RegExp/property-escapes/generated/strings/`. Do not edit it by hand.\n\n" % unicode_version
    ]
    out.append("/// The name of the property, and its strings. Sorted by the name.\n")
    out.append("#[rustfmt::skip]\npub(super) static STRING_PROPERTIES: [(&str, &[&str]); %d] = [\n" % len(props))
    for i, (expr, _) in enumerate(props):
        out.append('    ("%s", &S%d),\n' % (expr, i))
    out.append("];\n")
    for i, (_, strings) in enumerate(props):
        out.append("\n#[rustfmt::skip]\nstatic S%d: [&str; %d] = [\n" % (i, len(strings)))
        row = "   "
        for s in strings:
            lit = ' "%s",' % "".join("\\u{%X}" % ord(c) for c in s)
            if len(row) + len(lit) > 118:
                out.append(row + "\n")
                row = "   "
            row += lit
        out.append(row + "\n];\n")
    open(os.path.join(OUT, "strings_tables.rs"), "w", encoding="utf-8").write("".join(out))
    print("%d names, %d tables, %d string properties" % (len(names), len(tables), len(props)))


main()
