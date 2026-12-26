#!/usr/bin/env python3
"""Compare two core_bench AV_SYNC captures made in opposite library orders."""

import argparse
from array import array
import csv
from itertools import chain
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


def check_samples(core, trace):
    fps = number(core, "target_fps", positive=True)
    hz = number(core, "sample_hz", positive=True)
    if not (1e-8 <= fps < 1000 and 1e-8 <= hz < 1000000):
        raise ValueError(f"invalid clock rates for {trace}")
    total = missing = 0
    frame = 0
    peak = offset = 0.0
    for frame, delivered in enumerate(chain(*core["delivery"]), 1):
        total += delivered
        missing += delivered == 0
        offset = (total - frame * hz / fps) * 1000 / hz
        peak = max(peak, abs(offset))
    if total != count(core, "samples") or missing != count(core, "missing_audio"):
        raise ValueError(f"sample counts disagree with {trace}")
    # Clock rates have eight decimal places. Propagate that uncertainty
    # to the last frame, then allow half a unit of printed time precision.
    error = 5.01e-6 * (total / hz**2 + frame / fps**2) + 5.01e-8
    if (abs(peak - number(core, "peak_ms")) > error
            or abs(offset - float(core["end_ms"])) > error):
        raise ValueError(f"audio clock disagrees with {trace}")


def capture(summary, trace, window=0):
    with summary.open(encoding="utf-8-sig", newline="") as stream:
        cores = list(csv.DictReader(stream, delimiter="\t"))
    if [row["core"] for row in cores] != ["1", "2"]:
        raise ValueError(f"{summary} needs one row for each core")
    n = count(cores[0], "timed")
    total = count(cores[0], "frames")
    warm = total - n
    if not n or warm not in (0, n) or any(
            count(r, "timed") != n or count(r, "frames") != total for r in cores):
        raise ValueError(f"inconsistent frame counts in {summary}")
    with trace.open(encoding="utf-8-sig", newline="") as stream:
        rows = csv.DictReader(stream, delimiter="\t")
        sample_keys = ("warmup_samples", "frame_samples")
        present = set(sample_keys).intersection(rows.fieldnames or ())
        if not warm:
            sample_keys = ("frame_samples",)
        if (present or not warm) and present != set(sample_keys):
            raise ValueError(f"incomplete sample columns in {trace}")
        for core in cores:
            if present:
                core["delivery"] = tuple(array("I") for _ in sample_keys)
            core["late"] = {"wall": set(), "cpu": set()}
            core["budget"] = 1000 / number(core, "target_fps", positive=True)
            core["totals"] = {"wall": 0.0, "cpu": 0.0}
            if window:
                blocks = (n + window - 1) // window
                core["windows"] = {key: [0.0] * blocks for key in ("wall", "cpu")}
        for frame in range(warm, total):
            for core in cores:
                row = next(rows, None)
                if not row or row["core"] != core["core"] or count(row, "frame") != frame:
                    raise ValueError(f"incomplete or unordered pair at frame {frame} in {trace}")
                if present:
                    for counts, key in zip(core["delivery"], sample_keys):
                        value = count(row, key)
                        if value > 0xffffffff:
                            raise ValueError(f"invalid {key}")
                        counts.append(value)
                for clock in ("wall", "cpu"):
                    cost = number(row, clock + "_ms")
                    core["totals"][clock] += cost
                    if window:
                        core["windows"][clock][(frame - warm) // window] += cost
                    if cost > core["budget"]:
                        core["late"][clock].add(frame)
        if next(rows, None) is not None:
            raise ValueError(f"extra frames in {trace}")

    for core in cores:
        if present:
            check_samples(core, trace)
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
    if any(first[k] != second[k] for k in ("frames", "timed", "target_fps", "sample_hz")):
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
    if ("delivery" in first) != ("delivery" in second):
        raise ValueError("sample trace present in only one order")
    result["sample_frames_checked"] = 0
    if "delivery" in first:
        result["sample_frames_checked"] = count(first, "frames")
        pairs = zip(chain(*first["delivery"]), chain(*second["delivery"]))
        mismatch = next((i for i, (a, b) in enumerate(pairs) if a != b), None)
        result["first_sample_mismatch"] = mismatch
        result["av_ok"] &= mismatch is None
    for clock in ("wall", "cpu"):
        a, b = first["late"][clock], second["late"][clock]
        result[clock] = dict(fps=[float(r[clock + "_fps"]) for r in (first, second)],
                             misses=[len(a), len(b)], repeated=sorted(a & b))
    return result


def window_stats(clock, window, a, b, c, d):
    # Combine equal stretches from the two orders by total elapsed time,
    # including any shorter final stretch. Also count independent wins.
    gains = []
    both = 0
    for x, y, u, v in zip(*(r["windows"][clock] for r in (a, b, c, d))):
        if min(x + u, y + v) <= 0:
            raise ValueError(f"empty {clock} time window")
        gains.append(100 * ((y + v) / (x + u) - 1))
        both += x < y and u < v
    worst = min(gains)
    start = int(a["frames"]) - int(a["timed"]) + gains.index(worst) * window
    return dict(windows=len(gains), wins_both=both, combined_wins=sum(g > 0 for g in gains),
                min_pct=round(worst, 5), worst_start=start)


def audit(forward, first_rows, reverse, second_rows, window=0):
    if window < 0:
        raise ValueError("window must be nonnegative")
    if forward.samefile(reverse) or first_rows.samefile(second_rows):
        raise ValueError("use independent captures in opposite orders")
    a, b = capture(forward, first_rows, window)
    d, c = capture(reverse, second_rows, window)
    candidate, reference = compare(a, c), compare(b, d)
    wins = {}
    for clock in ("wall", "cpu"):
        if window:
            candidate[clock]["blocks"] = window_stats(clock, window, a, b, c, d)
        wins[clock] = [x > y for x, y in zip(candidate[clock]["fps"], reference[clock]["fps"])]
    ahead = all(wins["wall"])
    if window:
        blocks = candidate["wall"]["blocks"]
        ahead &= blocks["wins_both"] == blocks["windows"]
    return dict(timed_per_order=int(a["timed"]), candidate=candidate, reference=reference,
                wins=wins, ahead=ahead)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("forward", type=Path, help="summary with the candidate first")
    parser.add_argument("forward_rows", type=Path, help="corresponding AV_ROWS file")
    parser.add_argument("reverse", type=Path, help="summary with the reference first")
    parser.add_argument("reverse_rows", type=Path, help="corresponding AV_ROWS file")
    parser.add_argument("--require-ahead", action="store_true",
                        help="require elapsed FPS wins in both orders and every requested window")
    parser.add_argument("--window", type=int, default=0,
                        help="also compare consecutive blocks of this many timed frames")
    args = parser.parse_args()
    try:
        result = audit(args.forward, args.forward_rows, args.reverse, args.reverse_rows, args.window)
    except (OSError, KeyError, TypeError, ValueError, csv.Error) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, allow_nan=False))
    if not result["candidate"]["av_ok"] or (args.require_ahead and not result["ahead"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
