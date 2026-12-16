#!/bin/sh
# Run each case of the stack probe (crates/gloria/examples/stack_probe.rs) on threads with small and large stacks.
# Each run is one process, because a stack overflow stops the process. The exit code is 1 when a run does not
# end with "ok". A JavaScript error in the "ok" line is a correct result.
#
#   scripts/stack-probe.sh            all cases at 128, 256, 1024, and 8192 KB
#   scripts/stack-probe.sh -v         also print the result line of each run
#   SIZES="128" JOBS=4 TIME_LIMIT=60 scripts/stack-probe.sh
set -eu
cd "$(dirname "$0")/.."
cargo build --release -p gloria --example stack_probe
# A copy of the program: another build, or a build cache, can remove the file while the cases run.
DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
cp target/release/examples/stack_probe "$DIR/"
B="$DIR/stack_probe"
SIZES="${SIZES:-128 256 1024 8192}"
# The time limit of one run, in seconds. A run that is longer counts as a crash.
export TIME_LIMIT="${TIME_LIMIT:-300}"
OUT="$DIR/out"

for c in $("$B" list); do
    for k in $SIZES; do
        echo "$c $k"
    done
done | xargs -P "${JOBS:-8}" -L 1 sh -c '
    r=$(perl -e "alarm shift; exec @ARGV" "$TIME_LIMIT" "$0" "$1" "$2" 2>/dev/null | tail -1) || true
    case "$r" in
        ok*) echo "$1 $2 ok $r" ;;
        *) echo "$1 $2 CRASH $r" ;;
    esac' "$B" > "$OUT"

for c in $("$B" list); do
    line="$c"
    for k in $SIZES; do
        line="$line | $(grep "^$c $k " "$OUT" | cut -d' ' -f3)"
    done
    echo "$line"
done
if [ "${1:-}" = "-v" ]; then
    sort "$OUT" | cut -c1-120
fi
BAD=$(grep -c ' CRASH' "$OUT" || true)
echo "runs that did not end with ok: $BAD"
[ "$BAD" -eq 0 ]
