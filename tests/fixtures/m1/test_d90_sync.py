"""RED/GREEN unit tests for D90 P14 cancel sync and P15 readiness/descendant sampling sync."""
from __future__ import annotations

import inspect
import os
import pathlib
import sys
import tempfile
import threading
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_p14_delivery
import m2_p15_roles
import ready_gate
import terminal


class TestD90P14CancelHoldSync(unittest.TestCase):
    def test_cancel_hold_stays_held_past_400ms_until_durable_cancel_promoted(self) -> None:
        gate = threading.Event()
        prior = {"job-1", "job-2"}
        prior_deliveries = [
            {"job_id": "job-1", "response_kind": "final-answer", "state": "acknowledged"},
            {"job_id": "job-2", "response_kind": "final-answer", "state": "retrying"},
        ]

        # Negative control: 0.4s..9.9s elapsed with no Job 3 unavailable-notice -> MUST NOT release.
        for now in (10.4, 12.5, 19.9):
            outcome = ready_gate.advance_cancel_hold(
                gate=gate, cancel_sent_at=10.0, now=now, deliveries=prior_deliveries,
                prior_job_ids=prior, unexpected_answer_count=0, hold_timeout_s=10.0,
            )
            self.assertEqual(outcome, "pending")
            self.assertFalse(gate.is_set(), f"gate released prematurely at now={now}")

        # Negative control: cleanup-gated notice has not confirmed child shutdown yet.
        gated = [*prior_deliveries, {"job_id": "job-3", "response_kind": "unavailable-notice", "state": "cleanup-gated"}]
        self.assertEqual(
            ready_gate.advance_cancel_hold(
                gate=gate, cancel_sent_at=10.0, now=12.6, deliveries=gated,
                prior_job_ids=prior, unexpected_answer_count=0, hold_timeout_s=10.0,
            ),
            "pending",
        )
        self.assertFalse(gate.is_set())

        # Positive control: Job 3 unavailable-notice promoted out of cleanup-gated -> releases immediately.
        promoted = [*prior_deliveries, {"job_id": "job-3", "response_kind": "unavailable-notice", "state": "ready"}]
        self.assertEqual(
            ready_gate.advance_cancel_hold(
                gate=gate, cancel_sent_at=10.0, now=12.7, deliveries=promoted,
                prior_job_ids=prior, unexpected_answer_count=0, hold_timeout_s=10.0,
            ),
            "canceled",
        )
        self.assertTrue(gate.is_set())

    def test_cancel_hold_surfaces_product_fault_when_final_answer_beats_cancel(self) -> None:
        gate = threading.Event()
        prior = {"job-1", "job-2"}
        deliveries = [
            {"job_id": "job-1", "response_kind": "final-answer", "state": "acknowledged"},
            {"job_id": "job-2", "response_kind": "final-answer", "state": "retrying"},
            {"job_id": "job-3", "response_kind": "final-answer", "state": "ready"},
        ]
        self.assertEqual(
            ready_gate.advance_cancel_hold(
                gate=gate, cancel_sent_at=10.0, now=10.2, deliveries=deliveries,
                prior_job_ids=prior, unexpected_answer_count=0, hold_timeout_s=10.0,
            ),
            "answer_won",
        )
        self.assertTrue(gate.is_set())

        gate2 = threading.Event()
        self.assertEqual(
            ready_gate.advance_cancel_hold(
                gate=gate2, cancel_sent_at=10.0, now=10.2, deliveries=deliveries[:2],
                prior_job_ids=prior, unexpected_answer_count=1, hold_timeout_s=10.0,
            ),
            "answer_won",
        )
        self.assertTrue(gate2.is_set())

    def test_cancel_hold_timeout_releases_gate_without_masking_failure(self) -> None:
        gate = threading.Event()
        outcome = ready_gate.advance_cancel_hold(
            gate=gate, cancel_sent_at=10.0, now=20.0,
            deliveries=[{"job_id": "job-1", "response_kind": "final-answer", "state": "acknowledged"}],
            prior_job_ids={"job-1"}, unexpected_answer_count=0, hold_timeout_s=10.0,
        )
        self.assertEqual(outcome, "timed_out")
        self.assertTrue(gate.is_set())

    def test_p14_driver_wires_durable_cancel_hold_instead_of_fixed_400ms_sleep(self) -> None:
        self.assertIs(m2_p14_delivery.advance_cancel_hold, ready_gate.advance_cancel_hold)
        src = inspect.getsource(m2_p14_delivery._handle_p14)
        self.assertIn("advance_cancel_hold", src)
        self.assertNotIn('if st2["sub"] == 2 and dt >= 0.4:', src)


class TestD90P15ReadinessAndDescendantSync(unittest.TestCase):
    def test_filter_sampled_frontend_children_rejects_malformed_and_launcher_wrappers(self) -> None:
        raw = (
            (0, 100, "/opt/codex"),
            (100, 100, "/opt/codex"),
            (101, 100, "   "),
            (102, 100, "/opt/homebrew/bin/node"),
            (103, 100, "/opt/homebrew/vendor/bin/codex"),
            (104, 100, "/opt/homebrew/vendor/bin/codex"),
        )
        filtered = ready_gate.filter_sampled_frontend_children(
            raw, exclude_pids={103}, exclude_launcher_comms=("node", "nodejs"),
        )
        self.assertEqual(filtered, ((104, 100, "/opt/homebrew/vendor/bin/codex"),))

    def test_turn_observation_hold_requires_both_real_ready_and_real_child_with_bounded_timeout(
        self,
    ) -> None:
        gate = threading.Event()
        codex_child = ((4200, 4100, "/opt/homebrew/vendor/bin/codex"),)
        node_only = ((4150, 4100, "/usr/local/bin/node"),)

        since, state = ready_gate.advance_turn_observation_hold(
            gate=gate, held_seen=False, verified_ready_ids={"launch-1"},
            observed_children=codex_child, held_since=None, now=10.0, timeout_s=5.0,
        )
        self.assertIsNone(since)
        self.assertEqual(state, "waiting")
        self.assertFalse(gate.is_set())

        # Negative controls: missing child, node-only wrapper, and missing ready marker all stay held.
        since, state = ready_gate.advance_turn_observation_hold(
            gate=gate, held_seen=True, verified_ready_ids={"launch-1"},
            observed_children=(), held_since=since, now=11.0,
            exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((since, state, gate.is_set()), (11.0, "pending", False))

        _, state = ready_gate.advance_turn_observation_hold(
            gate=gate, held_seen=True, verified_ready_ids={"launch-1"},
            observed_children=node_only, held_since=since, now=11.3,
            exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((state, gate.is_set()), ("pending", False))

        _, state = ready_gate.advance_turn_observation_hold(
            gate=gate, held_seen=True, verified_ready_ids=set(),
            observed_children=codex_child, held_since=since, now=11.5,
            exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((state, gate.is_set()), ("pending", False))

        # Positive control: both real ready marker and real codex child observed -> releases immediately.
        _, state = ready_gate.advance_turn_observation_hold(
            gate=gate, held_seen=True, verified_ready_ids={"launch-1"},
            observed_children=codex_child, held_since=since, now=11.6,
            exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((state, gate.is_set()), ("observed", True))

        # Bounded timeout negative control: releases without synthesizing evidence.
        gate_to = threading.Event()
        ready_empty: set[str] = set()
        since_to, state_to = ready_gate.advance_turn_observation_hold(
            gate=gate_to, held_seen=True, verified_ready_ids=ready_empty,
            observed_children=(), held_since=None, now=20.0, timeout_s=5.0,
        )
        self.assertEqual((state_to, gate_to.is_set()), ("pending", False))
        _, state_to = ready_gate.advance_turn_observation_hold(
            gate=gate_to, held_seen=True, verified_ready_ids=ready_empty,
            observed_children=(), held_since=since_to, now=25.0, timeout_s=5.0,
        )
        self.assertEqual((state_to, gate_to.is_set(), ready_empty), ("timed_out", True, set()))

    def test_recovery_attempt1_and_attempt2_require_distinct_real_children_and_ready_markers(
        self,
    ) -> None:
        att1_since, att1_state = ready_gate.attempt_observation_ready(
            verified_ready_ids={"launch-1"}, observed_children=(), accepted_since=None,
            now=1.0, min_ready_count=1, exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((att1_since, att1_state), (1.0, "pending"))

        att1_child = (4200, 4100, "/opt/homebrew/vendor/bin/codex")
        _, att1_state = ready_gate.attempt_observation_ready(
            verified_ready_ids={"launch-1"}, observed_children=(att1_child,),
            accepted_since=att1_since, now=1.25, min_ready_count=1,
            exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual(att1_state, "observed")

        # Attempt 2 recovery gate requires BOTH a 2nd ready launch AND a NEW child PID != 4200.
        gate2 = threading.Event()
        s2, st2 = ready_gate.advance_turn_observation_hold(
            gate=gate2, held_seen=True, verified_ready_ids={"launch-1", "launch-2"},
            observed_children=(att1_child,), held_since=None, now=301.0, min_ready_count=2,
            exclude_child_pids={4200}, exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((st2, gate2.is_set()), ("pending", False))

        att2_child = (5200, 4100, "/opt/homebrew/vendor/bin/codex")
        _, st2 = ready_gate.advance_turn_observation_hold(
            gate=gate2, held_seen=True, verified_ready_ids={"launch-1", "launch-2"},
            observed_children=(att1_child, att2_child), held_since=s2, now=301.25, min_ready_count=2,
            exclude_child_pids={4200}, exclude_launcher_comms=("node", "nodejs"), timeout_s=5.0,
        )
        self.assertEqual((st2, gate2.is_set()), ("observed", True))

    def test_terminal_live_observed_frontend_children_samples_real_descendant_and_clears(
        self,
    ) -> None:
        terminal.reset_case_observations()
        self.assertEqual(terminal.live_observed_frontend_children(), ())

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            # Negative control: non-frontend process emits zero live frontend children.
            neg_seen: list[tuple[tuple[int, int, str], ...]] = []
            terminal.run_pty(
                "/bin/sh", ["-c", "sleep 0.4"], cwd=root,
                env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")},
                timeout_seconds=4.0, loopback_only=False, observe_frontend="codex",
                inherit_supported_dir=False,
                step_send=lambda: (neg_seen.append(terminal.live_observed_frontend_children()), None)[1],
            )
            self.assertTrue(all(snap == () for snap in neg_seen))
            self.assertEqual(terminal.live_observed_frontend_children(), ())

            # Positive control: real executable symlink `codex.d90test` -> `/bin/sleep` in a distinct slave PTY.
            fake_codex = root / "codex.d90test"
            fake_codex.symlink_to("/bin/sleep")
            driver = root / "spawn_slave_pty.py"
            driver.write_text(
                "import fcntl, os, pty, subprocess, sys, termios, time\n"
                "m, s = pty.openpty()\n"
                "def _setsid():\n"
                "    os.setsid()\n"
                "    fcntl.ioctl(0, termios.TIOCSCTTY, 0)\n"
                "p = subprocess.Popen([sys.argv[1], '3'], stdin=s, stdout=s, stderr=s, preexec_fn=_setsid)\n"
                "os.close(s)\n"
                "deadline = time.monotonic() + 3.5\n"
                "while time.monotonic() < deadline and p.poll() is None:\n"
                "    time.sleep(0.05)\n"
                "if p.poll() is None:\n"
                "    p.terminate()\n"
                "    p.wait(timeout=1.0)\n"
                "os.close(m)\n",
                encoding="utf-8",
            )
            observed_in_step: list[tuple[tuple[int, int, str], ...]] = []

            def _stop_when() -> bool:
                snap = terminal.live_observed_frontend_children()
                if snap:
                    observed_in_step.append(snap)
                    return True
                return False

            res = terminal.run_pty(
                sys.executable, ["-B", str(driver), str(fake_codex)], cwd=root,
                env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")},
                timeout_seconds=5.0, loopback_only=False, observe_frontend="codex",
                inherit_supported_dir=False, stop_when=_stop_when,
            )
            self.assertTrue(observed_in_step, "expected live_observed_frontend_children to observe real descendant")
            live_pids = {c[0] for c in observed_in_step[0]}
            self.assertTrue(live_pids.issubset({c[0] for c in res.frontend_children}))
            self.assertNotIn(os.getpid(), live_pids)
            self.assertEqual(terminal.live_observed_frontend_children(), ())

    def test_p15_receiver_role_wires_readiness_and_descendant_sync_helpers(self) -> None:
        import m2_p15_receiver_role

        self.assertIs(m2_p15_receiver_role.advance_turn_observation_hold, ready_gate.advance_turn_observation_hold)
        self.assertIs(m2_p15_receiver_role.attempt_observation_ready, ready_gate.attempt_observation_ready)
        self.assertIs(m2_p15_receiver_role.live_observed_frontend_children, terminal.live_observed_frontend_children)
        self.assertIs(m2_p15_roles.run_p15_receiver_role, m2_p15_receiver_role.run_p15_receiver_role)


if __name__ == "__main__":
    unittest.main()
