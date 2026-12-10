"""The core tables of the data crate: the locales, their parents, the likely subtags, and the locale preferences."""

from . import common

DAYS = {"mon": 1, "tue": 2, "wed": 3, "thu": 4, "fri": 5, "sat": 6, "sun": 7}
HOURS = {"h": "h12", "H": "h23", "K": "h11", "k": "h24"}
# The CLDR names of the calendars that have a different `ca` type.
CALENDARS = {"gregorian": "gregory", "ethiopic-amete-alem": "ethioaa", "islamicc": "islamic-civil"}


def generate(ctx):
    supplemental = "cldr-core/supplemental/"
    likely = ctx.load(supplemental + "likelySubtags.json")["supplemental"]["likelySubtags"]
    out = common.table("LOCALES", "&str", [common.rs(name) for name in ctx.locales], "The locales that have data, sorted.", 12)

    out += common.pairs("ALIASES", ctx.aliases.items(), "A second name of a locale, and the locale that has the data.", 6)
    parents = [(name, ctx.data_parent(name)) for name in ctx.locales if ctx.data_parent(name)]
    out += common.pairs("PARENTS", parents, "A locale and the locale that it inherits from. A locale that is not here inherits from the root.", 6)
    out += common.pairs("LIKELY", likely.items(), "The likely subtags (UTS 35, section 4.3).", 5)

    # The default numbering system of each locale, where it is not the one of the parent.
    numbering = []
    for name in ctx.locales:
        value = ctx.main("cldr-numbers-full", name, "numbers")["numbers"]["defaultNumberingSystem"]
        parent = ctx.data_parent(name)
        inherited = ctx.main("cldr-numbers-full", parent, "numbers")["numbers"]["defaultNumberingSystem"] if parent else "latn"
        if value != inherited:
            numbering.append((name, value))
    out += common.pairs("NUMBERING", numbering, "The default numbering system of a locale. A locale that is not here has the one of its parent, or `latn`.", 6)

    # The native numbering system of each locale, where it is not the one of the parent.
    native = []
    for name in ctx.locales:
        value = ctx.main("cldr-numbers-full", name, "numbers")["numbers"]["otherNumberingSystems"]["native"]
        parent = ctx.data_parent(name)
        inherited = ctx.main("cldr-numbers-full", parent, "numbers")["numbers"]["otherNumberingSystems"]["native"] if parent else "latn"
        if value != inherited:
            native.append((name, value))
    out += common.pairs("NATIVE_NUMBERING", native, "The native numbering system of a locale. A locale that is not here has the one of its parent, or `latn`.", 6)

    week = ctx.load(supplemental + "weekData.json")["supplemental"]["weekData"]
    rows = [f"({common.rs(region)}, {DAYS[day]})" for region, day in sorted(week["firstDay"].items()) if "-alt-" not in region]
    out += common.table("FIRST_DAY", "(&str, u8)", rows, "The first day of the week of a region: 1 is Monday, 7 is Sunday. `001` is the world.", 10)
    regions = sorted(r for r in set(week["weekendStart"]) | set(week["weekendEnd"]) if "-alt-" not in r)
    rows = []
    for region in regions:
        start = DAYS[week["weekendStart"].get(region, week["weekendStart"]["001"])]
        end = DAYS[week["weekendEnd"].get(region, week["weekendEnd"]["001"])]
        rows.append(f"({common.rs(region)}, {start}, {end})")
    out += common.table("WEEKEND", "(&str, u8, u8)", rows, "The first day and the last day of the weekend of a region.", 8)

    time = ctx.load(supplemental + "timeData.json")["supplemental"]["timeData"]
    hours = []
    for key, value in time.items():
        cycles = []
        for letter in [value["_preferred"]] + value["_allowed"].split():
            cycle = HOURS.get(letter[0])
            if cycle and cycle not in cycles:
                cycles.append(cycle)
        hours.append((key, " ".join(cycles)))
    out += common.pairs("HOUR_CYCLES", hours, "The hour cycles of a region or of a `language-REGION` locale, the preferred one first.", 8)

    calendars = ctx.load(supplemental + "calendarPreferenceData.json")["supplemental"]["calendarPreferenceData"]
    rows = [(region, " ".join(CALENDARS.get(c, c) for c in names)) for region, names in calendars.items()]
    out += common.pairs("CALENDARS", rows, "The calendars of a region in the order of preference.", 3)
    types = ctx.load("cldr-bcp47/bcp47/calendar.json")["keyword"]["u"]["ca"]
    names = sorted(name for name, info in types.items() if not name.startswith("_") and not info.get("_deprecated"))
    out += common.table("ALL_CALENDARS", "&str", [common.rs(name) for name in names], "The calendar types.", 10)

    scripts = ctx.load("cldr-core/scriptMetadata.json")["scriptMetadata"]
    rtl = sorted(code for code, info in scripts.items() if info.get("rtl") == "YES")
    out += common.table("RTL_SCRIPTS", "&str", [common.rs(code) for code in rtl], "The scripts that go from right to left.", 16)
    ltr = sorted(code for code, info in scripts.items() if info.get("rtl") == "NO")
    out += common.table("LTR_SCRIPTS", "&str", [common.rs(code) for code in ltr], "The scripts that go from left to right.", 16)

    zones = ctx.load("cldr-bcp47/bcp47/timezone.json")["keyword"]["u"]["tz"]
    by_region = {}
    fixed = []
    for short, info in zones.items():
        if short.startswith("_") or info.get("_deprecated") or "_preferred" in info or "_alias" not in info:
            continue
        name = info.get("_iana") or info["_alias"].split()[0]
        if name.startswith("Etc/GMT") and name != "Etc/GMT":
            fixed.append(name)
        elif "/" in name and not name.startswith("Etc/") and len(short) == 5:
            by_region.setdefault(short[:2].upper(), []).append(name)
    out += common.table("FIXED_ZONES", "&str", [common.rs(name) for name in sorted(fixed)], "The time zones with a fixed offset from UTC.", 8)
    rows = [(region, " ".join(sorted(names))) for region, names in by_region.items()]
    out += common.pairs("TIME_ZONES", rows, "The time zones of a region.", 2)
    return {"crates/gloria-locale-data/src/tables/core.rs": out}
