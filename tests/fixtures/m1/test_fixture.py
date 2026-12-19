"""Unit tests for the hermetic M1 PTY and model fixture."""
from __future__ import annotations

import json
import os
import sys
import unittest
import urllib.error
import urllib.request

if __package__:
    from .isolated import IsolatedContext, validate_loopback_url
    from .model import LoopbackModelServer, ToolCallSpec, TurnSpec
    from .registry import LoopbackNpmRegistry
    from .terminal import run_pty
else:
    from isolated import IsolatedContext, validate_loopback_url
    from model import LoopbackModelServer, ToolCallSpec, TurnSpec
    from registry import LoopbackNpmRegistry
    from terminal import run_pty

_CANARY_SCRIPT = """
import json, os, select, sys

is_tty = sys.stdin.isatty()
r, _, _ = select.select([sys.stdin], [], [], 0.15)
input_bytes = len(os.read(sys.stdin.fileno(), 4096)) if r else 0
secret = "M1_TEST_AMBIENT_SECRET" in os.environ
report = {"tty": is_tty, "input_bytes": input_bytes, "secret": secret}
sys.stdout.write("CANARY_REPORT:" + json.dumps(report, sort_keys=True) + "\\n")
sys.stdout.flush()
"""

_OUTBOUND_CANARY_SCRIPT = """
import errno, json, socket, sys, threading

srv = socket.socket()
srv.bind(("127.0.0.1", 0))
srv.listen(1)
port = srv.getsockname()[1]

def accept_one():
    conn, _ = srv.accept()
    conn.sendall(b"ok")
    conn.close()
    srv.close()

t = threading.Thread(target=accept_one, daemon=True)
t.start()
loopback_ok = False
try:
    with socket.create_connection(("127.0.0.1", port), timeout=1.0) as client:
        loopback_ok = client.recv(8) == b"ok"
except OSError:
    loopback_ok = False
t.join(1.0)

outbound_denied = False
try:
    with socket.create_connection(("192.0.2.1", 443), timeout=1.0):
        outbound_denied = False
except OSError as exc:
    outbound_denied = exc.errno in (errno.EPERM, errno.EACCES)

sys.stdout.write("CANARY_REPORT:" + json.dumps({
    "loopback_ok": loopback_ok,
    "outbound_denied": outbound_denied,
}, sort_keys=True) + "\\n")
sys.stdout.flush()
"""


def _extract_canary_report(output: bytes) -> dict[str, object]:
    text = output.decode("utf-8", errors="replace")
    for line in text.splitlines():
        if "CANARY_REPORT:" in line:
            payload = line.split("CANARY_REPORT:", 1)[1].strip()
            return json.loads(payload)
    raise AssertionError(f"missing CANARY_REPORT in PTY output: {text!r}")


class M1FixtureTest(unittest.TestCase):
    def test_no_input_or_ambient_secrets(self) -> None:
        sentinel_key = "M1_TEST_AMBIENT_SECRET"
        previous = os.environ.get(sentinel_key)
        os.environ[sentinel_key] = "do-not-leak-test-value"
        try:
            with IsolatedContext.create() as ctx:
                result = run_pty(
                    sys.executable,
                    ["-B", "-c", _CANARY_SCRIPT],
                    cwd=ctx.root,
                    env=ctx.env,
                    timeout_seconds=5.0,
                )
        finally:
            if previous is None:
                os.environ.pop(sentinel_key, None)
            else:
                os.environ[sentinel_key] = previous

        self.assertEqual(result.exit_code, 0)
        self.assertFalse(result.timed_out)
        report = _extract_canary_report(result.output)
        self.assertEqual(report, {"tty": True, "input_bytes": 0, "secret": False})

    def test_denied_outbound_network_and_loopback_validation(self) -> None:
        with self.assertRaises(ValueError):
            validate_loopback_url("https://api.example.com/v1/messages")
        self.assertEqual(
            validate_loopback_url("http://127.0.0.1:8080/v1"),
            "http://127.0.0.1:8080/v1",
        )

        with IsolatedContext.create() as ctx:
            result = run_pty(
                sys.executable,
                ["-B", "-c", _OUTBOUND_CANARY_SCRIPT],
                cwd=ctx.root,
                env=ctx.env,
                timeout_seconds=5.0,
                loopback_only=True,
            )

        self.assertEqual(result.exit_code, 0)
        self.assertFalse(result.timed_out)
        report = _extract_canary_report(result.output)
        self.assertEqual(report, {"loopback_ok": True, "outbound_denied": True})

    def test_exact_turn_only(self) -> None:
        def post_json(
            url: str,
            payload: dict[str, object],
            headers: dict[str, str],
        ) -> tuple[int, str]:
            req = urllib.request.Request(
                url,
                data=json.dumps(payload).encode("utf-8"),
                headers={"Content-Type": "application/json", **headers},
                method="POST",
            )
            try:
                with urllib.request.urlopen(req, timeout=3.0) as resp:
                    return resp.status, resp.read().decode("utf-8")
            except urllib.error.HTTPError as err:
                body = err.read().decode("utf-8", errors="replace")
                code = err.code
                err.close()
                return code, body

        turns = [
            TurnSpec(
                nonce="nonce-anthropic-1",
                answer_text="anthropic-exact-answer",
                tool_call=ToolCallSpec(
                    name="read_note",
                    call_id="call_anth_1",
                    arguments={"path": "note.md"},
                ),
            ),
            TurnSpec(
                nonce="nonce-responses-1",
                answer_text="responses-exact-answer",
                tool_call=ToolCallSpec(
                    name="read_note",
                    call_id="call_resp_1",
                    arguments={"path": "note.md"},
                ),
            ),
            TurnSpec(
                nonce="nonce-chat-1",
                answer_text="chat-exact-answer",
                tool_call=ToolCallSpec(
                    name="read_note",
                    call_id="call_chat_1",
                    arguments={"path": "note.md"},
                ),
            ),
        ]

        with LoopbackModelServer(turns, api_key="test-m1-secret-key") as srv:
            anth_headers = {"x-api-key": "test-m1-secret-key"}
            oai_headers = {"Authorization": "Bearer test-m1-secret-key"}

            # 1. Missing/wrong credentials rejected.
            status, _ = post_json(
                f"{srv.base_url}/v1/messages",
                {"model": "test", "stream": True, "messages": [{"role": "user", "content": "nonce-anthropic-1"}]},
                {},
            )
            self.assertEqual(status, 401)

            # 2. Unrelated request rejected by default.
            status, _ = post_json(
                f"{srv.base_url}/v1/messages",
                {"model": "test", "stream": True, "messages": [{"role": "user", "content": "unrelated-prompt"}]},
                anth_headers,
            )
            self.assertEqual(status, 400)

            # 3. Anthropic Messages: tool-call frame then final-text frame, then duplicate rejected.
            status, body = post_json(
                f"{srv.base_url}/v1/messages",
                {"model": "test", "stream": True, "messages": [{"role": "user", "content": "nonce-anthropic-1"}]},
                anth_headers,
            )
            self.assertEqual(status, 200)
            self.assertIn("tool_use", body)
            self.assertIn("call_anth_1", body)

            status, body = post_json(
                f"{srv.base_url}/v1/messages",
                {
                    "model": "test",
                    "stream": True,
                    "messages": [
                        {"role": "user", "content": "nonce-anthropic-1"},
                        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "call_anth_1", "content": "ok"}]},
                    ],
                },
                anth_headers,
            )
            self.assertEqual(status, 200)
            self.assertIn("anthropic-exact-answer", body)

            status, _ = post_json(
                f"{srv.base_url}/v1/messages",
                {"model": "test", "stream": True, "messages": [{"role": "user", "content": "nonce-anthropic-1"}]},
                anth_headers,
            )
            self.assertEqual(status, 409)

            # 4. OpenAI Responses: tool-call frame then final-text frame.
            status, body = post_json(
                f"{srv.base_url}/v1/responses",
                {"model": "test", "stream": True, "input": [{"role": "user", "content": "nonce-responses-1"}]},
                oai_headers,
            )
            self.assertEqual(status, 200)
            self.assertIn("function_call", body)
            self.assertIn("call_resp_1", body)

            status, body = post_json(
                f"{srv.base_url}/v1/responses",
                {
                    "model": "test",
                    "stream": True,
                    "input": [
                        {"role": "user", "content": "nonce-responses-1"},
                        {"type": "function_call_output", "call_id": "call_resp_1", "output": "ok"},
                    ],
                },
                oai_headers,
            )
            self.assertEqual(status, 200)
            self.assertIn("responses-exact-answer", body)

            # 5. OpenAI Chat Completions: tool-call frame then final-text frame.
            status, body = post_json(
                f"{srv.base_url}/v1/chat/completions",
                {"model": "test", "stream": True, "messages": [{"role": "user", "content": "nonce-chat-1"}]},
                oai_headers,
            )
            self.assertEqual(status, 200)
            self.assertIn("tool_calls", body)
            self.assertIn("call_chat_1", body)

            status, body = post_json(
                f"{srv.base_url}/v1/chat/completions",
                {
                    "model": "test",
                    "stream": True,
                    "messages": [
                        {"role": "user", "content": "nonce-chat-1"},
                        {"role": "tool", "tool_call_id": "call_chat_1", "content": "ok"},
                    ],
                },
                oai_headers,
            )
            self.assertEqual(status, 200)
            self.assertIn("chat-exact-answer", body)

            metrics = srv.metrics()
            self.assertEqual(metrics.matched_requests, 3)
            self.assertEqual(metrics.tool_frames_sent, 3)
            self.assertEqual(metrics.text_frames_sent, 3)
            self.assertEqual(metrics.unauthorized_requests, 1)
            self.assertEqual(metrics.rejected_requests, 1)
            self.assertEqual(metrics.duplicate_requests, 1)
            self.assertTrue(metrics.all_turns_matched)
            self.assertGreaterEqual(metrics.elapsed_seconds, 0.0)

    def test_loopback_npm_registry_fast_404_and_hang(self) -> None:
        with LoopbackNpmRegistry(mode="fast_404") as reg:
            req = urllib.request.Request(f"{reg.base_url}/@opencode-ai%2fplugin", method="GET")
            try:
                urllib.request.urlopen(req, timeout=2.0)
                self.fail("expected 404 from fast_404 registry")
            except urllib.error.HTTPError as err:
                code = err.code
                err.close()
            self.assertEqual(code, 404)
            metrics = reg.metrics()
            self.assertEqual(metrics.total_requests, 1)
            self.assertEqual(metrics.plugin_package_requests, 1)

        with LoopbackNpmRegistry(mode="hang", hang_seconds=5.0) as hang_reg:
            req = urllib.request.Request(f"{hang_reg.base_url}/@opencode-ai%2fplugin", method="GET")
            with self.assertRaises(OSError):
                urllib.request.urlopen(req, timeout=0.25)
            metrics = hang_reg.metrics()
            self.assertEqual(metrics.total_requests, 1)
            self.assertEqual(metrics.plugin_package_requests, 1)

    def test_pty_reaps_descendant_after_clean_parent_exit(self) -> None:
        script = (
            "import os, subprocess, sys\n"
            "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
            "sys.stdout.write(f'CHILD_PID:{child.pid}\\n')\n"
            "sys.stdout.flush()\n"
        )
        with IsolatedContext.create() as ctx:
            result = run_pty(
                sys.executable,
                ["-B", "-c", script],
                cwd=ctx.root,
                env=ctx.env,
                timeout_seconds=5.0,
            )
        self.assertEqual(result.exit_code, 0)
        text = result.output.decode("utf-8", errors="replace")
        child_pid = int(text.split("CHILD_PID:", 1)[1].splitlines()[0].strip())
        with self.assertRaises(ProcessLookupError):
            os.kill(child_pid, 0)

    def test_model_server_caps_tool_call_to_once_before_result(self) -> None:
        turn = TurnSpec(
            nonce="nonce-tool-once",
            answer_text="done",
            tool_call=ToolCallSpec(name="read_note", call_id="call_1", arguments={}),
        )
        with LoopbackModelServer([turn], api_key="k") as srv:
            req = urllib.request.Request(
                f"{srv.base_url}/v1/messages",
                data=json.dumps({"model": "t", "messages": [{"role": "user", "content": "nonce-tool-once"}]}).encode(),
                headers={"Content-Type": "application/json", "x-api-key": "k"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=2.0) as resp:
                self.assertEqual(resp.status, 200)
            req2 = urllib.request.Request(
                f"{srv.base_url}/v1/messages",
                data=json.dumps({"model": "t", "messages": [{"role": "user", "content": "nonce-tool-once"}]}).encode(),
                headers={"Content-Type": "application/json", "x-api-key": "k"},
                method="POST",
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx_err:
                urllib.request.urlopen(req2, timeout=2.0)
            self.assertEqual(ctx_err.exception.code, 409)
            ctx_err.exception.close()

    def test_opencode_turn_summary_sanitizes_raw_output_and_session_id(self) -> None:
        from opencode_native import _sanitize_turn_summary

        raw = {
            "new_requests": 0,
            "accepted_before_stop": False,
            "raw_output": b"secret-pty-bytes",
            "recorded_session_id": "ses_12345",
        }
        sanitized = _sanitize_turn_summary(raw)
        self.assertNotIn("raw_output", sanitized)
        self.assertNotIn("recorded_session_id", sanitized)
        self.assertTrue(sanitized["session_id_recorded"])
        # Original dict is not mutated unexpectedly if caller still inspects it.
        self.assertIn("raw_output", raw)


class EvidenceValidationTests(unittest.TestCase):
    def _valid_a03_row(self) -> dict[str, object]:
        return {
            "case_id": "A03:claude",
            "row": "A03",
            "revision": "0000000000000000000000000000000000000000",
            "frontend": "claude",
            "frontend_version": "2.1.345 (Claude Code)",
            "real_components": [
                "brain-binary",
                "installed-claude-binary",
                "brain-lifecycle-hooks",
            ],
            "simulated_components": [
                "local-loopback-model",
                "local-loopback-provider",
            ],
            "elapsed_ms": 120,
            "counts": {
                "frontend_turns": 1,
                "model_matched_requests": 1,
                "final_deliveries": 1,
                "provider_deliveries": 1,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": False,
                "frontend_launched": True,
                "real_model_turn_observed": True,
                "ready_marker_verified": True,
                "accepted_before_stop": True,
                "durable_observation_verified": True,
            },
            "passed": True,
            "reason": "ok",
        }

    def test_rejects_forged_passes_smoke_only_and_count_mismatches(self) -> None:
        from evidence import REPO_ROOT, validate_matrix_coverage, validate_row, write_sanitized_jsonl

        valid = self._valid_a03_row()
        self.assertEqual(validate_row(valid), [])

        # 1. Workspace-list-only / never launched frontend must fail.
        never_launched = dict(
            valid,
            checks={**valid["checks"], "frontend_launched": False},
        )
        self.assertTrue(validate_row(never_launched))

        # 2. Zero measured model requests / unobserved turn must fail.
        zero_model = dict(
            valid,
            counts={**valid["counts"], "model_matched_requests": 0, "frontend_turns": 0},
            checks={**valid["checks"], "real_model_turn_observed": False},
        )
        self.assertTrue(validate_row(zero_model))

        # 3. Forged turn count (frontend_turns != model_matched_requests) must fail.
        forged_turns = dict(
            valid,
            counts={**valid["counts"], "frontend_turns": 1, "model_matched_requests": 0},
        )
        self.assertTrue(validate_row(forged_turns))

        # 4. Leaked sentinel or trust prompt must fail.
        leaked_sentinel = dict(
            valid,
            checks={**valid["checks"], "sentinel_triggered": True},
        )
        self.assertTrue(validate_row(leaked_sentinel))
        trust_seen = dict(
            valid,
            checks={**valid["checks"], "trust_prompt_seen": True},
        )
        self.assertTrue(validate_row(trust_seen))

        # 5. Forged delivery count (final_deliveries != provider_deliveries) or zero provider deliveries.
        forged_delivery = dict(
            valid,
            counts={**valid["counts"], "final_deliveries": 1, "provider_deliveries": 0},
        )
        self.assertTrue(validate_row(forged_delivery))
        dup_delivery = dict(
            valid,
            counts={**valid["counts"], "final_deliveries": 2, "provider_deliveries": 1},
        )
        self.assertTrue(validate_row(dup_delivery))

        # 6. Completion-only (accepted_before_stop=False) or missing durable observation.
        completion_only = dict(
            valid,
            checks={**valid["checks"], "accepted_before_stop": False},
        )
        self.assertTrue(validate_row(completion_only))
        no_durable = dict(
            valid,
            checks={**valid["checks"], "durable_observation_verified": False},
        )
        self.assertTrue(validate_row(no_durable))

        # 7. Missing expected cases and duplicate cases are rejected.
        self.assertTrue(validate_matrix_coverage([valid], ("A03",)))
        self.assertTrue(validate_matrix_coverage([valid, valid], ("A03",)))

        # 8. Negative-control row claiming pass without negative_control_rejected=True must fail.
        bad_neg = dict(
            valid,
            case_id="A06:claude",
            row="A06",
            checks={"sentinel_triggered": False, "trust_prompt_seen": False, "negative_control_rejected": False},
        )
        self.assertTrue(validate_row(bad_neg))

        # 9. Writing results inside the repository worktree is rejected.
        with self.assertRaises(ValueError):
            write_sanitized_jsonl(REPO_ROOT / "illegal-results.jsonl", [valid])

    def test_loopback_provider_server_counts_and_blocks_duplicates(self) -> None:
        from providers import LoopbackProviderServer

        with LoopbackProviderServer(api_key="prov-key") as srv:
            # Unauthorized request blocked
            req_unauth = urllib.request.Request(
                f"{srv.base_url}/emails",
                data=b'{"to":"delivered@resend.dev"}',
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with self.assertRaises(urllib.error.HTTPError) as err_ctx:
                urllib.request.urlopen(req_unauth, timeout=2.0)
            self.assertEqual(err_ctx.exception.code, 401)
            err_ctx.exception.close()

            # First SMS delivery succeeds (201)
            sms_url = f"{srv.base_url}/2010-04-01/Accounts/AC_TEST/Messages.json"
            req_sms = urllib.request.Request(
                sms_url,
                data=b'{"To":"+15550100","Body":"hi"}',
                headers={
                    "Content-Type": "application/json",
                    "Authorization": "Bearer prov-key",
                    "Idempotency-Key": "k1",
                },
                method="POST",
            )
            with urllib.request.urlopen(req_sms, timeout=2.0) as resp:
                self.assertEqual(resp.status, 201)

            # Duplicate idempotency key blocked (409)
            req_dup = urllib.request.Request(
                sms_url,
                data=b'{"To":"+15550100","Body":"hi"}',
                headers={
                    "Content-Type": "application/json",
                    "Authorization": "Bearer prov-key",
                    "Idempotency-Key": "k1",
                },
                method="POST",
            )
            with self.assertRaises(urllib.error.HTTPError) as dup_ctx:
                urllib.request.urlopen(req_dup, timeout=2.0)
            self.assertEqual(dup_ctx.exception.code, 409)
            dup_ctx.exception.close()

            metrics = srv.metrics()
            self.assertEqual(metrics.total_deliveries, 1)
            self.assertEqual(metrics.sms_deliveries, 1)
            self.assertEqual(metrics.email_deliveries, 0)
            self.assertEqual(metrics.duplicate_deliveries_blocked, 1)
            self.assertEqual(metrics.unauthorized_requests, 1)

    def test_curl_shim_routes_allowlisted_providers_blocks_others_and_keeps_negative_control_zero(
        self,
    ) -> None:
        from providers import LoopbackProviderServer, sign_resend_webhook, sign_twilio_webhook

        import pathlib
        import subprocess

        shim = pathlib.Path(__file__).resolve().parent / "curl_shim.py"
        with LoopbackProviderServer(
            api_key="resend-send-key",
            twilio_account_sid="AC_SHIM_1",
            twilio_auth_token="tw-secret-token",
            resend_full_access_key="resend-full-key",
        ) as srv:
            # Negative control: with no Brain dispatch, delivery count stays 0.
            self.assertEqual(srv.metrics().total_deliveries, 0)

            env = dict(os.environ)
            env["M1_PROVIDER_BASE_URL"] = srv.base_url

            # 1. Twilio SMS POST via curl --config - (matching src/server/delivery/provider_attempt.rs)
            twilio_cfg = (
                "silent\n"
                "show-error\n"
                'user = "AC_SHIM_1:tw-secret-token"\n'
                'request = "POST"\n'
                'url = "https://api.twilio.com/2010-04-01/Accounts/AC_SHIM_1/Messages.json"\n'
                'data-urlencode = "To=+15550100002"\n'
                'data-urlencode = "From=+15550100001"\n'
                'data-urlencode = "Body=m1-answer-sms"\n'
                'write-out = "\\n__brain_http_status__:%{http_code}"\n'
            )
            proc = subprocess.run(
                [sys.executable, "-B", str(shim), "--config", "-"],
                input=twilio_cfg,
                text=True,
                capture_output=True,
                env=env,
                timeout=5.0,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("__brain_http_status__:201", proc.stdout)
            self.assertIn("SM00000000000000000000000000000001", proc.stdout)

            # 2. Resend email POST + duplicate Idempotency-Key + inbound GET
            srv.register_inbound_email(
                "em_test_1",
                {
                    "id": "em_test_1",
                    "from": "sender@example.test",
                    "to": ["brain@example.test"],
                    "subject": "M1 Test",
                    "text": "Hello Brain",
                    "attachments": [],
                },
            )
            recv_cfg = (
                "silent\n"
                "fail\n"
                'header = "Authorization: Bearer resend-full-key"\n'
                'url = "https://api.resend.com/emails/receiving/em_test_1"\n'
            )
            proc_get = subprocess.run(
                [sys.executable, "-B", str(shim), "--config", "-"],
                input=recv_cfg,
                text=True,
                capture_output=True,
                env=env,
                timeout=5.0,
                check=False,
            )
            self.assertEqual(proc_get.returncode, 0, proc_get.stderr)
            self.assertEqual(json.loads(proc_get.stdout)["text"], "Hello Brain")

            email_cfg = (
                "silent\n"
                'request = "POST"\n'
                'url = "https://api.resend.com/emails"\n'
                'header = "Authorization: Bearer resend-send-key"\n'
                'header = "Content-Type: application/json"\n'
                'header = "Idempotency-Key: deliv-1"\n'
                'data = "{\\"from\\":\\"brain@example.test\\",\\"to\\":[\\"sender@example.test\\"],\\"subject\\":\\"Re: M1\\",\\"text\\":\\"m1-answer-email\\"}"\n'
                'write-out = "\\n__brain_http_status__:%{http_code}"\n'
            )
            proc_em1 = subprocess.run(
                [sys.executable, "-B", str(shim), "--config", "-"],
                input=email_cfg,
                text=True,
                capture_output=True,
                env=env,
                timeout=5.0,
                check=False,
            )
            self.assertEqual(proc_em1.returncode, 0, proc_em1.stderr)
            self.assertIn("__brain_http_status__:200", proc_em1.stdout)

            proc_em2 = subprocess.run(
                [sys.executable, "-B", str(shim), "--config", "-"],
                input=email_cfg,
                text=True,
                capture_output=True,
                env=env,
                timeout=5.0,
                check=False,
            )
            self.assertEqual(proc_em2.returncode, 0, proc_em2.stderr)
            self.assertIn("__brain_http_status__:409", proc_em2.stdout)

            # 3. Unexpected host/URL is blocked without leaking secrets
            bad_cfg = (
                'request = "POST"\n'
                'url = "https://example.com/steal"\n'
                'header = "Authorization: Bearer super-secret"\n'
            )
            proc_bad = subprocess.run(
                [sys.executable, "-B", str(shim), "--config", "-"],
                input=bad_cfg,
                text=True,
                capture_output=True,
                env=env,
                timeout=5.0,
                check=False,
            )
            self.assertEqual(proc_bad.returncode, 22)
            self.assertNotIn("super-secret", proc_bad.stderr)
            self.assertNotIn("example.com", proc_bad.stderr)

            # 4. Verify recorded deliveries and pure webhook signatures
            deliveries = srv.deliveries()
            self.assertEqual(len(deliveries), 2)
            self.assertEqual(deliveries[0]["channel"], "sms")
            self.assertEqual(deliveries[0]["body"], "m1-answer-sms")
            self.assertEqual(deliveries[1]["channel"], "email")
            self.assertEqual(deliveries[1]["text"], "m1-answer-email")
            self.assertEqual(srv.metrics().duplicate_deliveries_blocked, 1)
            self.assertEqual(srv.metrics().inbound_email_fetches, 1)

            tw_sig = sign_twilio_webhook(
                "tw-secret-token",
                "https://receiver.example.test/sms",
                {"Body": "hi", "From": "+15550100002", "To": "+15550100001"},
            )
            self.assertTrue(len(tw_sig) > 10)
            rs_sig = sign_resend_webhook(
                "whsec_dGVzdC1zZWNyZXQtMTIzNA==",
                "msg_1",
                "1700000000",
                b'{"type":"email.received"}',
            )
            self.assertTrue(rs_sig.startswith("v1,"))

    def test_ready_marker_verification_enforces_mode_regular_file_and_exact_tag(self) -> None:
        import pathlib
        import tempfile
        from receiver_e2e import find_verified_ready_launch_ids

        with tempfile.TemporaryDirectory() as td:
            home = pathlib.Path(td)
            ws_id = "ws-ready-test"
            launches = home / ".cache" / "brain" / "workspaces" / ws_id / "launches"

            # 1. Missing ready file (only owner.json + lifecycle/) -> rejected
            b1 = launches / "b1" / "lifecycle"
            b1.mkdir(parents=True)
            os.chmod(b1, 0o700)
            (launches / "b1" / "owner.json").write_text("{}", encoding="utf-8")

            # 2. Wrong mode (0644) -> rejected
            b2 = launches / "b2" / "lifecycle"
            b2.mkdir(parents=True)
            os.chmod(b2, 0o700)
            r2 = b2 / "ready"
            r2.write_text("claude\n", encoding="utf-8")
            os.chmod(r2, 0o644)

            # 3. Wrong frontend tag -> rejected
            b3 = launches / "b3" / "lifecycle"
            b3.mkdir(parents=True)
            os.chmod(b3, 0o700)
            r3 = b3 / "ready"
            r3.write_text("codex\n", encoding="utf-8")
            os.chmod(r3, 0o600)

            # 4. Symlinked ready file -> rejected
            b4 = launches / "b4" / "lifecycle"
            b4.mkdir(parents=True)
            os.chmod(b4, 0o700)
            target_f = home / "outside_ready"
            target_f.write_text("claude\n", encoding="utf-8")
            os.chmod(target_f, 0o600)
            (b4 / "ready").symlink_to(target_f)

            # 5. Valid regular 0600 file inside 0700 lifecycle/ with exact tag -> accepted
            b5 = launches / "b5" / "lifecycle"
            b5.mkdir(parents=True)
            os.chmod(b5, 0o700)
            r5 = b5 / "ready"
            r5.write_text("claude\n", encoding="utf-8")
            os.chmod(r5, 0o600)

            # 6. Group/other-accessible lifecycle/ dir (0755) -> rejected
            b6 = launches / "b6" / "lifecycle"
            b6.mkdir(parents=True)
            os.chmod(b6, 0o755)
            r6 = b6 / "ready"
            r6.write_text("claude\n", encoding="utf-8")
            os.chmod(r6, 0o600)

            # 7. Hardlinked ready file (st_nlink == 2) -> rejected
            b7 = launches / "b7" / "lifecycle"
            b7.mkdir(parents=True)
            os.chmod(b7, 0o700)
            r7 = b7 / "ready"
            r7.write_text("claude\n", encoding="utf-8")
            os.chmod(r7, 0o600)
            os.link(r7, home / "hardlink_ready")

            self.assertEqual(find_verified_ready_launch_ids(home, ws_id, "claude"), {"b5"})

    def test_per_case_expected_keys_and_strict_a01_a02_forced_failure_guards(self) -> None:
        from evidence import expected_case_keys, validate_row

        keys = expected_case_keys()
        self.assertEqual(len(keys), 92)
        self.assertEqual(len(set(keys)), 92)
        self.assertIn("A01:claude:fresh-canonical-default", keys)
        self.assertIn("A01:claude:fresh-alias-custom", keys)
        self.assertIn("A01:codex:trusted-canonical-default", keys)
        self.assertIn("A01:pi:trusted-alias-custom", keys)
        self.assertIn("A01:codex:restart-palette", keys)
        self.assertIn("A03:opencode:sms:pre-accept-retry", keys)
        self.assertIn("A03:claude:email:interrupted-recovery", keys)
        self.assertIn("A03:pi:email:forced-failure", keys)
        self.assertIn("A05:opencode:sms", keys)
        self.assertIn("A05:opencode:email", keys)

        # A01 requires native_id_preserved, source_trust_unchanged, mapping_verified.
        a01_bad = dict(
            self._valid_a03_row(),
            case_id="A01:claude:fresh-canonical-default",
            row="A01",
        )
        self.assertTrue(validate_row(a01_bad))

        # A02 requires valid_signal_closed_once and replay_signal_ignored.
        a02_bad = dict(
            self._valid_a03_row(),
            case_id="A02:claude",
            row="A02",
            checks={
                **self._valid_a03_row()["checks"],
                "invalid_signal_rejected": True,
                "valid_signal_closed_once": False,
                "replay_signal_ignored": True,
            },
        )
        self.assertTrue(validate_row(a02_bad))

        # A03 forced-failure requires 0 final deliveries and exact 1 failure notice.
        forced_ok = {
            "case_id": "A03:claude:sms:forced-failure",
            "row": "A03",
            "revision": "deadbeef",
            "frontend": "claude",
            "frontend_version": "1.0",
            "real_components": ["brain-binary"],
            "simulated_components": ["local-loopback-provider"],
            "elapsed_ms": 1000,
            "counts": {
                "final_deliveries": 0,
                "provider_deliveries": 0,
                "provider_failure_notices": 1,
                "model_matched_requests": 0,
                "frontend_turns": 0,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": False,
                "frontend_launched": True,
                "forced_failure_notice_verified": True,
            },
            "passed": True,
            "reason": "ok",
        }
        self.assertEqual(validate_row(forced_ok), [])
        forced_bad = dict(
            forced_ok,
            counts={**forced_ok["counts"], "provider_failure_notices": 0},
        )
        self.assertTrue(validate_row(forced_bad))

    def test_loopback_model_hold_first_request_aborts_held_and_serves_retry(self) -> None:
        import threading
        import time

        gate = threading.Event()
        turn = TurnSpec(nonce="nonce-hold-1", answer_text="held-recovered-answer")
        with LoopbackModelServer([turn], api_key="k-hold") as srv:
            srv.hold_first_request("nonce-hold-1", gate, abort_held=True)
            results: list[int] = []

            def _call_first() -> None:
                req = urllib.request.Request(
                    f"{srv.base_url}/v1/messages",
                    data=json.dumps(
                        {"model": "test", "stream": True, "messages": [{"role": "user", "content": "nonce-hold-1"}]}
                    ).encode("utf-8"),
                    headers={"Content-Type": "application/json", "x-api-key": "k-hold"},
                    method="POST",
                )
                try:
                    with urllib.request.urlopen(req, timeout=5.0) as resp:
                        results.append(resp.status)
                except urllib.error.HTTPError as err:
                    results.append(err.code)
                    err.close()

            t = threading.Thread(target=_call_first)
            t.start()
            deadline = time.monotonic() + 3.0
            while not srv.held_request_seen("nonce-hold-1") and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(srv.held_request_seen("nonce-hold-1"))
            gate.set()
            t.join(timeout=3.0)
            self.assertEqual(results, [503])

            # Retry request succeeds with the exact answer.
            req2 = urllib.request.Request(
                f"{srv.base_url}/v1/messages",
                data=json.dumps(
                    {"model": "test", "stream": True, "messages": [{"role": "user", "content": "nonce-hold-1"}]}
                ).encode("utf-8"),
                headers={"Content-Type": "application/json", "x-api-key": "k-hold"},
                method="POST",
            )
            with urllib.request.urlopen(req2, timeout=3.0) as resp2:
                self.assertEqual(resp2.status, 200)
                self.assertIn("held-recovered-answer", resp2.read().decode("utf-8"))

    def test_seed_pretrusted_root_changes_trust_hashes_for_all_four_frontends(self) -> None:
        import pathlib
        import tempfile
        from manual import _hash_trust_files, _seed_pretrusted_root
        from runner import _configure_isolated_frontend_home

        with (
            LoopbackModelServer([], api_key="k-seed") as ms,
            LoopbackNpmRegistry(mode="fast_404") as reg,
        ):
            for fe in ("claude", "codex", "opencode", "pi"):
                with tempfile.TemporaryDirectory() as td:
                    base = pathlib.Path(td)
                    home = base / "home"
                    ws = base / "ws"
                    home.mkdir()
                    ws.mkdir()
                    env: dict[str, str] = {"HOME": str(home)}
                    _configure_isolated_frontend_home(
                        frontend=fe,
                        home=home,
                        model_srv=ms,
                        npm_reg=reg,
                        env=env,
                    )
                    before = _hash_trust_files(home, fe)
                    _seed_pretrusted_root(home, ws, fe)
                    after = _hash_trust_files(home, fe)
                    self.assertNotEqual(before, after, f"{fe} trust seed did not change trust hashes")
                    if fe == "opencode":
                        self.assertTrue((home / ".config" / "opencode" / "opencode.json").is_file())
                    if fe == "pi":
                        trust_doc = json.loads((home / ".pi" / "agent" / "trust.json").read_text(encoding="utf-8"))
                        self.assertTrue(trust_doc.get(str(ws.resolve())))

    def test_compiled_fixture_launcher_forwards_probes_fails_chosen_receiver_and_handshakes_skill(
        self,
    ) -> None:
        import pathlib
        import subprocess
        import tempfile
        from launcher import CompiledFixtureLauncher

        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "bin"
            with CompiledFixtureLauncher(
                real_binary=pathlib.Path("/bin/echo"),
                binary_name="echo-fe",
                out_dir=out_dir,
                fail_receiver_attempts={1},
            ) as fl:
                # 1. Ordinary probe (no Brain token) forwards argv transparently.
                p_probe = subprocess.run(
                    [str(fl.launcher_path), "--version", "ok"],
                    capture_output=True,
                    text=True,
                    check=False,
                    timeout=5.0,
                )
                self.assertEqual(p_probe.returncode, 0)
                self.assertEqual(p_probe.stdout.strip(), "--version ok")

                # 2. Receiver Attempt 1 fails pre-exec; Attempt 2 execs real binary.
                env1 = dict(os.environ)
                env1["BRAIN_RECEIVER_JOB_TOKEN"] = "tok-abc"
                env1["BRAIN_INSTANCE_ID"] = "inst-1"
                p_r1 = subprocess.run(
                    [str(fl.launcher_path), "never-printed"],
                    capture_output=True,
                    text=True,
                    env=env1,
                    check=False,
                    timeout=5.0,
                )
                self.assertEqual(p_r1.returncode, 1)
                self.assertEqual(p_r1.stdout, "")

                env2 = dict(os.environ)
                env2["BRAIN_RECEIVER_JOB_TOKEN"] = "tok-abc"
                env2["BRAIN_INSTANCE_ID"] = "inst-2"
                p_r2 = subprocess.run(
                    [str(fl.launcher_path), "attempt-2-ok"],
                    capture_output=True,
                    text=True,
                    env=env2,
                    check=False,
                    timeout=5.0,
                )
                self.assertEqual(p_r2.returncode, 0)
                self.assertEqual(p_r2.stdout.strip(), "attempt-2-ok")

                attempts = fl.receiver_attempts()
                self.assertEqual(len(attempts), 2)
                self.assertEqual((attempts[0].attempt_no, attempts[0].instance_id, attempts[0].action), (1, "inst-1", "fail"))
                self.assertEqual((attempts[1].attempt_no, attempts[1].instance_id, attempts[1].action), (2, "inst-2", "exec"))

                # 3. Skill handshake passes (url, token) in memory and execs real binary.
                env_s = dict(os.environ)
                env_s["BRAIN_SESSION_TOKEN"] = "skill-tok-xyz"
                env_s["BRAIN_SESSION_DONE_URL"] = "http://127.0.0.1:8787/session/done"
                p_s = subprocess.run(
                    [str(fl.launcher_path), "skill-ran"],
                    capture_output=True,
                    text=True,
                    env=env_s,
                    check=False,
                    timeout=5.0,
                )
                self.assertEqual(p_s.returncode, 0)
                self.assertEqual(p_s.stdout.strip(), "skill-ran")
                self.assertEqual(
                    fl.skill_callback(),
                    ("http://127.0.0.1:8787/session/done", "skill-tok-xyz"),
                )


if __name__ == "__main__":
    unittest.main()
