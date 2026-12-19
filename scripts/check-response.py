#!/usr/bin/env python3
"""Report the first visual and audible differences after pressing Start.

Build tests/arm_count.c with -DHASH_AV and link it to each core to test.
Use compatible states or pass - to run each replay from boot. See DIAGNOSTICS.md.
"""

import argparse
import bisect
import csv
import io
import os
from pathlib import Path
import subprocess
import sys


def replay(args, program, pressed):
    command = [program, args.rom, str(args.warm), args.state, str(args.frames), str(args.settle)]
    env = dict(os.environ, START_PROBE="on" if pressed else "off")
    stream = io.BytesIO(subprocess.check_output(command, env=env))
    video, ends = [], []
    pcm = bytearray()
    for i in range(args.frames):
        fields = stream.readline().split()
        if len(fields) != 4 or fields[0] != b"1" or not fields[1].isdigit():
            raise ValueError(f"expected a probe record at frame {i}, check the -DHASH_AV build")
        count = int(fields[1])
        if not 0 < count <= 4096:
            raise ValueError(f"invalid stereo sample count at frame {i}")
        pairs = stream.read(4 * count)
        if len(pairs) != 4 * count:
            raise ValueError(f"short audio output at frame {i}")
        video.append(fields[2])
        pcm.extend(pairs)
        ends.append(len(pcm) // 4)
    if stream.read(1):
        raise ValueError("unexpected output after last frame")
    return video, ends, pcm


def response(off, on):
    video, ends, audio = off
    other_video, other_ends, other_audio = on
    picture = next((i for i, (x, y) in enumerate(zip(video, other_video)) if x != y), None)
    # Interrupt timing can move one sample across a frame boundary. Compare
    # the common stereo stream first, then locate it in the unpressed replay.
    n = min(len(audio), len(other_audio))
    sample = sound = None
    if audio[:n] != other_audio[:n]:
        first = next(i for i, (x, y) in enumerate(zip(audio, other_audio)) if x != y)
        sample = first // 4
        sound = bisect.bisect_right(ends, sample)
    peak = max(abs(x - y) for x, y in zip(ends, other_ends))
    return picture, sound, sample, peak, ends[-1] - other_ends[-1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path, help="executable built with -DHASH_AV")
    parser.add_argument("rom", type=Path)
    parser.add_argument("state", type=Path,
                        help="state for this ROM, created if missing, or - for a continuous run")
    parser.add_argument("--compare", type=Path, help="second probe with compatible save states")
    parser.add_argument("--warm", type=int, default=1200)
    parser.add_argument("--settle", type=int, default=12)
    parser.add_argument("--frames", type=int, default=90)
    args = parser.parse_args()
    if min(args.warm, args.settle) < 0 or args.frames <= 0:
        parser.error("warmup and settling must be nonnegative and frames must be positive")
    if args.state != Path("-"):
        if not args.state.exists():
            subprocess.run([args.probe.resolve(), args.rom, str(args.warm), args.state], check=True)
        if not args.state.is_file() or not os.access(args.state, os.R_OK):
            parser.error("expected a regular save-state file")
    results = []
    for pressed in (False, True):
        run = replay(args, args.probe.resolve(), pressed)
        if args.compare and run != replay(args, args.compare.resolve(), pressed):
            raise ValueError(f"builds differ with Start {'on' if pressed else 'off'}")
        results.append(run)
    writer = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    writer.writerow(["game", "first_video_frame", "first_audio_frame", "first_audio_sample",
                     "peak_pair_count_delta", "end_pair_count_delta", "frames", "compared"])
    writer.writerow([args.rom.name, *response(*results), args.frames, int(bool(args.compare))])


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"response check failed: {error}")
