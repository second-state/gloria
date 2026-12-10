"""The display names of the data crate (`Intl.DisplayNames`).

A table is one locale and one kind of name: `language`, `region`, `script`, `currency`, `calendar`, `field`,
and the short forms (`language-short`, `region-short`, `script-short`, `currency-symbol`, `currency-narrow`,
`field-short`, `field-narrow`). A table is one string of entries `code:name|`.
A locale has an entry only where the name is different from the name in its parent.
The two symbol tables also have a root table (the locale `und`) with the most frequent symbol of each currency:
all locales inherit from it.

The size rule: the locales of `FULL` and their children get the names of all codes that CLDR has. Each other
locale gets only the names of the common codes: the languages and scripts of the locales in `common.LOCALES`,
the regions with a two-letter code, and the currencies of the regions of these locales.
Run the script to see the size of the table file."""

from . import common

# The locales that get the names of all codes. The children of these locales (`en-GB`, `zh-Hant-HK`) inherit them.
FULL = {"en", "zh", "zh-Hant", "de", "fr", "es", "ja", "ar"}

# The field names of ECMA-402 and their CLDR names.
FIELDS = {
    "era": "era", "year": "year", "quarter": "quarter", "month": "month", "weekOfYear": "week", "weekday": "weekday",
    "day": "day", "dayPeriod": "dayperiod", "hour": "hour", "minute": "minute", "second": "second", "timeZoneName": "zone",
}
# The CLDR names of the calendars that have a different `ca` type.
CALENDARS = {"gregorian": "gregory", "ethiopic-amete-alem": "ethioaa", "islamicc": "islamic-civil"}


def split_alt(entries, alt):
    """The plain names, and the names with the alternative form `alt`."""
    plain = {k: v for k, v in entries.items() if "-alt-" not in k and "-menu-" not in k}
    suffix = f"-alt-{alt}"
    other = {k[: -len(suffix)]: v for k, v in entries.items() if k.endswith(suffix)}
    return plain, other


def names(ctx, locale):
    """All tables of a locale, resolved: {table: {code: name}}."""

    def main(package, name):
        # CLDR has no file where a locale has no data of this kind.
        try:
            return ctx.main(package, locale, name)
        except FileNotFoundError:
            return {}

    def display(name):
        return main("cldr-localenames-full", name).get("localeDisplayNames", {})

    out = {}
    out["language"], out["language-short"] = split_alt(display("languages").get("languages", {}), "short")
    out["region"], out["region-short"] = split_alt(display("territories").get("territories", {}), "short")
    out["script"], out["script-short"] = split_alt(display("scripts").get("scripts", {}), "short")
    currencies = main("cldr-numbers-full", "currencies").get("numbers", {}).get("currencies", {})
    out["currency"] = {code: c["displayName"] for code, c in currencies.items() if "displayName" in c}
    out["currency-symbol"] = {code: c.get("symbol", code) for code, c in currencies.items()}
    out["currency-narrow"] = {code: c.get("symbol-alt-narrow", c.get("symbol", code)) for code, c in currencies.items()}
    calendars = display("localeDisplayNames").get("types", {}).get("calendar", {})
    out["calendar"] = {CALENDARS.get(k, k): v for k, v in calendars.items() if isinstance(v, str) and "-alt-" not in k}
    fields = main("cldr-dates-full", "dateFields").get("dates", {}).get("fields", {})
    for suffix in ("", "-short", "-narrow"):
        out["field" + suffix] = {name: fields[cldr + suffix]["displayName"] for name, cldr in FIELDS.items() if "displayName" in fields.get(cldr + suffix, {})}
    pattern = display("localeDisplayNames").get("localeDisplayPattern")
    out["pattern"] = {"locale": pattern["localePattern"], "separator": pattern["localeSeparator"]} if pattern else None
    return out


def common_codes(ctx):
    """The codes that each locale has names for."""
    likely = ctx.load("cldr-core/supplemental/likelySubtags.json")["supplemental"]["likelySubtags"]
    languages, scripts = {"und"}, set()
    for locale in list(ctx.locales) + list(ctx.aliases):
        parts = locale.split("-")
        languages.add(parts[0])
        scripts.update(p for p in parts[1:] if len(p) == 4)
        scripts.update(p for p in likely.get(parts[0], "").split("-")[1:] if len(p) == 4)
    # The regions of the locales: the region subtag, or the likely region of the language.
    wanted = set()
    for locale in list(ctx.locales) + list(ctx.aliases):
        parts = locale.split("-")
        wanted.update(p for p in parts[1:] if len(p) == 2)
        wanted.update(p for p in likely.get(parts[0], "").split("-")[1:] if len(p) == 2)
    regions = ctx.load("cldr-core/supplemental/currencyData.json")["supplemental"]["currencyData"]["region"]
    currencies = set()
    for region, entries in regions.items():
        for entry in entries:
            for code, info in entry.items():
                if region in wanted and "_to" not in info and info.get("_tender") != "false":
                    currencies.add(code)
    return languages, scripts, currencies


def generate(ctx):
    languages, scripts, currencies = common_codes(ctx)

    def keep(locale, table, code):
        root = locale
        while ctx.data_parent(root):
            root = ctx.data_parent(root)
        if locale in FULL or root in FULL or ctx.data_parent(locale) in FULL:
            return True
        if table.startswith("language"):
            return code.split("-")[0] in languages
        if table.startswith("script"):
            return code in scripts
        if table.startswith("region"):
            return len(code) == 2
        if table == "currency":
            return code in currencies
        return True

    cache = {}

    def resolved(locale):
        if locale not in cache:
            cache[locale] = names(ctx, locale)
        return cache[locale]

    # The root tables: the most frequent symbol of each currency.
    root = {}
    for table in ("currency-symbol", "currency-narrow"):
        counts = {}
        for locale in ctx.locales:
            if not ctx.data_parent(locale):
                for code, symbol in resolved(locale)[table].items():
                    counts.setdefault(code, {}).setdefault(symbol, 0)
                    counts[code][symbol] += 1
        root[table] = {code: max(sorted(symbols), key=symbols.get) for code, symbols in counts.items()}

    rows, patterns = [], []
    for table in sorted(root):
        # A symbol that is the code is not in the root table: the lookup code gives the code.
        entries = [f"{code}:{symbol}|" for code, symbol in sorted(root[table].items()) if symbol != code]
        rows.append((f"und {table}", f"({common.rs('und ' + table)}, {common.rs(''.join(entries))})"))
    for locale in ctx.locales:
        own = resolved(locale)
        parent = ctx.data_parent(locale)
        inherited = resolved(parent) if parent else root
        for table in sorted(own):
            if table == "pattern":
                continue
            lines = []
            for code in sorted(own[table]):
                name = own[table][code]
                if name != inherited.get(table, {}).get(code) and keep(locale, table, code) and "|" not in name:
                    lines.append(f"{code}:{name}|")
            if lines:
                rows.append((f"{locale} {table}", f"({common.rs(locale + ' ' + table)}, {common.rs(''.join(lines))})"))
        if own["pattern"] and own["pattern"] != inherited.get("pattern"):
            patterns.append(f"({common.rs(locale)}, {common.rs(own['pattern']['locale'])}, {common.rs(own['pattern']['separator'])})")
    rows = [row for _, row in sorted(rows)]
    patterns.sort()
    out = common.table("NAMES", "(&str, &str)", rows, "\"locale table\" and the entries of the table: `code:name|`. Sorted by the first item.\nThe locale `und` is the root: all locales inherit from it.")
    out += common.table("PATTERNS", "(&str, &str, &str)", patterns, "A locale, its locale pattern, and its separator pattern.", 3)
    return {"crates/gloria-locale-data/src/tables/display.rs": out}
