"""Unit tests for the disposable compiled Mach-O fixture launcher."""
from __future__ import annotations

import os
import pathlib
import subprocess
import tempfile
import threading
import unittest

if __package__:
    from .launcher import CompiledFixtureLauncher
    from .terminal import run_pty
else:
    from launcher import CompiledFixtureLauncher
    from terminal import run_pty


class CompiledFixtureLauncherTest(unittest.TestCase):
    def test_new_b2_hold_next_probe_skip_version_help_holds_only_long_stage_probes(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            with CompiledFixtureLauncher(
                real_binary=pathlib.Path("/bin/echo"),
                binary_name="probe-fe",
                out_dir=base / "bin",
            ) as fl:
                gate = threading.Event()
                fl.hold_next_probe(gate, count=1, skip_version_help=True)

                # Every 2.0s VersionHelp probe shape across all 4 frontends must pass unblocked.
                for vh_args in (
                    ["--version"],
                    ["-V"],
                    ["--help"],
                    ["-h"],
                    ["session", "list", "--help"],
                    ["debug", "config", "--help"],
                ):
                    p = subprocess.run(
                        [str(fl.launcher_path), *vh_args],
                        stdin=subprocess.DEVNULL,
                        capture_output=True,
                        text=True,
                        timeout=3.0,
                        check=False,
                    )
                    self.assertEqual(p.returncode, 0, vh_args)
                    self.assertFalse(fl.probe_held_seen(), f"VersionHelp probe {vh_args} must not be held")

                # Each 5.0s/15.0s non-VersionHelp probe shape MUST be held until gate releases.
                for long_args in (
                    ["auth", "status", "--json"],
                    ["-c", "features.codex_hooks=true", "app-server"],
                    ["debug", "config", "--pure"],
                    ["--list-models"],
                ):
                    gate.clear()
                    fl.hold_next_probe(gate, count=1, skip_version_help=True)
                    result_box: list[subprocess.CompletedProcess[str]] = []

                    def _run(argv: list[str] = long_args) -> None:
                        result_box.append(
                            subprocess.run(
                                [str(fl.launcher_path), *argv],
                                stdin=subprocess.DEVNULL,
                                capture_output=True,
                                text=True,
                                timeout=5.0,
                                check=False,
                            )
                        )

                    th = threading.Thread(target=_run)
                    th.start()
                    try:
                        deadline = threading.Event()
                        for _ in range(40):
                            if fl.probe_held_seen():
                                break
                            deadline.wait(0.05)
                        self.assertTrue(fl.probe_held_seen(), f"expected {long_args} to be held")
                        self.assertTrue(th.is_alive(), f"expected {long_args} to block while gate unset")
                    finally:
                        gate.set()
                        th.join(timeout=5.0)
                    self.assertEqual(len(result_box), 1)
                    self.assertEqual(result_box[0].returncode, 0)

    def test_probes_bypass_coordination_and_pty_children_coordinate_cleanly(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            out_dir = base / "bin"
            with CompiledFixtureLauncher(
                real_binary=pathlib.Path("/bin/echo"),
                binary_name="echo-fe",
                out_dir=out_dir,
                fail_receiver_attempts={1},
            ) as fl:
                # 1. Non-TTY preparation probes bypass coordination even when Brain tokens are in env.
                env_probe = dict(os.environ)
                env_probe["BRAIN_RECEIVER_JOB_TOKEN"] = "tok-abc"
                env_probe["BRAIN_INSTANCE_ID"] = "inst-probe"
                p_probe = subprocess.run(
                    [str(fl.launcher_path), "--version"],
                    capture_output=True,
                    text=True,
                    env=env_probe,
                    check=False,
                    timeout=5.0,
                )
                self.assertEqual(p_probe.returncode, 0)
                self.assertEqual(p_probe.stdout.strip(), "--version")
                self.assertEqual(fl.receiver_attempts(), [])

                # 2. Real PTY receiver Attempt 1 fails pre-exec; Attempt 2 execs real binary.
                env1 = dict(os.environ)
                env1["BRAIN_RECEIVER_JOB_TOKEN"] = "tok-abc"
                env1["BRAIN_INSTANCE_ID"] = "inst-1"
                p_r1 = run_pty(
                    fl.launcher_path,
                    ["never-printed"],
                    cwd=base,
                    env=env1,
                    timeout_seconds=5.0,
                    loopback_only=False,
                )
                self.assertEqual(p_r1.exit_code, 1)
                self.assertNotIn(b"never-printed", p_r1.output)

                env2 = dict(os.environ)
                env2["BRAIN_RECEIVER_JOB_TOKEN"] = "tok-abc"
                env2["BRAIN_INSTANCE_ID"] = "inst-2"
                p_r2 = run_pty(
                    fl.launcher_path,
                    ["attempt-2-ok"],
                    cwd=base,
                    env=env2,
                    timeout_seconds=5.0,
                    loopback_only=False,
                )
                self.assertEqual(p_r2.exit_code, 0)
                self.assertIn(b"attempt-2-ok", p_r2.output)

                # Repeated PTY invocation with Attempt 2's same instance_id stays Attempt 2.
                p_r2_sub = run_pty(
                    fl.launcher_path,
                    ["attempt-2-sub"],
                    cwd=base,
                    env=env2,
                    timeout_seconds=5.0,
                    loopback_only=False,
                )
                self.assertEqual(p_r2_sub.exit_code, 0)
                self.assertIn(b"attempt-2-sub", p_r2_sub.output)

                attempts = fl.receiver_attempts()
                self.assertEqual(len(attempts), 2)
                self.assertEqual(
                    (attempts[0].attempt_no, attempts[0].instance_id, attempts[0].action),
                    (1, "inst-1", "fail"),
                )
                self.assertEqual(
                    (attempts[1].attempt_no, attempts[1].instance_id, attempts[1].action),
                    (2, "inst-2", "exec"),
                )

                # 3. Real PTY skill handshake passes (url, token) in memory and execs real binary.
                env_s = dict(os.environ)
                env_s["BRAIN_SESSION_TOKEN"] = "skill-tok-xyz"
                env_s["BRAIN_SESSION_DONE_URL"] = "http://127.0.0.1:8787/session/done"
                p_s = run_pty(
                    fl.launcher_path,
                    ["skill-ran"],
                    cwd=base,
                    env=env_s,
                    timeout_seconds=5.0,
                    loopback_only=False,
                )
                self.assertEqual(p_s.exit_code, 0)
                self.assertIn(b"skill-ran", p_s.output)
                self.assertEqual(
                    fl.skill_callback(),
                    ("http://127.0.0.1:8787/session/done", "skill-tok-xyz"),
                )


if __name__ == "__main__":
    unittest.main()
