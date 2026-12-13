#!/usr/bin/env bash
# Rebuild authored test ROMs. Outputs are committed.
# Needs m68k binutils (Debian/Ubuntu binutils-m68k-linux-gnu, or Homebrew
# m68k-elf-binutils) and z80asm (apt or Homebrew package of the same name).
# Override the m68k tool prefix with M68K_PREFIX.
set -euo pipefail
cd "$(dirname "$0")/../tests/roms"
if [[ -z ${M68K_PREFIX:-} ]]; then
    for p in m68k-linux-gnu- m68k-elf-; do
        command -v "${p}as" >/dev/null && { M68K_PREFIX=$p; break; }
    done
fi
[[ -n ${M68K_PREFIX:-} ]] || { echo "Missing m68k binutils (m68k-linux-gnu-as or m68k-elf-as)" >&2; exit 2; }
for src in genesis_*.s pico_*.s scd_sub.s scd_boot.s; do
  out="${src%.s}.bin"
  "${M68K_PREFIX}as" -m68000 -o "${src%.s}.o" "$src"
  "${M68K_PREFIX}ld" -e 0 -Ttext=0 --oformat binary -o "$out" "${src%.s}.o"
  chmod 644 "$out" # ld marks its output executable
  rm -f "${src%.s}.o"
  echo "built $out ($(wc -c < "$out" | tr -d ' ') bytes)"
done
for src in sms_smoke.asm gg_smoke.asm sg_smoke.asm sms_tones.asm sms_fm_tones.asm; do
  out="${src%.asm}.bin"
  z80asm -I. -o "$out" "$src"
  echo "built $out ($(wc -c < "$out" | tr -d ' ') bytes)"
done
