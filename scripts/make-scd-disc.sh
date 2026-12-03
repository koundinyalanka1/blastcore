#!/usr/bin/env bash
# Write a synthetic Sega CD disc (game.cue + game.iso, US header) and the
# authored boot ROM as bios_CD_U.bin into DIR, for frontend checks.
set -euo pipefail
dir=${1:?usage: make-scd-disc.sh DIR}
mkdir -p "$dir"
cp tests/roms/scd_boot.bin "$dir/bios_CD_U.bin"
head -c 32768 /dev/zero > "$dir/game.iso"
printf 'SEGADISCSYSTEM  ' | dd of="$dir/game.iso" conv=notrunc status=none
printf 'U' | dd of="$dir/game.iso" bs=1 seek=$((0x1f0)) conv=notrunc status=none
printf 'FILE "game.iso" BINARY\n TRACK 01 MODE1/2048\n  INDEX 01 00:00:00\n' > "$dir/game.cue"
