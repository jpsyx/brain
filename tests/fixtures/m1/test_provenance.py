"""Offline unit tests for per-case executable provenance, child PID sampling, and PATH isolation."""
from __future__ import annotations

import os
import pathlib
import stat
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from exec_observer import (
    canonical_tool_name,
    match_frontend_descendants,
    observe_session_exec,
    probe_case_executable,
    validate_exec_provenance,
)
from isolated import build_child_path
from runner import ScopedSupportedDir


class TestProvenance(unittest.TestCase):
    def test_two_cases_with_different_path_entries_observe_distinct_binaries(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            dir_a = root / "a"
            dir_b = root / "b"
            dir_a.mkdir()
            dir_b.mkdir()
            tool_a = dir_a / "fake-agent"
            tool_b = dir_b / "fake-agent"
            tool_a.write_text("#!/bin/sh\necho 'fake-agent 0.178.0'\n", encoding="utf-8")
            tool_b.write_text("#!/bin/sh\necho 'fake-agent 0.179.0'\n", encoding="utf-8")
            tool_a.chmod(stat.S_IRWXU)
            tool_b.chmod(stat.S_IRWXU)

            # Post-hoc probe with pid=None labeled session MUST be rejected.
            post_hoc = probe_case_executable(
                "fake-agent", role="session", env={"PATH": str(dir_a)}
            )
            self.assertTrue(
                validate_exec_provenance([post_hoc.to_dict()], expected_session_execs=1)
            )

            probe_a = probe_case_executable(
                "fake-agent", role="probe", env={"PATH": str(dir_a)}
            )
            # Live descendant PID/PPID under brain (neither pid nor ppid equals runner probe pid).
            ev_a = observe_session_exec(
                "fake-agent",
                role="session",
                env={"PATH": str(dir_a)},
                pid=91002,
                ppid=91001,
            )
            ev_b = observe_session_exec(
                "fake-agent",
                role="session",
                env={"PATH": str(dir_b)},
                pid=92002,
                ppid=92001,
            )

            self.assertEqual(ev_a.version, "fake-agent 0.178.0")
            self.assertEqual(ev_b.version, "fake-agent 0.179.0")
            self.assertNotEqual(ev_a.realpath, ev_b.realpath)
            self.assertNotEqual(ev_a.identity, ev_b.identity)
            self.assertEqual(
                validate_exec_provenance(
                    [probe_a.to_dict(), ev_a.to_dict()],
                    expected_session_execs=1,
                ),
                [],
            )

    def test_validator_rejects_runner_pid_wrapper_ppid_null_exit_and_unsupported_builds(
        self,
    ) -> None:
        probe = {
            "role": "probe",
            "tool": "claude",
            "executable": "/opt/supported/claude",
            "realpath": "/opt/supported/claude",
            "native_realpath": "/opt/supported/claude",
            "version": "2.1.345 (Claude Code)",
            "identity": {"dev": 1, "ino": 2, "size": 3, "mtime_ns": 4},
            "pid": 5000,
            "ppid": 1000,
            "exit_code": 0,
            "error": None,
        }
        base_session = {
            **probe,
            "role": "session",
            "pid": 5202,
            "ppid": 5201,
        }
        self.assertEqual(
            validate_exec_provenance(
                [probe, base_session],
                expected_session_execs=1,
                expected_frontend="claude",
            ),
            [],
        )

        # Reject session.pid == probe.pid.
        spoof_pid = {**base_session, "pid": 5000, "ppid": 5201}
        errs = validate_exec_provenance([probe, spoof_pid], expected_session_execs=1)
        self.assertTrue(any("matches probe pid" in e for e in errs), errs)

        # Reject session.ppid == probe.pid (sandbox-exec wrapper directly parented by runner).
        wrapper_ppid = {**base_session, "pid": 5100, "ppid": 5000}
        errs = validate_exec_provenance([probe, wrapper_ppid], expected_session_execs=1)
        self.assertTrue(any("wrapper" in e or "probe pid" in e for e in errs), errs)

        # Reject exit_code=None or bool on positive session.
        for bad_exit in (None, True, False, 1):
            bad_ev = {**base_session, "exit_code": bad_exit}
            errs = validate_exec_provenance([probe, bad_ev], expected_session_execs=1)
            self.assertTrue(any("exit_code" in e for e in errs), (bad_exit, errs))

        # Accept a newer Claude on a positive session, and reject one that is too old.
        newer = {**base_session, "version": "2.1.358 (Claude Code)"}
        self.assertEqual(
            validate_exec_provenance([probe, newer], expected_session_execs=1, expected_frontend="claude"), []
        )
        for bad_ver in ("2.1.344 (Claude Code)", "2.1.196 (Claude Code)"):
            bad_claude = {**base_session, "version": bad_ver}
            errs = validate_exec_provenance(
                [probe, bad_claude],
                expected_session_execs=1,
                expected_frontend="claude",
            )
            self.assertTrue(any("unsupported" in e or "2.1.345" in e for e in errs), (bad_ver, errs))

        # The same rule for Codex.
        cx_probe = {**probe, "tool": "codex", "executable": "/opt/codex", "realpath": "/opt/codex", "version": "codex-cli 0.180.0"}
        cx_session = {**base_session, "tool": "codex", "executable": "/opt/codex", "realpath": "/opt/codex"}
        for version, accepted in (("codex-cli 0.178.0", True), ("codex-cli 0.180.0", True), ("codex-cli 0.177.0", False)):
            errs = validate_exec_provenance(
                [cx_probe, {**cx_session, "version": version}],
                expected_session_execs=1,
                expected_frontend="codex",
            )
            self.assertEqual(not errs, accepted, (version, errs))

    def test_match_frontend_descendants_selects_real_frontend_child_never_wrapper_or_brain(
        self,
    ) -> None:
        tree_claude = [
            (200, 100, "/usr/bin/sandbox-exec"),
            (201, 200, "/repo/target/release/brain"),
            (202, 201, "/bin/sh"),
            (203, 202, "/opt/tools/claude"),
            (204, 201, "/usr/bin/python3"),
        ]
        self.assertEqual(
            match_frontend_descendants(200, tree_claude, "claude"),
            [(203, 202, "/opt/tools/claude")],
        )

        tree_codex = [
            (300, 100, "/usr/bin/sandbox-exec"),
            (301, 300, "/repo/target/release/brain"),
            (302, 301, "/opt/node/bin/node"),
            (303, 302, "/opt/codex/vendor/aarch64-apple-darwin/bin/codex"),
            (304, 303, "/opt/codex/vendor/aarch64-apple-darwin/bin/codex-code-mode-host"),
        ]
        self.assertEqual(
            match_frontend_descendants(300, tree_codex, "codex"),
            [(303, 302, "/opt/codex/vendor/aarch64-apple-darwin/bin/codex")],
        )

        # When sandbox-exec execs brain in place (root_pid == TUI brain) and `brain server run`
        # is also a child of root_pid, children of root_pid must STILL be matched!
        tree_with_shared_server = [
            (401, 400, "/repo/target/release/brain"),  # brain server run
            (402, 400, "/bin/sh"),
            (403, 402, "/opt/tools/claude"),
        ]
        self.assertEqual(
            match_frontend_descendants(400, tree_with_shared_server, "claude"),
            [(403, 402, "/opt/tools/claude")],
        )
        # Non-PTY (`??`) and same-TTY (`ttys005`) availability probes must NEVER
        # be classified as live PTY session children; distinct slave-PTY children MUST match.
        tree_with_tty = [
            (501, 500, "/opt/homebrew/bin/claude", "ttys005"),  # --version probe on Brain's TTY
            (502, 500, "/opt/homebrew/bin/claude", "??"),       # detached probe
            (503, 500, "/opt/tools/claude", "ttys006"),         # real PtyPane session child
        ]
        self.assertEqual(
            match_frontend_descendants(500, tree_with_tty, "claude", root_tty="ttys005"),
            [(503, 500, "/opt/tools/claude")],
        )

    def test_b3_codex_node_launcher_is_deduplicated_and_native_bin_codex_resolved(self) -> None:
        from exec_observer import _resolve_native_realpath
        from proc_observer import merge_observed_frontend_children

        observed: dict[int, tuple[int, int, str]] = {}
        # Tick 1: early node launcher before native codex spawns.
        merge_observed_frontend_children(observed, [(302, 301, "/opt/node/bin/node")], "codex")
        self.assertEqual(list(observed.values()), [(302, 301, "/opt/node/bin/node")])
        # Tick 2: native codex child spawns under node -> parent node entry MUST be pruned!
        merge_observed_frontend_children(
            observed,
            [(303, 302, "/opt/codex/vendor/aarch64-apple-darwin/bin/codex")],
            "codex",
        )
        self.assertEqual(
            list(observed.values()),
            [(303, 302, "/opt/codex/vendor/aarch64-apple-darwin/bin/codex")],
        )

        # Native realpath resolution must support vendor/*/bin/codex layout.
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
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
                _resolve_native_realpath("codex", str(js_entry)),
                str(native.resolve()),
            )

    def test_b3_resolve_live_child_executable_prefers_comm_and_configured_cmd(self) -> None:
        import json
        from exec_observer import resolve_live_child_executable

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            live_bin = root / "custom-claude"
            live_bin.write_text("#!/bin/sh\n", encoding="utf-8")
            live_bin.chmod(stat.S_IRWXU)
            # 1. Absolute non-node live child comm wins over bare PATH lookup.
            self.assertEqual(
                resolve_live_child_executable("claude", str(live_bin), {"PATH": "/usr/bin"}),
                str(live_bin),
            )
            # 2. When child comm is node (e.g., pi), configured env.json `{frontend}_cmd` wins over PATH.
            cfg_pi = root / "custom-pi"
            cfg_pi.write_text("#!/bin/sh\n", encoding="utf-8")
            cfg_pi.chmod(stat.S_IRWXU)
            xdg = root / "xdg"
            (xdg / "brain").mkdir(parents=True)
            (xdg / "brain" / "env.json").write_text(
                json.dumps({"workspaces": {"ws": {"env": {"pi_cmd": str(cfg_pi)}}}}),
                encoding="utf-8",
            )
            self.assertEqual(
                resolve_live_child_executable(
                    "pi", "/opt/node/bin/node", {"XDG_CONFIG_HOME": str(xdg), "PATH": "/usr/bin"}
                ),
                str(cfg_pi),
            )
        self.assertEqual(
            canonical_tool_name(
                "/opt/node/lib/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js"
            ),
            "pi",
        )

    def test_build_child_path_propagates_supported_dir_without_global_mutation(self) -> None:
        before_global = os.environ.get("PATH")
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            sup = root / "sup"
            oc = root / "oc"
            sup.mkdir()
            oc.mkdir()
            with ScopedSupportedDir(sup):
                pos = build_child_path(prepend_dirs=[oc], include_supported=True)
                self.assertEqual(pos.split(os.pathsep)[0], str(sup.resolve()))
                self.assertIn(str(oc.resolve()), pos.split(os.pathsep))
                neg = build_child_path(
                    prepend_dirs=[oc],
                    include_supported=False,
                    exclude_dirs=[sup],
                )
                self.assertNotIn(str(sup.resolve()), neg.split(os.pathsep))
        self.assertEqual(os.environ.get("PATH"), before_global)

    def test_validator_rejects_zero_exec_and_leaked_sentinel(self) -> None:
        errs = validate_exec_provenance([], expected_session_execs=1)
        self.assertTrue(any("mismatch" in e for e in errs))

        leaked = {
            "role": "session",
            "tool": "codex",
            "executable": "/tmp/SECRET-TOKEN-123/codex",
            "realpath": "/tmp/codex",
            "version": "codex-cli 0.178.0",
            "identity": {"dev": 1, "ino": 2, "size": 3, "mtime_ns": 4},
            "pid": 6002,
            "ppid": 6001,
            "exit_code": 0,
            "error": None,
        }
        errs = validate_exec_provenance(
            [leaked],
            expected_session_execs=1,
            forbidden_sentinels=("SECRET-TOKEN-123",),
        )
        self.assertTrue(any("leaked" in e for e in errs))

    def test_new_b5_stop_when_sigterm_maps_to_clean_exit_while_crashes_and_timeouts_fail(self) -> None:
        import signal
        from exec_observer import effective_session_exit_code
        from m1_evidence import validate_m1_row
        from m2_evidence_fixtures import VALID_SHA256, valid_m1_row
        from matrix import _attach_per_case_provenance
        from terminal import ObservedPtyRun, _THREAD_LOCAL, observed_case_runs, reset_case_observations, run_pty

        sigterm = -int(signal.SIGTERM)
        sighup = -int(signal.SIGHUP)
        with tempfile.TemporaryDirectory() as tmp:
            reset_case_observations()
            res = run_pty(
                "/bin/sleep", ["30"], cwd=pathlib.Path(tmp), env=dict(os.environ),
                timeout_seconds=5.0, loopback_only=False, stop_when=lambda: True,
            )
            self.assertTrue(res.stopped_early)
            self.assertIn(res.exit_code, (sigterm, sighup))
            runs = observed_case_runs()
            self.assertEqual(len(runs), 1)
            self.assertTrue(runs[0].stopped_early)
            # Without observed frontend_children evidence, SIGTERM/SIGHUP must NOT normalize to 0.
            self.assertEqual(effective_session_exit_code(runs[0]), res.exit_code)

        kids = ((9102, 9101, "/opt/tools/claude"),)
        base = dict(child_env={}, sandbox_pid=100, brain_pid=101, frontend="claude")
        for children, exit_code, timed_out, stopped_early, expected in (
            (kids, sigterm, False, True, 0),
            (kids, sighup, False, True, 0),
            ((), sigterm, False, True, sigterm),
            ((), sighup, False, True, sighup),
            ((), 0, False, True, 0),
            (kids, sigterm, False, False, sigterm),
            (kids, sighup, False, False, sighup),
            (kids, sigterm, True, False, -1),
            (kids, 1, False, True, 1),
        ):
            run = ObservedPtyRun(
                **base, frontend_children=children, exit_code=exit_code,
                timed_out=timed_out, stopped_early=stopped_early,
            )
            self.assertEqual(effective_session_exit_code(run), expected)

        with tempfile.TemporaryDirectory() as tmp:
            fake_bin = pathlib.Path(tmp) / "claude"
            fake_bin.write_text("#!/bin/sh\necho '2.1.345 (Claude Code)'\n", encoding="utf-8")
            fake_bin.chmod(stat.S_IRWXU)
            child_env = {"PATH": f"{tmp}:/usr/bin:/bin"}
            for stopped_early, expect_ok in ((True, True), (False, False)):
                reset_case_observations()
                _THREAD_LOCAL.case_pty_runs = [
                    ObservedPtyRun(
                        child_env=child_env, sandbox_pid=9100, brain_pid=9101, frontend="claude",
                        frontend_children=((9102, 9101, str(fake_bin)),), exit_code=sigterm,
                        timed_out=False, stopped_early=stopped_early, loopback_only=True,
                    )
                ]
                row = valid_m1_row("A02:claude")
                row["case_id"] = "A02:claude"
                row["row"] = "A02"
                attached = _attach_per_case_provenance(
                    row, brain_bin=fake_bin, binary_sha=VALID_SHA256, target="claude"
                )
                errs = validate_m1_row(attached, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256)
                if expect_ok:
                    self.assertEqual(errs, [], errs)
                else:
                    self.assertTrue(any("exit_code=0" in e for e in errs), errs)

        # evidence.validate_row must allow real absolute provenance paths inside observed_execs
        # while still rejecting personal home paths leaked in non-exec fields (e.g. reason).
        from evidence import validate_row
        row_with_exec = valid_m1_row("A02:claude")
        row_with_exec["case_id"] = "A02:claude"
        row_with_exec["row"] = "A02"
        row_with_exec["checks"].update({
            "real_model_turn_observed": True, "invalid_signal_rejected": True,
            "valid_signal_closed_once": True, "replay_signal_ignored": True,
        })
        row_with_exec["observed_execs"][0]["executable"] = "/Users/example/.local/bin/claude"
        row_with_exec["observed_execs"][0]["realpath"] = "/Users/example/.local/bin/claude"
        self.assertEqual(validate_row(row_with_exec), [])
        leaked_reason = dict(row_with_exec, reason="failed at /Users/example/secret")
        self.assertTrue(any("personal home paths" in e for e in validate_row(leaked_reason)))


if __name__ == "__main__":
    unittest.main()
