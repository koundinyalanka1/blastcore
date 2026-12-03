#!/usr/bin/env bash
# Offline RetroAchievements client check: builds the threaded player, the
# Flutter plugin's rcheevos glue (vendored rcheevos) and a mock-server test.
set -euo pipefail
plugin=flutter/blastcore
rc=$plugin/third_party/rcheevos
out="$PWD/target/ra-client-check"
mkdir -p "$out"
export CARGO_TARGET_DIR="$out/build"
cargo +stable build --locked --offline --features player --release --lib
cc -std=gnu11 -O1 -w -pthread -DRC_CLIENT_SUPPORTS_HASH -Iinclude -I"$plugin/src" -I"$rc/include" -I"$rc/src" \
    tests/ra_client_check.c "$plugin/src/sega_ra.c" "$rc"/src/client/*.c \
    "$rc"/src/api/*.c "$rc"/src/runtime/*.c "$rc"/src/util/*.c "$rc"/src/hash/*.c \
    -L"$CARGO_TARGET_DIR/release" -lblastcore -Wl,-rpath,"$CARGO_TARGET_DIR/release" -ldl -lm -o "$out/ra_client_check"
"$out/ra_client_check" tests/roms/genesis_smoke.bin
