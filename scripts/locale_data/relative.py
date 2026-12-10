"""The relative time patterns of the data crate (`Intl.RelativeTimeFormat`).

A row is one locale, one unit, and one width. A locale has a row only where its patterns are different from
the patterns of its parent. Each of the three lists of a row is one string: the entries are separated by `|`,
and an entry is `key=text`."""

from . import common

UNITS = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"]
WIDTHS = {"": "long", "-short": "short", "-narrow": "narrow"}
CATEGORIES = ["zero", "one", "two", "few", "many", "other"]


def join(entries):
    entries = list(entries)
    for key, text in entries:
        assert "|" not in text and "=" not in key, (key, text)
    return "|".join(f"{key}={text}" for key, text in entries)


def patterns(ctx, locale):
    fields = ctx.main("cldr-dates-full", locale, "dateFields")["dates"]["fields"]
    out = {}
    for unit in UNITS:
        for suffix, width in WIDTHS.items():
            entry = fields.get(unit + suffix) or fields[unit]
            named = sorted((int(key[len("relative-type-"):]), text) for key, text in entry.items() if key.startswith("relative-type-"))

            def plural(direction):
                data = entry.get(f"relativeTime-type-{direction}", {})
                return [(c, data[f"relativeTimePattern-count-{c}"]) for c in CATEGORIES if f"relativeTimePattern-count-{c}" in data]

            out[f"{unit}-{width}"] = (join((str(n), text) for n, text in named), join(plural("past")), join(plural("future")))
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
    doc = (
        "\"locale unit-width\", then three lists: the names of fixed offsets (`offset=name`), the patterns for the past, and\n"
        "the patterns for the future (`category=pattern`). The entries of a list are separated by `|`. `{0}` is the number.\n"
        "Sorted by the first item."
    )
    return {"crates/gloria-locale-data/src/tables/relative.rs": common.table("RELATIVE_TIME", "(&str, &str, &str, &str)", rows, doc)}
