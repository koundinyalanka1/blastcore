"""Check llvm-readelf -Wl output for the Android build of the core."""

import sys

PAGE = 16384


def check(lines):
    loads = []
    relro = []
    stack = False
    for line in lines:
        fields = line.split()
        if not fields or fields[0] not in ("LOAD", "GNU_RELRO", "GNU_STACK"):
            continue
        kind = fields[0]
        start = int(fields[2], 16)
        end = start + int(fields[5], 16)
        flags = "".join(fields[6:-1])
        if kind == "GNU_STACK":
            if "E" in flags:
                raise ValueError("executable GNU_STACK")
            stack = True
        elif kind == "LOAD":
            align = int(fields[-1], 16)
            if align < PAGE or align & (align - 1) or (start - int(fields[1], 16)) % align:
                raise ValueError("PT_LOAD lacks 16 KiB alignment")
            if "W" in flags and "E" in flags:
                raise ValueError("writable and executable PT_LOAD")
            if "W" in flags:
                loads.append((start, end))
        else:
            relro.append(end)

    if not (stack and loads and relro):
        raise ValueError("expected GNU_STACK, writable PT_LOAD and GNU_RELRO")
    # Android protects whole pages. An unaligned RELRO end is fine when
    # its LOAD ends there and the next writable LOAD starts on a new page.
    for end in relro:
        limit = (end + PAGE - 1) & -PAGE
        for lo, hi in loads:
            if limit != end and lo < limit and hi > end:
                raise ValueError(f"16 KiB RELRO page at {end:#x} covers writable data")


if __name__ == "__main__":
    try:
        check(sys.stdin)
    except (IndexError, ValueError) as error:
        sys.exit(f"Android program headers: {error}")
