#!/usr/bin/env bash
# Exact comparison of this working tree's libretro core with another revision.
# Every ROM runs for the same frames in both builds with core_diff's scripted
# controls, and tests/core_hash.c hashes each frame's exact picture, audio
# samples and exposed memory. Use it to show that a speed-up or a refactor
# changes no output: any difference is listed with the first differing frame
# of each kind.
# usage: scripts/check-exact.sh <rom folder | list file | rom> [frames]
# A folder is searched recursively for .bin .md .gen .smd .sms .gg .sg .sc
# files; a .txt or .list file names one ROM per line. Frames default to 3000.
# Environment: BASE=<revision> (default HEAD) is built once from a clean
# export into target/exact/; JOBS (parallel runs, default: CPU count);
# CONTROLS, SEED, OPTS, STATE_EVERY, REWIND, SKIP and HASH_STATE pass through
# to core_hash (see tests/core_hash.c). The base build's hashes are cached under
# target/exact/.
# Exit status 1 if any ROM differs. Optional: needs ROMs, never used by the
# baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
src=${1:?usage: scripts/check-exact.sh <rom folder | list file | rom> [frames]}
src=${src%/}
frames=${2:-3000}
base=$(git rev-parse --verify "${BASE:-HEAD}^{commit}")
dir=target/exact
mkdir -p "$dir"
cc -std=gnu11 -O2 -Wall -Wextra -o "$dir/core_hash" tests/core_hash.c -ldl

cargo +stable build --locked --offline --features libretro --release --lib
new=$dir/new.$DYLIB
rm -f "$new" # macOS kills processes that load a library rewritten in place
cp "target/release/libblastcore.$DYLIB" "$new"
old=$dir/base-${base:0:12}.$DYLIB
if [ ! -f "$old" ]; then
    rm -rf "$dir/src"
    mkdir -p "$dir/src"
    git archive "$base" | tar -x -C "$dir/src"
    CARGO_TARGET_DIR="$PWD/$dir/target" cargo +stable build --locked --offline --features libretro \
        --release --lib --manifest-path "$dir/src/Cargo.toml"
    cp "$dir/target/release/libblastcore.$DYLIB" "$old"
fi

# The cache depends on everything that changes the base build's hashes.
key=$(printf '%s|%s|%s|%s|%s|%s|%s' "$base" "$frames" "${CONTROLS:-}" "${SEED:-}" "${OPTS:-}" \
    "${STATE_EVERY:-}" "${REWIND:-}" | cksum | cut -d' ' -f1)
# Newer variables join the key only when set, so older caches stay valid.
if [ -n "${SKIP:-}${HASH_STATE:-}" ]; then
    key=$(printf '%s|%s|%s' "$key" "${SKIP:-}" "${HASH_STATE:-}" | cksum | cut -d' ' -f1)
fi
cache=$dir/cache-${base:0:12}-$key out=$dir/run-$key
rm -rf "$out"
mkdir -p "$cache" "$out"
list=$out/list
if [ -d "$src" ]; then
    find "$src" -type f \( -iname '*.bin' -o -iname '*.md' -o -iname '*.gen' -o -iname '*.smd' \
        -o -iname '*.sms' -o -iname '*.gg' -o -iname '*.sg' -o -iname '*.sc' \) -print0 | sort -z
else
    case $src in
    *.txt | *.list) grep -v '^$' "$src" | tr '\n' '\0' ;;
    *) printf '%s\0' "$src" ;;
    esac
fi > "$list"
total=$(tr -cd '\0' < "$list" | wc -c | tr -d ' ')
jobs=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}
echo "$total ROMs, $frames frames each: $(git rev-parse --short "$base") against this tree" >&2
export EXACT_OLD=$old EXACT_NEW=$new EXACT_CACHE=$cache EXACT_OUT=$out EXACT_FRAMES=$frames \
    EXACT_BIN=$dir/core_hash
xargs -0 -n 1 -P "$jobs" bash -c '
    rom=$1
    id=$(printf "%s" "$rom" | cksum | cut -d" " -f1)
    # Renamed when complete, so a stopped run leaves no short cache entry.
    [ -s "$EXACT_CACHE/$id" ] || {
        "$EXACT_BIN" "$EXACT_OLD" "$rom" "$EXACT_FRAMES" > "$EXACT_CACHE/$id.part" 2>/dev/null
        mv "$EXACT_CACHE/$id.part" "$EXACT_CACHE/$id"
    }
    "$EXACT_BIN" "$EXACT_NEW" "$rom" "$EXACT_FRAMES" > "$EXACT_OUT/$id" 2>/dev/null || true
    if cmp -s "$EXACT_CACHE/$id" "$EXACT_OUT/$id"; then
        printf "same\t%s\n" "$rom"
    else
        # First differing frame of each kind; "end" when a run stopped early.
        res=$(paste -d" " "$EXACT_CACHE/$id" "$EXACT_OUT/$id" | awk "
            NF != 8 { if (!e) e = NR }
            NF == 8 && \$2 != \$6 && !v { v = \$1 }
            NF == 8 && \$3 != \$7 && !a { a = \$1 }
            NF == 8 && \$4 != \$8 && !m { m = \$1 }
            END { printf \"%s%s%s%s\", v ? \" video@\" v : \"\", a ? \" audio@\" a : \"\",
                  m ? \" memory@\" m : \"\", e ? \" end@\" e : \"\" }")
        printf "DIFF\t%s\t%s\n" "$rom" "${res# }"
    fi
' _ < "$list" | tee "$out/summary.tsv" | grep -v '^same' || true
same=$(grep -c '^same' "$out/summary.tsv" || true)
echo "$same of $total identical over $frames frames (details in $out)"
[ "$same" = "$total" ]
