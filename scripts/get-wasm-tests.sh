#!/bin/sh
# Fetch the WebAssembly tests of web-platform-tests/wpt into vendor/wpt (git-ignored).
# `wasm/core/js` has the core tests of WebAssembly/spec (`test/core/*.wast`). The reference interpreter compiled
# them to scripts with binary modules, so the test runner needs no reader for the text format.
# `wasm/jsapi` has the tests of the JavaScript API, and `wasm/webapi` has the tests of the web parts.
# The commit hash is pinned here. To change it, edit this line.
set -eu
REV=65ff08ea63e406771f1e74d022093c11eb0639dc
cd "$(dirname "$0")/.."
DIR=vendor/wpt
if [ -d "$DIR/.git" ] && [ "$(git -C "$DIR" rev-parse HEAD 2>/dev/null)" = "$REV" ]; then
    echo "wpt is already at $REV"
    exit 0
fi
mkdir -p "$DIR"
git -C "$DIR" init -q
git -C "$DIR" remote add origin https://github.com/web-platform-tests/wpt.git 2>/dev/null || true
git -C "$DIR" sparse-checkout set wasm/core/js wasm/jsapi wasm/webapi wasm/serialization resources
git -C "$DIR" fetch -q --depth 1 --filter=blob:none origin "$REV"
git -C "$DIR" checkout -q FETCH_HEAD
echo "wpt fetched at $REV"
