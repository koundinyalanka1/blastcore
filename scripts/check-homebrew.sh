#!/usr/bin/env bash
# Optional real-ROM sweep against Genesis Plus GX: every ROM under
# local-media/roms/{md,sms,gg,sg} (freeware homebrew, e.g. the retrobrews
# collections; never committed) runs FRAMES frames (default 10,000) in both
# cores with the scripted controls, comparing video, audio and work RAM on
# every frame (scripts/sweep-gpgx.sh, results in target/sweep_homebrew.tsv).
# The last frame of each ROM is kept under target/sweep_homebrew/ and drawn
# side by side in target/sweep_homebrew/montage.png (needs python3-PIL).
set -uo pipefail
cd "$(dirname "$0")/.."
. scripts/env.sh
frames=${FRAMES:-10000}
[[ -f $GPGX_CORE ]] || { echo "SKIP: Genesis Plus GX core not found ($GPGX_CORE)"; exit 0; }
cargo +stable build --locked --offline --features libretro --release --lib 2>/dev/null
rm -rf target/sweep_homebrew
LAST=1 bash scripts/sweep-gpgx.sh local-media/roms "$frames" homebrew
python3 - target/sweep_homebrew "$frames" <<'PY' 2>/dev/null || true
import sys, pathlib
from PIL import Image, ImageDraw
d, n = pathlib.Path(sys.argv[1]), sys.argv[2]
roms = sorted(p for p in d.iterdir() if (p / f'ours_{n}.ppm').exists())
cols = 4
grid = Image.new('RGB', (cols * 660, ((len(roms) + cols - 1) // cols) * 260), 'gray')
for i, r in enumerate(roms):
    x, y = i % cols * 660, i // cols * 260
    for j, w in enumerate(['ours', 'ref']):
        p = r / f'{w}_{n}.ppm'
        if p.exists():
            grid.paste(Image.open(p), (x + j * 325, y + 18))
    ImageDraw.Draw(grid).text((x + 4, y + 3), r.name, fill='white')
grid.save(d / 'montage.png')
PY
