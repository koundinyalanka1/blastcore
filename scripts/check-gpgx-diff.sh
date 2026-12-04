#!/usr/bin/env bash
# Optional differential check against a locally built Genesis Plus GX libretro
# core (GPGX_CORE, default local-media/gpgx/genesis_plus_gx_libretro.so or .dylib).
# Usage: bash scripts/check-gpgx-diff.sh [rom frames]...
set -euo pipefail
. scripts/env.sh
ref=$GPGX_CORE
if [[ ! -f $ref ]]; then
    echo "SKIP: Genesis Plus GX core not found ($ref)"
    exit 0
fi
cargo +stable build --locked --offline --features libretro --release --lib
mkdir -p target/libretro-check
cc -std=gnu11 -O2 -Wall -Wextra -o target/libretro-check/core_diff tests/core_diff.c -ldl -lm
if [[ $# -eq 0 ]]; then set -- tests/roms/genesis_smoke.bin 300; fi
status=0
while [[ $# -ge 2 ]]; do
    target/libretro-check/core_diff target/release/libblastcore.$DYLIB "$ref" "$1" "$2" 2>&1 \
        | grep -v 'should be located at\|is located at\|Frontend supports\|^Loading' || status=1
    shift 2
done
exit $status
