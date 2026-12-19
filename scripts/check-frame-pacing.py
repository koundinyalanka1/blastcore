#!/usr/bin/env python3
"""Compare two core_bench AV_SYNC captures made in opposite library orders."""

import argparse
import csv
import json
import math
from pathlib import Path
import sys


def number(row, key, *, positive=False):
    value = float(row[key])
    if not math.isfinite(value) or value < 0 or (positive and not value):
        raise ValueError(f"invalid {key}")
    return value


def count(row, key):
    value = int(row[key])
    if value < 0:
        raise ValueError(f"negative {key}")
    return value


def capture(summary, trace):
    with summary.open(encoding="utf-8-sig", newline="") as stream:
        cores = list(csv.DictReader(stream, delimiter="\t"))
    if [row["core"] for row in cores] != ["1", "2"]:
        raise ValueError(f"{summary} needs one row for each core")
    n = count(cores[0], "timed")
    if not n or any(count(r, "timed") != n or count(r, "frames") != 2 * n for r in cores):
        raise ValueError(f"inconsistent frame counts in {summary}")
    with trace.open(encoding="utf-8-sig", newline="") as stream:
        rows = csv.DictReader(stream, delimiter="\t")
        for core in cores:
            core["late"] = {"wall": set(), "cpu": set()}
            core["budget"] = 1000 / number(core, "target_fps", positive=True)
            core["totals"] = {"wall": 0.0, "cpu": 0.0}
        for frame in range(n, 2 * n):
            for core in cores:
                row = next(rows, None)
                if not row or row["core"] != core["core"] or count(row, "frame") != frame:
                    raise ValueError(f"incomplete or unordered pair at frame {frame} in {trace}")
                for clock in ("wall", "cpu"):
                    cost = number(row, clock + "_ms")
                    core["totals"][clock] += cost
                    if cost > core["budget"]:
                        core["late"][clock].add(frame)
        if next(rows, None) is not None:
            raise ValueError(f"extra frames in {trace}")

    for core in cores:
        for clock in ("wall", "cpu"):
            fps = number(core, clock + "_fps", positive=True)
            if fps < 0.001:
                raise ValueError(f"invalid {clock}_fps in {summary}")
            # FPS has three decimals and each duration has seven. Check
            # overlap of the two rounding intervals in milliseconds.
            mean = core["totals"][clock] / n
            if (mean + 5.01e-8 < 1000 / (fps + 0.0005)
                    or mean - 5.01e-8 > 1000 / (fps - 0.0005)):
                raise ValueError(f"{clock} frame times disagree with {summary}")
            key = "over_budget" if clock == "wall" else "cpu_over_budget"
            if len(core["late"][clock]) != count(core, key):
                raise ValueError(f"{key} disagrees with {trace}")
    return cores


def compare(first, second):
    if any(first[k] != second[k] for k in ("timed", "target_fps", "sample_hz")):
        raise ValueError("timing or run length changed between orders")
    hz = number(first, "sample_hz", positive=True)
    samples = [count(r, "samples") for r in (first, second)]
    peaks = [number(r, "peak_ms") for r in (first, second)]
    ends = [float(r["end_ms"]) for r in (first, second)]
    if any(not math.isfinite(end) or abs(end) > peak for end, peak in zip(ends, peaks)):
        raise ValueError("final audio offset exceeds the peak")
    missed = {k: [count(r, k) for r in (first, second)]
              for k in ("missing_audio", "bad_video", "no_poll")}
    # core_bench prints peak_ms to seven decimal places.
    valid = (samples[0] == samples[1] and samples[0] > 0
             and max(peaks) <= 2000 / hz + 5e-8 and not any(map(any, missed.values())))
    result = dict(target_fps=float(first["target_fps"]), sample_hz=hz, samples=samples,
                  peak_ms=peaks, end_ms=ends, av_ok=valid, **missed)
    for clock in ("wall", "cpu"):
        a, b = first["late"][clock], second["late"][clock]
        result[clock] = dict(fps=[float(r[clock + "_fps"]) for r in (first, second)],
                             misses=[len(a), len(b)], repeated=sorted(a & b))
    return result


def audit(forward, first_rows, reverse, second_rows):
    if forward.samefile(reverse) or first_rows.samefile(second_rows):
        raise ValueError("use independent captures in opposite orders")
    a, b = capture(forward, first_rows)
    d, c = capture(reverse, second_rows)
    candidate, reference = compare(a, c), compare(b, d)
    wins = {}
    for clock in ("wall", "cpu"):
        wins[clock] = [x > y for x, y in zip(candidate[clock]["fps"], reference[clock]["fps"])]
    return dict(timed_per_order=int(a["timed"]), candidate=candidate, reference=reference,
                wins=wins, ahead=all(wins["wall"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("forward", type=Path, help="summary with the candidate first")
    parser.add_argument("forward_rows", type=Path, help="corresponding AV_ROWS file")
    parser.add_argument("reverse", type=Path, help="summary with the reference first")
    parser.add_argument("reverse_rows", type=Path, help="corresponding AV_ROWS file")
    parser.add_argument("--require-ahead", action="store_true",
                        help="also fail unless the candidate leads in elapsed FPS in both orders")
    args = parser.parse_args()
    try:
        result = audit(args.forward, args.forward_rows, args.reverse, args.reverse_rows)
    except (OSError, KeyError, TypeError, ValueError, csv.Error) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, allow_nan=False))
    if not result["candidate"]["av_ok"] or (args.require_ahead and not result["ahead"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
