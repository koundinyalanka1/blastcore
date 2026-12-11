#!/usr/bin/env bash
# macOS only: build Frameworks/Blastcore.xcframework (Rust player + rcheevos
# glue) for iOS devices and simulators. Needs Xcode and the rustup targets
# aarch64-apple-ios, aarch64-apple-ios-sim and x86_64-apple-ios.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out="$repo/target/ios"
rc="$here/third_party/rcheevos"
export CARGO_TARGET_DIR="$out/cargo" IPHONEOS_DEPLOYMENT_TARGET=13.0
rm -rf "$out/lib" "$here/ios/Frameworks/Blastcore.xcframework"
build() { # triple sdk clang-target
    (cd "$repo" && cargo +stable rustc --locked --release --lib --features player --target "$1" --crate-type staticlib)
    local objs="$out/obj/$1"
    mkdir -p "$objs"
    for f in "$here/src/sega_ra.c" "$rc"/src/*/*.c; do
        xcrun --sdk "$2" clang -target "$3" -O2 -w -DRC_CLIENT_SUPPORTS_HASH -I"$here/src" -I"$rc/include" -I"$rc/src" \
            -c "$f" -o "$objs/$(basename "$(dirname "$f")")_$(basename "${f%.c}").o"
    done
    mkdir -p "$out/lib/$1"
    libtool -static -no_warning_for_no_symbols -o "$out/lib/$1/libblastcore.a" "$CARGO_TARGET_DIR/$1/release/libblastcore.a" "$objs"/*.o
}
build aarch64-apple-ios iphoneos arm64-apple-ios13.0
build aarch64-apple-ios-sim iphonesimulator arm64-apple-ios13.0-simulator
build x86_64-apple-ios iphonesimulator x86_64-apple-ios13.0-simulator
mkdir -p "$out/lib/sim"
lipo -create "$out/lib/aarch64-apple-ios-sim/libblastcore.a" "$out/lib/x86_64-apple-ios/libblastcore.a" \
    -output "$out/lib/sim/libblastcore.a"
mkdir -p "$here/ios/Frameworks"
xcodebuild -create-xcframework \
    -library "$out/lib/aarch64-apple-ios/libblastcore.a" -headers "$here/src" \
    -library "$out/lib/sim/libblastcore.a" -headers "$here/src" \
    -output "$here/ios/Frameworks/Blastcore.xcframework"
