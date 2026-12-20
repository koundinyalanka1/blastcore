#!/usr/bin/env python3
"""Measure both library orders for each cartridge and resume verified pairs."""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import runpy
import statistics
import subprocess
import sys
import tempfile


audit = runpy.run_path(str(Path(__file__).with_name("check-frame-pacing.py")))["audit"]


def identity(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return [str(path.absolute()), digest.hexdigest()]


def verify(directory, frames):
    result = audit(directory / "forward.tsv", directory / "forward-rows.tsv",
                   directory / "reverse.tsv", directory / "reverse-rows.tsv")
    if result["timed_per_order"] != frames or any(
            result[key]["sample_frames_checked"] != 2 * frames
            for key in ("candidate", "reference")):
        raise ValueError(f"incomplete sample coverage in {directory}")
    return result


def builds(args):
    return {name: identity(getattr(args, name)) for name in ("bench", "candidate", "reference")}


def measure(args, run, rom):
    # Retain the path as well as the content. Extensions select the machine.
    details = dict(run, rom=identity(rom))
    manifest = json.dumps(details, sort_keys=True, indent=2) + "\n"
    key = hashlib.sha256(manifest.encode()).hexdigest()
    dest = args.output / key
    if dest.exists():
        if not args.resume:
            raise ValueError(f"results already exist for {rom}, use --resume or a fresh directory")
        if (dest / "run.json").read_text(encoding="utf-8") != manifest:
            raise ValueError(f"capture identity changed for {rom}")
        return verify(dest, args.frames)

    # Publish only after both orders pass the trace and coverage checks.
    # An interrupted directory is never a cache hit.
    with tempfile.TemporaryDirectory(dir=args.output) as tmp:
        work = Path(tmp)
        (work / "run.json").write_text(manifest, encoding="utf-8")
        for order, first, second in (("forward", args.candidate, args.reference),
                                     ("reverse", args.reference, args.candidate)):
            env = dict(os.environ, FMT=run["format"], AV_SYNC="1", PAIR=str(second),
                       AV_ROWS=str(work / f"{order}-rows.tsv"), FRAME_TIMES="0")
            with (work / f"{order}.tsv").open("xb") as out:
                process = subprocess.run([args.bench, first, rom, str(args.frames)],
                                         stdout=out, env=env, timeout=args.timeout)
            # Status 1 reports an AV failure of the first library. Keep the
            # evidence and identify that library after checking both orders.
            if process.returncode not in (0, 1):
                raise ValueError(f"{order} failed for {rom} (exit {process.returncode})")
        result = verify(work, args.frames)
        if identity(rom) != details["rom"] or builds(args) != run["builds"]:
            raise ValueError(f"input changed during capture: {rom}")
        work.rename(dest)
    return result


def combined(clock):
    # Equal frame counts in the two captures, each with its own duration.
    a, b = clock["fps"]
    return 2 / (1 / a + 1 / b)


def report(rom, result):
    core, peer = result["candidate"], result["reference"]
    row = dict(rom=str(rom), target_fps=core["target_fps"], av_ok=core["av_ok"],
               peer_av_ok=peer["av_ok"], sample_hz=core["sample_hz"],
               checked=core["sample_frames_checked"],
               peak_ms=max(core["peak_ms"]), mismatch=core["first_sample_mismatch"])
    for clock in ("wall", "cpu"):
        ours, theirs = core[clock], peer[clock]
        row[clock + "_fps"] = round(combined(ours), 3)
        row[clock + "_peer_fps"] = round(combined(theirs), 3)
        row[clock + "_wins"] = sum(result["wins"][clock])
        row[clock + "_late"] = sum(ours["misses"])
        row[clock + "_repeated"] = ",".join(map(str, ours["repeated"]))
    return row


def sweep(args):
    if args.frames < 1 or args.timeout < 1:
        raise ValueError("frames and timeout must be positive")
    if args.candidate.samefile(args.reference):
        raise ValueError("use separate libraries")
    paths = args.list.read_text(encoding="utf-8-sig").splitlines()
    roms = [Path(p) for p in paths if p]
    if not roms or len(set(roms)) != len(roms):
        raise ValueError("expected a nonempty list of distinct cartridge paths")
    args.output.mkdir(parents=True, exist_ok=True)
    fmt = os.getenv("FMT") or "rgb565"
    if fmt not in ("rgb565", "xrgb8888"):
        raise ValueError(f"unknown FMT={fmt}")
    run = dict(builds=builds(args), format=fmt, frames=args.frames,
               options=os.getenv("OPTS", ""), host=platform.platform(), label=args.label)
    rows = []
    for rom in roms:
        row = report(rom, measure(args, run, rom))
        if not rows:
            writer = csv.DictWriter(sys.stdout, fieldnames=list(row), delimiter="\t",
                                    lineterminator="\n")
            writer.writeheader()
        writer.writerow(row)
        sys.stdout.flush()
        rows.append(row)
    if builds(args) != run["builds"]:
        raise ValueError("benchmark or library changed during sweep")
    wins = sum(row["wall_wins"] == 2 and row["av_ok"] and row["peer_av_ok"] for row in rows)
    failures = sum(not row["av_ok"] for row in rows)
    peer_failures = sum(not row["peer_av_ok"] for row in rows)
    fps = statistics.median(row["wall_fps"] for row in rows)
    peer = statistics.median(row["wall_peer_fps"] for row in rows)
    print(f"{wins}/{len(rows)} ahead in both orders, median {fps:.1f} vs {peer:.1f} FPS, "
          f"{failures} candidate and {peer_failures} reference AV failures", file=sys.stderr)
    return int(bool(failures) or (args.require_ahead and wins != len(rows)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("list", type=Path, help="one local cartridge path per line")
    parser.add_argument("output", type=Path, help="directory for raw captures")
    parser.add_argument("--bench", type=Path, default=Path("target/core_bench"))
    parser.add_argument("--frames", type=int, default=1200, help="warmup and timed frames each")
    parser.add_argument("--timeout", type=int, default=900, help="seconds per capture")
    parser.add_argument("--label", default="", help="device and test conditions for this run")
    parser.add_argument("--resume", action="store_true", help="reuse matching complete pairs")
    parser.add_argument("--require-ahead", action="store_true")
    args = parser.parse_args()
    for name in ("candidate", "reference", "bench"):
        setattr(args, name, getattr(args, name).absolute())
    try:
        return sweep(args)
    except (OSError, KeyError, TypeError, ValueError, csv.Error, subprocess.TimeoutExpired) as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
