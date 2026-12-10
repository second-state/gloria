"""Number symbols and patterns, currencies, and units. Also the digit table of the engine."""

from . import common

SEP = "|"
ORDER = ["zero", "one", "two", "few", "many", "other"]
SYMBOLS = ["decimal", "group", "percentSign", "plusSign", "minusSign", "exponential", "perMille", "infinity", "nan", "approximatelySign", "timeSeparator"]

# The simple units that ECMA-402 sanctions.
UNITS = """
acre bit byte celsius centimeter day degree fahrenheit fluid-ounce foot gallon gigabit gigabyte gram hectare hour inch
kilobit kilobyte kilogram kilometer liter megabit megabyte meter microsecond mile mile-scandinavian milliliter millimeter
millisecond minute month nanosecond ounce percent petabyte pound second stone terabit terabyte week yard year
""".split()

# The currencies that get names in each locale. All other currencies get names only in the locales of NAME_LOCALES.
MAJOR = """
USD EUR JPY GBP CNY CHF CAD AUD NZD HKD TWD KRW INR BRL MXN RUB SEK NOK DKK PLN CZK HUF TRY ILS SAR AED EGP ZAR SGD THB
IDR MYR PHP VND BDT PKR IRR AFN XTS XXX
""".split()
NAME_LOCALES = ["en", "zh", "zh-Hant"]
# The languages that get units, and symbols for all currencies. The other languages get the root patterns for a unit
# and the data of the currencies of MAJOR only. This keeps the tables small.
FULL = "en zh de fr es pt it nl ja ko th vi id ar he fa hi bn ru uk pl cs tr sv da nb fi el".split()


def full(name):
    return name.split("-")[0] in FULL


def join(items):
    """Join the items with the separator. No item can contain the separator."""
    items = list(items)
    assert all(SEP not in item for item in items), items
    return SEP.join(items)


def plural_map(entry, prefix):
    """`category=text` for each category, without the categories that have the text of `other`."""
    other = entry.get(prefix + "other")
    out = []
    for category in ORDER:
        text = entry.get(prefix + category)
        if text is not None and (category == "other" or text != other):
            out.append(f"{category}={text}")
    return join(out)


def compact(formats):
    """`magnitude category pattern` for each compact pattern, without the categories that have the pattern of `other`."""
    out = []
    for key, pattern in formats.items():
        # The key is `1000-count-one`. A key with `-alt-` is a second form.
        parts = key.split("-")
        if len(parts) != 3:
            continue
        magnitude = len(parts[0]) - 1
        if parts[2] != "other" and formats.get(f"{parts[0]}-count-other") == pattern:
            continue
        out.append(f"{magnitude} {parts[2]} {pattern}")
    return join(out)


def numbers_record(numbers, system, units):
    symbols = numbers[f"symbols-numberSystem-{system}"]
    decimal = numbers[f"decimalFormats-numberSystem-{system}"]
    currency = numbers[f"currencyFormats-numberSystem-{system}"]
    misc = numbers.get(f"miscPatterns-numberSystem-{system}", {})
    patterns = [
        decimal["standard"],
        numbers[f"percentFormats-numberSystem-{system}"]["standard"],
        numbers[f"scientificFormats-numberSystem-{system}"]["standard"],
        currency["standard"],
        currency.get("accounting", currency["standard"]),
        misc.get("range", "{0}–{1}"),
    ]
    spacing = currency.get("currencySpacing", {}).get("beforeCurrency", {}).get("insertBetween", " ")
    fields = [
        common.rs(join(symbols.get(name, "") for name in SYMBOLS)),
        numbers.get("minimumGroupingDigits", "1"),
        common.rs(join(patterns)),
        common.rs(compact(decimal.get("short", {}).get("decimalFormat", {}))),
        common.rs(compact(decimal.get("long", {}).get("decimalFormat", {}))),
        common.rs(spacing),
        common.rs(plural_map(currency, "unitPattern-count-")),
    ]
    return "Numbers(" + ", ".join(fields) + ")"


def unit_keys(long_units):
    """The CLDR key of each sanctioned unit and of each `x-per-y` unit that CLDR has a pattern for."""
    keys = {}
    for key in long_units:
        if "-" not in key:
            continue
        name = key.split("-", 1)[1]
        if name in UNITS:
            keys[name] = key
        elif "-per-" in name:
            first, second = name.split("-per-", 1)
            if first in UNITS and second in UNITS:
                keys[name] = key
    return keys


def unit_text(entry):
    text = plural_map(entry, "unitPattern-count-")
    if "perUnitPattern" in entry:
        text += SEP + "per=" + entry["perUnitPattern"]
    return text


def generate(ctx):
    files = {}

    # The digit table of the engine: the numbering systems with simple digits (ECMA-402, table "Numbering systems with simple digit mappings").
    systems = ctx.load("cldr-core/supplemental/numberingSystems.json")["supplemental"]["numberingSystems"]
    rows = [f"({common.rs(name)}, {common.rs(info['_digits'])})" for name, info in sorted(systems.items()) if info["_type"] == "numeric"]
    doc = "A numbering system with simple digits, and its ten digits from 0 to 9."
    files["crates/gloria-js/src/builtins/intl/numberformat/digits.rs"] = common.table("NUMBERING_SYSTEMS", "(&str, &str)", rows, doc, 4)

    out = "use super::Numbers;\n\n"

    # Symbols and patterns.
    records = {}
    for name in ctx.locales:
        numbers = ctx.main("cldr-numbers-full", name, "numbers")["numbers"]
        units = ctx.main("cldr-units-full", name, "units")["units"]
        for key in numbers:
            if key.startswith("symbols-numberSystem-"):
                system = key.rsplit("-", 1)[1]
                if f"decimalFormats-numberSystem-{system}" in numbers and f"currencyFormats-numberSystem-{system}" in numbers:
                    records[(name, system)] = numbers_record(numbers, system, units)
    rows = []
    # The key is one text. Sort by the text: the engine does a binary search.
    for (name, system), record in sorted(records.items(), key=lambda item: item[0][0] + "/" + item[0][1]):
        parent = ctx.data_parent(name)
        if parent is None or records.get((parent, system)) != record:
            rows.append(f"({common.rs(name + '/' + system)}, {record})")
    doc = "The symbols and patterns of `locale/numbering system`. An entry that is not here is the entry of the parent locale."
    out += common.table("NUMBERS", "(&str, Numbers)", rows, doc)

    # Currencies.
    fractions = ctx.load("cldr-core/supplemental/currencyData.json")["supplemental"]["currencyData"]["fractions"]
    rows = [f"({common.rs(code)}, {info['_digits']})" for code, info in sorted(fractions.items()) if code != "DEFAULT" and info["_digits"] != "2"]
    out += common.table("CURRENCY_DIGITS", "(&str, u8)", rows, "The number of fraction digits of a currency. A currency that is not here has 2.", 10)
    english = ctx.main("cldr-numbers-full", "en", "currencies")["numbers"]["currencies"]
    codes = sorted(code for code in english if len(code) == 3 and code.isupper())
    out += common.table("CURRENCY_CODES", "&str", [common.rs(code) for code in codes], "The currency codes.", 16)
    currencies = {}
    for name in ctx.locales:
        data = ctx.main("cldr-numbers-full", name, "currencies")["numbers"]["currencies"]
        base = name if name in NAME_LOCALES else None
        parent = name
        while base is None and parent is not None:
            parent = ctx.parent(parent)
            if parent in NAME_LOCALES:
                base = parent
        entries = {}
        for code in codes:
            if not full(name) and code not in MAJOR:
                continue
            entry = data.get(code, {})
            symbol = entry.get("symbol", code)
            narrow = entry.get("symbol-alt-narrow", symbol)
            names = plural_map(entry, "displayName-count-") if (base is not None or code in MAJOR) else ""
            if not names and "displayName" in entry and (base is not None or code in MAJOR):
                names = "other=" + entry["displayName"]
            # An empty symbol is the code. An empty narrow symbol is the symbol.
            if symbol != code or narrow != symbol or names:
                entries[code] = join(["" if symbol == code else symbol, "" if narrow == symbol else narrow]) + SEP + names
        currencies[name] = entries
    rows = []
    for name in ctx.locales:
        parent = ctx.data_parent(name)
        inherited = currencies[parent] if parent else {}
        items = [f"({common.rs(code)}, {common.rs(text)})" for code, text in sorted(currencies[name].items()) if inherited.get(code) != text]
        # A code that the parent has and the locale does not have gets an empty entry.
        items += [f"({common.rs(code)}, \"\")" for code in sorted(inherited) if code not in currencies[name]]
        if items:
            rows.append(f"({common.rs(name)}, &[{', '.join(sorted(items))}])")
    doc = (
        "The currencies of a locale: the code, then `symbol`, `narrow symbol`, and the names `category=name`, separated by `|`.\n"
        "An empty symbol is the code. An empty narrow symbol is the symbol.\n"
        "A locale has only the entries that are different from the entries of its parent. An empty entry means: no data."
    )
    out += common.table("CURRENCIES", "(&str, &[(&str, &str)])", rows, doc)

    # Units.
    units = {}
    per = {}
    for name in ctx.locales:
        data = ctx.main("cldr-units-full", name, "units")["units"]
        keys = unit_keys(data["long"]) if full(name) else {}
        entries = {}
        for unit, key in keys.items():
            texts = [unit_text(data[width].get(key, {})) for width in ("long", "short", "narrow")]
            # An empty text for the narrow width means: the same as the short width.
            if texts[2] == texts[1]:
                texts[2] = ""
            entries[unit] = texts
        units[name] = entries
        per[name] = [data[width].get("per", {}).get("compoundUnitPattern", "{0}/{1}") for width in ("long", "short", "narrow")]
    rows = []
    for name in ctx.locales:
        parent = ctx.data_parent(name)
        inherited = units[parent] if parent else {}
        items = []
        for unit, texts in sorted(units[name].items()):
            if inherited.get(unit) != texts:
                items.append(f"({common.rs(unit)}, [{', '.join(common.rs(t) for t in texts)}])")
        if items:
            rows.append(f"({common.rs(name)}, &[{', '.join(items)}])")
    doc = (
        "The units of a locale: the unit, then the patterns for the widths long, short, and narrow.\n"
        "The patterns of one width are `category=pattern` and `per=pattern`, separated by `|`. An empty narrow text is the short text.\n"
        "A locale has only the units that are different from the units of its parent."
    )
    out += common.table("UNITS", "(&str, &[(&str, [&str; 3])])", rows, doc)
    rows = []
    for name in ctx.locales:
        parent = ctx.data_parent(name)
        if parent is None or per[parent] != per[name]:
            rows.append(f"({common.rs(name)}, [{', '.join(common.rs(t) for t in per[name])}])")
    out += common.table("PER", "(&str, [&str; 3])", rows, "The pattern of `x per y` for the widths long, short, and narrow.", 2)
    files["crates/gloria-locale-data/src/tables/number.rs"] = out
    return files
