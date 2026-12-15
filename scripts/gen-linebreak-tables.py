#!/usr/bin/env python3
"""Generate the tables of the Unicode Line Breaking Algorithm (UAX 14) for the browser.

Usage: scripts/get-ucd.sh && scripts/gen-linebreak-tables.py

The data comes from the files of the Unicode Character Database in vendor/ucd:
- LineBreak.txt: the Line_Break property of each code point. The `@missing` lines give the default values of
  the code points that the file does not list.
- EastAsianWidth.txt: East_Asian_Width. The rules LB15a, LB15b, LB19a, and LB30 read the values F, W, and H.
  CSS Text reads the value A for the prefixes and the suffixes of `line-break: loose`.
- UnicodeData.txt: General_Category. Rule LB1 reads Mn and Mc, the quotation rules read Pi and Pf, and rule
  LB30b reads Cn.
- emoji-data.txt: Extended_Pictographic, for rule LB30b.

The script applies rule LB1 to the classes AI, SG, XX, and SA: the table has the class AL or CM for them.
The class CJ stays in the table: the `line-break` property of CSS decides between NS and ID.

The script writes `crates/gloria/src/linebreak/tables.rs`.
"""
import os
import re

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
UCD = os.path.join(ROOT, "vendor", "ucd")
OUT = os.path.join(ROOT, "crates", "gloria", "src", "linebreak", "tables.rs")

# The order is the order of `Class` in crates/gloria/src/linebreak/mod.rs.
CLASSES = [
    "BK", "CR", "LF", "CM", "NL", "WJ", "ZW", "GL", "SP", "ZWJ", "B2", "BA", "BB", "HY", "HH", "CB", "CL", "CP",
    "EX", "IN", "NS", "OP", "QU", "IS", "NU", "PO", "PR", "SY", "AL", "CJ", "EB", "EM", "H2", "H3", "HL", "ID",
    "JL", "JV", "JT", "RI", "AK", "AP", "AS", "VF", "VI",
    # The classes that follow are parts of a class of the standard, for one rule.
    "QUPI", "QUPF", "DC", "XP", "XA",
]
NAMES = {"Ambiguous": "AI", "Unknown": "XX", "Ideographic": "ID", "Prefix_Numeric": "PR", "Alphabetic": "AL"}


def version_of(path):
    with open(path, encoding="utf-8") as f:
        m = re.search(r"-(\d+\.\d+\.\d+)\.txt", f.readline())
        return m.group(1) if m else None


def code_range(text):
    parts = text.strip().split("..")
    return int(parts[0], 16), int(parts[-1], 16)


def read_property(name, default, short=lambda v: v):
    """A property file with `@missing` lines: the value of each code point."""
    path = os.path.join(UCD, name)
    values = [default] * 0x110000
    data = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            m = re.match(r"#\s*@missing:\s*([0-9A-F.]+)\s*;\s*(\w+)", line)
            if m:
                first, last = code_range(m.group(1))
                for cp in range(first, last + 1):
                    values[cp] = short(m.group(2))
                continue
            line = line.split("#", 1)[0].strip()
            if line:
                cps, value = [p.strip() for p in line.split(";")][:2]
                data.append((code_range(cps), short(value)))
    for (first, last), value in data:
        for cp in range(first, last + 1):
            values[cp] = value
    return version_of(path), values


def read_categories():
    """General_Category of each assigned code point. An unassigned code point has no entry (Cn)."""
    out = {}
    first = None
    with open(os.path.join(UCD, "UnicodeData.txt"), encoding="utf-8") as f:
        for line in f:
            parts = line.split(";")
            cp = int(parts[0], 16)
            if parts[1].endswith(", First>"):
                first = cp
            elif parts[1].endswith(", Last>"):
                for c in range(first, cp + 1):
                    out[c] = parts[2]
            else:
                out[cp] = parts[2]
    return out


def read_pictographic():
    # The first line of this file does not have its version: scripts/get-ucd.sh pins the version of the directory.
    path = os.path.join(UCD, "emoji-data.txt")
    out = set()
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if line:
                cps, value = [p.strip() for p in line.split(";")]
                if value == "Extended_Pictographic":
                    first, last = code_range(cps)
                    out.update(range(first, last + 1))
    return out


def ranges_of(values):
    out = []
    for cp, value in enumerate(values):
        if out and out[-1][2] == value and out[-1][1] == cp - 1:
            out[-1][1] = cp
        else:
            out.append([cp, cp, value])
    return out


def main():
    v1, classes = read_property("LineBreak.txt", "XX", lambda v: NAMES.get(v, v))
    v2, widths = read_property("EastAsianWidth.txt", "N", lambda v: "N" if v == "Neutral" else ("W" if v == "Wide" else v))
    pictographic = read_pictographic()
    categories = read_categories()
    if v1 != v2:
        raise SystemExit(f"the versions of the files are not the same: {v1} {v2}")
    entries = []
    loose = []
    for cp in range(0x110000):
        c = classes[cp]
        gc = categories.get(cp, "Cn")
        if c in ("AI", "SG", "XX"):
            c = "AL"
        elif c == "SA":
            c = "CM" if gc in ("Mn", "Mc") else "AL"
        if c == "QU" and gc == "Pi":
            c = "QUPI"
        elif c == "QU" and gc == "Pf":
            c = "QUPF"
        elif cp == 0x25CC:
            c = "DC"
        elif c in ("ID", "AL") and gc == "Cn" and cp in pictographic:
            c = "XP" if c == "ID" else "XA"
        if c not in CLASSES:
            raise SystemExit(f"unknown class {c} at U+{cp:04X}")
        east = widths[cp] in ("F", "W", "H")
        entries.append((c, east))
        if classes[cp] in ("PO", "PR") and widths[cp] in ("A", "F", "W"):
            loose.append(cp)
    out = []
    out.append("//! The tables of the Unicode Line Breaking Algorithm. Generated by scripts/gen-linebreak-tables.py from")
    out.append(f"//! the Unicode Character Database {v1}. Do not edit.")
    out.append("")
    out.append("use super::Class::*;")
    out.append("use super::{Entry, EAST};")
    out.append("")
    out.append(f'pub const UNICODE_VERSION: &str = "{v1}";')
    out.append("")
    out.append("const fn e(class: super::Class) -> Entry {")
    out.append("    Entry(class as u8)")
    out.append("}")
    out.append("")
    out.append("/// A class with East_Asian_Width F, W, or H.")
    out.append("const fn w(class: super::Class) -> Entry {")
    out.append("    Entry(class as u8 | EAST)")
    out.append("}")
    out.append("")

    def lit(entry):
        return f"{'w' if entry[1] else 'e'}({entry[0]})"

    out.append("/// The entries of U+0000 to U+007F.")
    out.append("pub static ASCII: [Entry; 128] = [")
    for row in range(0, 128, 8):
        out.append("    " + " ".join(lit(entries[cp]) + "," for cp in range(row, row + 8)))
    out.append("];")
    out.append("")
    ranges = [r for r in ranges_of(entries) if r[1] >= 0x80]
    ranges[0][0] = max(ranges[0][0], 0x80)
    out.append("/// Line_Break after rule LB1, from U+0080: (first code point, last code point, entry), in order.")
    out.append("pub static ENTRIES: &[(u32, u32, Entry)] = &[")
    for first, last, entry in ranges:
        out.append(f"    (0x{first:04X}, 0x{last:04X}, {lit(entry)}),")
    out.append("];")
    out.append("")
    out.append("/// The code points with the class PO or PR and East_Asian_Width A, F, or W, in order (CSS Text 3,")
    out.append("/// section 5.3: `line-break: loose`).")
    out.append("pub static WIDE_AFFIXES: &[u32] = &[")
    for row in range(0, len(loose), 12):
        out.append("    " + " ".join(f"0x{cp:04X}," for cp in loose[row:row + 12]))
    out.append("];")
    with open(OUT, "w", encoding="utf-8") as f:
        f.write("\n".join(out) + "\n")
    print(f"{OUT}: {len(ranges)} ranges, {len(loose)} wide prefixes and suffixes")


main()
