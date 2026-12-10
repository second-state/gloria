#!/bin/sh
# Fetch the files of the Unicode Character Database that scripts/gen-locale-data.py (part `segment`) reads,
# into vendor/ucd (git-ignored). The Unicode version is pinned here. To change it, edit this line.
# It must be the version of crates/gloria-js/src/regexp/tables.rs.
# The files are data of the Unicode Consortium. Their license is the Unicode License V3 (https://www.unicode.org/license.txt).
set -eu
VERSION=17.0.0
cd "$(dirname "$0")/.."
DIR=vendor/ucd
if [ "$(cat "$DIR/.gloria-version" 2>/dev/null)" = "$VERSION" ]; then
    echo "ucd is already at $VERSION"
    exit 0
fi
mkdir -p "$DIR"
BASE="https://www.unicode.org/Public/$VERSION/ucd"
for FILE in \
    auxiliary/GraphemeBreakProperty.txt \
    auxiliary/WordBreakProperty.txt \
    auxiliary/SentenceBreakProperty.txt \
    auxiliary/GraphemeBreakTest.txt \
    auxiliary/WordBreakTest.txt \
    auxiliary/SentenceBreakTest.txt \
    DerivedCoreProperties.txt \
    emoji/emoji-data.txt
do
    curl -fsSL "$BASE/$FILE" -o "$DIR/$(basename "$FILE")"
done
echo "$VERSION" > "$DIR/.gloria-version"
echo "ucd fetched at $VERSION"
