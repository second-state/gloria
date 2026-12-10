#!/bin/sh
# Fetch tc39/test262 into vendor/test262 (git-ignored). The commit hash is pinned here. To change it, edit this line.
set -eu
REV=6688321c936914503983d6145cd88f8ab3f3ec5a
cd "$(dirname "$0")/.."
DIR=vendor/test262
if [ -d "$DIR/.git" ] && [ "$(git -C "$DIR" rev-parse HEAD)" = "$REV" ]; then
    echo "test262 is already at $REV"
    exit 0
fi
mkdir -p "$DIR"
git -C "$DIR" init -q
git -C "$DIR" remote add origin https://github.com/tc39/test262.git 2>/dev/null || true
git -C "$DIR" fetch -q --depth 1 origin "$REV"
git -C "$DIR" checkout -q FETCH_HEAD
echo "test262 fetched at $REV"
