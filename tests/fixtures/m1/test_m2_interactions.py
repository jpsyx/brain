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
import m2_p04_reserve
import m2_p05_history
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

    def test_d84_p04_clean_exit_waits_to_settle_and_splits_slash_exit_from_cr(self) -> None:
        # Must exist as a staged helper (never single-burst b"/exit\r" at dt=0).
        step = m2_p04_reserve._clean_exit_step
        for fe in ("claude", "codex", "opencode"):
            # Before post-turn settle window, emit nothing.
            self.assertEqual(step(fe, mode="exit", sub=0, dt=0.5, cur_side="right"), (0, None))
            # After settle window, send b"/exit" WITHOUT carriage return so autocomplete/TUI never eats CR.
            self.assertEqual(step(fe, mode="exit", sub=0, dt=1.6, cur_side="right"), (1, b"/exit"))
            # Wait briefly before submitting CR.
            self.assertEqual(step(fe, mode="exit", sub=1, dt=0.4, cur_side="right"), (1, None))
            # Submit CR as a distinct write.
            self.assertEqual(step(fe, mode="exit", sub=1, dt=1.0, cur_side="right"), (2, b"\r"))
            # Once both bytes sent, stay idle without sending Ctrl+D over a non-empty buffer.
            self.assertEqual(step(fe, mode="exit", sub=2, dt=2.5, cur_side="right"), (2, None))

        # pi exits cleanly via Ctrl+D after post-turn settle.
        self.assertEqual(step("pi", mode="exit", sub=0, dt=0.5, cur_side="right"), (0, None))
        self.assertEqual(step("pi", mode="exit", sub=0, dt=1.6, cur_side="right"), (1, m2_common.CTRL_D))
        self.assertEqual(step("pi", mode="exit", sub=1, dt=2.0, cur_side="right"), (1, None))

        # Explicit close mode sends Ctrl+X immediately on entry.
        self.assertEqual(step("codex", mode="close", sub=0, dt=0.0, cur_side="right"), (1, m2_common.CTRL_X))
        self.assertEqual(step("codex", mode="close", sub=1, dt=1.0, cur_side="right"), (1, None))

    def test_d84_p05_seed_matches_manual_id_and_phase2_waits_for_hidden_banner(self) -> None:
        import sqlite3
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            db = pathlib.Path(tmp) / "state.db"
            conn = sqlite3.connect(db)
            conn.executescript(
                """
                CREATE TABLE brain_sessions (
                    agent_kind TEXT NOT NULL,
                    agent_session_id TEXT NOT NULL,
                    brain_instance_id TEXT NOT NULL,
                    locked_pid INTEGER,
                    source TEXT,
                    workspace_id TEXT NOT NULL,
                    actor_id TEXT NOT NULL,
                    channel TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    last_active_at INTEGER NOT NULL,
                    PRIMARY KEY (agent_kind, agent_session_id, workspace_id, actor_id, channel)
                );
                CREATE TABLE manual_sessions (
                    manual_session_id TEXT NOT NULL,
                    agent_kind TEXT NOT NULL,
                    agent_session_id TEXT NOT NULL,
                    workspace_id TEXT NOT NULL,
                    actor_id TEXT NOT NULL,
                    channel TEXT NOT NULL,
                    title TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    role TEXT NOT NULL,
                    FOREIGN KEY (agent_kind, agent_session_id, workspace_id, actor_id, channel)
                      REFERENCES brain_sessions(agent_kind, agent_session_id, workspace_id, actor_id, channel)
                );
                """
            )
            conn.close()
            m2_p05_history._seed_missing_main_mapping(
                db,
                frontend="codex",
                ws_id="ws-1",
                manual_id="manual-p05-abc123",
                missing_native="00000000-0000-4000-8000-000000000001",
                now_s=1700000000,
            )
            conn = sqlite3.connect(db)
            try:
                bs = conn.execute("SELECT brain_instance_id, locked_pid FROM brain_sessions").fetchone()
                ms = conn.execute("SELECT manual_session_id, role FROM manual_sessions").fetchone()
            finally:
                conn.close()
            # Brain's replace_manual_session requires brain_instance_id == manual_session_id.
            self.assertEqual(bs, ("manual-p05-abc123", None))
            self.assertEqual(ms, ("manual-p05-abc123", "main"))

        # Phase 2 must not latch started_hidden=False on a pre-rollback Starting frame.
        settled = m2_p05_history._phase2_conflict_settled
        log_hit = "manual session launch failed: manual session is already in use"
        banner = "Codex could not start. The session could not be opened. Choose 'Show brain logs' for details."
        self.assertFalse(settled(main_view="tasks", cur_side="right", snap_text="TASKS\nStarting...", logs_text=log_hit))
        self.assertFalse(settled(main_view="tasks", cur_side="right", snap_text=banner, logs_text=log_hit))
        self.assertFalse(settled(main_view="tasks", cur_side=None, snap_text="TASKS\n", logs_text=log_hit))
        self.assertFalse(settled(main_view=None, cur_side=None, snap_text=banner, logs_text=log_hit))
        self.assertFalse(settled(main_view="tasks", cur_side=None, snap_text=banner, logs_text="unrelated log"))
        self.assertTrue(settled(main_view="tasks", cur_side=None, snap_text=banner, logs_text=log_hit))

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
