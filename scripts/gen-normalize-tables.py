#!/usr/bin/env python3
"""Generate the Unicode normalization tables of the JavaScript engine.

Usage: scripts/gen-normalize-tables.py

The data comes from the `unicodedata` module of the Python that runs the script.
The script writes the Unicode version of that module into the generated file.
Test262 expects a recent Unicode version. Use a Python that has the same version as
`crates/gloria-js/src/regexp/tables.rs`.

The script writes `crates/gloria-js/src/normalize_tables.rs`:
- CCC: the ranges of code points that have a canonical combining class that is not zero.
- DECOMP_KEYS, DECOMP_OFFS, DECOMP_DATA: the decomposition mapping of each code point, one level deep,
  as in UnicodeData.txt. Hangul syllables are not in the table. The engine calculates them.
- COMP: the pairs of code points that compose (the primary composites).
"""
import os
import sys
import unicodedata

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
OUT = os.path.join(ROOT, "crates", "gloria-js", "src", "normalize_tables.rs")

HANGUL = range(0xAC00, 0xD7A4)


def is_surrogate(cp):
    return 0xD800 <= cp <= 0xDFFF


def utf16(cps):
    out = []
    for cp in cps:
        if cp >= 0x10000:
            cp -= 0x10000
            out += [0xD800 + (cp >> 10), 0xDC00 + (cp & 0x3FF)]
        else:
            out.append(cp)
    return out


def main():
    ccc = []
    decomp = []
    comp = []
    for cp in range(0x110000):
        if is_surrogate(cp):
            continue
        ch = chr(cp)
        c = unicodedata.combining(ch)
        if c:
            if ccc and ccc[-1][1] == cp - 1 and ccc[-1][2] == c:
                ccc[-1][1] = cp
            else:
                ccc.append([cp, cp, c])
        if cp in HANGUL:
            continue
        d = unicodedata.decomposition(ch)
        if not d:
            continue
        parts = d.split()
        compat = parts[0].startswith("<")
        if compat:
            parts = parts[1:]
        cps = [int(p, 16) for p in parts]
        decomp.append((cp, compat, cps))
        # A primary composite: a canonical pair that the composition step makes again.
        if not compat and len(cps) == 2:
            if unicodedata.normalize("NFC", chr(cps[0]) + chr(cps[1])) == ch:
                comp.append((cps[0], cps[1], cp))
    comp.sort()

    # The pool of mappings in UTF-16. Equal mappings share one place.
    pool = []
    where = {}
    keys = []
    offs = []
    for cp, compat, cps in decomp:
        units = tuple(utf16(cps))
        if units not in where:
            where[units] = len(pool)
            pool.extend(units)
        assert len(units) < 1024 and where[units] < 65536
        keys.append((cp << 11) | (int(compat) << 10) | len(units))
        offs.append(where[units])

    def rows(items, fmt, per_line):
        lines = []
        for i in range(0, len(items), per_line):
            lines.append("    " + " ".join(fmt(x) + "," for x in items[i : i + per_line]))
        return "\n".join(lines)

    with open(OUT, "w") as f:
        f.write(f"//! Tables for Unicode normalization: Unicode {unicodedata.unidata_version}.\n")
        f.write("//!\n")
        f.write("//! `scripts/gen-normalize-tables.py` generates this file from the `unicodedata` module of Python.\n")
        f.write("//! Do not edit it by hand.\n\n")
        f.write("/// Ranges of code points with a canonical combining class that is not zero: first, last, class.\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub static CCC: [(u32, u32, u8); {len(ccc)}] = [\n")
        f.write(rows(ccc, lambda r: f"({r[0]:#x}, {r[1]:#x}, {r[2]})", 6))
        f.write("\n];\n\n")
        f.write("/// One entry for each code point that has a decomposition mapping, sorted.\n")
        f.write("/// Bits 11 and up: the code point. Bit 10: the mapping is a compatibility mapping. Bits 0 to 9: its length in `DECOMP_DATA`.\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub static DECOMP_KEYS: [u32; {len(keys)}] = [\n")
        f.write(rows(keys, lambda k: f"{k:#x}", 10))
        f.write("\n];\n\n")
        f.write("/// The start of the mapping in `DECOMP_DATA` for each entry of `DECOMP_KEYS`.\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub static DECOMP_OFFS: [u16; {len(offs)}] = [\n")
        f.write(rows(offs, lambda k: f"{k}", 20))
        f.write("\n];\n\n")
        f.write("/// The mappings, in UTF-16.\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub static DECOMP_DATA: [u16; {len(pool)}] = [\n")
        f.write(rows(pool, lambda k: f"{k:#x}", 16))
        f.write("\n];\n\n")
        f.write("/// The pairs that compose: first, second, composite. Sorted by the pair.\n")
        f.write("#[rustfmt::skip]\n")
        f.write(f"pub static COMP: [(u32, u32, u32); {len(comp)}] = [\n")
        f.write(rows(comp, lambda r: f"({r[0]:#x}, {r[1]:#x}, {r[2]:#x})", 5))
        f.write("\n];\n")
    binary = len(ccc) * 12 + len(keys) * 4 + len(offs) * 2 + len(pool) * 2 + len(comp) * 12
    print(f"Unicode {unicodedata.unidata_version}: {len(ccc)} class ranges, {len(keys)} mappings, "
          f"{len(pool)} units in the pool, {len(comp)} pairs, about {binary} bytes of data")
    return 0


if __name__ == "__main__":
    sys.exit(main())
