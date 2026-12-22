"""Focused offline RED/GREEN unit tests for D99 repeating failure fixes (P15, P06, P11, A01)."""
from __future__ import annotations

import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_common
import m2_p06_mixed
import m2_p11_cancel
import m2_p15_roles
import manual
import ready_gate


class TestD99RepeatingFixes(unittest.TestCase):
    def test_p15_same_tui_reverse_rejects_codex_banner_false_positive(self) -> None:
        # Codex 0.178.0's own TUI banner prints `v0.178.0` on screen while the swapped
        # 0.179.0 Additional probe is still in AdmissionPhase::Starting.
        codex_live_banner = "OpenAI Codex (v0.178.0)\nStarting...\nmodel: gpt-5"
        logs_no_fail = "manual session launch ok target=main resumed=false\n"
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=codex_live_banner,
                logs_text=logs_no_fail,
                launches_before_swap=1,
            ),
            "Codex's own v0.178.0 banner must never trigger early same_tui_reverse pass",
        )

        # Genuine rejection requires BOTH failed launch log AND UI error banner, with no new launch ok.
        rejected_screen = (
            "OpenAI Codex (v0.178.0)\n"
            "Codex could not start. Unsupported version. Choose 'Show brain logs' for details.\n"
        )
        logs_failed = (
            "manual session launch ok target=main resumed=false\n"
            "manual session launch failed: frontend error: unsupported Codex version\n"
        )
        self.assertTrue(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=rejected_screen,
                logs_text=logs_failed,
                launches_before_swap=1,
            )
        )
        # If a second launch somehow succeeded, rejection must be False.
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=rejected_screen,
                logs_text=logs_failed + "manual session launch ok target=additional\n",
                launches_before_swap=1,
            )
        )

    def test_p06_close_picker_ready_never_matches_open_command_palette(self) -> None:
        palette_frame = (
            "Command palette\n"
            "> Close a brain session\n"
            "▎ 4. Close a brain session [^X]\n"
            "Brain   M2 Mix Skill   Receiver · SMS\n"
        )
        self.assertFalse(
            m2_p06_mixed._close_picker_ready(palette_frame, expect_row="M2 Mix Skill"),
            "still-open Command Palette must never satisfy SessionClosePicker readiness",
        )
        self.assertFalse(
            m2_p06_mixed._close_picker_ready(palette_frame),
            "still-open Command Palette must never satisfy close_tabs picker readiness",
        )

        picker_without_skill = (
            "Close a brain session\n"
            "Select a session to close\n"
            "▸ Brain\n"
            "  Additional\n"
            "  Receiver · SMS\n"
        )
        self.assertFalse(
            m2_p06_mixed._close_picker_ready(picker_without_skill, expect_row="M2 Mix Skill"),
            "stale_picker must confirm M2 Mix Skill is listed before completing it",
        )
        self.assertTrue(
            m2_p06_mixed._close_picker_ready(picker_without_skill),
            "close_tabs picker is ready once 'Select a session to close' renders",
        )

        picker_with_skill = picker_without_skill + "  M2 Mix Skill\n"
        self.assertTrue(
            m2_p06_mixed._close_picker_ready(picker_with_skill, expect_row="M2 Mix Skill"),
        )

    def test_p11_picker_sequence_waits_for_palette_and_close_picker_and_uses_safe_gates(self) -> None:
        # 1. Picker sequence must synchronize on actual Command Palette & SessionClosePicker frames.
        sub, payload = m2_p11_cancel._send_close_sequence("picker", 0, 0.0, snap_text="TASKS\n")
        self.assertEqual((sub, payload), (1, m2_common.ALT_H + m2_common.CTRL_P))

        # Before Command palette appears, must wait (not type blindly at dt=0.5).
        sub, payload = m2_p11_cancel._send_close_sequence("picker", 1, 0.5, snap_text="TASKS\n")
        self.assertEqual((sub, payload), (1, None))

        # Once Command palette renders, type the query.
        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 1, 0.5, snap_text="Command palette\n> \n"
        )
        self.assertEqual((sub, payload), (2, b"Close a brain session"))

        # Before filtered query renders, wait.
        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 2, 0.9, snap_text="Command palette\n> Close\n"
        )
        self.assertEqual((sub, payload), (2, None))

        # Once filtered query renders, submit Enter to open SessionClosePicker.
        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 2, 0.9, snap_text="Command palette\n> Close a brain session\n"
        )
        self.assertEqual((sub, payload), (3, b"\r"))

        # Even at dt=2.0, while Command palette is still on screen, MUST NOT emit second Enter!
        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 3, 2.0, snap_text="Command palette\n> Close a brain session\n"
        )
        self.assertEqual((sub, payload), (3, None))

        # Only once SessionClosePicker renders 'Select a session to close', emit confirming Enter.
        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 3, 2.1, snap_text="Close a brain session\nSelect a session to close\n"
        )
        self.assertEqual((sub, payload), (4, b"\r"))

        # 2. P11 must use skip_version_help=True (avoiding 2.0s VersionHelp timeout) and advance_cancel_hold.
        src = (HERE / "m2_p11_cancel.py").read_text(encoding="utf-8")
        self.assertIn("skip_version_help=True", src)
        self.assertIs(m2_p11_cancel.advance_cancel_hold, ready_gate.advance_cancel_hold)
        self.assertIn("advance_cancel_hold(", src)

    def test_a01_interactive_turn_submit_retries_under_slow_codex_startup_and_stops_when_matched(self) -> None:
        prompt = "Reply concisely to m1a01pre123456"
        state = {"sub": 0, "t": 0.0, "attempts": 0}
        emitted: list[tuple[float, bytes]] = []

        # Simulate slow Codex startup (composer unresponsive until t=18s).
        for step_idx in range(250):
            now = step_idx * 0.1
            payload = manual._step_interactive_turn_submit(
                state,
                now=now,
                prompt=prompt,
                matched_requests=0,
                target_matches=1,
                initial_focus_delay=1.2,
                initial_type_delay=2.0,
            )
            if payload is not None:
                emitted.append((round(now, 2), payload))

        # Must have retried multiple times past 12s (not single-shot or stopping at 10.3s).
        late_retries = [t for (t, b) in emitted if t >= 12.0 and prompt.encode("utf-8") in b]
        self.assertGreaterEqual(
            len(late_retries),
            2,
            f"A01 turn submit must keep retrying past 12s under slow Codex startup: {emitted}",
        )
        # Retries after the first attempt must clear partial composer input with Ctrl+U (\x15).
        self.assertTrue(
            any(b"\x15" in b for (t, b) in emitted if t >= 10.0),
            f"A01 retry should clear partial line with Ctrl+U before re-typing: {emitted}",
        )

        # Once matched_requests reaches target_matches, MUST emit zero further bytes.
        after_match = manual._step_interactive_turn_submit(
            state,
            now=30.0,
            prompt=prompt,
            matched_requests=1,
            target_matches=1,
        )
        self.assertIsNone(after_match)


if __name__ == "__main__":
    unittest.main()
