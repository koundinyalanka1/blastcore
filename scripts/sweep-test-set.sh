#!/usr/bin/env bash
# Sweep a local test set of user-supplied ROMs against Genesis Plus GX.
# usage: scripts/sweep-test-set.sh <root> [frames] [tag]
# Runs <root>/md, <root>/sms, <root>/gg and <root>/sg (each with its
# subfolders; <root>/32x is skipped, neither core emulates the 32X) for frames
# frames (default 10000) through scripts/sweep-gpgx.sh, writing
# target/sweep_<tag>_<system>.tsv (default tag: testset). BASE=<tag> lists, per
# system, the ROMs that diverge earlier than in that earlier sweep. The layout
# and the comparison are described in docs/DIAGNOSTICS.md. Optional: needs the
# local GPGX core; never used by the baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
root=${1:?usage: scripts/sweep-test-set.sh <root> [frames] [tag]}
frames=${2:-10000} tag=${3:-testset}
[ -f "$GPGX_CORE" ] || { echo "skip: no local GPGX core ($GPGX_CORE)"; exit 0; }
cargo +stable build --locked --offline --features libretro --release --lib
lib=target/sweep_$tag.$DYLIB
# Replace, never overwrite: macOS kills processes that load a library
# rewritten in place.
rm -f "$lib"
cp target/release/libblastcore.$DYLIB "$lib"
for sys in md sms gg sg; do
    [ -d "$root/$sys" ] || continue
    echo "== $sys"
    BASE=${BASE:+${BASE}_$sys} bash scripts/sweep-gpgx.sh "$root/$sys" "$frames" "${tag}_$sys" "$lib"
done
