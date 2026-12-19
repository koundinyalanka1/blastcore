"""Synthetic Start-probe checks. Run with python3 -I tests/test_response.py."""

from pathlib import Path
import runpy
import unittest


script = Path(__file__).resolve().parents[1] / "scripts/check-response.py"
response = runpy.run_path(str(script))["response"]


class ResponseTest(unittest.TestCase):
    def test_moving_a_sample_to_another_callback_is_silent(self):
        audio = bytes(range(24))
        off = ([b"a", b"b"], [3, 6], audio)
        on = ([b"a", b"b"], [2, 6], audio)
        self.assertEqual(response(off, on), (None, None, None, 1, 0))

    def test_changed_right_channel_at_frame_boundary(self):
        off = ([b"a", b"b"], [3, 6], bytes(24))
        audio = bytearray(24)
        audio[15] = 1
        on = ([b"x", b"b"], [4, 6], audio)
        # The fourth pair is in frame one of the unpressed replay.
        self.assertEqual(response(off, on), (0, 1, 3, 1, 0))

    def test_report_extra_tail_without_inventing_a_sound(self):
        off = ([b"a", b"b"], [3, 6], bytes(24))
        on = ([b"a", b"x"], [3, 7], bytes(24) + bytes([1, 2, 3, 4]))
        self.assertEqual(response(off, on), (1, None, None, 1, -1))
        self.assertEqual(response(on, off), (1, None, None, 1, 1))

    def test_sample_zero_and_missing_picture_response(self):
        off = ([b"a"], [1], bytes(4))
        on = ([b"a"], [1], bytes([1, 0, 0, 0]))
        self.assertEqual(response(off, on), (None, 0, 0, 0, 0))


if __name__ == "__main__":
    unittest.main()
