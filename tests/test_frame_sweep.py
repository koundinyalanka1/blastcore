"""Exercise the paired benchmark with local builds and authored media."""

import contextlib
import csv
import hashlib
import json
import io
import os
from pathlib import Path
import runpy
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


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

    def test_from_power_on_with_recorded_input_and_partial_window(self):
        pad = self.work / "first player.pad"
        flags = ("--from-boot", "--pad-trace", pad, "--window", "100")
        pad.write_bytes(b"\x80\x01" * 330)
        self.capture(*flags, status=2)  # two games
        self.games.write_text("game one.md\n", encoding="utf-8")
        self.capture(*flags[1:], status=2)
        for n in (659, 661):
            pad.write_bytes(bytes(n))
            self.capture(*flags, status=2)
        pad.write_bytes(b"\x80\x01" * 330)
        axes = self.work / "player.xy"
        axes.write_bytes(bytes(1319))
        self.capture(*flags, "--axis-trace", axes, status=2)
        first = self.capture(*flags)
        row = next(csv.DictReader(io.StringIO(first), delimiter="\t"))
        self.assertEqual((row["checked"], row["av_ok"]), ("330", "True"))
        self.assertEqual((row["wall_windows"], row["cpu_windows"]), ("4", "4"))
        self.assertIn(int(row["wall_worst_start"]), range(0, 330, 100))
        self.assertEqual(self.capture(*flags, "--resume"), first)
        trace = next(self.output.glob("*/reverse-rows.tsv"))
        lines = trace.read_text().splitlines()
        self.assertNotIn("warmup_samples", lines[0])
        self.assertEqual([int(line.split()[0]) for line in lines[1:]],
                         [i for i in range(330) for _ in range(2)])
        pad.write_bytes(bytes(660))
        self.capture(*flags, "--resume")
        self.assertEqual(len(list(self.output.glob("*/run.json"))), 2)
        trace.write_text(lines[0] + "\twarmup_samples\n", encoding="utf-8")
        pad.write_bytes(b"\x80\x01" * 330)
        self.capture(*flags, "--resume", status=2)

    def test_invalid_device_selection_cannot_start_a_host_sweep(self):
        self.capture("--adb", "", status=2)
        self.capture("--android-cpu", "0", status=2)
        self.capture("--adb", "unit-test-device", "--android-cpu", "-1", status=2)
        self.assertFalse(self.output.exists())

    def test_android_pair_runs_the_benchmark_and_cleans_up(self):
        # Substitute only ADB. Use the two real host libraries, benchmark
        # and trace audit. No physical device or external media are needed.
        sweep = runpy.run_path(str(ROOT / "scripts/sweep-frame-pacing.py"))
        remote = "/data/local/tmp/blastcore.abc123XY"
        scratch = self.work / "remote"
        self.games.write_text(str(self.work / "game one.md") + "\n", encoding="utf-8")
        commands = []
        corrupt = False
        options = "unused=don't split"
        real_run = subprocess.run

        def adb(argv, **kwargs):
            if argv[0] != "adb":
                return real_run(argv, **kwargs)
            self.assertEqual(argv[:3], ["adb", "-s", "unit-test-device"])
            action, *args = argv[3:]
            reply = b""
            if action == "push":
                path, dest = args
                shutil.copyfile(path, scratch / Path(dest).name)
            elif action == "pull":
                source, dest = args
                shutil.copyfile(scratch / Path(source).name, dest)
            else:
                self.assertEqual((action, args[0]), ("shell", "-T"))
                command = args[1]
                if command.startswith("getprop "):
                    reply = b"test-device\n"
                elif command.startswith("mktemp "):
                    scratch.mkdir()
                    reply = remote.encode()
                elif command.startswith("sha256sum "):
                    data = (scratch / Path(command.split()[1]).name).read_bytes()
                    reply = b"bad" if corrupt else hashlib.sha256(data).hexdigest().encode()
                elif " && env " in command:
                    cwd, invocation = command.split(" && ", 1)
                    self.assertEqual(cwd, "cd " + remote)
                    cmd = shlex.split(invocation)
                    i = cmd.index("taskset")
                    self.assertEqual(cmd[i + 1], "8")
                    self.assertIn("OPTS=" + options, cmd)
                    commands.append((cmd[i + 3], cmd[3]))
                    return real_run(cmd[:i] + cmd[i + 2:], cwd=scratch, **kwargs)
                else:
                    self.assertIn(remote, command)
                    self.assertTrue(command.startswith(("chmod ", "cd ", "rm ")))
                    return real_run(command.replace(remote, shlex.quote(str(scratch))),
                                    shell=True, **kwargs)
            return subprocess.CompletedProcess(argv, 0, stdout=reply)

        def run(*extra):
            argv = [*map(str, self.command[1:]), "--adb", "unit-test-device",
                    "--android-cpu", "3", *extra]
            stream = io.StringIO()
            with patch.object(sys, "argv", argv), patch.object(subprocess, "run", adb), \
                    patch.dict(os.environ, OPTS=options, FMT="rgb565"), \
                    contextlib.redirect_stdout(stream), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(sweep["main"](), 0)
            return stream.getvalue()

        first = run()
        self.assertFalse(scratch.exists())
        self.assertEqual(run("--resume"), first)
        self.assertEqual(commands, [("./candidate.so", "PAIR=./reference.so"),
                                    ("./reference.so", "PAIR=./candidate.so")])
        manifest = next(self.output.glob("*/run.json")).read_text(encoding="utf-8")
        self.assertNotIn("unit-test-device", manifest)
        self.assertEqual(json.loads(manifest)["android"]["cpu"], 3)
        pad = self.work / "player.pad"
        pad.write_bytes(bytes(660))
        axes = self.work / "player.xy"
        axes.write_bytes(b"\x00\x80\xff\x7f" * 330)
        replay = run("--from-boot", "--pad-trace", str(pad), "--axis-trace", str(axes))
        self.assertEqual(next(csv.DictReader(io.StringIO(replay), delimiter="\t"))["checked"], "330")
        self.assertFalse(scratch.exists())
        corrupt = True
        with self.assertRaises(SystemExit) as failure:
            run("--label", "bad-transfer")
        self.assertEqual(failure.exception.code, 2)
        self.assertFalse(scratch.exists())
        self.assertEqual(len(list(self.output.glob("*/run.json"))), 2)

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
