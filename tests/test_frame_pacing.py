"""Synthetic pairs for scripts/check-frame-pacing.py."""

import contextlib
import csv
import io
import json
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch


CHECK = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/check-frame-pacing.py"))


class FramePacing(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.paths = [Path(temp.name) / name for name in
                      ("forward.tsv", "forward.frames", "reverse.tsv", "reverse.frames")]
        self.write(self.paths[:2], False)
        self.write(self.paths[2:], True)

    def write(self, paths, reverse, *, slow=False, drift=0.01, dropped=0):
        candidate = [(21, 19), (6, 5), (35 if slow else 7, 6)]
        peer = [(23, 22), (15, 14), (13, 10)]
        orders = [peer, candidate] if reverse else [candidate, peer]
        with paths[0].open("w", newline="") as f:
            out = csv.writer(f, delimiter="\t")
            out.writerow("core frames timed target_fps wall_fps cpu_fps over_budget "
                         "cpu_over_budget sample_hz samples peak_ms end_ms missing_audio "
                         "bad_video no_poll".split())
            for i, costs in enumerate(orders, 1):
                wall, cpu = zip(*costs)
                ours = costs is candidate
                out.writerow([i, 6, 3, 50, round(3000 / sum(wall), 3), round(3000 / sum(cpu), 3),
                              sum(t > 20 for t in wall), sum(t > 20 for t in cpu),
                              48000 if ours else 44100, 5760 if ours else 5292,
                              drift if ours else 0.1, 0, dropped if ours else 0, 0, 0])
        with paths[1].open("w", newline="") as f:
            out = csv.writer(f, delimiter="\t")
            out.writerow(["frame", "core", "wall_ms", "cpu_ms"])
            for frame, pair in enumerate(zip(*orders), 3):
                for i, costs in enumerate(pair, 1):
                    out.writerow([frame, i, *costs])

    def run_check(self, *flags):
        args = ["check-frame-pacing", *map(str, self.paths), *flags]
        with patch.object(sys, "argv", args), contextlib.redirect_stdout(io.StringIO()) as stream:
            status = CHECK["main"]()
            return status, json.loads(stream.getvalue())

    def add_samples(self, paths, reverse, candidate=(959, 961, 960, 960, 960, 960)):
        with paths[0].open() as f:
            summary = list(csv.DictReader(f, delimiter="\t"))
        for i, core in enumerate(summary):
            core["peak_ms"] = "0.0208333" if i == reverse else "0"
        with paths[0].open("w", newline="") as f:
            out = csv.DictWriter(f, fieldnames=summary[0], delimiter="\t")
            out.writeheader()
            out.writerows(summary)
        with paths[1].open() as f:
            trace = list(csv.reader(f, delimiter="\t"))
        with paths[1].open("w", newline="") as f:
            out = csv.writer(f, delimiter="\t")
            out.writerow(trace[0] + ["warmup_samples", "frame_samples"])
            for row in trace[1:]:
                n, core = map(int, row[:2])
                counts = candidate if core - 1 == reverse else (882,) * 6
                out.writerow(row + [counts[n - 3], counts[n]])

    def test_each_frame_checked_at_each_cores_own_rate(self):
        self.add_samples(self.paths[:2], False)
        self.add_samples(self.paths[2:], True)
        status, report = self.run_check()
        self.assertEqual(status, 0)
        for key in ("candidate", "reference"):
            self.assertEqual(report[key]["sample_frames_checked"], 6)
            self.assertIsNone(report[key]["first_sample_mismatch"])

    def test_shifting_audio_between_frames_with_equal_peaks_and_totals_fails(self):
        for first in (0, 3):
            with self.subTest(first=first):
                a = [960] * 6
                b = a.copy()
                a[first:first + 2] = [959, 961]
                b[first:first + 2] = [961, 959]
                self.add_samples(self.paths[:2], False, a)
                self.add_samples(self.paths[2:], True, b)
                status, report = self.run_check()
                self.assertEqual(status, 1)
                self.assertEqual(report["candidate"]["first_sample_mismatch"], first)
                self.assertTrue(report["reference"]["av_ok"])
                self.write(self.paths[:2], False)
                self.write(self.paths[2:], True)

    def test_inconsistent_or_incomplete_sample_traces_fail(self):
        self.add_samples(self.paths[:2], False)
        with self.assertRaisesRegex(ValueError, "only one order"):
            CHECK["audit"](*self.paths)
        self.add_samples(self.paths[2:], True)
        path = self.paths[1]
        original = path.read_text()
        for bad in (original.replace("frame_samples", "unknown"),
                    original.replace("959", "958"),
                    original.replace("959", "960").replace("961", "960"),
                    original.replace("959", "-1")):
            path.write_text(bad)
            with self.assertRaises(ValueError):
                CHECK["audit"](*self.paths)

    def test_swapped_order_keeps_each_core_and_clock_separate(self):
        status, result = self.run_check("--require-ahead")
        self.assertEqual(status, 0)
        self.assertTrue(result["ahead"])
        self.assertEqual(result["candidate"]["sample_frames_checked"], 0)
        self.assertEqual(result["candidate"]["wall"]["repeated"], [3])
        self.assertEqual(result["candidate"]["cpu"]["repeated"], [])
        self.assertEqual(result["reference"]["cpu"]["repeated"], [3])
        self.assertFalse(result["reference"]["av_ok"])

    def test_order_change_loses_strict_comparison(self):
        self.write(self.paths[2:], True, slow=True)
        self.assertEqual(self.run_check()[0], 0)
        status, result = self.run_check("--require-ahead")
        self.assertEqual(status, 1)
        self.assertEqual(result["wins"]["wall"], [True, False])
        self.assertFalse(result["ahead"])

    def test_window_checks_both_orders_and_final_short_block(self):
        self.write(self.paths[2:], True, slow=True)
        _, result = self.run_check("--window", "2")
        wall = result["candidate"]["wall"]["blocks"]
        self.assertEqual(wall, dict(windows=2, wins_both=1, combined_wins=1,
                                    min_pct=-38.09524, worst_start=5))
        self.assertEqual(result["candidate"]["cpu"]["blocks"]["wins_both"], 2)
        # Both orders are ahead overall, but the first block ties in one order.
        self.write(self.paths[2:], True)
        summary, trace = self.paths[2:]
        trace.write_text(trace.read_text().replace("3\t2\t21\t", "3\t2\t23\t")
                         .replace("4\t2\t6\t", "4\t2\t4\t"))
        self.assertEqual(self.run_check("--require-ahead")[0], 0)
        status, result = self.run_check("--window", "1", "--require-ahead")
        self.assertEqual(status, 1)
        self.assertEqual(result["candidate"]["wall"]["blocks"]["combined_wins"], 3)

    def test_candidate_av_failure_in_second_slot(self):
        for kw in ({"drift": 0.042}, {"dropped": 1}):
            with self.subTest(kw=kw):
                self.write(self.paths[2:], True, **kw)
                status, result = self.run_check()
                self.assertEqual(status, 1)
                self.assertFalse(result["candidate"]["av_ok"])

    def test_reused_malformed_or_unpaired_inputs_fail(self):
        with self.assertRaises(ValueError):
            CHECK["audit"](*self.paths[:2], *self.paths[:2])
        path = self.paths[-1]
        lines = path.read_text().splitlines(keepends=True)
        for text in ("".join(lines[:-1]), "".join(lines + lines[-1:]),
                     "".join(lines).replace("21\t19", "nan\t19"),
                     "".join(lines).replace("21\t19", "22\t19")):
            path.write_text(text)
            with self.assertRaises(ValueError):
                CHECK["audit"](*self.paths)


if __name__ == "__main__":
    unittest.main()
