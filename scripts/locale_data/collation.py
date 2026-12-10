"""The collation table of the data crate.

CLDR JSON has no collation data. The table in this file is copied by hand from the collation files of CLDR
(`common/collation/<locale>.xml` of unicode-org/cldr), for the locales in the list of locales. It has only the
data that the engine can use: the default of `ignorePunctuation` (the setting `alternate=shifted`), and the
tailorings that are expansions.
"""

from . import common

# German: `&AE<<ä<<<Ä &OE<<ö<<<Ö &UE<<ü<<<Ü` in the collations `phonebook` and `search` (de.xml).
GERMAN = [("ä", "ae"), ("Ä", "AE"), ("ö", "oe"), ("Ö", "OE"), ("ü", "ue"), ("Ü", "UE")]

# locale: (ignore punctuation, {collation type: expansions}). `standard` and `search` are not types of the `co` key.
DATA = {
    "de": (False, {"phonebk": GERMAN, "search": GERMAN}),
    # th.xml: `[alternate shifted]`.
    "th": (True, {}),
}


def generate(ctx):
    rows = []
    for locale in sorted(DATA):
        if locale not in ctx.locales:
            continue
        ignore, tailorings = DATA[locale]
        parts = []
        for name in sorted(tailorings):
            pairs = ", ".join(f"({common.rs(a)}, {common.rs(b)})" for a, b in tailorings[name])
            parts.append(f"({common.rs(name)}, &[{pairs}])")
        rows.append(f"({common.rs(locale)}, {str(ignore).lower()}, &[{', '.join(parts)}])")
    doc = "A locale, the default of `ignorePunctuation`, and the tailorings: the collation type and its expansions.\nA locale that is not here has the data of its parent, or the root order."
    out = "/// One tailoring: the collation type, and the pairs of a string and the string that it sorts as.\n"
    out += "pub type Tailoring = (&'static str, &'static [(&'static str, &'static str)]);\n\n"
    out += common.table("COLLATIONS", "(&str, bool, &[Tailoring])", rows, doc)
    return {"crates/gloria-locale-data/src/tables/collation.rs": out}
