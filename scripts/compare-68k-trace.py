#!/usr/bin/env python3
"""Find the first divergence between two Mega Drive 68000 traces.

usage: scripts/compare-68k-trace.py gpgx.txt ours.txt

Each line is `PC frame line cycle`, written before the instruction runs
(docs/DIAGNOSTICS.md), and with MD_68KTRACE_REGS=1 then D0-D7, A0-A7 and SR. An
entry that only one trace has is skipped when the next entries agree again:
GPGX occasionally does not log an instruction. Prints the surrounding
instructions of both traces with each one's cycles, and the registers that
differ at the first difference.
"""
import sys


def load(path):
    with open(path) as f:
        return [tuple(line.split()) for line in f if line.strip()]


def show(trace, at):
    rows = []
    for k in range(max(at - 12, 0), min(at + 6, len(trace))):
        pc, frame, line, cycle = trace[k][:4]
        took = ""
        if k + 1 < len(trace) and trace[k + 1][1:3] == (frame, line):
            took = f"+{int(trace[k + 1][3]) - int(cycle)}"
        rows.append(f"{'>' if k == at else ' '} {pc} f{frame} l{line} {cycle:>5} {took:>5}")
    return rows


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    gpgx, ours = load(sys.argv[1]), load(sys.argv[2])
    i = j = skipped = 0
    while i < len(gpgx) and j < len(ours):
        if gpgx[i] == ours[j]:
            i, j = i + 1, j + 1
        elif i + 1 < len(gpgx) and gpgx[i + 1] == ours[j]:
            i, skipped = i + 1, skipped + 1
        elif j + 1 < len(ours) and gpgx[i] == ours[j + 1]:
            j, skipped = j + 1, skipped + 1
        else:
            print(f"first difference at gpgx line {i + 1}, ours line {j + 1}"
                  f" ({skipped} unmatched entries skipped)")
            print(f"  {'gpgx':<30}  ours (cycles to the next entry)")
            for a, b in zip(show(gpgx, i), show(ours, j)):
                print(f"{a:<32}| {b}")
            names = [f"{r}{n}" for r in "DA" for n in range(8)] + ["SR"]
            for name, a, b in zip(names, gpgx[i][4:], ours[j][4:]):
                if a != b:
                    print(f"  {name}: gpgx {a}, ours {b}")
            return 1
    print(f"no difference in {i} gpgx and {j} ours entries"
          f" ({skipped} unmatched entries skipped)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
