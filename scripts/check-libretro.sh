#!/usr/bin/env bash
# Invoke from the repository root: bash scripts/check-libretro.sh
# Offline headless checks (Linux or macOS); no frontend, ROM download or external headers.
set -euo pipefail
if [[ ! -f Cargo.toml || ! -f tests/libretro_smoke.c ]]; then
    echo "Run this script from the repository root." >&2
    exit 2
fi
. scripts/env.sh
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"

# Explicit host target prevents inherited cross-compilation settings from
# selecting another platform's library. Keep every generated artifact below target/.
host=$(rustc +stable -vV | sed -n 's/^host: //p')
export CARGO_TARGET_DIR="$PWD/target/libretro-check/build"
out="$PWD/target/libretro-check"
mkdir -p "$out"
# A cold build must not use up the callback deadlock watchdog.
tests=(cargo +stable test --locked --offline --features libretro --target "$host" --lib)
"${tests[@]}" --no-run
timeout 180 "${tests[@]}" libretro::tests
cargo +stable build --locked --offline --features libretro \
    --target "$host" --release --lib
cc -std=c11 -O2 -Wall -Wextra -Werror -pedantic tests/libretro_smoke.c \
    -ldl -o "$out/libretro_smoke"
rm -f "$out/blastcore_libretro.$DYLIB" # macOS kills processes that load a library rewritten in place
cp "$CARGO_TARGET_DIR/$host/release/libblastcore.$DYLIB" "$out/blastcore_libretro.$DYLIB"
cp packaging/blastcore_libretro.info "$out/blastcore_libretro.info"
# Timeout makes a callback-query deadlock a failing check, not a hung build.
timeout 60 "$out/libretro_smoke" "$out/blastcore_libretro.$DYLIB" tests/roms/genesis_smoke.bin
# Check the actual 16-bit video callbacks against a separate conversion
# of XRGB8888. Audio, exposed memory and state must also match per frame.
cc -std=gnu11 -O2 -Wall -Wextra -Werror tests/core_hash.c -ldl -o "$out/core_hash"
bash scripts/make-scd-disc.sh "$out/formats"
for sys in genesis pico sms gg sg; do
    ext=$sys
    case $sys in genesis|pico) ext=md ;; esac
    cp "tests/roms/${sys}_smoke.bin" "$out/formats/$sys.$ext"
done
(
    cd "$out/formats" # core_hash uses the current directory for the CD BIOS
    unset CONTROLS SEED OPTS BITMASKS SKIP FMT HASH_AS PAD_TRACE AXIS_TRACE
    export STATE_EVERY=5 HASH_STATE=1 REWIND=4,9
    hash_frames() {
        timeout 30 "$out/core_hash" "$out/blastcore_libretro.$DYLIB" "$1" 12
    }
    if FMT=invalid hash_frames genesis.md > /dev/null 2>&1; then
        echo "core_hash accepted an invalid pixel format" >&2
        exit 1
    fi
    "$out/core_hash" --write-pad genesis.md 360 >script.pad
    replay() {
        timeout 30 "$out/core_hash" "$out/blastcore_libretro.$DYLIB" genesis.md 360
    }
    FMT=rgb565 replay >script.expected
    FMT=rgb565 CONTROLS=off PAD_TRACE=script.pad replay >script.actual
    cmp script.expected script.actual
    if PAD_TRACE=script.pad hash_frames genesis.md >/dev/null 2>&1; then
        echo "core_hash accepted an oversized input trace" >&2
        exit 1
    fi
    for rom in genesis.md pico.md sms.sms gg.gg sg.sg game.iso; do
        for fmt in rgb565 0rgb1555; do
            FMT=xrgb8888 HASH_AS=$fmt hash_frames "$rom" > "$rom.$fmt.expected"
            FMT=$fmt hash_frames "$rom" > "$rom.$fmt.actual"
            cmp "$rom.$fmt.expected" "$rom.$fmt.actual"
        done
        echo "16-bit video, audio, RAM and states matched for $rom"
    done
)
# A second copy of the same core exercises both benchmark orders without
# needing a reference emulator. No CI timing threshold depends on host load.
if command -v python3 >/dev/null; then
    cc -std=gnu11 -O2 -Wall -Wextra -Werror tests/core_bench.c -ldl -o "$out/core_bench"
    python3 tests/test_frame_pacing.py
    timeout 120 python3 tests/test_frame_sweep.py
fi
echo "Core artifacts: target/libretro-check/"
