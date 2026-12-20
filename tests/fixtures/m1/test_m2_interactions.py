"""Offline unit tests for Task 23 M2 PTY interaction helpers and registration."""
from __future__ import annotations

import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_driver
import m2_matrix


class TestM2Interactions(unittest.TestCase):
    def test_kitty_ctrl_m_is_distinct_from_legacy_cr(self) -> None:
        self.assertEqual(m2_driver.CTRL_M_KITTY, bytes.fromhex("1b 5b 31 30 39 3b 35 75"))
        self.assertEqual(m2_driver.LEGACY_CR, bytes([13]))
        self.assertNotEqual(m2_driver.CTRL_M_KITTY, m2_driver.LEGACY_CR)
        self.assertEqual(m2_driver.CTRL_X, bytes([24]))
        self.assertEqual(m2_driver.CTRL_P, bytes([16]))

    def test_p01_through_p09_handlers_are_registered(self) -> None:
        for row in ("P01", "P02", "P03", "P04", "P05", "P06", "P07", "P08", "P09"):
            self.assertIn(row, m2_matrix._HANDLERS)


if __name__ == "__main__":
    unittest.main()
