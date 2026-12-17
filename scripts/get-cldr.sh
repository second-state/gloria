#!/bin/sh
# Fetch unicode-org/cldr-json into vendor/cldr-json (git-ignored). The release tag is pinned here. To change it, edit this line.
# CLDR is data of the Unicode Consortium. Its license is the Unicode License V3 (https://www.unicode.org/license.txt).
# Only the packages that scripts/gen-locale-data.py reads are checked out.
#
# The collation data is not in cldr-json. It comes from unicode-org/cldr into vendor/cldr-collation: the root collation
# with its test files (common/uca) and the rules of the locales (common/collation).
# The release is the last one with the data of Unicode 17.0.0 (the version of the engine). CLDR 49 has Unicode 18.
set -eu
TAG=49.0.0
COLLATION_TAG=release-48-2
cd "$(dirname "$0")/.."

DIR=vendor/cldr-collation
if [ "$(cat "$DIR/.gloria-tag" 2>/dev/null)" = "$COLLATION_TAG" ]; then
    echo "the collation data is already at $COLLATION_TAG"
else
    mkdir -p "$DIR"
    git -C "$DIR" init -q
    git -C "$DIR" remote add origin https://github.com/unicode-org/cldr.git 2>/dev/null || true
    git -C "$DIR" sparse-checkout set --no-cone \
        '/common/collation/*.xml' \
        '/common/uca/FractionalUCA_SHORT.txt' \
        '/common/uca/CollationTest_CLDR_*_SHORT.txt'
    git -C "$DIR" fetch -q --depth 1 --filter=blob:none origin "refs/tags/$COLLATION_TAG"
    git -C "$DIR" checkout -q FETCH_HEAD
    echo "$COLLATION_TAG" > "$DIR/.gloria-tag"
    echo "the collation data fetched at $COLLATION_TAG"
fi

DIR=vendor/cldr-json
if [ -d "$DIR/.git" ] && [ "$(cat "$DIR/.gloria-tag" 2>/dev/null)" = "$TAG" ] && [ -d "$DIR/cldr-json/cldr-cal-roc-full" ]; then
    echo "cldr-json is already at $TAG"
    exit 0
fi
mkdir -p "$DIR"
git -C "$DIR" init -q
git -C "$DIR" remote add origin https://github.com/unicode-org/cldr-json.git 2>/dev/null || true
git -C "$DIR" sparse-checkout set --cone \
    cldr-json/cldr-core \
    cldr-json/cldr-bcp47 \
    cldr-json/cldr-numbers-full \
    cldr-json/cldr-units-full \
    cldr-json/cldr-misc-full \
    cldr-json/cldr-dates-full \
    cldr-json/cldr-cal-buddhist-full \
    cldr-json/cldr-cal-chinese-full \
    cldr-json/cldr-cal-coptic-full \
    cldr-json/cldr-cal-dangi-full \
    cldr-json/cldr-cal-ethiopic-full \
    cldr-json/cldr-cal-hebrew-full \
    cldr-json/cldr-cal-indian-full \
    cldr-json/cldr-cal-islamic-full \
    cldr-json/cldr-cal-japanese-full \
    cldr-json/cldr-cal-persian-full \
    cldr-json/cldr-cal-roc-full \
    cldr-json/cldr-localenames-full
git -C "$DIR" fetch -q --depth 1 --filter=blob:none origin "refs/tags/$TAG"
git -C "$DIR" checkout -q FETCH_HEAD
echo "$TAG" > "$DIR/.gloria-tag"
echo "cldr-json fetched at $TAG"
