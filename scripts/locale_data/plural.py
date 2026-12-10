"""The plural rules of each locale: cardinal rules, ordinal rules, and plural ranges."""

from . import common

SEP = "|"
ORDER = ["zero", "one", "two", "few", "many", "other"]


def find(ctx, table, locale):
    """The entry of the locale or of its nearest parent in a table that CLDR keys by language."""
    name = locale
    while name is not None:
        if name in table:
            return table[name]
        name = ctx.parent(name)
    return {}


def rules(entry):
    """`category=condition` for each category that has a condition, in the order of the categories."""
    out = []
    for category in ORDER:
        text = entry.get(f"pluralRule-count-{category}")
        if text is None:
            continue
        condition = text.split("@")[0].strip()
        if condition:
            out.append(f"{category}={condition}")
    return SEP.join(out)


def ranges(entry):
    out = []
    for key, result in entry.items():
        # The key is `pluralRange-start-<category>-end-<category>`.
        parts = key.split("-")
        out.append(f"{parts[2]} {parts[4]} {result}")
    return ",".join(sorted(out))


def generate(ctx):
    supplemental = "cldr-core/supplemental/"
    cardinal = ctx.load(supplemental + "plurals.json")["supplemental"]["plurals-type-cardinal"]
    ordinal = ctx.load(supplemental + "ordinals.json")["supplemental"]["plurals-type-ordinal"]
    range_table = ctx.load(supplemental + "pluralRanges.json")["supplemental"]["plurals"]
    record = {}
    for name in ctx.locales:
        record[name] = (rules(find(ctx, cardinal, name)), rules(find(ctx, ordinal, name)), ranges(find(ctx, range_table, name)))
    rows = []
    for name in ctx.locales:
        parent = ctx.data_parent(name)
        if parent is None or record[parent] != record[name]:
            rows.append("(" + ", ".join(common.rs(text) for text in (name,) + record[name]) + ")")
    doc = (
        "A locale, its cardinal rules, its ordinal rules, and its plural ranges. A locale that is not here has the rules of its parent.\n"
        "The rules are `category=condition`, separated by `|`. A range is `start end result`, separated by a comma."
    )
    out = common.table("PLURALS", "(&str, &str, &str, &str)", rows, doc)
    return {"crates/gloria-locale-data/src/tables/plural.rs": out}
