"""RED/GREEN unit tests for D94 fork-safe PTY spawning and CompiledFixtureLauncher warmup."""
from __future__ import annotations

import concurrent.futures
import os
import pathlib
import pty
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from launcher import CompiledFixtureLauncher
from terminal import reset_case_observations, run_pty


class TestD94Reliability(unittest.TestCase):
    def test_run_pty_uses_posix_spawn_without_multithreaded_fork_and_preserves_controlling_tty(
        self,
    ) -> None:
        # Multi-threaded callers must never invoke `pty.fork()` (`os.forkpty()`),
        # which risks macOS malloc/runtime deadlocks and leaks non-CLOEXEC master_fds.
        probe_script = (
            "import os, sys\n"
            "tty_fd = os.open('/dev/tty', os.O_RDWR)\n"
            "os.close(tty_fd)\n"
            "assert os.isatty(0) and os.isatty(1) and os.isatty(2)\n"
            "assert os.getpgrp() == os.getpid()\n"
            "open_fds = sorted(int(name) for name in os.listdir('/dev/fd') if name.isdigit())\n"
            "extra_fds = [fd for fd in open_fds if fd > 2]\n"
            "print(f'OK_TTY_PGRP={os.getpid()} EXTRA_FDS={len(extra_fds)}')\n"
        )

        def _run_worker(tmp_dir: pathlib.Path) -> tuple[int | None, bytes]:
            reset_case_observations()
            res = run_pty(
                sys.executable,
                ["-B", "-c", probe_script],
                cwd=tmp_dir,
                env=dict(os.environ),
                timeout_seconds=10.0,
                loopback_only=False,
            )
            return res.exit_code, res.output

        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            with mock.patch.object(
                pty,
                "fork",
                side_effect=AssertionError("run_pty must not call multi-threaded pty.fork()"),
            ):
                with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
                    outcomes = list(ex.map(lambda _: _run_worker(base), range(8)))

            for exit_code, output in outcomes:
                self.assertEqual(exit_code, 0, f"unexpected output: {output!r}")
                self.assertIn(b"OK_TTY_PGRP=", output)
                # Only `/dev/fd` dirfd itself (<= 1 fd) may exist above fd 2;
                # zero sibling PTY master_fds may ever leak across threads.
                text = output.decode("utf-8", errors="replace")
                self.assertRegex(text, r"EXTRA_FDS=[01]\b", text)

    def test_compiled_fixture_launcher_warms_macho_inode_without_invoking_real_binary(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            sentinel = base / "real-binary-invoked"
            marker = base / "real-marker.sh"
            marker.write_text(
                f"#!/bin/sh\ntouch '{sentinel}'\nexit 1\n",
                encoding="utf-8",
            )
            os.chmod(marker, 0o700)

            with CompiledFixtureLauncher(
                real_binary=marker,
                binary_name="pi",
                out_dir=base / "launcher",
                fail_receiver_attempts={1},
            ) as fl:
                # __enter__ warmup must NOT invoke real_binary or record attempts.
                self.assertFalse(
                    sentinel.exists(),
                    "CompiledFixtureLauncher warmup must not execute real_binary",
                )
                self.assertEqual(fl.receiver_attempts(), [])

                # Explicit warmup env exits 0 immediately without touching real_binary.
                warmup_env = dict(os.environ)
                warmup_env["_BRAIN_M1_LAUNCHER_WARMUP"] = "1"
                proc = subprocess.run(
                    [str(fl.launcher_path)],
                    stdin=subprocess.DEVNULL,
                    capture_output=True,
                    text=True,
                    env=warmup_env,
                    timeout=5.0,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)
                self.assertFalse(sentinel.exists())
                self.assertEqual(fl.receiver_attempts(), [])
                self.assertTrue(
                    getattr(fl, "_warmed", False),
                    "CompiledFixtureLauncher.__enter__ must record completed Mach-O warmup",
                )


if __name__ == "__main__":
    unittest.main()
