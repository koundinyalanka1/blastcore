"""Offline fixtures for the Android program header and QEMU trace readers."""

from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
check = runpy.run_path(str(ROOT / "scripts/check-android-segments.py"))["check"]


class AndroidHeaders(unittest.TestCase):
    # Type, offset, virtual/physical addresses, file/memory sizes, flags, alignment.
    headers = [
        "LOAD 0x680 0x4680 0 0x980 0x980 RW 0x4000",
        "LOAD 0 0x8000 0 0x100 0x300 RW 0x4000",
        "GNU_RELRO 0x680 0x4680 0 0x980 0x980 R 0x1",
        "GNU_STACK 0 0 0 0 0 RW 0x0",
    ]

    def test_relro_may_end_with_its_load(self):
        check(self.headers)

    def test_trailing_page_cannot_contain_writable_data(self):
        for row in ("LOAD 0x680 0x4680 0 0x980 0x1000 RW 0x4000",
                    "LOAD 0x1000 0x5000 0 0x300 0x300 RW 0x4000"):
            with self.assertRaisesRegex(ValueError, "covers writable data"):
                check([row, *self.headers[2:]])

    def test_rejects_bad_alignment_and_execute_permissions(self):
        for old, new in (("0x4000", "0x1000"), ("0x4680", "0x4684"),
                         ("RW 0x4000", "RWE 0x4000"), ("RW 0x0", "RW E 0x0")):
            with self.assertRaises(ValueError):
                check([line.replace(old, new) for line in self.headers])


class ArmCount(unittest.TestCase):
    def test_counts_raw_and_disassembled_blocks_between_markers(self):
        trace = """IN: first
0x00001000:  d503201f  nop
0x00001004:  d65f03c0  ret

IN: second
0x00002000:
OBJD-T: 1f2003d51f2003d5c0035fd6

Trace 0: 0 [0/1000/0/0] first
Trace 0: 0 [0/3000/0/0] arm_count_mark
Trace 0: 0 [0/2000/0/0] second
Trace 0: 0 [0/1000/0/0] first
Trace 0: 0 [0/3000/0/0] arm_count_mark
"""
        with tempfile.TemporaryDirectory() as folder:
            exe = Path(folder) / "tb_count"
            subprocess.run(["cc", "-std=c11", ROOT / "tests/tb_count.c", "-o", exe], check=True)
            output = subprocess.check_output([exe], input=trace, text=True)
            self.assertEqual(output.strip(), "instructions 5 blocks 2 toggles 2 unknown 0")


if __name__ == "__main__":
    unittest.main()
