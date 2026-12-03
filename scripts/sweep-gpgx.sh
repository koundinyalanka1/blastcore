#!/usr/bin/env bash
# Differential sweep against a locally built Genesis Plus GX libretro core.
# usage: scripts/sweep-gpgx.sh '<rom glob>' <frames> <tag> [our-core-library]
# Writes target/sweep_<tag>.txt (one line per ROM) and prints totals.
# Optional: needs the local GPGX core ($GPGX_CORE, see scripts/env.sh) and
# target/core_diff (built by scripts/check-gpgx-diff.sh); never used by the baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
glob=$1 frames=$2 tag=$3
ref=$GPGX_CORE
[ -f "$ref" ] && [ -x target/core_diff ] || { echo "skip: no local GPGX core or core_diff"; exit 0; }
lib=${4:-target/sweep_$tag.$DYLIB}
[ -n "${4:-}" ] || cp target/release/libblastcore.$DYLIB "$lib"
export INPUT="${INPUT:-300-305:3;500-505:3;700-705:8;900-905:3;1100-1105:8;1200-1260:7}"
# shellcheck disable=SC2086
ls $glob | xargs -P 8 -I{} sh -c "timeout 300 target/core_diff $lib $ref {} $frames 2>/dev/null | tail -1 || echo '{}: CRASH'" > "target/sweep_$tag.txt"
awk '{n++; d+=$4; r+=$7; if ($4 == 0) z++} END {print n" roms, diff frames "d", diff ram "r", identical "z}' "target/sweep_$tag.txt"
