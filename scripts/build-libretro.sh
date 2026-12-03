#!/usr/bin/env bash
# Builds the libretro core for one Rust target and copies it to the requested
# file. Makefile.libretro passes its make variables as BLASTCORE_* environment
# variables; see the variable list there. Usage: build-libretro.sh build|clean
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

action=${1:-build}
cargo=${CARGO:-cargo}
command -v "$cargo" >/dev/null 2>&1 || cargo=$HOME/.cargo/bin/cargo

cc=${BLASTCORE_CC:-}
target=${BLASTCORE_RUST_TARGET:-}
platform=${BLASTCORE_PLATFORM:-}
sdk=${BLASTCORE_IOSSDK:-}

# The compiler's own target triple decides the Rust target, so the NDK clang
# for an ABI, or an iOS wrapper that pins -target, needs no extra variable.
triple=
if [ -n "$cc" ]; then
  # shellcheck disable=SC2086 # like make, CC may carry flags
  triple=$($cc -print-target-triple 2>/dev/null || true)
fi
if [ -z "$target" ]; then
  case $triple in
    aarch64*-linux-android*) target=aarch64-linux-android ;;
    arm*-linux-android*) target=armv7-linux-androideabi ;;
    x86_64*-linux-android*) target=x86_64-linux-android ;;
    i686*-linux-android*) target=i686-linux-android ;;
    arm64*-apple-ios*-simulator | aarch64*-apple-ios*-simulator) target=aarch64-apple-ios-sim ;;
    x86_64*-apple-ios*) target=x86_64-apple-ios ;;
    arm64*-apple-ios* | aarch64*-apple-ios*) target=aarch64-apple-ios ;;
    *)
      case $platform:$sdk in
        ios*:*simulator*) target=aarch64-apple-ios-sim ;;
        ios*) target=aarch64-apple-ios ;;
        android*) echo "build-libretro: an Android build needs CC (the NDK clang for the ABI) or RUST_TARGET" >&2; exit 2 ;;
      esac
      ;;
  esac
fi

case $target in
  *-android*) ext=so default_out=blastcore_libretro_android.so ;;
  *-apple-ios*) ext=dylib default_out=blastcore_libretro_ios.dylib ;;
  '')
    case $(uname -s) in
      Darwin) ext=dylib default_out=blastcore_libretro.dylib ;;
      *) ext=so default_out=blastcore_libretro.so ;;
    esac
    ;;
  *) echo "build-libretro: unsupported Rust target $target" >&2; exit 2 ;;
esac
out=${BLASTCORE_TARGET:-$default_out}
export CARGO_TARGET_DIR=$root/target/libretro
built=$CARGO_TARGET_DIR/${target:+$target/}release/libblastcore.$ext

if [ "$action" = clean ]; then
  rm -rf "$CARGO_TARGET_DIR/${target:-release}" "$out"
  exit 0
fi

envs=()
if [ -n "$target" ] && [ -n "$cc" ]; then
  var=CARGO_TARGET_$(printf '%s' "$target" | tr 'a-z-' 'A-Z_')_LINKER
  envs+=("$var=${cc%% *}")
fi
case $target in
  *-apple-ios*)
    # Minimum iOS: the wrapper's -target (ios15.0), else 15.0.
    min=$(printf '%s' "$triple" | sed -nE 's/.*-ios([0-9]+\.[0-9]+).*/\1/p')
    envs+=("IPHONEOS_DEPLOYMENT_TARGET=${min:-15.0}")
    ;;
esac

# Link flags reach the final link only. Cargo's cdylib link already makes a
# shared library with its own export list, so the generic flags are dropped.
set -f
link=()
# shellcheck disable=SC2086 # flag lists are whitespace-separated, as in make
for flag in ${BLASTCORE_LDFLAGS:-} ${BLASTCORE_SHARED:-}; do
  case $flag in
    -shared | -dynamiclib | -fPIC | -fpic | -Wl,--version-script=*) ;;
    *) link+=(-C "link-arg=$flag") ;;
  esac
done
set +f
version=$(printf '%s' "${BLASTCORE_GIT_VERSION:-}" | tr -d '"' | sed 's/^ *//; s/ *$//')
envs+=("BLASTCORE_GIT_VERSION=$version")

env ${envs[@]+"${envs[@]}"} "$cargo" rustc --locked --offline --release --lib \
  --features libretro ${target:+--target "$target"} --crate-type cdylib \
  -- ${link[@]+"${link[@]}"}
cp "$built" "$out"
echo "build-libretro: ${target:-host} -> $out"
