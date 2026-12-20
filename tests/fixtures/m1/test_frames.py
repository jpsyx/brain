"""Offline unit tests for M2 terminal frame tracking and waitid preflight."""
from __future__ import annotations

import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from frames import CannedFrameAdapter, FrameSnapshot, ScreenHelper
import terminal


class TestFramesAndTerminal(unittest.TestCase):
    def test_canned_frame_adapter_enforces_monotonic_seq_and_current_cells(self) -> None:
        frames = [
            FrameSnapshot(seq=1, rows=10, cols=40, cursor=(0, 0), lines=("Brain | OldTitle",)),
            FrameSnapshot(seq=2, rows=10, cols=40, cursor=(0, 0), lines=("FullWidthTasks",)),
        ]
        adapter = CannedFrameAdapter(frames)
        first = adapter.next_frame()
        self.assertTrue(first.contains("OldTitle"))
        second = adapter.wait_for(lambda f: f.contains("FullWidthTasks"))
        self.assertFalse(second.contains("OldTitle"))
        self.assertEqual(second.seq, 2)

    def test_canned_frame_adapter_rejects_stale_or_non_monotonic_seq(self) -> None:
        frames = [
            FrameSnapshot(seq=2, rows=10, cols=40, cursor=(0, 0), lines=("A",)),
            FrameSnapshot(seq=2, rows=10, cols=40, cursor=(0, 0), lines=("B",)),
        ]
        adapter = CannedFrameAdapter(frames)
        adapter.next_frame()
        with self.assertRaises(ValueError):
            adapter.next_frame()

    def test_missing_screen_helper_fails_preflight(self) -> None:
        with self.assertRaises(FileNotFoundError):
            ScreenHelper(pathlib.Path("/nonexistent/m2_screen"))

    def test_waitid_wnowait_preflight_is_available(self) -> None:
        terminal.assert_waitid_wnowait_available()


if __name__ == "__main__":
    unittest.main()
