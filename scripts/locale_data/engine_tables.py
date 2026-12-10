"""The alias table of the engine: the data that the canonicalization of a language tag needs (UTS 35, Annex C)."""

import os
import re

from . import common

TYPE = re.compile(r"^[a-z0-9]{3,8}(-[a-z0-9]{3,8})*$")


def generate(ctx):
    alias = ctx.load("cldr-core/supplemental/aliases.json")["supplemental"]["metadata"]["alias"]
    simple, complex_rules = [], []
    for source, value in alias["languageAlias"].items():
        target = value["_replacement"]
        if re.fullmatch(r"[a-z]{2,8}", source) and source != "und":
            simple.append((source, target))
        else:
            complex_rules.append((source, target))
    # UTS 35: use the rule with the most subtags first, then the alphabetical order. `und` is not a subtag here.
    complex_rules.sort(key=lambda rule: (-len([p for p in rule[0].split("-") if p != "und"]), rule[0]))
    out = common.pairs("LANGUAGE_ALIASES", simple, "A language subtag and its replacement. The replacement can have more than one subtag.")
    rows = [f"({common.rs(k)}, {common.rs(v)})" for k, v in complex_rules]
    out += common.table("COMPLEX_LANGUAGE_ALIASES", "(&str, &str)", rows, "Rules with more than one subtag in the source, in the order of use.", 3)
    out += common.pairs("SCRIPT_ALIASES", [(k, v["_replacement"]) for k, v in alias["scriptAlias"].items()])
    out += common.pairs(
        "REGION_ALIASES",
        [(k, v["_replacement"]) for k, v in alias["territoryAlias"].items()],
        "A region subtag and its replacement. More than one replacement is separated by a space.",
        6,
    )
    out += common.pairs("VARIANT_ALIASES", [(k, v["_replacement"]) for k, v in alias["variantAlias"].items()])
    out += common.pairs(
        "SUBDIVISION_ALIASES",
        [(k, v["_replacement"]) for k, v in alias["subdivisionAlias"].items()],
        "A subdivision and its replacement, for the `sd` and `rg` keys.",
        6,
    )
    # The types of the `-u-` and `-t-` keys.
    keys = {"u": [], "t": []}
    names = sorted(n for n in os.listdir(os.path.join(ctx.cldr, "cldr-bcp47", "bcp47")) if n.endswith(".json"))
    for name in names:
        data = ctx.load(f"cldr-bcp47/bcp47/{name}")["keyword"]
        for ext, entries in data.items():
            for key, types in entries.items():
                for type_name, info in types.items():
                    if type_name.startswith("_") or not isinstance(info, dict):
                        continue
                    if "_preferred" in info:
                        keys[ext].append((f"{key} {type_name}", info["_preferred"]))
                        continue
                    for other in info.get("_alias", "").split():
                        other = other.lower()
                        if TYPE.match(other) and other != type_name:
                            keys[ext].append((f"{key} {other}", type_name))
    out += common.pairs("UNICODE_TYPE_ALIASES", keys["u"], "\"key type\" of a `-u-` keyword and the preferred type.", 5)
    out += common.pairs("TRANSFORM_TYPE_ALIASES", keys["t"], "\"key type\" of a `-t-` field and the preferred type.", 5)
    return {"crates/gloria-js/src/builtins/intl/alias_tables.rs": out}
