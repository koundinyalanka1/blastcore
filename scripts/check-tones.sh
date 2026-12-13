#!/usr/bin/env bash
# Tone sweeps against Genesis Plus GX: PSG, YM2612 and YM2413.
# See tests/roms/{sms_tones.asm,genesis_tones.s,sms_fm_tones.asm}.
# usage: scripts/check-tones.sh [our-core-library]
# Prints the level of each tone's fundamental in GPGX's output minus
# Blastcore's, from 500 Hz to 16 kHz, and fails when one differs by more than
# TOLERANCE dB (default 0.3). Optional: needs the local GPGX core ($GPGX_CORE,
# see scripts/env.sh) and a release build of the core; never used by the
# baseline. The WAV files stay in target/tones/.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
ref=$GPGX_CORE
[ -f "$ref" ] || { echo "skip: no local GPGX core ($ref)"; exit 0; }
lib=${1:-target/release/libblastcore.$DYLIB}
[ -f "$lib" ] || { echo "build the release core first (scripts/check-gpgx-diff.sh)"; exit 1; }
if [ ! -x target/core_diff ] || [ tests/core_diff.c -nt target/core_diff ]; then
    cc -std=gnu11 -O2 -Wall -Wextra -o target/core_diff tests/core_diff.c -ldl -lm
fi
out=target/tones
mkdir -p "$out/sms" "$out/md" "$out/opll"
cp tests/roms/sms_fm_tones.bin "$out/fm.sms"
cp tests/roms/sms_tones.bin "$out/tones.sms" # the extension picks the system
for run in "sms 260 $out/tones.sms" "md 530 tests/roms/genesis_tones.bin" "opll 260 $out/fm.sms"; do
    read -r sys frames rom <<< "$run"
    code=0
    CONTROLS=off WAV_DIR=$out/$sys target/core_diff "$lib" "$ref" "$rom" "$frames" >/dev/null 2>"$out/$sys/log" || code=$?
    [ "$code" -le 1 ] || { cat "$out/$sys/log" >&2; exit 1; }
done
python3 -I - "$out" "${TOLERANCE:-0.3}" <<'PY'
import math, struct, sys, wave

out, tol = sys.argv[1], float(sys.argv[2])
PSG = [3579545 / 32 / n for n in (224, 112, 56, 40, 28, 24, 20, 18, 16, 14, 13, 12, 11, 10, 9, 8, 7)]
# Operator 4 at block 7 and MUL 3 advances 192 * F-number per 53,267 Hz sample.
FM = [f * 192 * 53693175 / 1008 / 2**20 for f in
      (51, 103, 205, 287, 410, 478, 574, 636, 718, 820, 882, 954, 1046, 1148, 1271, 1435, 1640)]

# YM2413 custom patch at block 7, multiplier 3 and one tick per 72 Z80 cycles.
OPLL = [f * 128 * 3 * 3579545 / 72 / 2**19 for f in
        (14, 27, 55, 77, 110, 128, 154, 170, 192, 220, 236, 256, 280, 308, 341, 384, 439)]

def load(path):
    w = wave.open(path, 'rb')
    ch, n = w.getnchannels(), w.getnframes()
    return w.getframerate(), struct.unpack('<%dh' % (n * ch), w.readframes(n))[::ch]

def segments(rate, x, tones):
    """Sample ranges of each tone, found in order by the zero-crossing rate."""
    hop = rate // 50
    runs, j, start, last = [], 0, None, None
    for h in range(len(x) // hop - 1):
        seg = x[h * hop:(h + 1) * hop]
        mean = sum(seg) / hop
        signs = [v > mean for v in seg]
        f = sum(a != b for a, b in zip(signs, signs[1:])) * rate / (2 * hop)
        close = lambda k: k < len(tones) and abs(f - tones[k]) < 0.05 * tones[k] + 30
        if close(j):
            start = h if start is None else start
            last = h
        elif start is not None and close(j + 1):
            runs.append((start, last))
            j, start, last = j + 1, h, h
    if start is not None:
        runs.append((start, last))
    # The middle of each run, away from the tone changes.
    return [((a + 3) * hop, (b - 2) * hop) for a, b in runs]

def amplitude(rate, x, f, a, b):
    seg = x[a:b]
    n = len(seg)
    mean = sum(seg) / n
    re = im = ws = 0.0
    for i, v in enumerate(seg):
        w = 0.5 - 0.5 * math.cos(2 * math.pi * i / n)
        p = 2 * math.pi * f * i / rate
        re += (v - mean) * w * math.cos(p)
        im += (v - mean) * w * math.sin(p)
        ws += w
    return 2 * math.hypot(re, im) / ws

worst, ok = 0.0, True
for sys_name, label, tones in (('sms', 'Master System PSG', PSG), ('md', 'Mega Drive PSG, then FM', PSG + FM),
                               ('opll', 'Master System YM2413', OPLL)):
    ro, xo = load(f'{out}/{sys_name}/ours.wav')
    rr, xr = load(f'{out}/{sys_name}/ref.wav')
    found = segments(ro, xo, tones)
    print(f'{label}: tone Hz, Blastcore, GPGX, GPGX - Blastcore dB')
    if len(found) != len(tones):
        print(f'  found {len(found)} of {len(tones)} tones')
        ok = False
    for f, (a, b) in zip(tones, found):
        t0, t1 = a / ro, b / ro
        ao = amplitude(ro, xo, f, a, b)
        ar = amplitude(rr, xr, f, int(t0 * rr), int(t1 * rr))
        d = 20 * math.log10(ar / ao)
        worst = max(worst, abs(d))
        print(f'  {f:8.1f} {ao:8.1f} {ar:8.1f} {d:+6.2f}')
print(f'largest difference {worst:.2f} dB (tolerance {tol} dB)')
sys.exit(0 if ok and worst <= tol else 1)
PY
