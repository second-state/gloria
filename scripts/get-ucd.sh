#!/bin/sh
# Fetch the files of the Unicode Character Database that scripts/gen-locale-data.py (part `segment`),
# scripts/gen-case-tables.py, scripts/gen-bidi-tables.py, scripts/gen-linebreak-tables.py, and
# scripts/gen-vertical-tables.py read, into
# vendor/ucd (git-ignored).
# The test crates/gloria/tests/bidi_conformance.rs reads BidiTest.txt and BidiCharacterTest.txt from there, and
# crates/gloria/tests/linebreak_conformance.rs reads LineBreakTest.txt. The Unicode version is pinned here.
# To change it, edit this line. It must be the version of crates/gloria-js/src/regexp/tables.rs.
# The files are data of the Unicode Consortium. Their license is the Unicode License V3 (https://www.unicode.org/license.txt).
set -eu
VERSION=17.0.0
cd "$(dirname "$0")/.."
DIR=vendor/ucd
FILES="
    auxiliary/GraphemeBreakProperty.txt
    auxiliary/WordBreakProperty.txt
    auxiliary/SentenceBreakProperty.txt
    auxiliary/GraphemeBreakTest.txt
    auxiliary/WordBreakTest.txt
    auxiliary/SentenceBreakTest.txt
    DerivedCoreProperties.txt
    emoji/emoji-data.txt
    UnicodeData.txt
    SpecialCasing.txt
    CaseFolding.txt
    extracted/DerivedBidiClass.txt
    BidiBrackets.txt
    BidiMirroring.txt
    BidiTest.txt
    BidiCharacterTest.txt
    LineBreak.txt
    EastAsianWidth.txt
    auxiliary/LineBreakTest.txt
    VerticalOrientation.txt
"
if [ "$(cat "$DIR/.gloria-version" 2>/dev/null)" != "$VERSION" ]; then
    rm -rf "$DIR"
fi
mkdir -p "$DIR"
BASE="https://www.unicode.org/Public/$VERSION/ucd"
FETCHED=0
for FILE in $FILES; do
    if [ ! -f "$DIR/$(basename "$FILE")" ]; then
        curl -fsSL "$BASE/$FILE" -o "$DIR/$(basename "$FILE")"
        FETCHED=1
    fi
done
echo "$VERSION" > "$DIR/.gloria-version"
if [ "$FETCHED" = 1 ]; then
    echo "ucd fetched at $VERSION"
else
    echo "ucd is already at $VERSION"
fi
