#!/usr/bin/env python3
"""Measure both library orders for each cartridge and resume verified pairs."""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import runpy
import shlex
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


def verify(directory, frames, from_boot=False, window=0):
    result = audit(directory / "forward.tsv", directory / "forward-rows.tsv",
                   directory / "reverse.tsv", directory / "reverse-rows.tsv", window)
    if result["timed_per_order"] != frames or any(
            result[key]["sample_frames_checked"] != (frames if from_boot else 2 * frames)
            for key in ("candidate", "reference")):
        raise ValueError(f"incomplete sample coverage in {directory}")
    return result


def builds(args):
    inputs = ("bench", "candidate", "reference")
    inputs += tuple(key for key in ("pad_trace", "axis_trace") if getattr(args, key))
    return {name: identity(getattr(args, name)) for name in inputs}


class Android:
    """Run the same paired benchmark on a single selected ADB target."""

    def __init__(self, args):
        self.args = args
        self.directory = None
        self.game = None
        self.files = ("bench", "candidate.so", "reference.so")

    def adb(self, *args, **kwargs):
        kwargs.setdefault("stdout", subprocess.PIPE)
        kwargs.setdefault("check", True)
        return subprocess.run(["adb", "-s", self.args.adb, *args],
                              timeout=self.args.timeout, **kwargs)

    def query(self, command):
        return self.adb("shell", "-T", command).stdout.decode().strip()

    def identify(self):
        props = {key: self.query("getprop " + key) for key in
                 ("ro.product.model", "ro.product.cpu.abi", "ro.build.fingerprint")}
        if not all(props.values()):
            raise ValueError("incomplete Android device identity")
        props["serial_sha256"] = hashlib.sha256(self.args.adb.encode()).hexdigest()
        props["cpu"] = self.args.android_cpu
        return props

    def push(self, target, source):
        path, digest = source
        remote = f"{self.directory}/{target}"
        self.adb("push", path, remote)
        if self.query("sha256sum " + remote).split()[:1] != [digest]:
            raise ValueError(f"transfer failed verification for {target}")

    def prepare(self, details):
        suffix = Path(details["rom"][0]).suffix
        if not re.fullmatch(r"\.[a-zA-Z0-9]{1,12}", suffix):
            raise ValueError("expected a cartridge extension")
        if self.directory is None:
            directory = self.query("mktemp -d /data/local/tmp/blastcore.XXXXXXXX")
            if not re.fullmatch(r"/data/local/tmp/blastcore\.[a-zA-Z0-9]{8}", directory):
                raise ValueError("unexpected Android scratch directory")
            self.directory = directory
            for key, target in zip(("bench", "candidate", "reference"), self.files):
                self.push(target, details["builds"][key])
            if self.args.pad_trace:
                self.push("input.pad", details["builds"]["pad_trace"])
            if self.args.axis_trace:
                self.push("input.xy", details["builds"]["axis_trace"])
            self.query(f"chmod 700 {directory}/bench")
        self.game = "game" + suffix
        self.push(self.game, details["rom"])

    def capture(self, order, details, out, rows):
        if order == "forward":
            self.prepare(details)
        first, second = self.files[1:]
        if order == "reverse":
            first, second = second, first
        cmd = ["env", "AV_SYNC=1", "AV_ROWS=rows.tsv", "PAIR=./" + second,
               "FMT=" + details["format"], "OPTS=" + details["options"]]
        if self.args.from_boot:
            cmd.append("AV_FROM_BOOT=1")
        if self.args.pad_trace:
            cmd.append("PAD_TRACE=input.pad")
        if self.args.axis_trace:
            cmd.append("AXIS_TRACE=input.xy")
        if self.args.android_cpu is not None:
            cmd += ["taskset", format(1 << self.args.android_cpu, "x")]
        cmd += ["./bench", "./" + first, self.game, str(self.args.frames)]
        command = f"cd {self.directory} && " + " ".join(map(shlex.quote, cmd))
        proc = self.adb("shell", "-T", command, stdout=out, check=False)
        if proc.returncode in (0, 1):
            self.adb("pull", f"{self.directory}/rows.tsv", str(rows))
            # core_bench creates the trace exclusively on each invocation.
            self.query(f"cd {self.directory} && rm -f rows.tsv")
        if order == "reverse":
            self.query(f"cd {self.directory} && rm -f {self.game}")
            self.game = None
        return proc

    def close(self):
        if self.directory:
            files = [*self.files, "rows.tsv", "input.pad", "input.xy"]
            if self.game:
                files.append(self.game)
            paths = " ".join(f"{self.directory}/{f}" for f in files)
            self.query(f"rm -f {paths} && rmdir {self.directory}")


def measure(args, run, rom, device):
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
        return verify(dest, args.frames, args.from_boot, args.window)

    # Publish only after both orders pass the trace and coverage checks.
    # An interrupted directory is never a cache hit.
    with tempfile.TemporaryDirectory(dir=args.output) as tmp:
        work = Path(tmp)
        (work / "run.json").write_text(manifest, encoding="utf-8")
        for order, first, second in (("forward", args.candidate, args.reference),
                                     ("reverse", args.reference, args.candidate)):
            rows = work / f"{order}-rows.tsv"
            with (work / f"{order}.tsv").open("xb") as out:
                if device:
                    process = device.capture(order, details, out, rows)
                else:
                    env = dict(os.environ, FMT=run["format"], AV_SYNC="1", PAIR=str(second),
                               AV_ROWS=str(rows), FRAME_TIMES="0",
                               AV_FROM_BOOT="1" if args.from_boot else "0",
                               PAD_TRACE=str(args.pad_trace or ""),
                               AXIS_TRACE=str(args.axis_trace or ""))
                    process = subprocess.run([args.bench, first, rom, str(args.frames)],
                                             stdout=out, env=env, timeout=args.timeout)
            # Status 1 reports an AV failure of the first library. Keep the
            # evidence and identify that library after checking both orders.
            if process.returncode not in (0, 1):
                raise ValueError(f"{order} failed for {rom} (exit {process.returncode})")
        result = verify(work, args.frames, args.from_boot, args.window)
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
        for key, value in ours.get("blocks", {}).items():
            row[clock + "_" + key] = value
    return row


def sweep(args, device):
    if args.frames < 1 or args.timeout < 1:
        raise ValueError("frames and timeout must be positive")
    if args.candidate.samefile(args.reference):
        raise ValueError("use separate libraries")
    paths = args.list.read_text(encoding="utf-8-sig").splitlines()
    roms = [Path(p) for p in paths if p]
    if not roms or len(set(roms)) != len(roms):
        raise ValueError("expected a nonempty list of distinct cartridge paths")
    if args.window < 0:
        raise ValueError("window must be nonnegative")
    for recording, size in ((args.pad_trace, 2), (args.axis_trace, 4)):
        if not recording:
            continue
        if not args.from_boot or len(roms) != 1:
            raise ValueError("input replay requires --from-boot and exactly one cartridge")
        if recording.stat().st_size != size * args.frames:
            raise ValueError(f"{recording} must contain {size} bytes per frame")
    args.output.mkdir(parents=True, exist_ok=True)
    fmt = os.getenv("FMT") or "rgb565"
    if fmt not in ("rgb565", "xrgb8888"):
        raise ValueError(f"unknown FMT={fmt}")
    run = dict(builds=builds(args), format=fmt, frames=args.frames,
               options=os.getenv("OPTS", ""), host=platform.platform(), label=args.label)
    if args.from_boot:
        run["from_boot"] = True
    if device:
        run["android"] = device.identify()
    rows = []
    for rom in roms:
        row = report(rom, measure(args, run, rom, device))
        if not rows:
            writer = csv.DictWriter(sys.stdout, fieldnames=list(row), delimiter="\t",
                                    lineterminator="\n")
            writer.writeheader()
        writer.writerow(row)
        sys.stdout.flush()
        rows.append(row)
    if builds(args) != run["builds"]:
        raise ValueError("benchmark or library changed during sweep")
    wins = sum(row["wall_wins"] == 2 and row["av_ok"] and row["peer_av_ok"]
               and row.get("wall_windows") == row.get("wall_wins_both") for row in rows)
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
    parser.add_argument("--frames", type=int, default=1200, help="timed frames per order")
    parser.add_argument("--from-boot", action="store_true",
                        help="time every frame instead of warming up for --frames frames first")
    parser.add_argument("--pad-trace", type=Path,
                        help="single-game recording, one little-endian u16 joypad mask per frame")
    parser.add_argument("--axis-trace", type=Path,
                        help="left-stick recording, two little-endian signed i16s (X,Y) per frame")
    parser.add_argument("--window", type=int, default=0,
                        help="compare consecutive blocks of this many timed frames")
    parser.add_argument("--timeout", type=int, default=900, help="seconds per capture")
    parser.add_argument("--label", default="", help="device and test conditions for this run")
    parser.add_argument("--resume", action="store_true", help="reuse matching complete pairs")
    parser.add_argument("--require-ahead", action="store_true",
                        help="require elapsed FPS wins in both orders and every requested window")
    parser.add_argument("--adb", metavar="SERIAL", help="run Android binaries on this ADB device")
    parser.add_argument("--android-cpu", type=int, metavar="N", help="pin both cores to CPU N")
    args = parser.parse_args()
    if args.adb is not None and not args.adb.strip():
        parser.error("--adb requires a nonempty device serial")
    if args.android_cpu is not None and (not args.adb or not 0 <= args.android_cpu < 64):
        parser.error("--android-cpu requires --adb and a CPU number in 0..63")
    for name in ("candidate", "reference", "bench"):
        setattr(args, name, getattr(args, name).absolute())
    device = Android(args) if args.adb else None
    try:
        try:
            return sweep(args, device)
        finally:
            if device:
                device.close()
    except (OSError, KeyError, TypeError, ValueError, csv.Error, subprocess.SubprocessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
