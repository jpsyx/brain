"""Focused offline RED/GREEN unit tests for D99/v0.122.61-62 fixes (P15, P06, P11, A01)."""
from __future__ import annotations

import pathlib
import sys
import unicodedata
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from frames import FrameSnapshot
import m2_common
import m2_p06_mixed
import m2_p11_cancel
import m2_p15_roles
import manual
import ready_gate


def _display_width(text: str) -> int:
    total = 0
    for ch in text:
        if unicodedata.combining(ch) or unicodedata.category(ch) in ("Mn", "Me", "Cf"):
            continue
        total += 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1
    return total


def _pad_display(text: str, width: int) -> str:
    pad = width - _display_width(text)
    if pad < 0:
        raise ValueError(f"text width {_display_width(text)} exceeds {width}: {text!r}")
    return text + (" " * pad)


def _make_split_brain_search_frame(
    *,
    left_rows: dict[int, str] | None = None,
    right_rows: dict[int, str] | None = None,
    panel_side: str = "right",
    agent_label: str = "Codex",
    footer_right: str = " Alt+H tasks",
    rows: int = 32,
    cols: int = 120,
    seq: int = 1,
) -> FrameSnapshot:
    """Build a realistic 32x120 BrainSearch + Brain panel snapshot matching `m2_screen`."""
    half = cols // 2
    default_left = {
        0: " BRAIN · search · 0 of 0",
        1: " ›  ",  # Exact U+203A prompt from src/render/mod.rs:91
        2: "─" * half,
        3: "  No entries found in this workspace.",
        rows - 1: " type filter   ↑↓ / C-k C-n move   C-p palette   Esc quit",
    }
    if left_rows:
        default_left.update(left_rows)

    title = f"┌ m1-fixture · {agent_label} "
    panel_top = title + ("─" * max(0, half - _display_width(title)))
    default_panel: dict[int, str] = {rows - 1: footer_right}
    if right_rows:
        default_panel.update(right_rows)

    lines: list[str] = []
    for row_idx in range(rows):
        if panel_side == "right":
            if row_idx == 0:
                left = _pad_display(default_left.get(0, ""), half)
                line = (left + panel_top).rstrip()
            else:
                left = _pad_display(default_left.get(row_idx, ""), half)
                inner = default_panel.get(row_idx, "")
                line = (left + "│" + inner).rstrip()
        elif panel_side == "left":
            if row_idx == 0:
                line = (panel_top + default_left.get(0, "")).rstrip()
            else:
                panel_cell = _pad_display("│" + default_panel.get(row_idx, ""), half)
                line = (panel_cell + default_left.get(row_idx, "")).rstrip()
        else:
            raise ValueError(f"unsupported panel_side: {panel_side}")
        lines.append(line)
    return FrameSnapshot(seq=seq, rows=rows, cols=cols, cursor=(0, 0), lines=tuple(lines))


class TestD99RepeatingFixes(unittest.TestCase):
    def test_p15_same_tui_reverse_rejects_codex_banner_unavailable_and_palette_false_positives(self) -> None:
        # 1. Codex 0.178.0's own TUI banner prints `v0.178.0` while the swapped 0.179.0
        #    Additional probe is still in AdmissionPhase::Starting.
        codex_live_banner = "OpenAI Codex (v0.178.0)\nStarting...\nmodel: gpt-5"
        logs_before = "manual session launch ok target=main resumed=false\n"
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=codex_live_banner,
                logs_text=logs_before,
                logs_before_swap=logs_before,
                launches_before_swap=1,
            ),
            "Codex's own v0.178.0 banner must never trigger early same_tui_reverse pass",
        )

        # 2. V60-HARN-B2: a 2.0s VersionHelp probe timeout / missing binary logs
        #    `Codex is unavailable` (NOT version incompatibility) and MUST return False!
        unavailable_screen = (
            "OpenAI Codex (v0.178.0)\n"
            "Codex could not start. Codex is unavailable: install codex-cli 0.178.0. "
            "Choose 'Show brain logs' for details.\n"
        )
        logs_unavailable = (
            logs_before
            + "pending launch failed target=additional error=Codex is unavailable: "
            "install codex-cli 0.178.0 or set `brain env set codex_cmd <command>`.\n"
            + "manual session launch failed: frontend error: Codex is unavailable: "
            "install codex-cli 0.178.0\n"
        )
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=unavailable_screen,
                logs_text=logs_unavailable,
                logs_before_swap=logs_before,
                launches_before_swap=1,
            ),
            "2s probe timeout / `Codex is unavailable` must NOT false-positive as 0.179.0 rejection",
        )

        # 3. Pre-swap 0.179.0 incompatibility log from an earlier phase must NOT satisfy post-swap delta.
        stale_before = (
            "manual session launch failed: frontend error: Codex is incompatible: "
            "version 0.179.0 is not supported; expected codex-cli 0.178.0.\n"
            + logs_before
        )
        logs_stale_then_unavailable = (
            stale_before
            + "manual session launch failed: frontend error: Codex is unavailable: timed out\n"
        )
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=unavailable_screen,
                logs_text=logs_stale_then_unavailable,
                logs_before_swap=stale_before,
                launches_before_swap=1,
            ),
            "pre-swap 0.179.0 log must not mask a post-swap unavailable/timeout failure",
        )

        # 4. Command palette's `"Show brain logs"` row WITHOUT `"could not start"` MUST return False.
        palette_screen = (
            "Command palette\n"
            "> Show brain logs\n"
            "▎ 1. Show brain logs\n"
        )
        logs_incompatible = (
            logs_before
            + "pending launch failed target=additional error=Codex is incompatible: "
            "version 0.179.0 is not supported; expected codex-cli 0.178.0.\n"
            + "manual session launch failed: frontend error: Codex is incompatible: "
            "version 0.179.0 is not supported; expected codex-cli 0.178.0.\n"
        )
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=palette_screen,
                logs_text=logs_incompatible,
                logs_before_swap=logs_before,
                launches_before_swap=1,
            ),
            "`Show brain logs` alone without `could not start` must not satisfy screen check",
        )

        # 5. Genuine 0.179.0 incompatibility in post-swap delta + `could not start` banner -> True.
        rejected_screen = (
            "OpenAI Codex (v0.178.0)\n"
            "Codex could not start. Codex is incompatible: version 0.179.0 is not supported; "
            "expected codex-cli 0.178.0. Choose 'Show brain logs' for details.\n"
        )
        self.assertTrue(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=rejected_screen,
                logs_text=logs_incompatible,
                logs_before_swap=logs_before,
                launches_before_swap=1,
            )
        )

        # 6. If a second launch somehow succeeded, rejection must be False.
        self.assertFalse(
            m2_p15_roles._same_tui_reverse_rejected(
                snap_text=rejected_screen,
                logs_text=logs_incompatible + "manual session launch ok target=additional\n",
                logs_before_swap=logs_before,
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
        sub, payload = m2_p11_cancel._send_close_sequence("picker", 0, 0.0, snap_text="TASKS\n")
        self.assertEqual((sub, payload), (1, m2_common.ALT_H + m2_common.CTRL_P))

        sub, payload = m2_p11_cancel._send_close_sequence("picker", 1, 0.5, snap_text="TASKS\n")
        self.assertEqual((sub, payload), (1, None))

        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 1, 0.5, snap_text="Command palette\n> \n"
        )
        self.assertEqual((sub, payload), (2, b"Close a brain session"))

        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 2, 0.9, snap_text="Command palette\n> Close\n"
        )
        self.assertEqual((sub, payload), (2, None))

        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 2, 0.9, snap_text="Command palette\n> Close a brain session\n"
        )
        self.assertEqual((sub, payload), (3, b"\r"))

        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 3, 2.0, snap_text="Command palette\n> Close a brain session\n"
        )
        self.assertEqual((sub, payload), (3, None))

        sub, payload = m2_p11_cancel._send_close_sequence(
            "picker", 3, 2.1, snap_text="Close a brain session\nSelect a session to close\n"
        )
        self.assertEqual((sub, payload), (4, b"\r"))

        src = (HERE / "m2_p11_cancel.py").read_text(encoding="utf-8")
        self.assertIn("skip_version_help=True", src)
        self.assertIs(m2_p11_cancel.advance_cancel_hold, ready_gate.advance_cancel_hold)
        self.assertIn("advance_cancel_hold(", src)

    def test_a01_post_ready_claude_and_pi_never_retry_and_do_not_mask_delivery_faults(self) -> None:
        self.assertFalse(manual._allows_startup_turn_retry("claude", pre_turn_ready=True))
        self.assertFalse(manual._allows_startup_turn_retry("pi", pre_turn_ready=True))
        self.assertTrue(manual._allows_startup_turn_retry("codex", pre_turn_ready=False))
        self.assertTrue(manual._allows_startup_turn_retry("opencode", pre_turn_ready=False))
        self.assertFalse(manual._allows_startup_turn_retry("opencode", pre_turn_ready=True))

        prompt = "Reply concisely to m1a01claude123"
        state = {"sub": 0, "t": 0.0, "attempts": 0, "composer_dirty": False}
        emitted: list[tuple[float, bytes]] = []
        for step_idx in range(300):
            now = step_idx * 0.1
            payload = manual._step_interactive_turn_submit(
                state,
                now=now,
                prompt=prompt,
                matched_requests=0,
                target_matches=1,
                allow_startup_retries=False,
                composer_ready=True,
                initial_focus_delay=1.2,
                initial_type_delay=2.0,
            )
            if payload is not None:
                emitted.append((round(now, 2), payload))

        # Post-ready Claude/pi must emit exactly ONE Alt+L, ONE prompt, and ONE Enter — zero retries.
        self.assertEqual([b for _, b in emitted], [b"\x1bl", prompt.encode("utf-8"), b"\r"])
        self.assertEqual(state["attempts"], 1)
        self.assertFalse(state["composer_dirty"])

    def test_a01_startup_retry_waits_for_composer_respects_in_flight_and_clears_dangling_input(self) -> None:
        prompt = "Reply concisely to m1a01codex123"

        # 1. Waits cleanly while composer_ready=False (e.g. slow 18s Codex mount), then submits once.
        state_slow = {"sub": 0, "t": 0.0, "attempts": 0, "composer_dirty": False}
        emitted_slow: list[tuple[float, bytes]] = []
        for step_idx in range(250):
            now = step_idx * 0.1
            payload = manual._step_interactive_turn_submit(
                state_slow,
                now=now,
                prompt=prompt,
                matched_requests=0,
                target_matches=1,
                allow_startup_retries=True,
                composer_ready=(now >= 18.0),
                turn_in_flight=False,
                initial_focus_delay=1.2,
                initial_type_delay=2.0,
            )
            if payload is not None:
                emitted_slow.append((round(now, 2), payload))
        self.assertTrue(
            all(t >= 18.0 for t, _ in emitted_slow),
            f"must not send keystrokes while composer_ready=False: {emitted_slow}",
        )
        self.assertGreaterEqual(len(emitted_slow), 3)
        self.assertEqual(emitted_slow[0][1], b"\x1bl")
        self.assertEqual(emitted_slow[1][1], prompt.encode("utf-8"))
        self.assertEqual(emitted_slow[2][1], b"\r")

        # 2. When turn_in_flight=True after attempt 1, MUST NOT fire duplicate retries.
        state_inflight = {"sub": 0, "t": 0.0, "attempts": 0, "composer_dirty": False}
        emitted_inflight: list[bytes] = []
        for step_idx in range(250):
            now = step_idx * 0.1
            payload = manual._step_interactive_turn_submit(
                state_inflight,
                now=now,
                prompt=prompt,
                matched_requests=0,
                target_matches=1,
                allow_startup_retries=True,
                composer_ready=True,
                turn_in_flight=(state_inflight["attempts"] >= 1),
            )
            if payload is not None:
                emitted_inflight.append(payload)
        self.assertEqual(emitted_inflight, [b"\x1bl", prompt.encode("utf-8"), b"\r"])
        self.assertEqual(state_inflight["attempts"], 1)

        # 3. Startup retries are strictly bounded (<= 3 attempts, not 8) when composer drops input.
        state_bounded = {"sub": 0, "t": 0.0, "attempts": 0, "composer_dirty": False}
        emitted_bounded: list[bytes] = []
        for step_idx in range(400):
            now = step_idx * 0.1
            payload = manual._step_interactive_turn_submit(
                state_bounded,
                now=now,
                prompt=prompt,
                matched_requests=0,
                target_matches=1,
                allow_startup_retries=True,
                composer_ready=True,
                turn_in_flight=False,
            )
            if payload is not None:
                emitted_bounded.append(payload)
        self.assertEqual(state_bounded["attempts"], 3)
        self.assertTrue(any(b"\x15" in b for b in emitted_bounded))

        # 4. If matched_requests hits target_matches while composer_dirty=True (between typing
        #    and Enter), next step clears the dangling composer with Ctrl+U before stage exit!
        state_dirty = {"sub": 2, "t": 5.0, "attempts": 1, "composer_dirty": True}
        clear_payload = manual._step_interactive_turn_submit(
            state_dirty,
            now=5.2,
            prompt=prompt,
            matched_requests=1,
            target_matches=1,
            allow_startup_retries=True,
        )
        self.assertEqual(clear_payload, b"\x1bl\x15")
        self.assertFalse(state_dirty["composer_dirty"])
        self.assertIsNone(
            manual._step_interactive_turn_submit(
                state_dirty,
                now=5.3,
                prompt=prompt,
                matched_requests=1,
                target_matches=1,
                allow_startup_retries=True,
            )
        )

    def test_a01_screen_checks_ignore_left_pane_brain_search_prompt_in_split_text(self) -> None:
        # V61-HARN-B1 regression: BrainSearch unconditionally draws ` › ` (U+203A) on row 1
        # of the left pane (src/render/mod.rs:91). A blank right-side Codex pane must NOT
        # match composer readiness at elapsed=0.0, even when passed as split-pane text.
        blank_codex = _make_split_brain_search_frame()
        self.assertFalse(
            manual._composer_ready_from_screen("codex", blank_codex.text(), elapsed=0.0),
            "left-pane BrainSearch U+203A prompt must NOT trigger Codex composer readiness",
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", blank_codex.text(), elapsed=18.0),
            "blank Codex right pane must stay not-ready before the fallback ceiling",
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", blank_codex.text(), elapsed=20.0),
            "Codex fallback ceiling must still release after 20s",
        )

        # Left-pane notes/search text mentioning Codex/OpenCode markers or in-flight status
        # must never satisfy right-pane readiness or in-flight checks.
        left_poisoned = _make_split_brain_search_frame(
            left_rows={
                1: " › OpenAI Codex for shortcuts Ask anything ctrl+p",
                4: "  Working (2s • esc to interrupt) esc interrupt",
            }
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", left_poisoned.text(), elapsed=0.0)
        )
        self.assertFalse(
            manual._composer_ready_from_screen("opencode", left_poisoned.text(), elapsed=0.0)
        )
        self.assertFalse(
            manual._turn_in_flight_from_screen("codex", left_poisoned.text())
        )
        self.assertFalse(
            manual._turn_in_flight_from_screen("opencode", left_poisoned.text())
        )

        # Right-side Codex composer prompt (U+203A) and in-flight status MUST match.
        mounted_codex = _make_split_brain_search_frame(
            right_rows={10: " › Ask Codex anything"}
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", mounted_codex.text(), elapsed=0.0)
        )
        codex_working = _make_split_brain_search_frame(
            right_rows={12: " • Working (3s • esc to interrupt)"}
        )
        self.assertTrue(
            manual._turn_in_flight_from_screen("codex", codex_working.text())
        )

    def test_a01_screen_checks_scope_frame_snapshots_to_brain_panel_columns(self) -> None:
        # 1. Right-side blank Codex pane with BrainSearch left-pane U+203A -> not ready.
        blank_codex = _make_split_brain_search_frame()
        self.assertFalse(
            manual._composer_ready_from_screen("codex", blank_codex, elapsed=0.0)
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", blank_codex, elapsed=18.0)
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", blank_codex, elapsed=20.0)
        )
        self.assertFalse(manual._turn_in_flight_from_screen("codex", blank_codex))

        # 2. Right-side Codex composer prompt, banner, and shortcuts markers -> ready.
        for marker_row in (
            " › ",
            " >_ OpenAI Codex (v0.178.0)",
            " ? for shortcuts",
        ):
            mounted = _make_split_brain_search_frame(right_rows={8: marker_row})
            self.assertTrue(
                manual._composer_ready_from_screen("codex", mounted, elapsed=0.0),
                f"right-pane Codex marker {marker_row!r} must trigger ready",
            )

        # 3. Right-side Starting… blocks readiness even past fallback; left-pane Starting… does not.
        right_starting = _make_split_brain_search_frame(
            right_rows={1: " Starting… (Codex)"},
            footer_right=" Starting…",
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", right_starting, elapsed=25.0)
        )
        left_starting_right_ready = _make_split_brain_search_frame(
            left_rows={1: " › Starting…", 4: "  Starting..."},
            right_rows={8: " › Ask Codex anything"},
        )
        self.assertTrue(
            manual._composer_ready_from_screen(
                "codex", left_starting_right_ready, elapsed=0.0
            )
        )

        # 4. Additional-tab strip in right pane with blank PTY stays not-ready until prompt appears.
        add_tab_blank = _make_split_brain_search_frame(
            right_rows={1: " 1 Brain   2 Additional "},
            footer_right=" Alt+H tasks   Alt+[ ] brain   ^X close tab",
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", add_tab_blank, elapsed=0.0)
        )
        add_tab_mounted = _make_split_brain_search_frame(
            right_rows={1: " 1 Brain   2 Additional ", 12: " › "},
            footer_right=" Alt+H tasks   Alt+[ ] brain   ^X close tab",
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", add_tab_mounted, elapsed=0.0)
        )

        # 5. OpenCode readiness and in-flight detection stay scoped to the Brain panel.
        blank_oc = _make_split_brain_search_frame(
            agent_label="OpenCode",
            left_rows={1: " › Ask anything ctrl+p esc interrupt"},
        )
        self.assertFalse(
            manual._composer_ready_from_screen("opencode", blank_oc, elapsed=0.0)
        )
        self.assertTrue(
            manual._composer_ready_from_screen("opencode", blank_oc, elapsed=10.0)
        )
        self.assertFalse(manual._turn_in_flight_from_screen("opencode", blank_oc))

        mounted_oc = _make_split_brain_search_frame(
            agent_label="OpenCode",
            right_rows={14: " Ask anything...  ctrl+p commands"},
        )
        self.assertTrue(
            manual._composer_ready_from_screen("opencode", mounted_oc, elapsed=0.0)
        )
        oc_working = _make_split_brain_search_frame(
            agent_label="OpenCode",
            right_rows={16: " esc interrupt"},
        )
        self.assertTrue(manual._turn_in_flight_from_screen("opencode", oc_working))
        self.assertFalse(manual._turn_in_flight_from_screen("codex", oc_working))

        codex_working = _make_split_brain_search_frame(
            right_rows={16: " Working (4s • esc to interrupt)"},
        )
        self.assertTrue(manual._turn_in_flight_from_screen("codex", codex_working))
        self.assertFalse(manual._turn_in_flight_from_screen("opencode", codex_working))

        # 6. PanelSide::Left (Brain panel on left, BrainSearch with U+203A on right).
        left_panel_blank = _make_split_brain_search_frame(
            panel_side="left",
            left_rows={1: " ›  Working (2s • esc to interrupt)"},
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", left_panel_blank, elapsed=0.0)
        )
        self.assertFalse(manual._turn_in_flight_from_screen("codex", left_panel_blank))

        left_panel_mounted = _make_split_brain_search_frame(
            panel_side="left",
            right_rows={9: " › Ask Codex", 10: " Working (1s • esc to interrupt)"},
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", left_panel_mounted, elapsed=0.0)
        )
        self.assertTrue(manual._turn_in_flight_from_screen("codex", left_panel_mounted))

        # 7. Wide CJK glyphs in left pane shift str index vs display col 60; column slicing stays exact.
        cjk_blank_right = _make_split_brain_search_frame(
            left_rows={1: " › 中文笔记搜索"},
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", cjk_blank_right, elapsed=0.0)
        )
        cjk_mounted_right = _make_split_brain_search_frame(
            left_rows={1: " › 中文笔记搜索"},
            right_rows={1: " › Ask Codex"},
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", cjk_mounted_right, elapsed=0.0)
        )

        # 8. Unsplit / blank / full-width BrainSearch frames (no Brain panel border) stay not-ready
        #    until fallback, while `None` (no ScreenHelper) preserves legacy non-blocking fallback.
        blank_screen = FrameSnapshot(
            seq=1, rows=32, cols=120, cursor=(0, 0), lines=("",) * 32
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", blank_screen, elapsed=0.0)
        )
        self.assertTrue(
            manual._composer_ready_from_screen("codex", blank_screen, elapsed=20.0)
        )
        full_search = FrameSnapshot(
            seq=2,
            rows=32,
            cols=120,
            cursor=(1, 3),
            lines=(
                " BRAIN · search · 0 of 0",
                " ›  ",
                "─" * 120,
                "  No entries found in this workspace.",
            )
            + ("",) * 28,
        )
        self.assertFalse(
            manual._composer_ready_from_screen("codex", full_search, elapsed=0.0)
        )
        self.assertFalse(manual._turn_in_flight_from_screen("codex", full_search))
        self.assertTrue(manual._composer_ready_from_screen("codex", None, elapsed=0.0))
        self.assertFalse(manual._turn_in_flight_from_screen("codex", None))

        # 9. End-to-end turn submit wired directly to _composer_ready_from_screen and
        #    _turn_in_flight_from_screen on real split frames: zero sends while Codex right pane
        #    is blank for 18s (despite left-pane U+203A), single clean send on mount, zero
        #    duplicate retries while right pane displays in-flight status.
        prompt = "Reply concisely to m1a01codexsplit"
        state = {"sub": 0, "t": 0.0, "attempts": 0, "composer_dirty": False}
        mounted_right = _make_split_brain_search_frame(right_rows={10: " › "})
        emitted: list[tuple[float, bytes]] = []
        for step_idx in range(300):
            now = step_idx * 0.1
            if now < 18.0:
                frame = blank_codex
            elif state["attempts"] >= 1:
                frame = codex_working
            else:
                frame = mounted_right
            payload = manual._step_interactive_turn_submit(
                state,
                now=now,
                prompt=prompt,
                matched_requests=0,
                target_matches=1,
                allow_startup_retries=True,
                composer_ready=manual._composer_ready_from_screen(
                    "codex", frame, elapsed=now
                ),
                turn_in_flight=manual._turn_in_flight_from_screen("codex", frame),
                initial_focus_delay=1.2,
                initial_type_delay=2.0,
            )
            if payload is not None:
                emitted.append((round(now, 2), payload))
        self.assertEqual([b for _, b in emitted], [b"\x1bl", prompt.encode("utf-8"), b"\r"])
        self.assertTrue(all(t >= 18.0 for t, _ in emitted), f"premature send: {emitted}")
        self.assertEqual(state["attempts"], 1)

    def test_a01_verdict_enforces_zero_duplicates_zero_rejections_and_rotation_id_change(self) -> None:
        base_kwargs = dict(
            frontend="codex",
            main_ok=True,
            add_ok=True,
            matched_requests=4,
            text_frames_sent=4,
            duplicate_requests=0,
            rejected_requests=0,
            add_session_id_before_rotate="sess-add-1",
            add_session_id_after_rotate="sess-add-2",
            relaunch_ok=True,
            native_id_preserved=True,
            mapping_verified=True,
            ready_verified=True,
            trusted_seed_verified=True,
            source_trust_unchanged=True,
            trust_seen=False,
            post_ready_retries=0,
        )
        self.assertTrue(manual._a01_manual_variant_passed(**base_kwargs))
        # Duplicate model request must fail.
        self.assertFalse(manual._a01_manual_variant_passed(**{**base_kwargs, "duplicate_requests": 1}))
        # Rejected model request must fail.
        self.assertFalse(manual._a01_manual_variant_passed(**{**base_kwargs, "rejected_requests": 1}))
        # Unchanged Additional session ID across Ctrl+N must fail.
        self.assertFalse(
            manual._a01_manual_variant_passed(
                **{**base_kwargs, "add_session_id_after_rotate": "sess-add-1"}
            )
        )
        # Post-ready retry on Claude or pi must fail.
        self.assertFalse(
            manual._a01_manual_variant_passed(
                **{**base_kwargs, "frontend": "claude", "post_ready_retries": 1}
            )
        )
        self.assertFalse(
            manual._a01_manual_variant_passed(
                **{**base_kwargs, "frontend": "pi", "post_ready_retries": 1}
            )
        )

        # Restart palette verdict also enforces duplicate_requests == 0, rejected_requests == 0,
        # and post_ready_retries == 0 on Claude/pi.
        restart_base = dict(
            frontend="codex",
            restart_ok=True,
            native_id_preserved=True,
            mapping_verified=True,
            source_trust_unchanged=True,
            trust_seen=False,
            duplicate_requests=0,
            rejected_requests=0,
            post_ready_retries=0,
        )
        self.assertTrue(manual._a01_restart_palette_passed(**restart_base))
        self.assertFalse(manual._a01_restart_palette_passed(**{**restart_base, "duplicate_requests": 1}))
        self.assertFalse(manual._a01_restart_palette_passed(**{**restart_base, "rejected_requests": 1}))
        self.assertFalse(
            manual._a01_restart_palette_passed(
                **{**restart_base, "frontend": "claude", "post_ready_retries": 1}
            )
        )

    def test_model_server_distinguishes_auxiliary_title_rejections_from_unmatched_user_prompts(self) -> None:
        import json
        import urllib.error
        import urllib.request
        import model

        nonce = "m1auxcheck123456"
        with model.LoopbackModelServer([model.TurnSpec(nonce=nonce, answer_text="ok")]) as srv:
            headers = {
                "Content-Type": "application/json",
                "Authorization": f"Bearer {srv.api_key}",
            }

            def _post(body: dict[str, object]) -> int:
                req = urllib.request.Request(
                    f"{srv.base_url}/v1/responses",
                    data=json.dumps(body).encode("utf-8"),
                    headers=headers,
                    method="POST",
                )
                try:
                    with urllib.request.urlopen(req, timeout=2.0) as resp:
                        return int(resp.status)
                except urllib.error.HTTPError as err:
                    code = int(err.code)
                    err.close()
                    return code

            # 1. Valid turn matches cleanly.
            self.assertEqual(
                _post({"model": "m1", "input": [{"role": "user", "content": f"Reply to {nonce}"}]}),
                200,
            )
            # 2. Codex automatic background title-generation auxiliary request is counted as
            #    auxiliary_rejected_requests (non_auxiliary_rejected_requests stays 0).
            self.assertEqual(
                _post(
                    {
                        "model": "m1",
                        "input": [
                            {
                                "role": "user",
                                "content": f"Generate a concise, single-line task title of at most 36 characters: {nonce}",
                            }
                        ],
                    }
                ),
                400,
            )
            mid = srv.metrics()
            self.assertEqual(mid.rejected_requests, 1)
            self.assertEqual(mid.auxiliary_rejected_requests, 1)
            self.assertEqual(mid.non_auxiliary_rejected_requests, 0)

            # 3. A corrupted/unmatched non-auxiliary user prompt increments non_auxiliary_rejected_requests.
            self.assertEqual(
                _post({"model": "m1", "input": [{"role": "user", "content": "Reply to partial-corrupt"}]}),
                400,
            )
            after = srv.metrics()
            self.assertEqual(after.rejected_requests, 2)
            self.assertEqual(after.auxiliary_rejected_requests, 1)
            self.assertEqual(after.non_auxiliary_rejected_requests, 1)


if __name__ == "__main__":
    unittest.main()
