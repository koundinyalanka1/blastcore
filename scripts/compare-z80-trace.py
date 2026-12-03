#!/usr/bin/env python3
"""Find the first divergence between a GPGX Z80 trace and an SMS_ZTRACE trace.

usage: scripts/compare-z80-trace.py gpgx.txt ours.txt [--no-a]
Both files hold "PC master-clock [A] ..." per instruction. GPGX logs the PC
after accepting an interrupt, ours before, so our entry immediately before an
interrupt vector ($0038/$0066) is dropped before comparing.
"""
import sys

def rows(path):
    with open(path) as f:
        return [line.split() for line in f]

def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    fields = 2 if "--no-a" in sys.argv else 3
    g, o0 = rows(args[0]), rows(args[1])
    o = [x for i, x in enumerate(o0)
         if not (i + 1 < len(o0) and o0[i + 1][0] in ("0038", "0066")
                 and x[0] not in ("0038", "0066")
                 and int(o0[i + 1][1]) - int(x[1]) in (165, 195))]
    for i, (a, b) in enumerate(zip(g, o)):
        if a[:fields] != b[:fields]:
            print(f"first difference at instruction {i} (gpgx {len(g)}, ours {len(o)})")
            for j in range(max(0, i - 8), min(i + 4, len(g), len(o))):
                print(" ".join(g[j]).ljust(24), "|", " ".join(o[j]))
            return 1
    print(f"no difference in {min(len(g), len(o))} instructions")
    return 0

sys.exit(main())
