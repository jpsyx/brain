"""Offline unit tests for Task 23-24 M2 PTY interaction helpers, distinct per-row handlers, and modularity."""
from __future__ import annotations

import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_cases
import m2_driver
import m2_matrix
import m2_receiver


class TestM2Interactions(unittest.TestCase):
    def test_kitty_ctrl_m_is_distinct_from_legacy_cr(self) -> None:
        self.assertEqual(m2_driver.CTRL_M_KITTY, bytes.fromhex("1b 5b 31 30 39 3b 35 75"))
        self.assertEqual(m2_driver.LEGACY_CR, bytes([13]))
        self.assertNotEqual(m2_driver.CTRL_M_KITTY, m2_driver.LEGACY_CR)
        self.assertEqual(m2_driver.CTRL_X, bytes([24]))
        self.assertEqual(m2_driver.CTRL_P, bytes([16]))

    def test_all_16_rows_have_distinct_genuine_handlers(self) -> None:
        rows = list(m2_cases.AXES.keys())
        self.assertEqual(len(rows), 16)
        handlers = []
        for row in rows:
            self.assertIn(row, m2_matrix._HANDLERS)
            handlers.append(m2_matrix._HANDLERS[row])
        self.assertEqual(
            len(set(handlers)),
            16,
            "Every M2 row P01-P16 must register its own distinct handler (no shared M1 wrapper)",
        )

    def test_all_m2_driver_modules_stay_under_400_lines(self) -> None:
        for path in sorted(HERE.glob("m2_*.py")):
            line_count = len(path.read_text(encoding="utf-8").splitlines())
            self.assertLess(
                line_count,
                400,
                f"{path.name} exceeded 400 lines ({line_count})",
            )


if __name__ == "__main__":
    unittest.main()
