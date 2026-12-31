"""Synthetic recording checks. No screen capture, compositor or GPU."""
import unittest
import numpy as np
from frames import moved


class Movement(unittest.TestCase):
    def test_stationary_red_content_is_not_a_39_row_jump(self):
        a = np.zeros((64, 32, 3), dtype=np.int16)
        b = a.copy()
        b[32, 0, 2] = 127
        self.assertEqual(moved(a, b), 0)

    def test_known_scroll_is_measured_both_ways(self):
        rng = np.random.default_rng(42)
        a = rng.integers(0, 256, (64, 32, 3), dtype=np.int16)
        b = np.roll(a, -4, axis=0)
        self.assertEqual((moved(a, b), moved(b, a), moved(a, a)), (4, -4, 0))


if __name__ == "__main__":
    unittest.main()
