#!/usr/bin/env python3
"""Generate the Rust tables for `Intl` from CLDR JSON.

Usage: scripts/gen-locale-data.py [--cldr DIR] [part...]

Run scripts/get-cldr.sh first. The default DIR is vendor/cldr-json.
Each part is one module in scripts/locale_data/. A part writes one or more Rust files:
- `engine_tables` writes the alias table of the engine (crates/gloria-js/src/builtins/intl/alias_tables.rs).
- All other parts write the tables of the data crate (crates/gloria-locale-data/src/tables/).
Without a part name, the script runs all parts. The script uses only the standard library.
"""

import importlib
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)

from locale_data import common  # noqa: E402

# The parts, in the order in which they run. A part that has no module yet is skipped.
PARTS = [
    "engine_tables",
    "core",
    "number",
    "plural",
    "list",
    "relative",
    "display",
    "duration",
    "collation",
    "segment",
]


def main():
    args = sys.argv[1:]
    cldr = os.path.join(ROOT, "vendor", "cldr-json")
    if args[:1] == ["--cldr"]:
        cldr = args[1]
        args = args[2:]
    if not os.path.isdir(os.path.join(cldr, "cldr-json", "cldr-core")):
        sys.exit(f"cannot find CLDR JSON in {cldr}. Run scripts/get-cldr.sh first, or give --cldr.")
    ctx = common.Context(cldr, ROOT)
    for name in args or PARTS:
        try:
            module = importlib.import_module(f"locale_data.{name}")
        except ModuleNotFoundError as error:
            if error.name != f"locale_data.{name}":
                raise
            continue
        for path, text in module.generate(ctx).items():
            full = os.path.join(ROOT, path)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w", encoding="utf-8") as out:
                out.write(getattr(module, "header", common.header)(ctx, name) + text)
            print(f"{path}: {os.path.getsize(full)} bytes")


if __name__ == "__main__":
    main()
