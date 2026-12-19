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
# that state with qemu's in_asm and exec logs (tests/tb_count.c). SETTLE
# advances both builds by this many uncounted frames after loading the
# state (default 0), using the same ongoing input script. Counting
# runs at about a second per frame. FROM_BOOT=1 skips the save and restore,
# which also sends all the warmup frames through the tracer (slow).
# ARCH=host counts this host's
# instructions instead, with a native build under callgrind (a few frames a
# second).
# Environment: ARCH=a64|a32|host (default a64); BASE=<revision> also measures
# that revision, built once from a clean export under target/arm-count/, and
# prints the change; NDK=<NDK root> (default $ANDROID_NDK_HOME, then
# $ANDROID_NDK_ROOT); FMT=rgb565 asks for 16-bit video. Runs for several ROMs
# may go in parallel.
# Linux only: needs qemu-user (qemu-aarch64, qemu-arm), the Android NDK and the
# Rust Android targets, or valgrind for ARCH=host. Optional: needs ROMs, never
# used by the baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
rom=${1:?usage: scripts/arm-count.sh <rom> [warm] [frames]}
warm=${2:-3000}
frames=${3:-30}
settle=${SETTLE:-0}
from_boot=${FROM_BOOT:-0}
[[ $from_boot == 0 || $from_boot == 1 ]] || { echo "arm-count: FROM_BOOT must be 0 or 1" >&2; exit 2; }
for value in "$warm" "$frames" "$settle"; do
  [[ $value =~ ^(0|[1-9][0-9]{0,8})$ ]] || { echo "arm-count: invalid frame count: $value" >&2; exit 2; }
done
(( frames > 0 )) || { echo "arm-count: frames must be positive" >&2; exit 2; }
start=$((warm + settle))
arch=${ARCH:-a64}
case $arch in
  a64) target=aarch64-linux-android clang=aarch64-linux-android24-clang qemu=qemu-aarch64 ;;
  a32) target=armv7-linux-androideabi clang=armv7a-linux-androideabi24-clang qemu=qemu-arm ;;
  host) target= qemu= ;;
  *) echo "arm-count: ARCH is a64, a32 or host" >&2; exit 2 ;;
esac
if [ "$arch" = host ]; then
  command -v valgrind >/dev/null || { echo "arm-count: valgrind not found" >&2; exit 2; }
else
  ndk=${NDK:-${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}}
  cc_arm=$(ls "$ndk"/toolchains/llvm/prebuilt/*/bin/$clang 2>/dev/null | head -1)
  [ -n "$cc_arm" ] || { echo "arm-count: set NDK to an Android NDK root" >&2; exit 2; }
  command -v "$qemu" >/dev/null || { echo "arm-count: $qemu not found (qemu-user)" >&2; exit 2; }
fi
[ -f "$rom" ] || { echo "arm-count: no ROM at $rom" >&2; exit 2; }
dir=target/arm-count
mkdir -p "$dir"
tmp=$(mktemp -d "$dir/run.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
cc -std=gnu11 -O2 -Wall -Wextra -o "$tmp/tb_count" tests/tb_count.c

# build <source root> <cargo target dir> <output program>; replaces the
# program in one step, for runs in parallel.
build() {
  if [ "$arch" = host ]; then
    CARGO_TARGET_DIR=$2 cargo +stable rustc --locked --offline --release --lib \
      --features libretro --crate-type staticlib --manifest-path "$1/Cargo.toml" >&2
    cc -std=gnu11 -O2 -o "$3.$$" tests/arm_count.c "$2/release/libblastcore.a" -lm -ldl -lpthread
  else
    CARGO_TARGET_DIR=$2 cargo +stable rustc --locked --offline --release --lib \
      --features libretro --target "$target" --crate-type staticlib \
      --manifest-path "$1/Cargo.toml" >&2
    # The NDK's static libc.a carries Rust standard library objects of its
    # own; the core's copies come first and are the ones kept.
    "$cc_arm" -std=gnu11 -O2 -static -o "$3.$$" tests/arm_count.c \
      "$2/$target/release/libblastcore.a" -lm -ldl -Wl,--allow-multiple-definition
  fi
  mv -f "$3.$$" "$3"
}

# count <program> <state file>: instructions per frame of the window
count() {
  local state=$2
  if [ "$from_boot" = 1 ]; then
    state=-
  elif [ ! -f "$state" ]; then
    # Bash clears errexit in command substitutions. Stop here on startup
    # failure instead of trying to count from a missing state.
    if [ "$arch" = host ]; then
      "$1" "$rom" "$warm" "$state.$$" || return 1
    else
      "$qemu" "$1" "$rom" "$warm" "$state.$$" || return 1
    fi
    mv -f "$state.$$" "$state" || return 1
  fi
  local out
  if [ "$arch" = host ]; then
    valgrind --tool=callgrind --toggle-collect=arm_count_window --callgrind-out-file="$tmp/cg" \
      "$1" "$rom" "$warm" "$state" "$frames" "$settle" >/dev/null 2>"$tmp/cg.err" ||
      { echo "arm-count: callgrind failed: $(tail -3 "$tmp/cg.err")" >&2; exit 1; }
    out="total $(grep -E '^(summary|totals):' "$tmp/cg" | head -1 | awk '{print $2}')"
  else
    out=$("$qemu" -d in_asm,exec,nochain -D /dev/fd/3 "$1" "$rom" "$warm" "$state" "$frames" "$settle" \
      3>&1 1>/dev/null | "$tmp/tb_count" arm_count_mark "$arch") ||
      { echo "arm-count: counting failed: $out" >&2; exit 1; }
  fi
  echo $(($(echo "$out" | awk '{print $2}') / frames))
}

key=$arch-$(cksum < "$rom" | awk '{print $1}')-$warm
build "$PWD" "$PWD/$dir/target" "$dir/arm_count-new-$arch"
# This tree's state is saved afresh by the program just built, in this run's
# own directory.
new=$(count "$dir/arm_count-new-$arch" "$tmp/new-$key.state")
name=$(basename "$rom")
if [ "$from_boot" = 1 ]; then name="$name (from boot)"; fi
if [ -n "${BASE:-}" ]; then
  base=$(git rev-parse --verify "$BASE^{commit}")
  # A cached executable must support the same arguments as the current harness.
  old=$dir/arm_count-${base:0:12}-$arch-$(cksum < tests/arm_count.c | awk '{print $1}')
  # One run at a time builds a base revision.
  exec 9>"$dir/base.lock"
  flock 9
  if [ ! -f "$old" ]; then
    rm -rf "$dir/src"
    mkdir -p "$dir/src"
    git archive "$base" | tar -x -C "$dir/src"
    build "$PWD/$dir/src" "$PWD/$dir/target-base" "$old"
  fi
  flock -u 9
  was=$(count "$old" "$dir/${base:0:12}-$key.state")
  awk -v n="$name" -v a="$arch" -v w="$start" -v f="$frames" -v b="${base:0:12}" -v o="$was" -v c="$new" \
    'BEGIN { printf "%s %s frames %d-%d: %s %d, this tree %d instructions per frame (%+.2f%%)\n",
             n, a, w, w + f - 1, b, o, c, (c / o - 1) * 100 }'
else
  echo "$name $arch frames $start-$((start + frames - 1)): $new instructions per frame"
fi
