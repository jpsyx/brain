"""RED/GREEN unit tests for D92 B1: P14 per-exec provenance sync across Launch 1 and Launch 2."""
from __future__ import annotations

import inspect
import pathlib
import sys
import threading
import unittest
from types import SimpleNamespace

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import m2_p14_delivery
import ready_gate
import terminal


class TestD92P14PerExecProvenance(unittest.TestCase):
    def test_launcher_comms_excludes_node_only_for_codex_never_pi(self) -> None:
        self.assertEqual(ready_gate.launcher_comms_for_frontend("codex"), ("node", "nodejs"))
        self.assertEqual(ready_gate.launcher_comms_for_frontend("CODEX"), ("node", "nodejs"))
        self.assertEqual(ready_gate.launcher_comms_for_frontend("pi"), ())
        self.assertEqual(ready_gate.launcher_comms_for_frontend("claude"), ())
        self.assertEqual(ready_gate.launcher_comms_for_frontend("opencode"), ())

        # Codex MUST NOT release on a transient `node` wrapper; only native `codex` releases.
        codex_gate = threading.Event()
        codex_comms = ready_gate.launcher_comms_for_frontend("codex")
        node_child = ((4100, 4000, "/opt/homebrew/bin/node"),)
        codex_child = ((4101, 4100, "/opt/homebrew/vendor/bin/codex"),)

        since, state = ready_gate.advance_turn_observation_hold(
            gate=codex_gate,
            held_seen=True,
            verified_ready_ids={"r1"},
            observed_children=node_child,
            held_since=None,
            now=10.0,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((state, codex_gate.is_set()), ("pending", False))

        _, state = ready_gate.advance_turn_observation_hold(
            gate=codex_gate,
            held_seen=True,
            verified_ready_ids={"r1"},
            observed_children=codex_child,
            held_since=since,
            now=10.25,
            min_ready_count=1,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual((state, codex_gate.is_set()), ("observed", True))

        # pi runs directly inside `node` and MUST accept `node` children immediately.
        pi_gate = threading.Event()
        pi_comms = ready_gate.launcher_comms_for_frontend("pi")
        pi_child = ((5100, 5000, "/opt/homebrew/bin/node"),)
        _, pi_state = ready_gate.advance_turn_observation_hold(
            gate=pi_gate,
            held_seen=True,
            verified_ready_ids={"r1"},
            observed_children=pi_child,
            held_since=None,
            now=20.0,
            min_ready_count=1,
            exclude_launcher_comms=pi_comms,
            timeout_s=5.0,
        )
        self.assertEqual((pi_state, pi_gate.is_set()), ("observed", True))

    def test_p14_launch1_n1_n2_require_distinct_children_and_ready_markers(self) -> None:
        for frontend, child1, child2 in (
            (
                "codex",
                (7001, 7000, "/opt/homebrew/vendor/bin/codex"),
                (7002, 7000, "/opt/homebrew/vendor/bin/codex"),
            ),
            (
                "pi",
                (8001, 8000, "/opt/homebrew/bin/node"),
                (8002, 8000, "/opt/homebrew/bin/node"),
            ),
        ):
            comms = ready_gate.launcher_comms_for_frontend(frontend)
            g1, g2 = threading.Event(), threading.Event()

            # Job 1 (n1): stays pending until both ready #1 and child #1 are sampled.
            s1, st1 = ready_gate.advance_turn_observation_hold(
                gate=g1,
                held_seen=True,
                verified_ready_ids={"r1"},
                observed_children=(),
                held_since=None,
                now=1.0,
                min_ready_count=1,
                exclude_launcher_comms=comms,
                timeout_s=5.0,
            )
            self.assertEqual((st1, g1.is_set()), ("pending", False))

            _, st1 = ready_gate.advance_turn_observation_hold(
                gate=g1,
                held_seen=True,
                verified_ready_ids={"r1"},
                observed_children=(child1,),
                held_since=s1,
                now=1.25,
                min_ready_count=1,
                exclude_launcher_comms=comms,
                timeout_s=5.0,
            )
            self.assertEqual((st1, g1.is_set()), ("observed", True))

            # Job 2 (n2): stays pending if only Job 1's child or only 1 ready ID is present.
            s2, st2 = ready_gate.advance_turn_observation_hold(
                gate=g2,
                held_seen=True,
                verified_ready_ids={"r1", "r2"},
                observed_children=(child1,),
                held_since=None,
                now=65.0,
                min_ready_count=2,
                exclude_child_pids={child1[0]},
                exclude_launcher_comms=comms,
                timeout_s=5.0,
            )
            self.assertEqual((st2, g2.is_set()), ("pending", False))

            _, st2 = ready_gate.advance_turn_observation_hold(
                gate=g2,
                held_seen=True,
                verified_ready_ids={"r1"},
                observed_children=(child1, child2),
                held_since=s2,
                now=65.2,
                min_ready_count=2,
                exclude_child_pids={child1[0]},
                exclude_launcher_comms=comms,
                timeout_s=5.0,
            )
            self.assertEqual((st2, g2.is_set()), ("pending", False))

            _, st2 = ready_gate.advance_turn_observation_hold(
                gate=g2,
                held_seen=True,
                verified_ready_ids={"r1", "r2"},
                observed_children=(child1, child2),
                held_since=s2,
                now=65.3,
                min_ready_count=2,
                exclude_child_pids={child1[0]},
                exclude_launcher_comms=comms,
                timeout_s=5.0,
            )
            self.assertEqual((st2, g2.is_set()), ("observed", True))

    def test_p14_launch2_n3_attempt_observation_ready_gates_before_cancel(self) -> None:
        codex_comms = ready_gate.launcher_comms_for_frontend("codex")
        pi_comms = ready_gate.launcher_comms_for_frontend("pi")

        # Codex Launch 2: pending until ready #3 and real non-launcher codex child sampled.
        since, st = ready_gate.attempt_observation_ready(
            verified_ready_ids={"r1", "r2"},
            observed_children=((9001, 9000, "/opt/homebrew/bin/node"),),
            accepted_since=None,
            now=100.0,
            min_ready_count=3,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual(st, "pending")

        _, st = ready_gate.attempt_observation_ready(
            verified_ready_ids={"r1", "r2", "r3"},
            observed_children=((9001, 9000, "/opt/homebrew/bin/node"),),
            accepted_since=since,
            now=100.2,
            min_ready_count=3,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual(st, "pending")

        _, st = ready_gate.attempt_observation_ready(
            verified_ready_ids={"r1", "r2", "r3"},
            observed_children=((9002, 9000, "/opt/homebrew/vendor/bin/codex"),),
            accepted_since=since,
            now=100.4,
            min_ready_count=3,
            exclude_launcher_comms=codex_comms,
            timeout_s=5.0,
        )
        self.assertEqual(st, "observed")

        # pi Launch 2: observes real `node` child once ready #3 is present.
        _, pi_st = ready_gate.attempt_observation_ready(
            verified_ready_ids={"r1", "r2", "r3"},
            observed_children=((9102, 9100, "/opt/homebrew/bin/node"),),
            accepted_since=None,
            now=110.0,
            min_ready_count=3,
            exclude_launcher_comms=pi_comms,
            timeout_s=5.0,
        )
        self.assertEqual(pi_st, "observed")

    def test_runs_provenance_complete_rejects_v53_rep1_rep3_defects_and_accepts_complete(
        self,
    ) -> None:
        c1 = (7830, 7478, "/opt/homebrew/vendor/bin/codex")
        c2 = (11453, 7478, "/opt/homebrew/vendor/bin/codex")
        c3 = (32415, 32150, "/opt/homebrew/vendor/bin/codex")
        node_wrap = (7829, 7478, "/opt/homebrew/bin/node")

        # v53 rep1 defect: Launch 2 missed its child completely (ready=3, execs=2, distinct_ppids=1).
        self.assertFalse(
            ready_gate.runs_provenance_complete(
                frontend="codex",
                runs=[SimpleNamespace(frontend_children=(c1, c2)), SimpleNamespace(frontend_children=())],
                ready_cnt=3,
                sess_cnt=2,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )
        # v53 rep3 defect: Launch 1 missed Job 1 (only 1 child in Launch 1, 1 in Launch 2).
        self.assertFalse(
            ready_gate.runs_provenance_complete(
                frontend="codex",
                runs=[SimpleNamespace(frontend_children=(c2,)), SimpleNamespace(frontend_children=(c3,))],
                ready_cnt=3,
                sess_cnt=2,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )
        # Unbalanced 3 execs all in Launch 1, 0 in Launch 2 -> MUST fail closed.
        self.assertFalse(
            ready_gate.runs_provenance_complete(
                frontend="codex",
                runs=[SimpleNamespace(frontend_children=(c1, c2, c3)), SimpleNamespace(frontend_children=())],
                ready_cnt=3,
                sess_cnt=3,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )
        # Codex transient node wrapper cannot substitute for a real codex child.
        self.assertFalse(
            ready_gate.runs_provenance_complete(
                frontend="codex",
                runs=[
                    SimpleNamespace(frontend_children=(c1, node_wrap)),
                    SimpleNamespace(frontend_children=(c3,)),
                ],
                ready_cnt=3,
                sess_cnt=3,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )
        # Ready count below 3 -> MUST fail closed.
        self.assertFalse(
            ready_gate.runs_provenance_complete(
                frontend="codex",
                runs=[SimpleNamespace(frontend_children=(c1, c2)), SimpleNamespace(frontend_children=(c3,))],
                ready_cnt=2,
                sess_cnt=3,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )
        # Positive codex: 2 distinct codex children in Launch 1, 1 in Launch 2, ready=3, execs=3.
        self.assertTrue(
            ready_gate.runs_provenance_complete(
                frontend="codex",
                runs=[SimpleNamespace(frontend_children=(c1, c2)), SimpleNamespace(frontend_children=(c3,))],
                ready_cnt=3,
                sess_cnt=3,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )
        # Positive pi: 2 distinct node children in Launch 1, 1 in Launch 2, ready=3, execs=3.
        p1 = (62575, 62280, "/opt/homebrew/bin/node")
        p2 = (66163, 62280, "/opt/homebrew/bin/node")
        p3 = (66774, 66364, "/opt/homebrew/bin/node")
        self.assertTrue(
            ready_gate.runs_provenance_complete(
                frontend="pi",
                runs=[SimpleNamespace(frontend_children=(p1, p2)), SimpleNamespace(frontend_children=(p3,))],
                ready_cnt=3,
                sess_cnt=3,
                min_ready_count=3,
                min_session_execs=3,
                min_children_by_run=(2, 1),
            )
        )

    def test_p14_driver_wires_launch1_launch2_sync_and_per_launch_assertions(self) -> None:
        import m2_p14_launch1

        self.assertIs(m2_p14_launch1.advance_turn_observation_hold, ready_gate.advance_turn_observation_hold)
        self.assertIs(m2_p14_launch1.launcher_comms_for_frontend, ready_gate.launcher_comms_for_frontend)
        self.assertIs(m2_p14_launch1.live_observed_frontend_children, terminal.live_observed_frontend_children)

        self.assertIs(m2_p14_delivery.attempt_observation_ready, ready_gate.attempt_observation_ready)
        self.assertIs(m2_p14_delivery.advance_cancel_hold, ready_gate.advance_cancel_hold)
        self.assertIs(m2_p14_delivery.runs_provenance_complete, ready_gate.runs_provenance_complete)
        self.assertIs(m2_p14_delivery.launcher_comms_for_frontend, ready_gate.launcher_comms_for_frontend)
        self.assertIs(m2_p14_delivery.live_observed_frontend_children, terminal.live_observed_frontend_children)

        l1_src = inspect.getsource(m2_p14_launch1.run_p14_launch1)
        self.assertIn("advance_turn_observation_hold", l1_src)
        self.assertIn("abort_held=False", l1_src)
        self.assertIn("g1.set()", l1_src)
        self.assertIn("g2.set()", l1_src)

        p14_src = inspect.getsource(m2_p14_delivery._handle_p14)
        obs_idx = p14_src.find("attempt_observation_ready")
        alt_l_idx = p14_src.find("return ALT_L")
        self.assertGreater(obs_idx, 0, "Launch 2 must gate ALT_L behind attempt_observation_ready")
        self.assertGreater(alt_l_idx, obs_idx, "attempt_observation_ready must run before return ALT_L")
        self.assertIn("ready_cnt >= 3", p14_src)
        self.assertIn("sess_cnt >= 3", p14_src)
        self.assertIn("runs_provenance_complete", p14_src)
        self.assertNotIn("ready_cnt >= 1", p14_src)

        for name in ("m2_p14_delivery.py", "m2_p14_launch1.py", "ready_gate.py", "test_d92_p14_provenance.py"):
            lines = len((HERE / name).read_text(encoding="utf-8").splitlines())
            self.assertLess(lines, 400, f"{name} exceeded 400 lines ({lines})")


if __name__ == "__main__":
    unittest.main()
