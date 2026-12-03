#!/usr/bin/env bash
# Build the Rust player library for every Android ABI into android/src/main/jniLibs.
# Needs ANDROID_NDK_HOME (or ANDROID_HOME/ndk/<version>) and the rustup targets.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
ndk=${ANDROID_NDK_HOME:-$(ls -d "${ANDROID_HOME:-$HOME/android-sdk}"/ndk/* | sort -V | tail -1)}
bin="$ndk/toolchains/llvm/prebuilt/$(uname -s | tr A-Z a-z)-x86_64/bin"
export CARGO_TARGET_DIR="$repo/target/android"
for pair in arm64-v8a:aarch64-linux-android armeabi-v7a:armv7-linux-androideabi x86_64:x86_64-linux-android; do
    abi=${pair%%:*} triple=${pair#*:}
    clang=$triple; [[ $triple == armv7* ]] && clang=armv7a-linux-androideabi
    var=CARGO_TARGET_$(tr a-z- A-Z_ <<< "$triple")_LINKER
    export "$var=$bin/${clang}26-clang"
    (cd "$repo" && cargo +stable build --locked --offline --release --lib --features player --target "$triple" \
        --config "target.$triple.rustflags=['-C','link-arg=-Wl,-z,max-page-size=16384','-C','link-arg=-Wl,-soname,libblastcore.so']")
    mkdir -p "$here/android/src/main/jniLibs/$abi"
    cp "$CARGO_TARGET_DIR/$triple/release/libblastcore.so" "$here/android/src/main/jniLibs/$abi/"
done
