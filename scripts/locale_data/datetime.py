"""The tables for `Intl.DateTimeFormat`: the names and patterns of each calendar, and the names of the time zones.

A table has a field of a locale only where a lookup without the field gives a different value. `lookup` in this file
is the same algorithm as `field` in `crates/gloria-locale-data/src/datetime.rs`. Keep the two the same.
"""

import calendar as pycalendar
import os

from . import common

# The CLDR calendar, the package that has it, and the name of the calendar in the table (the `ca` type).
# A calendar is after the calendar that it inherits from (`PARENTS`).
CALENDARS = [
    ("gregorian", "cldr-dates-full", "gregory"),
    ("generic", "cldr-dates-full", "generic"),
    ("buddhist", "cldr-cal-buddhist-full", "buddhist"),
    ("chinese", "cldr-cal-chinese-full", "chinese"),
    ("coptic", "cldr-cal-coptic-full", "coptic"),
    ("dangi", "cldr-cal-dangi-full", "dangi"),
    ("ethiopic", "cldr-cal-ethiopic-full", "ethiopic"),
    ("hebrew", "cldr-cal-hebrew-full", "hebrew"),
    ("indian", "cldr-cal-indian-full", "indian"),
    ("islamic", "cldr-cal-islamic-full", "islamic"),
    ("japanese", "cldr-cal-japanese-full", "japanese"),
    ("persian", "cldr-cal-persian-full", "persian"),
    ("roc", "cldr-cal-roc-full", "roc"),
]
# The calendar that a calendar inherits from. A calendar that is not here inherits from `generic`.
PARENTS = {"gregory": None, "generic": "gregory", "dangi": "chinese"}
WIDTHS = [("w", "wide"), ("a", "abbreviated"), ("n", "narrow")]
ERA_WIDTHS = [("w", "eraNames"), ("a", "eraAbbr"), ("n", "eraNarrow")]
DAYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"]
STYLES = ["full", "long", "medium", "short"]
ROOT = "und"


def text(value):
    """The pattern of a value. CLDR gives some patterns as an object with `_value` and the numbering system of a field."""
    return value["_value"] if isinstance(value, dict) else value


def join(items):
    return "\t".join(items)


def pairs(items):
    return "\t".join(f"{k}={v}" for k, v in items)


def fields_of(ctx, cal, data, gregorian_eras):
    """The fields of one calendar of one locale. The order is the order in which the generator makes its decisions:
    a field that another field inherits from is first."""
    out = []
    for context, name in [("f", "format"), ("s", "stand-alone")]:
        for w, width in WIDTHS:
            months = dict(data["months"][name][width])
            names = [months[str(i)] for i in range(1, len([k for k in months if k.isdigit()]) + 1)]
            if "7-yeartype-leap" in months:
                names.append(months["7-yeartype-leap"])
            out.append((f"M.{context}.{w}", join(names)))
    for context, name in [("f", "format"), ("s", "stand-alone")]:
        for w, width in WIDTHS:
            out.append((f"D.{context}.{w}", join(data["days"][name][width][d] for d in DAYS)))
    codes = ctx.load("cldr-core/supplemental/calendarData.json")["supplemental"]["calendarData"].get(cal, {}).get("eras", {})
    for w, width in ERA_WIDTHS:
        eras = data.get("eras", {}).get(width, {})
        items = [(info["_code"], eras[index]) for index, info in codes.items() if "_code" in info and index in eras and (cal != "japanese" or int(index) >= 232)]
        if cal == "japanese":
            # The years before the era Meiji have the eras of the Gregorian calendar.
            items += gregorian_eras[w]
        out.append((f"E.{w}", pairs(items)))
    for w, width in WIDTHS:
        periods = data.get("dayPeriods", {}).get("format", {}).get(width, {})
        out.append((f"P.{w}", pairs((k, v) for k, v in periods.items() if "-alt-" not in k)))
    if "monthPatterns" in data:
        leap = [data["monthPatterns"]["format"][width]["leap"] for _, width in WIDTHS]
        leap.append(data["monthPatterns"]["numeric"]["all"]["leap"])
        out.append(("L", join(leap)))
    else:
        out.append(("L", ""))
    years = data.get("cyclicNameSets", {}).get("years", {}).get("format", {}).get("abbreviated", {})
    out.append(("Y", join(years[str(i)] for i in range(1, len(years) + 1))))
    out.append(("df", join(text(data["dateFormats"][s]) for s in STYLES)))
    out.append(("tf", join(text(data["timeFormats"][s]) for s in STYLES)))
    formats = data["dateTimeFormats"]
    out.append(("dtf", join(text(formats[s]) for s in STYLES)))
    at = data.get("dateTimeFormats-atTime", {}).get("standard", formats)
    out.append(("dta", join(text(at[s]) for s in STYLES)))
    out.append(("af", pairs((k, text(v)) for k, v in formats["availableFormats"].items() if "-" not in k)))
    out.append(("ai", pairs((k, v) for k, v in formats.get("appendItems", {}).items())))
    intervals = formats["intervalFormats"]
    out.append(("iff", intervals["intervalFormatFallback"]))
    items = []
    for skeleton, by_field in intervals.items():
        if isinstance(by_field, dict) and "-" not in skeleton and skeleton != "intervalFormatRanges":
            items += [(f"{skeleton}/{field}", pattern) for field, pattern in by_field.items() if "-alt-" not in field]
    out.append(("if", pairs(items)))
    return out


def inherits_from(name):
    """The field that a field inherits from in the same calendar, or None."""
    if name.startswith(("M.s.", "D.s.")):
        return name.replace(".s.", ".f.")
    return None


class Table:
    def __init__(self, ctx):
        self.ctx = ctx
        self.rows = {}

    def chain(self, locale):
        out = []
        while locale is not None and locale != ROOT:
            out.append(locale)
            locale = self.ctx.data_parent(locale)
        return out + [ROOT]

    def lookup(self, locale, cal, name):
        for l in self.chain(locale):
            value = self.rows.get((l, cal), {}).get(name)
            if value is not None:
                return value
        parent = inherits_from(name)
        if parent:
            return self.lookup(locale, cal, parent)
        parent = PARENTS.get(cal, "generic")
        if parent:
            return self.lookup(locale, parent, name)
        return ""

    def add(self, locale, cal, name, value):
        if self.lookup(locale, cal, name) != value:
            self.rows.setdefault((locale, cal), {})[name] = value


def dates(ctx):
    table = Table(ctx)
    # A parent is before its children.
    locales = [ROOT] + sorted(ctx.locales, key=lambda l: (len(table.chain(l)), l))
    for locale in locales:
        gregorian_eras = {}
        for cal, package, name in CALENDARS:
            path = f"{package}/main/{locale}/ca-{cal}.json"
            if not os.path.exists(os.path.join(ctx.cldr, path)):
                continue
            data = ctx.load(path)["main"][locale]["dates"]["calendars"][cal]
            for key, value in fields_of(ctx, cal, data, gregorian_eras):
                if cal == "gregorian" and key.startswith("E."):
                    gregorian_eras[key[2:]] = [tuple(item.split("=", 1)) for item in value.split("\t")]
                table.add(locale, name, key, value)
    rows = []
    for (locale, cal), fields in sorted(table.rows.items(), key=lambda row: row[0][0] + "/" + row[0][1]):
        items = ", ".join(f"({common.rs(k)}, {common.rs(v)})" for k, v in sorted(fields.items()))
        rows.append(f"({common.rs(locale + '/' + cal)}, &[{items}])")
    doc = (
        "The date fields of a locale and a calendar. The key is `locale/calendar`. The root locale is `und`.\n"
        "A value with more than one item has a tab between the items. `datetime.rs` gives the meaning of each field."
    )
    out = common.table("DATES", "(&str, &[(&str, &str)])", rows, doc)

    rules = ctx.load("cldr-core/supplemental/dayPeriods.json")["supplemental"]["dayPeriodRuleSet"]
    rows = []
    languages = {l.split("-")[0] for l in ctx.locales} | {ROOT}
    for language, periods in sorted(rules.items()):
        if language not in languages:
            continue
        items = []
        for period, rule in periods.items():
            start = rule.get("_from", rule.get("_at"))
            items.append((period, f"{start}-{rule.get('_before', start)}"))
        rows.append((language, pairs(items)))
    out += common.pairs("DAY_PERIOD_RULES", rows, "The day periods of a language: the name, the first minute, and the minute after the last minute.", 1)
    return out


def epoch(stamp):
    """The seconds since 1970 of a `yyyy-mm-dd hh:mm` or `yyyy-mm-dd hh:mm:ss` text in UTC."""
    date, time = stamp.split(" ")
    y, m, d = (int(x) for x in date.split("-"))
    parts = [int(x) for x in time.split(":")] + [0]
    return pycalendar.timegm((y, m, d, parts[0], parts[1], parts[2]))


def flatten(tree, prefix=""):
    """The zones of the tree of CLDR, with the full name of each."""
    for key, value in tree.items():
        if isinstance(value, list) or (isinstance(value, dict) and (value.get("_type") == "zone" or "exemplarCity" in value or "long" in value or "short" in value)):
            yield prefix + key, value
        elif isinstance(value, dict):
            yield from flatten(value, prefix + key + "/")


def names_of(info):
    """The six names of a zone or of a metazone: long generic, standard, daylight, then the same for short."""
    out = []
    for width in ["long", "short"]:
        for kind in ["generic", "standard", "daylight"]:
            out.append(info.get(width, {}).get(kind, ""))
    return join(out)


def zones(ctx):
    table = Table(ctx)
    locales = [ROOT] + sorted(ctx.locales, key=lambda l: (len(table.chain(l)), l))
    for locale in locales:
        data = ctx.main("cldr-dates-full", locale, "timeZoneNames")["dates"]["timeZoneNames"]
        table.add(locale, "", "gmt", data["gmtFormat"])
        table.add(locale, "", "gmt0", data.get("gmtZeroFormat", data["gmtFormat"].replace("{0}", "")))
        table.add(locale, "", "hour", data["hourFormat"])
        for name, info in sorted(data.get("metazone", {}).items()):
            table.add(locale, "", "m/" + name, names_of(info))
        for name, info in sorted(flatten(data.get("zone", {}))):
            if "long" in info or "short" in info:
                table.add(locale, "", "z/" + name, names_of(info))
    rows = []
    for (locale, _), fields in sorted(table.rows.items()):
        items = ", ".join(f"({common.rs(k)}, {common.rs(v)})" for k, v in sorted(fields.items()))
        rows.append(f"({common.rs(locale)}, &[{items}])")
    doc = (
        "The time zone names of a locale. The root locale is `und`. `gmt`, `gmt0`, and `hour` are the offset formats.\n"
        "`m/<metazone>` and `z/<zone>` have six names with a tab between them: long generic, long standard,\n"
        "long daylight, short generic, short standard, short daylight. An empty name is a name that the locale does not have."
    )
    out = common.table("ZONE_NAMES", "(&str, &[(&str, &str)])", rows, doc)

    info = ctx.load("cldr-core/supplemental/metaZones.json")["supplemental"]["metaZones"]["metazoneInfo"]["timezone"]
    rows = []
    for zone, uses in sorted(flatten(info)):
        items = []
        for use in uses:
            use = use["usesMetazone"]
            start = epoch(use["_from"]) if "_from" in use else -(1 << 62)
            end = epoch(use["_to"]) if "_to" in use else 1 << 62
            items.append(f"({common.rs(use['_mzone'])}, {start}, {end})")
        rows.append(f"({common.rs(zone)}, &[{', '.join(items)}])")
    doc = "The metazones of a time zone: the name, the first second, and the second after the last second (seconds since 1970)."
    out += "/// One use of a metazone.\npub type MetazoneUse = (&'static str, i64, i64);\n\n"
    out += common.table("METAZONES", "(&str, &[MetazoneUse])", rows, doc)

    aliases = []
    for short, info in ctx.load("cldr-bcp47/bcp47/timezone.json")["keyword"]["u"]["tz"].items():
        if short.startswith("_") or "_alias" not in info:
            continue
        names = info["_alias"].split()
        aliases += [(name, names[0]) for name in names[1:]]
    out += common.pairs("ZONE_ALIASES", aliases, "A second name of a time zone, and the name that the other tables use.", 3)
    return out


def generate(ctx):
    return {
        "crates/gloria-locale-data/src/tables/dates.rs": dates(ctx),
        "crates/gloria-locale-data/src/tables/zones.rs": zones(ctx),
    }
