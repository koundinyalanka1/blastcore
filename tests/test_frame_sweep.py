"""Exercise the paired benchmark with local builds and authored media."""

import csv
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/libretro-check"
CORE = OUT / ("blastcore_libretro.dylib" if sys.platform == "darwin" else "blastcore_libretro.so")


@unittest.skipUnless(CORE.exists() and (OUT / "core_bench").exists(), "run scripts/check-libretro.sh")
class Sweep(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=OUT)
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.output = self.work / "pairs"
        peer = self.work / CORE.name
        shutil.copyfile(CORE, peer)
        self.games = self.work / "games.list"
        self.games.write_text("game one.md\ngame two.gg\n", encoding="utf-8")
        shutil.copyfile(OUT / "formats/genesis.md", self.work / "game one.md")
        shutil.copyfile(OUT / "formats/gg.gg", self.work / "game two.gg")
        self.command = [sys.executable, ROOT / "scripts/sweep-frame-pacing.py", CORE, peer,
                        self.games, self.output, "--bench", OUT / "core_bench", "--frames", "330"]

    def capture(self, *flags, status=0, fmt="rgb565"):
        result = subprocess.run([*self.command, *flags], cwd=self.work, text=True,
                                env=dict(os.environ, FMT=fmt, OPTS=""), capture_output=True)
        self.assertEqual(result.returncode, status, result.stderr)
        return result.stdout

    def test_resume_rechecks_traces_and_keeps_formats_separate(self):
        first = self.capture()
        rows = list(csv.DictReader(io.StringIO(first), delimiter="\t"))
        self.assertEqual([r["rom"] for r in rows], ["game one.md", "game two.gg"])
        for row in rows:
            self.assertEqual((row["av_ok"], row["peer_av_ok"]), ("True", "True"))
            self.assertEqual(row["checked"], "660")
            self.assertGreater(float(row["wall_fps"]), 0)
            self.assertGreater(float(row["cpu_peer_fps"]), 0)
        self.capture(status=2)
        self.assertEqual(self.capture("--resume"), first)
        self.capture("--resume", fmt="xrgb8888")
        self.assertEqual(len(list(self.output.glob("*/run.json"))), 4)
        for trace in self.output.glob("*/reverse-rows.tsv"):
            trace.write_text("frame\tcore\n", encoding="utf-8")
        self.capture("--resume", status=2)

    def test_resume_after_missing_game_and_changed_cartridge(self):
        rom = self.work / "game two.gg"
        rom.rename(self.work / "pending")
        partial = self.capture(status=2)
        self.assertEqual(len(list(self.output.glob("*/run.json"))), 1)
        (self.work / "pending").rename(rom)
        self.assertTrue(self.capture("--resume").startswith(partial))
        self.assertEqual(len(list(self.output.glob("*/run.json"))), 2)
        # Replace an unused byte without changing the path or length.
        data = bytearray(rom.read_bytes())
        data[0x6000] ^= 1
        rom.write_bytes(data)
        self.capture("--resume")
        self.assertEqual(len(list(self.output.glob("*/run.json"))), 3)


if __name__ == "__main__":
    unittest.main()
