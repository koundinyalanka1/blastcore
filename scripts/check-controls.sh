#!/usr/bin/env bash
# Check that the scripted button presses reach the games, in both cores.
# usage: scripts/check-controls.sh <rom | folder>...
# Each ROM runs twice through tests/core_diff.c against the local Genesis Plus
# GX core: with the scripted controls (docs/DIAGNOSTICS.md) and with
# CONTROLS=off. The per-frame hashes of each core's picture and work RAM
# (HASH_LOG) show the first frame at which the input changes the game. Folders
# are searched recursively like scripts/sweep-gpgx.sh does.
# Results go to target/controls_<tag>.tsv, one line per ROM:
#   rom ours_first ref_first verdict video_first ram_first
# ours_first/ref_first: first frame the presses changed that core (0 = never).
# verdict: same (both cores react at the same frame), differ (both react, at
# different frames), ours-only, ref-only, or none (the presses never reach the
# game: extend FRAMES or change the script). video_first and ram_first are the
# first frames at which the scripted run differs from GPGX (0 = never).
# Environment: FRAMES (default 3000), SAMPLE=n (n ROMs spread evenly over each
# folder), TAG (default controls), JOBS, TIMEOUT (seconds per run, default 900),
# CONTROLS and SEED (passed to the scripted run). Optional: needs the local GPGX
# core and a release build of the libretro core; never used by the baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
[ $# -gt 0 ] || { sed -n '2,3p' "$0" | sed 's/^# //'; exit 2; }
[ -f "$GPGX_CORE" ] || { echo "skip: no local GPGX core ($GPGX_CORE)"; exit 0; }
if [ ! -x target/core_diff ] || [ tests/core_diff.c -nt target/core_diff ]; then
    cc -std=gnu11 -O2 -Wall -Wextra -o target/core_diff tests/core_diff.c -ldl -lm
fi
[ -f target/release/libblastcore.$DYLIB ] || { echo "build the release core first (cargo build --release --features libretro --lib)"; exit 1; }
tag=${TAG:-controls}
lib=target/controls_$tag.$DYLIB
rm -f "$lib" # macOS kills processes that load a library rewritten in place
cp target/release/libblastcore.$DYLIB "$lib"
tbin=$(type -P timeout || type -P gtimeout) || { echo "Missing prerequisite: timeout" >&2; exit 2; }
out=target/controls_$tag.tsv list=target/controls_$tag.list
: > "$list"
for src in "$@"; do
    src=${src%/}
    if [ -d "$src" ]; then
        find "$src" -type f \( -iname '*.bin' -o -iname '*.md' -o -iname '*.gen' -o -iname '*.smd' \
            -o -iname '*.sms' -o -iname '*.gg' -o -iname '*.sg' -o -iname '*.sc' \) -print0 | sort -z |
            if [ -n "${SAMPLE:-}" ]; then
                # Spread SAMPLE picks evenly over the sorted list.
                tr '\0' '\n' | awk -v n="$SAMPLE" '{ a[NR] = $0 } END {
                    k = NR < n ? NR : n
                    for (i = 0; i < k; i++) printf "%s%c", a[int(i * NR / k) + 1], 0 }'
            else
                cat
            fi
    else
        printf '%s\0' "$src"
    fi
done >> "$list"
total=$(tr -cd '\0' < "$list" | wc -c | tr -d ' ')
jobs=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}
frames=${FRAMES:-3000}
echo "$total ROMs, $frames frames each, with and without the scripted controls; results in $out" >&2
export CHK_LIB=$lib CHK_REF=$GPGX_CORE CHK_FRAMES=$frames CHK_TIMEOUT=${TIMEOUT:-900} \
    CHK_TBIN=$tbin CHK_OUT=$out CHK_TOTAL=$total CHK_START=$(date +%s) CHK_CONTROLS=${CONTROLS:-auto}
: > "$out"
rmdir "$out.lock" 2>/dev/null || true
xargs -0 -n 1 -P "$jobs" bash -c '
    rom=$1
    d=$(mktemp -d)
    run() { "$CHK_TBIN" "$CHK_TIMEOUT" target/core_diff "$CHK_LIB" "$CHK_REF" "$rom" "$CHK_FRAMES" 2>/dev/null; }
    HASH_LOG=$d/off CONTROLS=off run > /dev/null && c1=0 || c1=$?
    line=$(HASH_LOG=$d/on CONTROLS=$CHK_CONTROLS run) && c2=0 || c2=$?
    if [ "$c1" -gt 1 ] || [ "$c2" -gt 1 ]; then
        res=$(printf "%s\t0\t0\tfailed\t0\t0" "$rom")
    else
        IFS=$(printf "\t") read -r _ _ _ vf _ _ _ rf _ <<< "$line"
        res=$(paste -d " " "$d/on" "$d/off" | awk -v rom="$rom" -v vf="$vf" -v rf="$rf" "
            !o && \$2 != \$5 { o = \$1 }
            !r && \$3 != \$6 { r = \$1 }
            END {
                v = !o && !r ? \"none\" : o == r ? \"same\" : !r ? \"ours-only\" : !o ? \"ref-only\" : \"differ\"
                printf \"%s\t%d\t%d\t%s\t%d\t%d\", rom, o, r, v, vf, rf
            }")
    fi
    rm -rf "$d"
    until mkdir "$CHK_OUT.lock" 2>/dev/null; do sleep 0.05; done
    printf "%s\n" "$res" >> "$CHK_OUT"
    n=$(wc -l < "$CHK_OUT" | tr -d " ")
    t=$(( $(date +%s) - CHK_START ))
    IFS=$(printf "\t") read -r _ o r v _ _ <<< "$res"
    printf "[%*d/%d] %d:%02d  %-9s ours %5s  GPGX %5s  %s\n" ${#CHK_TOTAL} "$n" "$CHK_TOTAL" \
        $((t / 60)) $((t % 60)) "$v" "$o" "$r" "$(basename "$rom")" >&2
    rmdir "$CHK_OUT.lock"
' _ < "$list"
rm -f "$list"

awk -F'\t' '
{ n++; c[$4]++ }
END {
    printf "%d ROMs: ", n
    split("same differ ours-only ref-only none failed", k, " ")
    for (i = 1; i <= 6; i++) printf "%s%s %d", (i > 1 ? ", " : ""), k[i], c[k[i]] + 0
    print ""
}' "$out"
if awk -F'\t' '$4 == "none" { found = 1; print "  no effect: " $1 } END { exit !found }' "$out"; then :; fi
echo "results: $out (rom, first frame input changed ours / GPGX, verdict, first video / RAM divergence)"
