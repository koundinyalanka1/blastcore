#!/usr/bin/env bash
# Optional real-ROM sweep against Genesis Plus GX: every ROM under
# local-media/roms/{md,sms,gg,sg} (freeware homebrew, e.g. the retrobrews
# collections; never committed) runs FRAMES frames in both cores with Start/A
# presses, and the last frame of each is written to target/homebrew/ as
# ours/ref PPMs plus a side-by-side montage (needs python3-PIL).
set -uo pipefail
. scripts/env.sh
frames=${FRAMES:-1500}
ref=$GPGX_CORE
[[ -f $ref ]] || { echo "SKIP: Genesis Plus GX core not found ($ref)"; exit 0; }
out=target/homebrew
rm -rf "$out" && mkdir -p "$out"
cargo +stable build --locked --offline --features libretro --release --lib 2>/dev/null
cc -std=gnu11 -O2 -o target/core_diff tests/core_diff.c -ldl
export INPUT="300-305:3;500-505:3;700-705:8;900-905:3;1100-1105:8;1200-1260:7" DUMP=$frames DUMP_DIR=$out
for rom in local-media/roms/{md,sms,gg,sg}/*; do
    [[ -f $rom ]] || continue
    name=$(basename "${rom%.*}")
    line=$(timeout 300 target/core_diff target/release/libblastcore.$DYLIB "$ref" "$rom" "$frames" 2>/dev/null | tail -1)
    echo "${line:-$rom: CRASH/TIMEOUT}"
    for w in ours ref; do [[ -f $out/${w}_$frames.ppm ]] && mv "$out/${w}_$frames.ppm" "$out/${name}_$w.ppm"; done
done | tee "$out/summary.txt"
python3 - "$out" <<'PY' 2>/dev/null || true
import sys, pathlib
from PIL import Image, ImageDraw
d = pathlib.Path(sys.argv[1])
names = sorted({p.name.rsplit('_', 1)[0] for p in d.glob('*_ours.ppm')})
cols = 4
grid = Image.new('RGB', (cols * 660, ((len(names) + cols - 1) // cols) * 260), 'gray')
for i, n in enumerate(names):
    x, y = i % cols * 660, i // cols * 260
    for j, w in enumerate(['ours', 'ref']):
        p = d / f'{n}_{w}.ppm'
        if p.exists():
            grid.paste(Image.open(p), (x + j * 325, y + 18))
    ImageDraw.Draw(grid).text((x + 4, y + 3), n, fill='white')
grid.save(d / 'montage.png')
PY
