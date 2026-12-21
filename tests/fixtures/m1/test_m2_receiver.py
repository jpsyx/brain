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


if __name__ == "__main__":
    unittest.main()
