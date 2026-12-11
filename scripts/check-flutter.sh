#!/usr/bin/env bash
# Optional Flutter plugin check: builds host (Linux or macOS) copies of the
# player and RetroAchievements glue, runs the Android audio glue against a fake
# AAudio under AddressSanitizer, then `flutter analyze` and the plugin's Dart
# tests (player over FFI, RA against a local mock HTTP server).
# App builds happen in an app that depends on the plugin (RetroPal uses the
# libretro core instead).
# --android builds the Rust library for every ABI into jniLibs, links the JNI
#   glue for arm64 as the plugin's CMakeLists does, and checks that it exports
#   every Kotlin `external fun` (needs the Android NDK and Rust Android targets).
# --ios (macOS only) builds ios/Frameworks/Blastcore.xcframework (needs Xcode
#   and the Rust iOS targets), then type-checks the plugin's Swift against the
#   iOS simulator SDK and the Flutter engine (fetched by `flutter precache`).
set -euo pipefail
. scripts/env.sh
flutter=${FLUTTER:-$(command -v flutter || echo "$HOME/flutter/bin/flutter")}
if [[ ! -x $flutter ]]; then
    echo "SKIP: flutter not found"
    exit 0
fi
plugin="$PWD/flutter/blastcore"
rc=$plugin/third_party/rcheevos
out="$PWD/target/flutter-check"
export CARGO_TARGET_DIR="$out/build"
cargo +stable build --locked --offline --features player --release --lib
lib="$CARGO_TARGET_DIR/release"
cc -std=gnu11 -O2 -w -fPIC -shared -pthread -DRC_CLIENT_SUPPORTS_HASH -I"$plugin/src" -I"$rc/include" -I"$rc/src" \
    "$plugin/src/sega_ra.c" "$rc"/src/*/*.c -L"$lib" -lblastcore -Wl,-rpath,"$lib" -o "$lib/libsega_host.$DYLIB"
cmp include/sega_player.h "$plugin/src/sega_player.h"
# Android audio glue against a fake AAudio: an audio error racing stop.
cc -std=gnu11 -g -fsanitize=address -fno-omit-frame-pointer -w -I"$plugin/test/native/stub" -I"$plugin/src" \
    "$plugin/test/native/android_audio_race.c" "$plugin/src/sega_android.c" -pthread -o "$out/android_audio_race"
"$out/android_audio_race"
python3 "$plugin/tool/keep_symbols.py" --check
unset CARGO_TARGET_DIR
cd "$plugin"
"$flutter" pub get >/dev/null
"$flutter" analyze --no-fatal-infos
BLASTCORE_LIB_DIR="$lib" "$flutter" test

android_check() {
    bash tool/build_android.sh
    local ndk bin host_so=$out/android/libsega_host.so
    ndk=${ANDROID_NDK_HOME:-$(ls -d "${ANDROID_HOME:-$HOME/android-sdk}"/ndk/* | sort -V | tail -1)}
    bin=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)
    mkdir -p "$out/android"
    "$bin/aarch64-linux-android26-clang" -std=c11 -O2 -w -fPIC -shared -DRC_CLIENT_SUPPORTS_HASH \
        -Isrc -I"$rc/include" -I"$rc/src" src/sega_ra.c src/sega_android.c "$rc"/src/*/*.c \
        -Landroid/src/main/jniLibs/arm64-v8a -lblastcore -landroid -llog -laaudio \
        -Wl,-z,max-page-size=16384 -o "$host_so"
    local prefix=Java_com_yourmateapps_sega_blastcore_BlastcorePlugin_
    diff <(grep -rho 'external fun [A-Za-z0-9_]*' android/src/main/kotlin | awk '{print $3}' | sort) \
        <("$bin/llvm-nm" -D --defined-only "$host_so" | awk '{print $3}' | sed -n "s/^$prefix//p" | sort)
    echo "PASS: Android libraries built; the JNI glue exports every Kotlin external fun"
}

ios_check() {
    bash tool/build_ios.sh
    "$flutter" precache --ios >/dev/null
    local root sim
    root=$("$flutter" --version --machine | python3 -c 'import json, sys; print(json.load(sys.stdin)["flutterRoot"])')
    sim=$(ls -d "$root"/bin/cache/artifacts/engine/ios/Flutter.xcframework/ios-*simulator | head -1)
    xcrun --sdk iphonesimulator swiftc -typecheck -target "$(uname -m)-apple-ios13.0-simulator" \
        -F "$sim" ios/Classes/*.swift
    echo "PASS: iOS xcframework built; the plugin's Swift type-checks"
}

for arg in "$@"; do
    case $arg in
        --android) android_check ;;
        --ios) ios_check ;;
        *) echo "Unknown option: $arg" >&2; exit 2 ;;
    esac
done
