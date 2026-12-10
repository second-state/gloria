#!/bin/sh
# Fetch unicode-org/cldr-json into vendor/cldr-json (git-ignored). The release tag is pinned here. To change it, edit this line.
# CLDR is data of the Unicode Consortium. Its license is the Unicode License V3 (https://www.unicode.org/license.txt).
# Only the packages that scripts/gen-locale-data.py reads are checked out.
set -eu
TAG=49.0.0
cd "$(dirname "$0")/.."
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
