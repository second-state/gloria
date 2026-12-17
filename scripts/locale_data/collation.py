"""The collation tables of the data crate: the CLDR root collation and the tailorings of the locales.

CLDR JSON has no collation data. `scripts/get-cldr.sh` fetches `common/uca` and `common/collation` of
unicode-org/cldr into `vendor/cldr-collation`. `collation_rules.py` compiles them into mappings, and this module
writes the mappings in the form of `gloria_js::locale_data::CollationTable`.

The collations with a long and a short form (`pinyin`, `stroke`, and `zhuyin`) use the short form, as ICU does.
`unihan` has the order of the code points and not the order of radicals and strokes: the order of Chrome.
"""

import os
import re
from collections import Counter

from . import common
from .collation_rules import COMMON2, COMMON3, SUB2, Root, Tailoring, Unicode

# The names of the types in the `co` key (common/bcp47/collation.xml).
TYPES = {"phonebook": "phonebk", "traditional": "trad", "dictionary": "dict"}
# The first code of a value that is not a simple primary weight. `SPECIAL` of the engine has the same number.
SPECIAL = 0xA000
MAX_GAP = 5
MIN_RUN = 24


def wanted(name):
    return common.COLLATIONS is None or name in common.COLLATIONS or name == "search"


class Source:
    """The rule texts of `common/collation`."""

    def __init__(self, directory):
        self.directory = directory
        self.files = {}

    def file(self, locale):
        if locale not in self.files:
            path = os.path.join(self.directory, locale.replace("-", "_") + ".xml")
            default, rules = None, {}
            if os.path.exists(path):
                with open(path, encoding="utf-8") as f:
                    text = re.sub(r"<!--.*?-->", "", f.read(), flags=re.S)
                m = re.search(r"<defaultCollation>(.*?)<", text)
                default = m and m[1].strip()
                found = list(re.finditer(r"<collation\s([^>]*)>(.*?)</collation\s*>", text, re.S))
                assert len(found) == len(re.findall(r"<collation\s", text))
                for m in found:
                    attributes = dict(re.findall(r"(\w+)\s*=\s*[\"']([^\"']*)", m[1]))
                    name = TYPES.get(attributes["type"], attributes["type"])
                    alt = attributes.get("alt")
                    if alt == "proposed" or name in rules and alt != "short":
                        continue
                    rules[name] = "\n".join(re.findall(r"<!\[CDATA\[(.*?)\]\]>", m[2], re.S))
            self.files[locale] = (default, rules)
        return self.files[locale]

    @staticmethod
    def chain(locale):
        """A locale and its parents. The parents of the collations are the shorter tags (parentLocales.json)."""
        if locale in ("nb", "nn"):
            return [locale, "no", "root"]
        parts = locale.split("-")
        return ["-".join(parts[:i]) for i in range(len(parts), 0, -1)] + ["root"]

    def default(self, locale):
        return next(d for d in (self.file(name)[0] for name in self.chain(locale)) if d)

    def types(self, locale):
        """The types that a locale has and that the root does not give to each locale.

        `digits-after` (only `cs` has it) is not there: no browser gives it, and Test262 permits it for no locale.
        """
        names = {t for name in self.chain(locale)[:-1] for t in self.file(name)[1]}
        return sorted(t for t in names if not t.startswith("private-") and t not in ("standard", "search", "digits-after") and wanted(t))

    def rules(self, locale, name):
        """The rules of a type, and the locale that has them. A locale without the type gets the type of the root."""
        for parent in self.chain(locale):
            rules = self.file(parent)[1]
            if name in rules:
                return parent, rules[name]
        return "root", ""

    def load(self, tag):
        """The text of `[import de-u-co-phonebk]`."""
        locale, _, name = tag.partition("-u-co-")
        if name == "private-unihan":
            return ""
        return self.rules("root" if locale == "und" else locale, name or "standard")[1]


class Table:
    """The writer of one `CollationTable`."""

    def __init__(self, base, unit):
        self.base, self.unit = base, unit
        self.codes = {}
        self.ces32, self.ces64, self.complex, self.strings = {(0, 0, 0): 0}, {}, {}, []

    def single(self, ce):
        """The key of one CE: a simple value, or an entry of one of the two lists of CEs."""
        p, s, t = ce
        if (s, t) == (COMMON2, COMMON3) and p:
            v, rest = divmod(p - self.base, self.unit)
            if rest == 0 and 0 < v < SPECIAL:
                return ("simple", v)
        code = (s >> SUB2) - (0 if p else 16)
        if not (p & 0xFFFF or s & ((1 << SUB2) - 1) or t & 0xFF) and (0 <= code < 256):
            self.ces32.setdefault(ce, len(self.ces32))
            return ("32", ce)
        self.ces64.setdefault(ce, len(self.ces64))
        return ("64", ce)

    def entry(self, words):
        words = tuple(words)
        self.complex.setdefault(words, len(self.complex))
        return ("complex", words)

    def value(self, ces):
        if not ces:
            ces = ((0, 0, 0),)
        if len(ces) == 1:
            return self.single(ces[0])
        return self.entry([len(ces)] + [self.single(c) for c in ces])

    def context(self, ces, contexts, lookup):
        """The value of a code point with contexts."""
        rows = sorted(((k, v) for k, v in contexts.items() if k != ((), ())), key=lambda r: (-len(r[0][0]), r[0][0], -len(r[0][1]), r[0][1]))
        if all(not prefix and len(suffix) == 1 and suffix[0] < 0x10000 and tuple(v) == tuple(lookup(suffix[0])) + tuple(ces) for (prefix, suffix), v in rows):
            # A vowel that is written before its consonant (Thai): the two change their places.
            ranges = []
            for (_, (c,)), _ in rows:
                if ranges and ranges[-1][1] == c - 1:
                    ranges[-1][1] = c
                else:
                    ranges.append([c, c])
            return self.entry([2 << 12 | len(ranges), self.value(ces)] + [x for r in ranges for x in r])
        words = [1 << 12 | len(rows), self.value(ces)]
        for (prefix, suffix), v in rows:
            units = []
            for c in prefix + suffix:
                units += [0xD800 + (c - 0x10000 >> 10), 0xDC00 + (c & 0x3FF)] if c > 0xFFFF else [c]
            assert len(prefix) < 16 and len(suffix) < 64 and len(units) < 64
            words += [len(prefix) << 12 | len(suffix) << 6 | len(units), self.value(v)] + units
        return self.entry(words)

    def write(self, values):
        """`values` maps a code point to a key of `value` or `context`. The result is the fields of the table."""
        n32, n64 = len(self.ces32), len(self.ces64)
        offsets = []
        code = {}

        def number(key):
            kind, x = key
            if kind == "simple":
                return x
            return SPECIAL + (self.ces32[x] if kind == "32" else n32 + self.ces64[x] if kind == "64" else n32 + n64 + self.complex[x])

        for words in self.complex:
            offsets.append(len(self.strings))
            self.strings += [number(w) if isinstance(w, tuple) else w for w in words]
        assert SPECIAL + n32 + n64 + len(offsets) < 0x10000
        code = {cp: number(k) for cp, k in values.items()}
        assert 0 not in code.values()
        starts, lengths, data, dense = [], [], [], []
        cps = sorted(code)
        i = 0
        previous = None
        while i < len(cps):
            j = i + 1
            while j < len(cps) and cps[j] == cps[i] + j - i and code[cps[j]] == code[cps[i]] + j - i and code[cps[j]] < SPECIAL and j - i < 0xFFFF:
                j += 1
            if j - i >= MIN_RUN and code[cps[i]] < SPECIAL:
                starts.append(cps[i])
                lengths.append(j - i)
                data.append(1 << 31 | code[cps[i]])
                previous = None
                i = j
                continue
            cp = cps[i]
            if previous is not None and cp - previous - 1 <= MAX_GAP and lengths[-1] < 0xFF00:
                dense += [0] * (cp - previous - 1)
                lengths[-1] += cp - previous - 1
            else:
                starts.append(cp)
                lengths.append(0)
                data.append(len(dense))
            dense.append(code[cp])
            lengths[-1] += 1
            previous = cp
            i += 1

        def pack(ce):
            p, s, t = ce
            return p | ((s >> SUB2) - (0 if p or not s else 16)) << 8 | t >> 8

        fields = {
            "starts": starts, "lengths": lengths, "data": data, "values": dense,
            "ces32": [pack(c) for c in self.ces32], "ces64": [c[0] << 32 | c[1] << 16 | c[2] for c in self.ces64],
            "offsets": offsets, "strings": self.strings,
        }
        self.bytes = sum(len(v) * {"lengths": 2, "values": 2, "strings": 2, "ces64": 8}.get(k, 4) for k, v in fields.items())
        return fields


def rust(name, table, fields, settings=""):
    lines = [f"static {name}: CollationTable = CollationTable {{"]
    for key, items in fields.items():
        if key in ("base", "unit"):
            continue
        lines.append(f"    {key}: &[")
        for i in range(0, len(items), 24):
            lines.append("        " + " ".join(f"{x}," for x in items[i:i + 24]))
        lines.append("    ],")
        if not items:
            del lines[-2]
            lines[-1] = lines[-1].strip()
            lines[-1] = f"    {key}: &[],"
    lines.append(f"    base: {table.base},\n    unit: {table.unit},\n{settings}}};\n")
    return "\n".join(lines)


def generate(ctx):
    directory = os.path.join(ctx.root, "vendor", "cldr-collation", "common")
    unicode = Unicode(os.path.join(ctx.root, "vendor", "ucd", "UnicodeData.txt"))
    root = Root(os.path.join(directory, "uca"), unicode)
    source = Source(os.path.join(directory, "collation"))
    out = ["use gloria_js::locale_data::{CollationRoot, CollationTable};\n\nuse super::Row;\n"]
    sizes = []

    def emit(name, table, values, settings):
        out.append(rust(name, table, table.write(values), settings))
        sizes.append((name, table.bytes))

    # The root. The engine calculates the decomposition, so a character with a decomposition is not in the table.
    table = Table(0, 0x10000)
    values = {}
    for cp in sorted(set(root.map) | set(root.contexts)):
        if unicode.nfd([cp]) != (cp,) or cp == 0xFDD1:
            continue
        ces, contexts = root.lookup(cp)
        contexts = {k: v for k, v in (contexts or {}).items()}
        values[cp] = table.context(ces, contexts, lambda c: root.lookup(c)[0]) if contexts else table.value(ces)
    emit("ROOT_TABLE", table, values, "    case_first: None,\n    backwards: false,\n    shifted: false,\n    reorder: &[],\n")
    han = ", ".join(f"({a}, {b})" for a, b in root.han)
    out.append(
        "/// The CLDR root collation.\npub static ROOT: CollationRoot = CollationRoot {\n"
        f"    table: &ROOT_TABLE,\n    han: &[{han}],\n    han_rank: {root.han_rank},\n    unassigned_rank: {root.unassigned_rank},\n"
        f"    digit_rank: {root.boundaries[0x34] >> 16},\n    last_variable_rank: {root.variable_top},\n}};\n"
    )

    names = {}

    def tailoring(locale, name):
        """The name of the table of a collation type, or `None` for the root order."""
        owner, text = source.rules(locale, name)
        key = (owner, name)
        if key not in names:
            t = Tailoring(root, source.load)
            t.rules(text)
            t.finish()
            # Most of the new primary weights come after one root weight.
            new = Counter(p & 0xFFFF0000 for ces, _ in t.map.values() for p, s, w in ces if p & 0xFFFF and (s, w) == (COMMON2, COMMON3))
            table = Table(new.most_common(1)[0][0] if new else 0, 1)
            values = {}

            def lookup(cp):
                return t.map[cp][0] if cp in t.map else root.lookup(cp)[0]

            for cp in sorted(t.map):
                ces, contexts = t.map[cp]
                if not contexts and root.contexts.get(cp) is None and cp in root.map and tuple(ces) == tuple(root.map[cp]):
                    continue
                values[cp] = table.context(ces, contexts, lookup) if contexts else table.value(ces)
            reorder = ", ".join(f"({a}, {b})" for a, b in t.reorder_table())
            first = f'Some("{t.case_first}")' if t.case_first else "None"
            settings = f"    case_first: {first},\n    backwards: {str(t.backwards).lower()},\n    shifted: {str(t.shifted).lower()},\n    reorder: &[{reorder}],\n"
            if not values and settings.count("None") and not (t.backwards or t.shifted or reorder):
                names[key] = None
            else:
                names[key] = re.sub(r"\W", "_", f"{owner}_{name}").upper()
                emit(names[key], table, values, settings)
        return names[key]

    def row(locale):
        types = ["standard", "search"] + source.types(locale)
        default = source.default(locale)
        return [(t, tailoring(locale, default if t == "standard" else t)) for t in types]

    rows = []
    shared = [(t, tailoring("root", t)) for t in ("search", "emoji", "eor") if wanted(t)]
    plain = row("und")
    found = {}
    for locale in ctx.locales:
        found[locale] = row(locale)
    for locale in ctx.locales:
        parent = ctx.data_parent(locale)
        if found[locale] != (found[parent] if parent else plain):
            rows.append((locale, found[locale]))

    def items(pairs):
        return ", ".join(f'("{t}", {"None" if n is None else f"Some(&{n})"})' for t, n in pairs)

    doc = "The collation types of a locale. `standard` is the default of the locale. The type `None` has the root order.\nA locale that is not here has the types of its parent, or only the types of `SHARED`."
    out.append(common.table("COLLATIONS", "(&str, &[Row])", [f'("{l}", &[{items(r)}])' for l, r in rows], doc))
    out.append(common.table("SHARED", "Row", [items([s]) for s in shared], "The types that each locale has."))
    print("  bytes of the collation tables: " + ", ".join(f"{n} {b}" for n, b in sizes) + f"; total {sum(b for _, b in sizes)}")
    return {"crates/gloria-locale-data/src/tables/collation.rs": "\n".join(out)}


def header(ctx, part):
    with open(os.path.join(ctx.root, "vendor", "cldr-collation", ".gloria-tag"), encoding="ascii") as f:
        tag = f.read().strip()
    return common.header(ctx, part).replace(f"CLDR {ctx.version}", f"CLDR {tag}").replace("unicode-org/cldr-json", "unicode-org/cldr")
