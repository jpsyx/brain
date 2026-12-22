"""RED/GREEN unit tests for v0.122.59 A03 and P15 Codex fast-exit observation sync."""
from __future__ import annotations

import inspect
import json
import pathlib
import sys
import threading
import unittest
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_cases
import m2_p15_gate
import m2_p15_receiver_role
import m2_p15_roles
import model
import ready_gate
import receiver_recovery
import terminal


class TestA03CodexObservationSync(unittest.TestCase):
    def test_a03_fresh_followup_holds_all_three_turns_until_ready_and_real_child(self) -> None:
        codex_comms = ready_gate.launcher_comms_for_frontend("codex")
        node_wrap = (4001, 4000, "/opt/homebrew/bin/node")
        c1 = (4011, 4001, "/opt/homebrew/vendor/bin/codex")
        c2 = (4022, 4002, "/opt/homebrew/vendor/bin/codex")
        c3 = (4033, 4003, "/opt/homebrew/vendor/bin/codex")

        g1, g2, g3 = threading.Event(), threading.Event(), threading.Event()
        # Turn 1 negative controls: empty, node-only wrapper, or missing ready marker stay pending.
        s1, st1 = ready_gate.advance_turn_observation_hold(
            gate=g1,
            held_seen=True,
            verified_ready_ids=set(),
            observed_children=(),
            held_since=None,
            now=10.0,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st1, g1.is_set()), ("pending", False))

        _, st1 = ready_gate.advance_turn_observation_hold(
            gate=g1,
            held_seen=True,
            verified_ready_ids={"launch-1"},
            observed_children=(node_wrap,),
            held_since=s1,
            now=10.2,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st1, g1.is_set()), ("pending", False))

        _, st1 = ready_gate.advance_turn_observation_hold(
            gate=g1,
            held_seen=True,
            verified_ready_ids=set(),
            observed_children=(c1,),
            held_since=s1,
            now=10.3,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st1, g1.is_set()), ("pending", False))

        # Turn 1 positive: both real ready marker and native codex child release immediately.
        _, st1 = ready_gate.advance_turn_observation_hold(
            gate=g1,
            held_seen=True,
            verified_ready_ids={"launch-1"},
            observed_children=(node_wrap, c1),
            held_since=s1,
            now=10.4,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st1, g1.is_set()), ("observed", True))

        # Turn 2 requires a 2nd verified ready launch and a new child PID distinct from Turn 1.
        s2, st2 = ready_gate.advance_turn_observation_hold(
            gate=g2,
            held_seen=True,
            verified_ready_ids={"launch-1", "launch-2"},
            observed_children=(c1,),
            held_since=None,
            now=12.0,
            min_ready_count=2,
            exclude_child_pids={c1[0]},
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st2, g2.is_set()), ("pending", False))

        _, st2 = ready_gate.advance_turn_observation_hold(
            gate=g2,
            held_seen=True,
            verified_ready_ids={"launch-1", "launch-2"},
            observed_children=(c1, c2),
            held_since=s2,
            now=12.25,
            min_ready_count=2,
            exclude_child_pids={c1[0]},
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st2, g2.is_set()), ("observed", True))

        # Turn 3 requires a 3rd verified ready launch and a 3rd distinct child PID.
        s3, st3 = ready_gate.advance_turn_observation_hold(
            gate=g3,
            held_seen=True,
            verified_ready_ids={"launch-1", "launch-2", "launch-3"},
            observed_children=(c1, c2),
            held_since=None,
            now=14.0,
            min_ready_count=3,
            exclude_child_pids={c1[0], c2[0]},
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st3, g3.is_set()), ("pending", False))

        _, st3 = ready_gate.advance_turn_observation_hold(
            gate=g3,
            held_seen=True,
            verified_ready_ids={"launch-1", "launch-2", "launch-3"},
            observed_children=(c1, c2, c3),
            held_since=s3,
            now=14.25,
            min_ready_count=3,
            exclude_child_pids={c1[0], c2[0]},
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((st3, g3.is_set()), ("observed", True))

        # Wiring checks on run_a03_fresh_followup_dup_unrelated.
        self.assertIs(
            receiver_recovery.advance_turn_observation_hold,
            ready_gate.advance_turn_observation_hold,
        )
        self.assertIs(
            receiver_recovery.launcher_comms_for_frontend,
            ready_gate.launcher_comms_for_frontend,
        )
        self.assertIs(
            receiver_recovery.live_observed_frontend_children,
            terminal.live_observed_frontend_children,
        )
        src = inspect.getsource(receiver_recovery.run_a03_fresh_followup_dup_unrelated)
        self.assertIn("hold_first_request", src)
        self.assertIn("abort_held=False", src)
        self.assertIn("advance_turn_observation_hold", src)
        self.assertIn("live_observed_frontend_children", src)
        self.assertIn("launcher_comms_for_frontend", src)
        self.assertIn("finally:", src)

    def test_a03_pre_accept_retry_wires_child_and_ready_observation_hold(self) -> None:
        # Child-blind advance_ready_hold would release on ready_ids alone even with 0 children;
        # advance_turn_observation_hold MUST stay held until a real non-launcher child is sampled.
        codex_comms = ready_gate.launcher_comms_for_frontend("codex")
        gate = threading.Event()
        since, state = ready_gate.advance_turn_observation_hold(
            gate=gate,
            held_seen=True,
            verified_ready_ids={"launch-retry-2"},
            observed_children=((5100, 5000, "/opt/homebrew/bin/node"),),
            held_since=None,
            now=30.0,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((state, gate.is_set()), ("pending", False))

        _, state = ready_gate.advance_turn_observation_hold(
            gate=gate,
            held_seen=True,
            verified_ready_ids={"launch-retry-2"},
            observed_children=((5101, 5100, "/opt/homebrew/vendor/bin/codex"),),
            held_since=since,
            now=30.25,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((state, gate.is_set()), ("observed", True))

        src = inspect.getsource(receiver_recovery.run_a03_pre_acceptance_retry)
        self.assertIn("advance_turn_observation_hold", src)
        self.assertIn("live_observed_frontend_children", src)
        self.assertIn("launcher_comms_for_frontend", src)
        self.assertNotIn("advance_ready_hold(", src)

    def test_a03_interrupted_recovery_wires_attempt1_and_attempt2_observation_sync(self) -> None:
        self.assertIs(
            receiver_recovery.attempt_observation_ready,
            ready_gate.attempt_observation_ready,
        )
        query_src = inspect.getsource(receiver_recovery._query_jobs)
        self.assertIn("attempt_kind", query_src)

        src = inspect.getsource(receiver_recovery.run_a03_interrupted_accepted_recovery)
        obs_idx = src.find("attempt_observation_ready")
        kill_idx = src.find("_kill_receiver_child")
        self.assertGreater(obs_idx, 0, "Attempt 1 must check attempt_observation_ready before SIGKILL")
        self.assertGreater(kill_idx, obs_idx, "attempt_observation_ready must precede _kill_receiver_child")
        self.assertIn("abort_held=False", src)
        self.assertIn("advance_turn_observation_hold", src)
        self.assertIn("live_observed_frontend_children", src)
        self.assertIn("launcher_comms_for_frontend", src)
        self.assertIn("attempt_kind", src)


class TestP15CodexObservationSync(unittest.TestCase):
    def test_p15_skill_turn_hold_blocks_matched_requests_until_ready_and_real_codex_child(self) -> None:
        nonce = "m2p15skilltestnonce"
        ans = "p15-ok-skill-test"
        codex_comms = ready_gate.launcher_comms_for_frontend("codex")
        turn_gate = threading.Event()
        responses: list[int] = []

        with model.LoopbackModelServer([model.TurnSpec(nonce=nonce, answer_text=ans)], api_key="k") as srv:
            srv.hold_first_request(nonce, turn_gate, abort_held=False)

            def _send_turn() -> None:
                req = urllib.request.Request(
                    f"{srv.base_url}/v1/responses",
                    data=json.dumps({
                        "model": "m1-test-model",
                        "input": [{"role": "user", "content": [{"type": "input_text", "text": f"Reply to {nonce}"}]}],
                    }).encode("utf-8"),
                    headers={"Content-Type": "application/json", "Authorization": "Bearer k"},
                    method="POST",
                )
                with urllib.request.urlopen(req, timeout=5.0) as resp:
                    responses.append(int(resp.status))

            th = threading.Thread(target=_send_turn)
            th.start()
            try:
                waiter = threading.Event()
                for _ in range(40):
                    if srv.held_request_seen(nonce):
                        break
                    waiter.wait(0.05)
                self.assertTrue(srv.held_request_seen(nonce))
                # While held without a real non-launcher codex child, matched_requests stays 0
                # so P15 skill callback cannot close the tab before descendant sampling sees Codex.
                since, st = ready_gate.advance_turn_observation_hold(
                    gate=turn_gate,
                    held_seen=srv.held_request_seen(nonce),
                    verified_ready_ids={"skill-launch-1"},
                    observed_children=((6100, 6000, "/opt/homebrew/bin/node"),),
                    held_since=None,
                    now=50.0,
                    min_ready_count=1,
                    exclude_launcher_comms=codex_comms,
                    timeout_s=5.0,
                )
                self.assertEqual((st, turn_gate.is_set()), ("pending", False))
                self.assertEqual(srv.metrics().matched_requests, 0)
                self.assertTrue(th.is_alive())

                # Once real native codex child is sampled alongside verified ready marker, release.
                _, st = ready_gate.advance_turn_observation_hold(
                    gate=turn_gate,
                    held_seen=srv.held_request_seen(nonce),
                    verified_ready_ids={"skill-launch-1"},
                    observed_children=((6101, 6100, "/opt/homebrew/vendor/bin/codex"),),
                    held_since=since,
                    now=50.25,
                    min_ready_count=1,
                    exclude_launcher_comms=codex_comms,
                    timeout_s=5.0,
                )
                self.assertEqual((st, turn_gate.is_set()), ("observed", True))
            finally:
                turn_gate.set()
                th.join(timeout=5.0)

            self.assertEqual(responses, [200])
            self.assertEqual(srv.metrics().matched_requests, 1)

    def test_p15_roles_all_seven_roles_wire_observation_hold_and_stay_modular(self) -> None:
        self.assertEqual(
            m2_cases.ROLES,
            ("main", "additional", "skill", "email", "sms", "email-recovery", "sms-recovery"),
        )
        self.assertIs(
            m2_p15_roles.advance_turn_observation_hold,
            ready_gate.advance_turn_observation_hold,
        )
        self.assertIs(
            m2_p15_roles.launcher_comms_for_frontend,
            ready_gate.launcher_comms_for_frontend,
        )
        self.assertIs(
            m2_p15_roles.live_observed_frontend_children,
            terminal.live_observed_frontend_children,
        )
        self.assertIs(
            m2_p15_receiver_role.advance_turn_observation_hold,
            ready_gate.advance_turn_observation_hold,
        )
        self.assertIs(
            m2_p15_receiver_role.attempt_observation_ready,
            ready_gate.attempt_observation_ready,
        )
        self.assertIs(
            m2_p15_receiver_role.live_observed_frontend_children,
            terminal.live_observed_frontend_children,
        )

        role_src = inspect.getsource(m2_p15_roles.run_p15_role_positive)
        self.assertIn("hold_first_request", role_src)
        self.assertIn("abort_held=False", role_src)
        self.assertIn("advance_turn_observation_hold", role_src)
        self.assertIn("live_observed_frontend_children", role_src)
        self.assertIn("launcher_comms_for_frontend", role_src)
        self.assertIn("held_request_seen", role_src)
        self.assertIn("finally:", role_src)

        gate_src = inspect.getsource(m2_p15_gate._handle_p15)
        self.assertIn("run_p15_role_positive", gate_src)

        for name in (
            "m2_p15_gate.py",
            "m2_p15_roles.py",
            "m2_p15_receiver_role.py",
            "test_v122_59_codex_obs_sync.py",
        ):
            lines = len((HERE / name).read_text(encoding="utf-8").splitlines())
            self.assertLess(lines, 400, f"{name} exceeded 400 lines ({lines})")


if __name__ == "__main__":
    unittest.main()
