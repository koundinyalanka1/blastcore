#!/usr/bin/env bash
# ARM instructions per frame of this tree's libretro core under qemu-user, and
# optionally of another revision's: a cost model for low-end ARM phones and TV
# boxes, whose in-order cores track instruction count more closely than an
# x86 host's frame time does.
# usage: scripts/arm-count.sh <rom> [warm] [frames]
# Builds the core as a static library for Android (aarch64-linux-android, or
# armv7-linux-androideabi with ARCH=a32, both as RetroPal builds them), links
# tests/arm_count.c statically with the NDK's clang, runs `warm` frames
# (default 3000) of core_bench's controller script and saves a state there,
# then counts the instructions of the next `frames` frames (default 30) from
# that state with qemu's in_asm and exec logs (tests/tb_count.c). Counting
# runs at about a second per frame.
# Environment: ARCH=a64|a32 (default a64); BASE=<revision> also measures that
# revision, built once from a clean export under target/arm-count/, and prints
# the change; NDK=<NDK root> (default $ANDROID_NDK_HOME, then
# $ANDROID_NDK_ROOT); FMT=rgb565 asks for 16-bit video.
# Linux only: needs qemu-user (qemu-aarch64, qemu-arm), the Android NDK and the
# Rust Android targets. Optional: needs ROMs, never used by the baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
rom=${1:?usage: scripts/arm-count.sh <rom> [warm] [frames]}
warm=${2:-3000}
frames=${3:-30}
arch=${ARCH:-a64}
case $arch in
  a64) target=aarch64-linux-android clang=aarch64-linux-android24-clang qemu=qemu-aarch64 ;;
  a32) target=armv7-linux-androideabi clang=armv7a-linux-androideabi24-clang qemu=qemu-arm ;;
  *) echo "arm-count: ARCH is a64 or a32" >&2; exit 2 ;;
esac
ndk=${NDK:-${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}}
cc_arm=$(ls "$ndk"/toolchains/llvm/prebuilt/*/bin/$clang 2>/dev/null | head -1)
[ -n "$cc_arm" ] || { echo "arm-count: set NDK to an Android NDK root" >&2; exit 2; }
command -v "$qemu" >/dev/null || { echo "arm-count: $qemu not found (qemu-user)" >&2; exit 2; }
[ -f "$rom" ] || { echo "arm-count: no ROM at $rom" >&2; exit 2; }
dir=target/arm-count
mkdir -p "$dir"
cc -std=gnu11 -O2 -Wall -Wextra -o "$dir/tb_count" tests/tb_count.c

# build <source root> <cargo target dir> <output program>
build() {
  CARGO_TARGET_DIR=$2 cargo +stable rustc --locked --offline --release --lib \
    --features libretro --target "$target" --crate-type staticlib \
    --manifest-path "$1/Cargo.toml" >&2
  # The NDK's static libc.a carries Rust standard library objects of its own;
  # the core's copies come first and are the ones kept.
  "$cc_arm" -std=gnu11 -O2 -static -o "$3" tests/arm_count.c \
    "$2/$target/release/libblastcore.a" -lm -ldl -Wl,--allow-multiple-definition
}

# count <program> <state file>: instructions per frame of the window
count() {
  [ -f "$2" ] || "$qemu" "$1" "$rom" "$warm" "$2"
  local out
  out=$("$qemu" -d in_asm,exec,nochain -D /dev/fd/3 "$1" "$rom" "$warm" "$2" "$frames" \
    3>&1 1>/dev/null | "$dir/tb_count" arm_count_mark "$arch") ||
    { echo "arm-count: counting failed: $out" >&2; exit 1; }
  echo $(($(echo "$out" | awk '{print $2}') / frames))
}

key=$arch-$(cksum < "$rom" | awk '{print $1}')-$warm
build "$PWD" "$PWD/$dir/target" "$dir/arm_count-new-$arch"
rm -f "$dir/new-$key.state"
new=$(count "$dir/arm_count-new-$arch" "$dir/new-$key.state")
name=$(basename "$rom")
if [ -n "${BASE:-}" ]; then
  base=$(git rev-parse --verify "$BASE^{commit}")
  old=$dir/arm_count-${base:0:12}-$arch
  if [ ! -f "$old" ]; then
    rm -rf "$dir/src"
    mkdir -p "$dir/src"
    git archive "$base" | tar -x -C "$dir/src"
    build "$PWD/$dir/src" "$PWD/$dir/target-base" "$old"
  fi
  was=$(count "$old" "$dir/${base:0:12}-$key.state")
  awk -v n="$name" -v a="$arch" -v w="$warm" -v f="$frames" -v b="${base:0:12}" -v o="$was" -v c="$new" \
    'BEGIN { printf "%s %s frames %d-%d: %s %d, this tree %d instructions per frame (%+.2f%%)\n",
             n, a, w, w + f - 1, b, o, c, (c / o - 1) * 100 }'
else
  echo "$name $arch frames $warm-$((warm + frames - 1)): $new instructions per frame"
fi
