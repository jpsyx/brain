"""Offline unit tests for Task 24 receiver/compatibility handlers and symlink swap."""
from __future__ import annotations

import pathlib
import stat
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_matrix
import m2_receiver


class TestM2ReceiverHandlers(unittest.TestCase):
    def test_p10_through_p16_handlers_are_registered(self) -> None:
        for row in ("P10", "P11", "P12", "P13", "P14", "P15", "P16"):
            self.assertIn(row, m2_matrix._HANDLERS)

    def test_atomic_symlink_swap_updates_target_in_place(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            target_a = root / "codex-a"
            target_b = root / "codex-b"
            target_a.write_text("#!/bin/sh\necho 0.178.0\n", encoding="utf-8")
            target_b.write_text("#!/bin/sh\necho 0.179.0\n", encoding="utf-8")
            target_a.chmod(stat.S_IRWXU)
            target_b.chmod(stat.S_IRWXU)
            stable = root / "codex-stable"
            resolved_a = m2_receiver.atomic_symlink_swap(stable, target_a)
            self.assertEqual(resolved_a, target_a.resolve(strict=True))
            resolved_b = m2_receiver.atomic_symlink_swap(stable, target_b)
            self.assertEqual(resolved_b, target_b.resolve(strict=True))


if __name__ == "__main__":
    unittest.main()
