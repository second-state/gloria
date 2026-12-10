"""The list patterns of the data crate (`Intl.ListFormat`).

A row is one locale, one list kind, and one width. A locale has a row only where its patterns are different from
the patterns of its parent."""

from . import common

# The CLDR name of each kind and width, and the key in the table: the kind letter and the width.
KINDS = {"standard": "c", "or": "d", "unit": "u"}
WIDTHS = {"": "long", "-short": "short", "-narrow": "narrow"}


def patterns(ctx, locale):
    data = ctx.main("cldr-misc-full", locale, "listPatterns")["listPatterns"]
    out = {}
    for kind, letter in KINDS.items():
        for suffix, width in WIDTHS.items():
            entry = data.get(f"listPattern-type-{kind}{suffix}") or data[f"listPattern-type-{kind}"]
            out[f"{letter}-{width}"] = (entry["start"], entry["middle"], entry["end"], entry["2"])
    return out


def generate(ctx):
    rows = []
    for locale in ctx.locales:
        own = patterns(ctx, locale)
        parent = ctx.data_parent(locale)
        inherited = patterns(ctx, parent) if parent else {}
        for key in sorted(own):
            if own[key] != inherited.get(key):
                rows.append("(" + ", ".join(common.rs(x) for x in (f"{locale} {key}",) + own[key]) + ")")
    rows.sort()
    doc = "\"locale kind-width\", then the patterns start, middle, end, and pair. The kind is c (conjunction), d (disjunction), or u (unit).\nSorted by the first item."
    return {"crates/gloria-locale-data/src/tables/list.rs": common.table("LIST_PATTERNS", "(&str, &str, &str, &str, &str)", rows, doc)}
