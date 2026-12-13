#!/usr/bin/env bash
# Fetch the optional reference tools and freeware fixtures used by the roadmap's
# differential work into the ignored local-media/ folder. Needs git, network
# access once, and make plus a C compiler for the GPGX build. Nothing here is
# committed, and the offline baseline (scripts/check.sh) never requires it.
# Existing checkouts are verified in place. Move one aside to fetch it again.
#
# usage: bash scripts/setup-local-media.sh [component...]
#   rcheevos      rcheevos sources for scripts/check-rcheevos.sh
#   lrcommon      libretro-common (libretro.h) for scripts/check-rcheevos.sh
#   gpgx          Genesis Plus GX libretro core, built, plus an uninstrumented copy
#   roms          retrobrews md-games and sms-games into local-media/roms/{md,sms}
#   z80           zexdoc/zexall Z80 exercisers (z80_zex test)
#   m68k-vectors  SingleStepTests/m68000 v1, about 130 MiB (m68000_vectors test)
# Default: every component except m68k-vectors. Use "all" for everything.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
media=local-media
mkdir -p "$media"

# Pinned revisions keep differential numbers reproducible. Update a pin
# deliberately and record the new sweep baseline in ROADMAP.md.
RCHEEVOS_REV=5a109c7b63ee39d2ea1d128b3df73c372a3bea21   # same as flutter/blastcore/third_party/rcheevos
LRCOMMON_REV=ae22debd425c33fe355ac2e51d9a140d7e8b3fa6
GPGX_REV=51348f65738b0c75f4b8b4488fbc67645e3769af
MD_GAMES_REV=69799854cb357a252ff5eda173381feb5e81aac5
SMS_GAMES_REV=81fb3d1b9d435eb5af930e3ac2bc39de1fdcb730
Z80EMU_REV=1c418fa0d719abab9273131113defbe276101d95
SST_M68000_REV=64b253116a3de04aaac4346c43680960dc9b67e5

fetch() { # dir url rev: shallow checkout of one commit
    local dir=$1 url=$2 rev=$3 actual tmp
    if [[ ! -e $dir && ! -L $dir ]]; then
        echo "fetch $url @ ${rev:0:12} -> $dir"
        mkdir -p "$(dirname "$dir")"
        # Only publish a checkout once the fetch and checkout both succeed.
        tmp=$(mktemp -d "$dir.fetch.XXXXXXXX")
        git init -q "$tmp"
        git -C "$tmp" remote add origin "$url"
        git -C "$tmp" fetch -q --depth 1 origin "$rev"
        git -C "$tmp" -c advice.detachedHead=false checkout -q FETCH_HEAD
        mv "$tmp" "$dir"
    fi
    if [[ ! -e $dir/.git ]] || ! actual=$(git -C "$dir" rev-parse --verify HEAD 2>/dev/null); then
        echo "Incomplete checkout: $dir. Move it aside and rerun setup." >&2
        return 1
    fi
    if [[ $actual != "$rev" ]]; then
        echo "$dir is at $actual, expected $rev. Move it aside to fetch the pinned revision." >&2
        return 1
    fi
    # Local instrumentation is allowed. Missing tracked files are not.
    if ! git -C "$dir" diff --no-renames --quiet --diff-filter=D HEAD --; then
        echo "Missing tracked files in $dir. Restore them or move the checkout aside." >&2
        return 1
    fi
    echo "have $dir (${actual:0:12})"
}

rcheevos() { fetch "$media/rcheevos" https://github.com/RetroAchievements/rcheevos "$RCHEEVOS_REV"; }
lrcommon() { fetch "$media/lrcommon" https://github.com/libretro/libretro-common "$LRCOMMON_REV"; }

gpgx() {
    fetch "$media/gpgx" https://github.com/libretro/Genesis-Plus-GX "$GPGX_REV"
    local core=$media/gpgx/genesis_plus_gx_libretro.$DYLIB
    if [[ ! -f $core ]]; then
        echo "build $core"
        make -C "$media/gpgx" -f Makefile.libretro -j"$(getconf _NPROCESSORS_ONLN)" >"$media/gpgx-build.log" 2>&1 \
            || { echo "GPGX build failed; see $media/gpgx-build.log" >&2; exit 1; }
    fi
    # Keep an uninstrumented copy before adding trace hooks (docs/DIAGNOSTICS.md).
    [[ -f $media/gpgx_ref.$DYLIB ]] || cp "$core" "$media/gpgx_ref.$DYLIB"
    echo "GPGX core: $core"
}

roms() {
    fetch "$media/retrobrews/md-games" https://github.com/retrobrews/md-games "$MD_GAMES_REV"
    fetch "$media/retrobrews/sms-games" https://github.com/retrobrews/sms-games "$SMS_GAMES_REV"
    mkdir -p "$media/roms/md" "$media/roms/sms"
    local f
    for f in "$media"/retrobrews/md-games/*; do
        case $f in
            */README.md) ;;
            *.bin | *.md | *.smd | *.gen) cp "$f" "$media/roms/md/" ;;
        esac
    done
    for f in "$media"/retrobrews/sms-games/*.sms; do cp "$f" "$media/roms/sms/"; done
    echo "ROMs: $(ls "$media/roms/md" | wc -l | tr -d ' ') md, $(ls "$media/roms/sms" | wc -l | tr -d ' ') sms" \
        "(licences in $media/retrobrews/*/*.txt)"
}

z80() { fetch "$media/z80emu" https://github.com/anotherlin/z80emu "$Z80EMU_REV"; }
m68k_vectors() { fetch "$media/m68000-tests" https://github.com/SingleStepTests/m68000 "$SST_M68000_REV"; }

if [[ $# -eq 0 ]]; then set -- rcheevos lrcommon gpgx roms z80; fi
if [[ $* == all ]]; then set -- rcheevos lrcommon gpgx roms z80 m68k-vectors; fi
for c in "$@"; do
    case $c in
        rcheevos | lrcommon | gpgx | roms | z80) "$c" ;;
        m68k-vectors) m68k_vectors ;;
        *) echo "Unknown component: $c" >&2; exit 2 ;;
    esac
done
