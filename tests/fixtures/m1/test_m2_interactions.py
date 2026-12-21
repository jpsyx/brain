"""Offline unit tests for Task 23-24 M2 PTY interaction helpers, distinct per-row handlers, and modularity."""
from __future__ import annotations

import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_cases
import m2_common
import m2_driver
import m2_matrix
import m2_p02_startup
import m2_p07_queue
import m2_receiver


class TestM2Interactions(unittest.TestCase):
    def test_new_b1_p02_focus_fallback_never_sends_esc_in_brain_search(self) -> None:
        # In BrainSearch, Esc quits Brain unconditionally; focus fallback must transition
        # straight to Ctrl+P ("Restart brain") without emitting ESC.
        next_stage, next_sub, payload, fb_ok = m2_p02_startup._focus_fallback_step(
            expected_view="search",
            snap_text="BRAIN · search\n> m2-note\n",
            panel_hidden=True,
            sub=0,
            dt=0.6,
        )
        self.assertTrue(fb_ok)
        self.assertNotEqual(payload, m2_common.ESC)
        self.assertEqual((next_stage, next_sub, payload), ("restart", 0, m2_common.CTRL_P))

        # In Tasks view (`/` search mode), Esc exits search cleanly before Ctrl+P.
        t_stage, t_sub, t_payload, t_fb_ok = m2_p02_startup._focus_fallback_step(
            expected_view="tasks",
            snap_text="TASKS\n/Fixture\n",
            panel_hidden=True,
            sub=0,
            dt=0.6,
        )
        self.assertTrue(t_fb_ok)
        self.assertEqual((t_stage, t_sub, t_payload), ("check_focus_fallback", 1, m2_common.ESC))
        t2_stage, t2_sub, t2_payload, t2_fb_ok = m2_p02_startup._focus_fallback_step(
            expected_view="tasks",
            snap_text="TASKS\n",
            panel_hidden=True,
            sub=1,
            dt=0.4,
        )
        self.assertIsNone(t2_fb_ok)
        self.assertEqual((t2_stage, t2_sub, t2_payload), ("restart", 0, m2_common.CTRL_P))
        # Delegated `brain tasks --no-manual-sessions` also resolves startup_destination.
        self.assertEqual(m2_p02_startup._expected_delegated_view("brain_llm", "empty"), "search")
        self.assertEqual(m2_p02_startup._expected_delegated_view("brain_llm", "populated"), "tasks")
        self.assertEqual(m2_p02_startup._expected_delegated_view("brain_dir", "populated"), "search")

    def test_new_b2_p07_starting_hold_cadence_stays_below_probe_timeout(self) -> None:
        # Both Starting probe holds must stay strictly below 1.0s (well under both the 2.0s
        # VersionHelp cap and the 5.0s/15.0s non-version probe stages).
        self.assertLess(m2_p07_queue.DISCARD_HOLD_TOTAL_S, 1.0)
        self.assertLess(m2_p07_queue.START_QUEUE_HOLD_TOTAL_S, 1.0)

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
