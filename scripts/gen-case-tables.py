#!/usr/bin/env python3
"""Generate the case mapping tables of the JavaScript engine.

Usage: scripts/get-ucd.sh && scripts/gen-case-tables.py

The data comes from the files of the Unicode Character Database in vendor/ucd:
- UnicodeData.txt: the simple lowercase and uppercase mappings (fields 13 and 12).
- SpecialCasing.txt: the full mappings without a condition. The engine implements the conditions itself.
- CaseFolding.txt: the simple case folding (the lines with the status C and S).

The script writes `crates/gloria-js/src/case_tables.rs`. The standard library of Rust also has case
mappings, but their Unicode version is the version of the compiler. These tables keep the version of
the other tables of the engine.
"""
import os
import re
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
UCD = os.path.join(ROOT, "vendor", "ucd")
OUT = os.path.join(ROOT, "crates", "gloria-js", "src", "case_tables.rs")


def data_lines(name):
    with open(os.path.join(UCD, name), encoding="utf-8") as f:
        first = f.readline()
        version = re.search(r"-(\d+\.\d+\.\d+)\.txt", first)
        yield ("version", version.group(1) if version else None)
        for line in f:
            line = line.split("#", 1)[0].strip()
            if line:
                yield ("line", [p.strip() for p in line.split(";")])


def read_unicode_data():
    lower, upper = {}, {}
    rows = data_lines("UnicodeData.txt")
    next(rows)
    for _, f in rows:
        cp = int(f[0], 16)
        if f[13]:
            lower[cp] = int(f[13], 16)
        if f[12]:
            upper[cp] = int(f[12], 16)
    return lower, upper


def read_special_casing():
    lower, upper = {}, {}
    rows = data_lines("SpecialCasing.txt")
    _, version = next(rows)
    for _, f in rows:
        # Fields: code, lower, title, upper, [condition,] and an empty field after the last semicolon.
        if len(f) > 5 and f[4]:
            continue
        cp = int(f[0], 16)
        lower[cp] = [int(x, 16) for x in f[1].split()]
        upper[cp] = [int(x, 16) for x in f[3].split()]
    return version, lower, upper


def read_case_folding():
    fold = {}
    rows = data_lines("CaseFolding.txt")
    _, version = next(rows)
    for _, f in rows:
        if f[1] in ("C", "S"):
            fold[int(f[0], 16)] = int(f[2], 16)
    return version, fold


def ranges(mapping):
    """Ranges (first, last, step, delta): each code point first, first + step, ..., last maps to itself plus delta."""
    out = []
    for cp in sorted(mapping):
        delta = mapping[cp] - cp
        if out:
            first, last, step, d = out[-1]
            if d == delta and first == last and cp - last in (1, 2):
                out[-1] = [first, cp, cp - last, d]
                continue
            if d == delta and first != last and cp - last == step:
                out[-1][1] = cp
                continue
        out.append([cp, cp, 1, delta])
    # Check that the ranges give the mapping again, and nothing more.
    expanded = {}
    for first, last, step, delta in out:
        for cp in range(first, last + 1, step):
            expanded[cp] = cp + delta
    assert expanded == mapping
    for a, b in zip(out, out[1:]):
        assert a[1] < b[0]
    return out


def special(full, simple):
    """The full mappings that are not the simple mapping. A missing simple mapping maps to the code point."""
    out = []
    for cp in sorted(full):
        cps = full[cp]
        if cps != [simple.get(cp, cp)]:
            assert 1 <= len(cps) <= 3
            out.append((cp, cps + [0] * (3 - len(cps))))
    return out


def main():
    simple_lower, simple_upper = read_unicode_data()
    version, full_lower, full_upper = read_special_casing()
    fold_version, fold = read_case_folding()
    assert version == fold_version, (version, fold_version)
    lower = ranges(simple_lower)
    upper = ranges(simple_upper)
    folds = ranges(fold)
    special_lower = special(full_lower, simple_lower)
    special_upper = special(full_upper, simple_upper)

    def rows(items, fmt, per_line):
        lines = []
        for i in range(0, len(items), per_line):
            lines.append("    " + " ".join(fmt(x) + "," for x in items[i : i + per_line]))
        return "\n".join(lines)

    def range_table(f, name, doc, table):
        f.write(f"/// {doc}\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub(crate) static {name}: [(u32, u32, u8, i32); {len(table)}] = [\n")
        f.write(rows(table, lambda r: f"({r[0]:#x}, {r[1]:#x}, {r[2]}, {r[3]})", 5))
        f.write("\n];\n\n")

    def special_table(f, name, doc, table):
        f.write(f"/// {doc}\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub(crate) static {name}: [(u32, [u32; 3]); {len(table)}] = [\n")
        f.write(rows(table, lambda r: f"({r[0]:#x}, [{r[1][0]:#x}, {r[1][1]:#x}, {r[1][2]:#x}])", 4))
        f.write("\n];\n")

    with open(OUT, "w") as f:
        f.write(f"//! Tables of case mappings: Unicode {version}.\n")
        f.write("//!\n")
        f.write("//! `scripts/gen-case-tables.py` generates this file from UnicodeData.txt, SpecialCasing.txt, and\n")
        f.write("//! CaseFolding.txt. Do not edit it by hand.\n")
        f.write("//!\n")
        f.write("//! A range `(first, last, step, delta)` maps the code points `first`, `first + step`, ..., `last`\n")
        f.write("//! to the code point plus `delta`. The ranges are sorted and do not overlap.\n\n")
        range_table(f, "LOWER", "The simple lowercase mapping (UnicodeData.txt, field 13).", lower)
        range_table(f, "UPPER", "The simple uppercase mapping (UnicodeData.txt, field 12).", upper)
        range_table(f, "FOLD", "The simple case folding (CaseFolding.txt, status C and S).", folds)
        special_table(f, "SPECIAL_LOWER", "The full lowercase mappings without a condition that are not the simple mapping\n/// (SpecialCasing.txt). Zero ends a mapping that is shorter than 3.", special_lower)
        f.write("\n")
        special_table(f, "SPECIAL_UPPER", "The full uppercase mappings without a condition that are not the simple mapping\n/// (SpecialCasing.txt). Zero ends a mapping that is shorter than 3.", special_upper)
    binary = (len(lower) + len(upper) + len(folds)) * 16 + (len(special_lower) + len(special_upper)) * 16
    print(f"Unicode {version}: {len(lower)} lowercase ranges ({len(simple_lower)} code points), "
          f"{len(upper)} uppercase ranges ({len(simple_upper)}), {len(folds)} folding ranges ({len(fold)}), "
          f"{len(special_lower)} + {len(special_upper)} full mappings, {binary} bytes of data")
    return 0


if __name__ == "__main__":
    sys.exit(main())
