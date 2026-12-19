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
echo "Core artifacts: target/libretro-check/"
