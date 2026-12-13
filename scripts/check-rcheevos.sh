#!/usr/bin/env bash
# Optional offline RetroAchievements check. Needs rcheevos and libretro-common
# checkouts (default: local-media/rcheevos, local-media/lrcommon; fetch them with
# scripts/setup-local-media.sh); skips if absent.
set -euo pipefail
. scripts/env.sh
rc=${RCHEEVOS_DIR:-local-media/rcheevos}
lr=${LIBRETRO_COMMON_DIR:-local-media/lrcommon}
if [[ ! -f $rc/include/rc_runtime.h || ! -f $lr/include/libretro.h ]]; then
    if [[ ${BLASTCORE_REQUIRE_RCHEEVOS:-0} == 1 ]]; then
        echo "Missing required rcheevos/libretro-common headers ($rc, $lr)" >&2
        exit 1
    fi
    echo "SKIP: rcheevos/libretro-common not found ($rc, $lr)"
    exit 0
fi
out="$PWD/target/libretro-check"
mkdir -p "$out"
export CARGO_TARGET_DIR="$PWD/target/rcheevos-build"
cargo +stable build --locked --offline --features libretro --release --lib
cc -std=gnu11 -O1 -w -I"$rc/include" -I"$rc/src" -I"$rc/src/libretro" -I"$lr/include" \
    tests/rcheevos_check.c "$rc"/src/libretro/rc_libretro.c \
    "$rc"/src/runtime/*.c "$rc"/src/util/*.c "$rc"/src/hash/*.c -ldl -lm -o "$out/rcheevos_check"
core=$CARGO_TARGET_DIR/release/libblastcore.$DYLIB
"$out/rcheevos_check" "$core" tests/roms/genesis_smoke.bin md
for sys in sms gg sg; do
    cp tests/roms/${sys}_smoke.bin "$out/${sys}_smoke.$sys"
    "$out/rcheevos_check" "$core" "$out/${sys}_smoke.$sys" $sys
done
# Sega CD: authored boot ROM as the BIOS and a synthetic one-track disc.
bash scripts/make-scd-disc.sh "$out/scd"
"$out/rcheevos_check" "$core" "$out/scd/game.cue" scd "$out/scd"
