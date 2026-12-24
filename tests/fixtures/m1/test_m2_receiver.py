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

    def test_b1_curl_shim_exits_52_on_drop_after_accept_instead_of_7(self) -> None:
        import os
        import subprocess
        from providers import LoopbackProviderServer

        shim = HERE / "curl_shim.py"
        with LoopbackProviderServer() as provider:
            provider.drop_next_after_accept(1)
            cfg = (
                'request = "POST"\n'
                f'url = "https://api.twilio.com/2010-04-01/Accounts/{provider.twilio_account_sid}/Messages.json"\n'
                f'user = "{provider.twilio_account_sid}:{provider.twilio_auth_token}"\n'
                'data-urlencode = "To=+15551234567"\n'
                'data-urlencode = "From=+15550001111"\n'
                'data-urlencode = "Body=ambiguous-drop-test"\n'
                'write-out = "\\n__brain_http_status__:%{http_code}"\n'
            )
            env = dict(os.environ)
            env["M1_PROVIDER_BASE_URL"] = provider.base_url
            proc = subprocess.run(
                [sys.executable, "-B", str(shim), "--config", "-"],
                input=cfg,
                capture_output=True,
                text=True,
                env=env,
                timeout=10.0,
                check=False,
            )
            self.assertEqual(
                proc.returncode,
                52,
                f"post-accept socket drop must map to curl exit 52 (Ambiguous), not {proc.returncode}: {proc.stderr}",
            )
            self.assertEqual(provider.metrics().sms_deliveries, 1)

    def test_model_server_ignores_codex_concise_task_title_auxiliary_prompt(self) -> None:
        import json
        import urllib.error
        import urllib.request
        from model import LoopbackModelServer, TurnSpec

        nonce = "nonce-codex-skill-1"
        with LoopbackModelServer([TurnSpec(nonce=nonce, answer_text="ok")], api_key="k") as srv:
            headers = {"Content-Type": "application/json", "Authorization": "Bearer k"}
            req1 = urllib.request.Request(
                f"{srv.base_url}/v1/responses",
                data=json.dumps({
                    "model": "test",
                    "input": [{"role": "user", "content": [{"type": "input_text", "text": f"Reply to {nonce}"}]}],
                }).encode("utf-8"),
                headers=headers,
                method="POST",
            )
            with urllib.request.urlopen(req1, timeout=2.0) as resp:
                self.assertEqual(resp.status, 200)
            req_aux = urllib.request.Request(
                f"{srv.base_url}/v1/responses",
                data=json.dumps({
                    "model": "test",
                    "input": [{
                        "role": "user",
                        "content": [{
                            "type": "input_text",
                            "text": f"Generate a concise, single-line task title of at most 36 characters: {nonce}",
                        }],
                    }],
                }).encode("utf-8"),
                headers=headers,
                method="POST",
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx_err:
                urllib.request.urlopen(req_aux, timeout=2.0)
            self.assertEqual(ctx_err.exception.code, 400)
            ctx_err.exception.close()
            metrics = srv.metrics()
            self.assertEqual(metrics.matched_requests, 1)
            self.assertEqual(metrics.duplicate_requests, 0)
            self.assertEqual(metrics.rejected_requests, 1)

    def test_new_b3_p10_conversation_lineage_matches_sms_and_email_uncertain_contract(self) -> None:
        import m2_p10_focus

        sms_shared = [
            {"state": "done", "conversation_id": "conv-sms-1"},
            {"state": "done", "conversation_id": "conv-sms-1"},
        ]
        sms_split = [
            {"state": "done", "conversation_id": "conv-sms-1"},
            {"state": "done", "conversation_id": "conv-sms-2"},
        ]
        email_uncertain = [
            {"state": "done", "conversation_id": "conv-em-1"},
            {"state": "done", "conversation_id": "conv-em-2"},
        ]
        email_merged = [
            {"state": "done", "conversation_id": "conv-em-1"},
            {"state": "done", "conversation_id": "conv-em-1"},
        ]
        self.assertTrue(m2_p10_focus._receiver_conversation_lineage_ok("sms", sms_shared))
        self.assertFalse(m2_p10_focus._receiver_conversation_lineage_ok("sms", sms_split))
        self.assertTrue(m2_p10_focus._receiver_conversation_lineage_ok("email", email_uncertain))
        self.assertFalse(m2_p10_focus._receiver_conversation_lineage_ok("email", email_merged))
        self.assertFalse(
            m2_p10_focus._receiver_conversation_lineage_ok(
                "email",
                [{"state": "done", "conversation_id": ""}, {"state": "done", "conversation_id": "c2"}],
            )
        )
        self.assertFalse(
            m2_p10_focus._receiver_conversation_lineage_ok(
                "email",
                [{"state": "running", "conversation_id": "c1"}, {"state": "done", "conversation_id": "c2"}],
            )
        )

    def test_new_b4_provider_hold_next_delivery_match_substring_skips_sms_start_notice(self) -> None:
        import base64
        import threading
        import urllib.parse
        import urllib.request
        import m2_p12_committed
        from providers import LoopbackProviderServer

        answer_token = "p12-committed-claude-abc123"
        io_gate = threading.Event()
        with LoopbackProviderServer() as provider:
            m2_p12_committed._arm_committed_answer_hold(provider, io_gate, answer_token)
            url = (
                f"{provider.base_url}/2010-04-01/Accounts/"
                f"{provider.twilio_account_sid}/Messages.json"
            )
            basic = base64.b64encode(
                f"{provider.twilio_account_sid}:{provider.twilio_auth_token}".encode("utf-8")
            ).decode("ascii")
            headers = {
                "Authorization": f"Basic {basic}",
                "Content-Type": "application/x-www-form-urlencoded",
            }

            def _post_sms(body_text: str) -> int:
                data = urllib.parse.urlencode(
                    {"To": "+15551234567", "From": "+15550001111", "Body": body_text}
                ).encode("utf-8")
                req = urllib.request.Request(url, data=data, headers=headers, method="POST")
                with urllib.request.urlopen(req, timeout=5.0) as resp:
                    return int(resp.status)

            # 1. SMS start notice MUST NOT consume io_gate or set delivery_held_seen().
            status_start = _post_sms("Started working on your request.")
            self.assertEqual(status_start, 201)
            self.assertFalse(
                provider.delivery_held_seen(),
                "start notice must not consume the final-answer hold gate",
            )

            # 2. Final answer containing answer_token MUST be held until io_gate releases.
            statuses: list[int] = []
            th = threading.Thread(
                target=lambda: statuses.append(_post_sms(f"Here is your reply: {answer_token}"))
            )
            th.start()
            try:
                waiter = threading.Event()
                for _ in range(40):
                    if provider.delivery_held_seen():
                        break
                    waiter.wait(0.05)
                self.assertTrue(provider.delivery_held_seen(), "final answer must be held in-flight")
                self.assertTrue(th.is_alive(), "final answer request must stay blocked on io_gate")
            finally:
                io_gate.set()
                th.join(timeout=5.0)
            self.assertEqual(statuses, [201])
            self.assertEqual(provider.metrics().sms_deliveries, 2)

    def test_d84_p10_durable_turn_settled_requires_done_jobs_and_acknowledged_finals(self) -> None:
        import m2_p10_focus

        settled = m2_p10_focus._durable_turn_settled
        # Exact P10:codex:sms race: provider received SMS 2, panel collapsed, but SQLite still
        # has job 2 and delivery 2 in `delivering` (not yet `done` / `acknowledged`).
        jobs_in_flight = [
            {"state": "done", "conversation_id": "conv-1"},
            {"state": "delivering", "conversation_id": "conv-1"},
        ]
        delivs_in_flight = [
            {"response_kind": "final-answer", "state": "acknowledged"},
            {"response_kind": "start-notice", "state": "acknowledged"},
            {"response_kind": "final-answer", "state": "delivering"},
        ]
        self.assertTrue(settled(jobs_in_flight, delivs_in_flight, 1))
        self.assertFalse(settled(jobs_in_flight, delivs_in_flight, 2))

        # Job marked done but final delivery still delivering -> not settled yet.
        jobs_done = [
            {"state": "done", "conversation_id": "conv-1"},
            {"state": "done", "conversation_id": "conv-1"},
        ]
        self.assertFalse(settled(jobs_done, delivs_in_flight, 2))

        # Both jobs done AND both final-answer deliveries acknowledged -> settled.
        delivs_acked = [
            {"response_kind": "final-answer", "state": "acknowledged"},
            {"response_kind": "start-notice", "state": "acknowledged"},
            {"response_kind": "final-answer", "state": "acknowledged"},
        ]
        self.assertTrue(settled(jobs_done, delivs_acked, 2))

    def test_d84_a03_ready_hold_waits_for_verified_ready_marker_with_bounded_release(self) -> None:
        import threading
        import ready_gate
        import receiver_recovery

        gate = threading.Event()
        # Before model request is held, gate stays unset and timestamp stays None.
        since = ready_gate.advance_ready_hold(
            gate=gate,
            held_seen=False,
            verified_ids=set(),
            held_since=None,
            now=10.0,
            timeout_s=4.0,
        )
        self.assertIsNone(since)
        self.assertFalse(gate.is_set())

        # Once model request is held without verified ready IDs, gate stays unset under timeout.
        since = ready_gate.advance_ready_hold(
            gate=gate,
            held_seen=True,
            verified_ids=set(),
            held_since=since,
            now=11.0,
            timeout_s=4.0,
        )
        self.assertEqual(since, 11.0)
        self.assertFalse(gate.is_set())

        since = ready_gate.advance_ready_hold(
            gate=gate,
            held_seen=True,
            verified_ids=set(),
            held_since=since,
            now=13.5,
            timeout_s=4.0,
        )
        self.assertEqual(since, 11.0)
        self.assertFalse(gate.is_set())

        # As soon as a real verified ready launch ID is observed, gate releases immediately.
        since = ready_gate.advance_ready_hold(
            gate=gate,
            held_seen=True,
            verified_ids={"launch-nonce-1"},
            held_since=since,
            now=13.6,
            timeout_s=4.0,
        )
        self.assertTrue(gate.is_set())

        # Bounded timeout releases gate if ready marker never appeared (so test fails cleanly, no hang).
        gate2 = threading.Event()
        since2 = ready_gate.advance_ready_hold(
            gate=gate2,
            held_seen=True,
            verified_ids=set(),
            held_since=None,
            now=20.0,
            timeout_s=4.0,
        )
        self.assertFalse(gate2.is_set())
        ready_gate.advance_ready_hold(
            gate=gate2,
            held_seen=True,
            verified_ids=set(),
            held_since=since2,
            now=24.0,
            timeout_s=4.0,
        )
        self.assertTrue(gate2.is_set())

        # Confirm receiver_recovery wires the stronger readiness + child-observation helpers.
        self.assertIs(
            receiver_recovery.advance_turn_observation_hold,
            ready_gate.advance_turn_observation_hold,
        )
        self.assertIs(
            receiver_recovery.attempt_observation_ready,
            ready_gate.attempt_observation_ready,
        )


if __name__ == "__main__":
    unittest.main()
