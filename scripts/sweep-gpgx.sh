#!/usr/bin/env bash
# Differential sweep against a locally built Genesis Plus GX libretro core.
# usage: scripts/sweep-gpgx.sh <rom folder | 'glob'> <frames> <tag> [our-core-library]
# A folder is searched recursively for .bin .md .gen .smd .sms .gg .sg .sc
# files. Every ROM runs in tests/core_diff.c with the scripted controls (see
# docs/DIAGNOSTICS.md), which compares video, audio and work RAM on every frame.
# Results go to target/sweep_<tag>.tsv, one tab-separated line per ROM:
#   rom frames video video_first audio audio_first ram ram_first gain_db
# (TIMEOUT or CRASH in the second column when core_diff failed). Totals per
# folder are printed.
# Environment: JOBS (parallel runs, default: CPU count), TIMEOUT (seconds per
# ROM, default 1800), BASE=<tag> also lists the ROMs that diverge earlier than
# in target/sweep_<tag>.tsv, LAST=1 keeps each ROM's last frame as PPMs under
# target/sweep_<tag>/, QUIET=1 drops the progress line printed (on stderr) as
# each ROM finishes. CONTROLS, SEED, INPUT and AUDIO_* pass through to core_diff,
# and so does OPTIONS, which by default picks GPGX's FM chips that were read
# from the die (OPTIONS= for its own defaults).
# Optional: needs the local GPGX core ($GPGX_CORE, see scripts/env.sh) and a
# release build of the core; never used by the baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
src=${1%/} frames=$2 tag=$3
export OPTIONS="${OPTIONS-ym2612=nuked (ym2612);ym2413_core=nuked}"
ref=$GPGX_CORE
[ -f "$ref" ] || { echo "skip: no local GPGX core ($ref)"; exit 0; }
if [ ! -x target/core_diff ] || [ tests/core_diff.c -nt target/core_diff ]; then
    cc -std=gnu11 -O2 -Wall -Wextra -o target/core_diff tests/core_diff.c -ldl -lm
fi
lib=${4:-target/sweep_$tag.$DYLIB}
if [ -z "${4:-}" ]; then
    [ -f target/release/libblastcore.$DYLIB ] || { echo "build the release core first (scripts/check-gpgx-diff.sh)"; exit 1; }
    rm -f "$lib" # macOS kills processes that load a library rewritten in place
    cp target/release/libblastcore.$DYLIB "$lib"
fi
tbin=$(type -P timeout || type -P gtimeout) || { echo "Missing prerequisite: timeout" >&2; exit 2; }
out=target/sweep_$tag.tsv list=target/sweep_$tag.list
if [ -d "$src" ]; then
    find "$src" -type f \( -iname '*.bin' -o -iname '*.md' -o -iname '*.gen' -o -iname '*.smd' \
        -o -iname '*.sms' -o -iname '*.gg' -o -iname '*.sg' -o -iname '*.sc' \) -print0
else
    # shellcheck disable=SC2086
    for f in $src; do if [ -f "$f" ]; then printf '%s\0' "$f"; fi; done
fi | sort -z > "$list"
jobs=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}
total=$(tr -cd '\0' < "$list" | wc -c | tr -d ' ')
export SWEEP_LIB=$lib SWEEP_REF=$ref SWEEP_FRAMES=$frames SWEEP_TIMEOUT=${TIMEOUT:-1800} \
    SWEEP_TBIN=$tbin SWEEP_LAST=${LAST:-} SWEEP_DIR=target/sweep_$tag SWEEP_OUT=$out \
    SWEEP_TOTAL=$total SWEEP_START=$(date +%s) SWEEP_QUIET=${QUIET:-} SWEEP_ROOT=$src
echo "$total ROMs, $frames frames each, $jobs at a time; results in $out" >&2
[ -z "${LAST:-}" ] || mkdir -p "$SWEEP_DIR"
: > "$out"
rmdir "$out.lock" 2>/dev/null || true
xargs -0 -n 1 -P "$jobs" bash -c '
    rom=$1
    if [ -n "$SWEEP_LAST" ]; then
        d=$SWEEP_DIR/$(basename "$rom"); mkdir -p "$d"
        export DUMP=$SWEEP_FRAMES DUMP_DIR=$d
    fi
    line=$("$SWEEP_TBIN" "$SWEEP_TIMEOUT" target/core_diff "$SWEEP_LIB" "$SWEEP_REF" "$rom" "$SWEEP_FRAMES" 2>/dev/null) \
        && code=0 || code=$?
    case $code in
    0 | 1) ;;
    124) line=$(printf "%s\tTIMEOUT" "$rom") ;;
    *) line=$(printf "%s\tCRASH\t%s" "$rom" "$code") ;;
    esac
    # One worker at a time appends and reports, so the count runs in order.
    until mkdir "$SWEEP_OUT.lock" 2>/dev/null; do sleep 0.05; done
    printf "%s\n" "$line" >> "$SWEEP_OUT"
    if [ -n "$SWEEP_QUIET" ]; then rmdir "$SWEEP_OUT.lock"; exit 0; fi
    # Progress: count, elapsed, estimated time left, first differing frames.
    n=$(wc -l < "$SWEEP_OUT" | tr -d " ")
    t=$(( $(date +%s) - SWEEP_START ))
    left=$(( t * (SWEEP_TOTAL - n) / n ))
    hms() { printf "%d:%02d:%02d" $(($1 / 3600)) $(($1 / 60 % 60)) $(($1 % 60)); }
    IFS=$(printf "\t") read -r _ _ v vf a af r rf _ <<< "$line"
    case $v in
    TIMEOUT | CRASH) res=$v ;;
    *) res=""
       [ "$v" = 0 ] || res="$res video@$vf"
       [ "$a" = 0 ] || res="$res audio@$af"
       [ "$r" = 0 ] || res="$res ram@$rf"
       res=${res:- same} ;;
    esac
    name=${rom#"$SWEEP_ROOT"/}
    printf "[%*d/%d] %s, about %s left  %-34s %s\n" ${#SWEEP_TOTAL} "$n" "$SWEEP_TOTAL" \
        "$(hms $t)" "$(hms $left)" "${res# }" "$name" >&2
    rmdir "$SWEEP_OUT.lock"
' _ < "$list"
rm -f "$list"

# Totals per folder: ROMs, ROMs fully identical in video, audio and RAM (and
# in each alone), failed runs, and the mean gain (ours minus GPGX, dB).
awk -F'\t' -v root="$src" '
function group(p,   d) {
    d = p; sub(/\/[^\/]*$/, "", d)
    if (index(d, root) == 1) d = substr(d, length(root) + 1)
    sub(/^\//, "", d)
    return d == "" ? "." : d
}
{
    g = group($1); n[g]++
    if ($2 !~ /^[0-9]+$/) { fail[g]++; next }
    v = $3 == 0; a = $5 == 0; r = $7 == 0
    vid[g] += v; aud[g] += a; ram[g] += r; all[g] += v && a && r
    if ($9 != "-") { gain[g] += $9; gn[g]++ }
}
END {
    printf "%-28s %6s %9s %7s %7s %7s %6s %8s\n", "folder", "roms", "identical", "video", "audio", "ram", "failed", "gain dB"
    for (g in n) {
        printf("%-28s %6d %9d %7d %7d %7d %6d %8s\n", g, n[g], all[g], vid[g], aud[g], ram[g], fail[g],
            gn[g] ? sprintf("%.1f", gain[g] / gn[g]) : "-") | "sort"
        N += n[g]; A += all[g]; V += vid[g]; U += aud[g]; R += ram[g]; F += fail[g]; G += gain[g]; GN += gn[g]
    }
    close("sort")
    printf "%-28s %6d %9d %7d %7d %7d %6d %8s\n", "total", N, A, V, U, R, F, GN ? sprintf("%.1f", G / GN) : "-"
}' "$out"
echo "results: $out (identical = every frame matched; video, audio, ram = ROMs matching in that alone)"

if [ -n "${BASE:-}" ] && [ -f "target/sweep_$BASE.tsv" ]; then
    echo "Earlier divergences than in $BASE (rom, kind, frame before -> now; 0 = never):"
    awk -F'\t' 'NR == FNR { base[$1] = $0; next }
    ($1 in base) {
        split(base[$1], b, "\t")
        if (b[2] ~ /^[0-9]+$/ && $2 !~ /^[0-9]+$/) { print $1 "\t" $2; next }
        if (b[2] !~ /^[0-9]+$/ || $2 !~ /^[0-9]+$/) next
        for (k = 4; k <= 8; k += 2)
            if ($k > 0 && (b[k] == 0 || $k < b[k]))
                print $1 "\t" (k == 4 ? "video" : k == 6 ? "audio" : "ram") "\t" b[k] " -> " $k
    }' "target/sweep_$BASE.tsv" "$out"
fi
