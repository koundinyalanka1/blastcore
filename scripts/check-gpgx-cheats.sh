#!/usr/bin/env bash
# Differential check of cheat decoding against Genesis Plus GX. Compiles
# GPGX's own decode_cheat() from its libretro.c (local media, never copied into
# this repository), decodes generated codes in every GPGX format with both
# decoders and fails on any difference. Optional: skipped without the source.
# Usage, from the repository root:
#   bash scripts/check-gpgx-cheats.sh [path/to/genesis_plus_gx/libretro/libretro.c] [count]
set -euo pipefail
if [[ ! -f Cargo.toml ]]; then
    echo "Run this script from the repository root." >&2
    exit 2
fi
export PATH="$HOME/.cargo/bin:$PATH"
src=${1:-local-media/gpgx/libretro/libretro.c}
count=${2:-20000}
if [[ ! -f $src ]]; then
    echo "SKIP: $src not found (bash scripts/setup-local-media.sh gpgx)"
    exit 0
fi
out=$PWD/target/gpgx-cheats
mkdir -p "$out"
start=$(grep -n '^static uint32_t decode_cheat' "$src" | cut -d: -f1)
[[ -n $start ]] || { echo "decode_cheat not found in $src" >&2; exit 1; }
end=$(awk -v s="$start" 'NR > s && /^}/ { print NR; exit }' "$src")
{
    cat <<'EOF'
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define SYSTEM_MD 0x80
#define SYSTEM_PBC 0x81
typedef struct { bool enable; uint16_t data; uint16_t old; uint32_t address; uint8_t *prev; } CHEATENTRY;
static CHEATENTRY cheatlist[1];
static int system_hw;
static char ggvalidchars[] = "ABCDEFGHJKLMNPRSTVWXYZ0123456789";
static char arvalidchars[] = "0123456789ABCDEF";
EOF
    sed -n "${start},${end}p" "$src"
    cat <<'EOF'
/* Each input line: "M <code>" (Mega Drive) or "S <code>" (Master System). */
int main(void) {
    char line[64], code[64];
    while (fgets(line, sizeof line, stdin)) {
        line[strcspn(line, "\n")] = 0;
        system_hw = line[0] == 'M' ? SYSTEM_MD : 0x20;
        strcpy(code, line + 2);
        memset(cheatlist, 0, sizeof cheatlist);
        if (decode_cheat(code, 0))
            printf("%s %06X %04X %02X\n", line, cheatlist[0].address, cheatlist[0].data, (uint8_t)cheatlist[0].old);
        else
            printf("%s invalid\n", line);
    }
    return 0;
}
EOF
} >"$out/gpgx_cheats.c"
cc -std=c99 -O1 -w "$out/gpgx_cheats.c" -o "$out/gpgx_cheats"
# Upper-case codes of the exact lengths GPGX documents; Blastcore also accepts
# lower case and pasted lists, which GPGX does not.
python3 -I - "$count" >"$out/codes.txt" <<'PY'
import random, sys
random.seed(51348)
G, H = "ABCDEFGHJKLMNPRSTVWXYZ0123456789", "0123456789ABCDEF"
r = lambda a, n: "".join(random.choice(a) for _ in range(n))
lines = []
for _ in range(int(sys.argv[1])):
    lines += [
        "M " + r(G, 4) + "-" + r(G, 4),                     # Game Genie
        "M " + r(H, 6) + ":" + r(H, 4),                     # Pro Action Replay / patch
        "S " + r(H, 3) + "-" + r(H, 3),                     # Game Genie
        "S " + r(H, 3) + "-" + r(H, 3) + "-" + r(H, 3),     # Game Genie with compare
        "S 00" + r(H, 2) + "-" + r(H, 4),                   # Action Replay
        "S " + r(H, 4) + ":" + r(H, 2),                     # Fusion RAM
        "S " + r(H, 6) + ":" + r(H, 2),                     # Fusion ROM
    ]
for pos in range(8):  # every Game Genie letter in every position
    for c in G:
        s = ["A"] * 8
        s[pos] = c
        lines.append("M " + "".join(s[:4]) + "-" + "".join(s[4:]))
print("\n".join(lines))
PY
"$out/gpgx_cheats" <"$out/codes.txt" >"$out/gpgx.txt"
BLASTCORE_GPGX_CHEATS=$out/gpgx.txt cargo +stable test --locked --offline --features libretro --lib \
    cheats::tests::decodes_like_gpgx -- --ignored --exact --nocapture 2>&1 | grep -E 'codes|panicked|test result'
