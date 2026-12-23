"""RED/GREEN unit tests for V49-B1 personal-path scoping and V49-B2 teardown/exit integrity."""
from __future__ import annotations

import copy
import os
import pathlib
import signal
import stat
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from evidence import validate_row
from pty_reap import _peek_exited
from exec_observer import (
    _resolve_native_realpath,
    effective_session_exit_code,
    probe_case_executable,
)
from m1_evidence import validate_m1_row
from m2_evidence import validate_m2_row
from m2_evidence_fixtures import VALID_SHA256, valid_m1_row, valid_m2_row
from terminal import (
    ObservedPtyRun,
    observed_case_runs,
    reset_case_observations,
    run_pty,
)


def _valid_evidence_row() -> dict[str, object]:
    row = valid_m1_row("A02:claude")
    row["case_id"] = "A02:claude"
    row["row"] = "A02"
    row["checks"].update(
        {
            "real_model_turn_observed": True,
            "invalid_signal_rejected": True,
            "valid_signal_closed_once": True,
            "replay_signal_ignored": True,
        }
    )
    row["observed_execs"][0]["executable"] = "/Users/example/.local/bin/claude"
    row["observed_execs"][0]["realpath"] = "/Users/example/.local/bin/claude"
    row["observed_execs"][0]["native_realpath"] = "/Users/example/.local/bin/claude"
    return row


class TestV49Hardening(unittest.TestCase):
    def test_v49_b1_rejects_personal_paths_outside_verified_observed_exec_path_fields(
        self,
    ) -> None:
        # Positive control: single-line absolute executable/realpath/native_realpath in list dicts pass.
        clean = _valid_evidence_row()
        self.assertEqual(validate_row(clean), [])

        # Negative cases: /Users/ or /home/ in error, version, tool, arbitrary keys,
        # non-absolute or multiline path fields, non-list observed_execs, or non-dict elements MUST fail.
        bad_cases: list[tuple[str, dict[str, object]]] = []

        r_err_users = copy.deepcopy(clean)
        r_err_users["observed_execs"][0]["error"] = "failed at /Users/pablo/secret.key"
        bad_cases.append(("error:/Users/", r_err_users))

        r_err_home = copy.deepcopy(clean)
        r_err_home["observed_execs"][0]["error"] = "cannot open /home/alice/.ssh/id_rsa"
        bad_cases.append(("error:/home/", r_err_home))

        r_version = copy.deepcopy(clean)
        r_version["observed_execs"][0]["version"] = "2.1.345 /Users/pablo/secret"
        bad_cases.append(("version:/Users/", r_version))

        r_arbitrary = copy.deepcopy(clean)
        r_arbitrary["observed_execs"][0]["leaked_note"] = "/Users/pablo/private/notes.md"
        bad_cases.append(("arbitrary_key:/Users/", r_arbitrary))

        r_tool = copy.deepcopy(clean)
        r_tool["observed_execs"][0]["tool"] = "/Users/pablo/test-tools/claude"
        bad_cases.append(("tool:/Users/", r_tool))

        r_non_abs = copy.deepcopy(clean)
        r_non_abs["observed_execs"][0]["executable"] = "prefix /Users/pablo/secret"
        bad_cases.append(("non_abs_executable", r_non_abs))

        r_multiline = copy.deepcopy(clean)
        r_multiline["observed_execs"][0]["realpath"] = "/Users/pablo/bin/claude\n/Users/pablo/secret"
        bad_cases.append(("multiline_realpath", r_multiline))

        r_str_execs = copy.deepcopy(clean)
        r_str_execs["observed_execs"] = "/Users/pablo/secret"
        bad_cases.append(("non_list_str", r_str_execs))

        r_dict_execs = copy.deepcopy(clean)
        r_dict_execs["observed_execs"] = {"executable": "/Users/pablo/secret"}
        bad_cases.append(("non_list_dict", r_dict_execs))

        r_list_str_elem = copy.deepcopy(clean)
        r_list_str_elem["observed_execs"] = ["/home/alice/secret"]
        bad_cases.append(("non_dict_list_elem", r_list_str_elem))

        for label, payload in bad_cases:
            errs = validate_row(payload)
            self.assertTrue(
                any("personal home paths" in e for e in errs),
                f"{label} bypassed personal-home-path validation: {errs}",
            )

        # Shared strictness across validate_m1_row and validate_m2_row (NB2).
        m1_leaked = valid_m1_row("A02:claude")
        m1_leaked["reason"] = "failed at /Users/pablo/secret"
        m1_errs = validate_m1_row(
            m1_leaked, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
        )
        self.assertTrue(any("personal home paths" in e for e in m1_errs), m1_errs)

        m2_leaked = valid_m2_row("P01:claude:tasks:right")
        m2_leaked["observed_execs"][0]["leaked_extra"] = "/home/alice/private"
        m2_errs = validate_m2_row(
            m2_leaked, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
        )
        self.assertTrue(any("personal home paths" in e for e in m2_errs), m2_errs)

    def test_v49_b1_probe_canonicalizes_absolute_tool_name_and_codex_native_realpath(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            claude_bin = root / "claude"
            claude_bin.write_text("#!/bin/sh\necho '2.1.345 (Claude Code)'\n", encoding="utf-8")
            claude_bin.chmod(stat.S_IRWXU)
            ev = probe_case_executable(str(claude_bin), role="probe", env={"PATH": str(root)})
            self.assertEqual(ev.tool, "claude")
            self.assertEqual(ev.executable, str(claude_bin))

            js_entry = root / "bin" / "codex.js"
            native = (
                root
                / "node_modules"
                / "@openai"
                / "codex-darwin-arm64"
                / "vendor"
                / "aarch64-apple-darwin"
                / "bin"
                / "codex"
            )
            js_entry.parent.mkdir(parents=True)
            native.parent.mkdir(parents=True)
            js_entry.write_text("#!/usr/bin/env node\n", encoding="utf-8")
            native.write_text("#!/bin/sh\n", encoding="utf-8")
            self.assertEqual(
                _resolve_native_realpath(str(root / "launcher" / "codex"), str(js_entry)),
                str(native.resolve()),
            )

    def test_v49_b2_sigterm_sighup_normalization_requires_valid_frontend_children_evidence(
        self,
    ) -> None:
        sigterm = -int(signal.SIGTERM)
        sighup = -int(signal.SIGHUP)
        valid_kids = ((9102, 9101, "/opt/tools/claude"),)
        base = dict(child_env={}, sandbox_pid=100, brain_pid=101, frontend="claude")

        # Without frontend_children, SIGTERM/SIGHUP MUST NOT normalize to 0 even with stopped_early=True.
        for sig in (sigterm, sighup):
            no_kids = ObservedPtyRun(
                **base,
                frontend_children=(),
                exit_code=sig,
                timed_out=False,
                stopped_early=True,
            )
            self.assertEqual(effective_session_exit_code(no_kids), sig)

            # Invalid child tuples (zero pid, bool pid, empty comm, pid==ppid) must also stay raw.
            for bad_kids in (
                ((0, 9101, "/opt/tools/claude"),),
                ((True, 9101, "/opt/tools/claude"),),
                ((9102, 0, "/opt/tools/claude"),),
                ((9102, 9102, "/opt/tools/claude"),),
                ((9102, 9101, "   "),),
            ):
                bad_run = ObservedPtyRun(
                    **base,
                    frontend_children=bad_kids,
                    exit_code=sig,
                    timed_out=False,
                    stopped_early=True,
                )
                self.assertEqual(effective_session_exit_code(bad_run), sig, bad_kids)

            # With actual valid frontend_children and stopped_early=True, SIGTERM/SIGHUP normalize to 0.
            with_kids = ObservedPtyRun(
                **base,
                frontend_children=valid_kids,
                exit_code=sig,
                timed_out=False,
                stopped_early=True,
            )
            self.assertEqual(effective_session_exit_code(with_kids), 0)

            # Crashes (stopped_early=False) remain non-zero even when children exist.
            crashed = ObservedPtyRun(
                **base,
                frontend_children=valid_kids,
                exit_code=sig,
                timed_out=False,
                stopped_early=False,
            )
            self.assertEqual(effective_session_exit_code(crashed), sig)

        # Genuine clean exit_code=0 stays 0 regardless of frontend_children.
        clean = ObservedPtyRun(
            **base,
            frontend_children=(),
            exit_code=0,
            timed_out=False,
            stopped_early=False,
        )
        self.assertEqual(effective_session_exit_code(clean), 0)

    def test_v49_b2_run_pty_checks_peek_exited_before_stop_when_preventing_pre_stop_sigterm_masking(
        self,
    ) -> None:
        sigterm = -int(signal.SIGTERM)
        child: list[int] = []

        def _wait_until_exited() -> None:
            # Order by observed child exit, never by sleeps a loaded host can outrun.
            deadline = time.monotonic() + 4.0
            while not _peek_exited(child[-1]):
                self.assertLess(time.monotonic(), deadline, "child never exited")
                time.sleep(0.01)

        with tempfile.TemporaryDirectory() as tmp:
            # 1. Child dies from SIGTERM while/before stop_when returns True -> stopped_early MUST be False.
            reset_case_observations()
            res = run_pty(
                "/bin/sh",
                ["-c", "kill -TERM $$"],
                cwd=pathlib.Path(tmp),
                env=dict(os.environ),
                timeout_seconds=5.0,
                loopback_only=False,
                on_start=child.append,
                stop_when=lambda: (_wait_until_exited() or True),
            )
            self.assertFalse(
                res.stopped_early,
                "pre-stop SIGTERM death must never be classified as stopped_early=True",
            )
            self.assertEqual(res.exit_code, sigterm)
            runs = observed_case_runs()
            self.assertEqual(len(runs), 1)
            self.assertFalse(runs[0].stopped_early)
            self.assertEqual(effective_session_exit_code(runs[0]), sigterm)

            # 2. Child already died before second loop iteration evaluates stop_when -> stop_when not honored.
            reset_case_observations()
            calls = {"n": 0}

            def _delayed_stop() -> bool:
                calls["n"] += 1
                if calls["n"] == 1:
                    _wait_until_exited()
                    return False
                return True

            res2 = run_pty(
                "/bin/sh",
                ["-c", "sleep 0.3; kill -TERM $$"],
                cwd=pathlib.Path(tmp),
                env=dict(os.environ),
                timeout_seconds=5.0,
                loopback_only=False,
                on_start=child.append,
                stop_when=_delayed_stop,
            )
            self.assertLessEqual(calls["n"], 1, "an exited child must not be asked to stop")
            self.assertFalse(res2.stopped_early)
            self.assertEqual(res2.exit_code, sigterm)
            runs2 = observed_case_runs()
            self.assertEqual(effective_session_exit_code(runs2[0]), sigterm)


if __name__ == "__main__":
    unittest.main()
