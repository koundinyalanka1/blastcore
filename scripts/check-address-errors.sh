#!/usr/bin/env bash
# Run authored 68000 address-error probes through two libretro cores.
# Expected stack frames follow the SingleStepTests/m68000 v1 model.
# GPGX is a comparator. Only Blastcore's results gate this check.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
if [[ ! -f $GPGX_CORE ]]; then
    echo "SKIP: no local GPGX core ($GPGX_CORE)"
    exit 0
fi
if [[ $# == 0 ]]; then
    cargo +stable build --locked --offline --features libretro --release --lib
fi
lib=${1:-target/release/libblastcore.$DYLIB}
out=target/address-errors
mkdir -p "$out"
cc -std=gnu11 -O2 -Wall -Wextra -o "$out/core_diff" tests/core_diff.c -ldl -lm
python3 -I - "$out" "$lib" "$GPGX_CORE" <<'PY'
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

root, core, ref = sys.argv[1:]

def probe(directory, words):
    # Use the authored cartridge header. Set SR explicitly on both cores.
    rom = bytearray(8192)
    rom[0x100:0x200] = Path('tests/roms/genesis_smoke.bin').read_bytes()[0x100:0x200]
    struct.pack_into('>4I', rom, 0, 0xffff00, 0x3fc, 0, 0x500)
    def emit(offset, code):
        struct.pack_into(f'>{len(code)}H', rom, offset, *code)
    emit(0x3fc, [0x46fc, 0x2700] + words + [0x60fe])  # MOVE #$2700,SR ... BRA *
    # Copy the seven exception words from A7 to work RAM, then signal done.
    emit(0x500, [0x207c, 0xff, 0] + [0x30df] * 7 + [0x30bc, 0xfeed, 0x60fe])
    path = directory / 'fault.bin'
    path.write_bytes(rom)
    run = subprocess.run([f'{root}/core_diff', core, ref, path, '3'], timeout=15,
                         stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                         env=dict(os.environ, DUMP='3', DUMP_DIR=str(directory)))
    if run.returncode not in (0, 1):  # 1 means the two cores differed.
        sys.exit(run.stderr.decode(errors='replace') or f'core_diff exited {run.returncode}')
    def frame(who):
        data = (directory / f'{who}_3.ram').read_bytes()
        *stack, done = struct.unpack_from('<8H', data)
        return stack if done == 0xfeed else None
    return frame('ours'), frame('ref')

def show(frame):
    return ' '.join(f'{word:04X}' for word in frame) if frame else 'handler did not finish'

load_a0 = [0x207c, 0xe0, 1]  # MOVEA.L #$E00001,A0
ok = True
for name, code, expected in [
    ('MOVE.W (A0),D0', load_a0 + [0x3010], [0x3015, 0xe0, 1, 0x3010, 0x2700, 0, 0x408]),
    ('CLR.W (A0)', load_a0 + [0x4250], [0x4255, 0xe0, 1, 0x4250, 0x2700, 0, 0x408]),
    ('MOVE.W (1,PC),D0', [0x303a, 1], [0x3036, 0, 0x403, 0x303a, 0x2700, 0, 0x402]),
    ('BSR.S +1', [0x6101], [0x6116, 0, 0x403, 0x6101, 0x2700, 0, 0x403]),
]:
    with tempfile.TemporaryDirectory(dir=root) as directory:
        ours, theirs = probe(Path(directory), code)
    print(f'{name}\n  expected  {show(expected)}\n  Blastcore {show(ours)}\n  GPGX      {show(theirs)}')
    ok &= ours == expected
sys.exit(0 if ok else 1)
PY
