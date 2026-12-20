"""Offline unit tests for per-case executable provenance validation."""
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
    observe_session_exec,
    probe_case_executable,
    validate_exec_provenance,
)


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

            ev_a = observe_session_exec(
                "fake-agent",
                role="session",
                env={"PATH": str(dir_a)},
                pid=os.getpid(),
                ppid=os.getppid(),
            )
            ev_b = observe_session_exec(
                "fake-agent",
                role="session",
                env={"PATH": str(dir_b)},
                pid=os.getpid(),
                ppid=os.getppid(),
            )

            self.assertEqual(ev_a.version, "fake-agent 0.178.0")
            self.assertEqual(ev_b.version, "fake-agent 0.179.0")
            self.assertNotEqual(ev_a.realpath, ev_b.realpath)
            self.assertNotEqual(ev_a.identity, ev_b.identity)
            self.assertEqual(
                validate_exec_provenance([ev_a.to_dict()], expected_session_execs=1),
                [],
            )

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
        }
        errs = validate_exec_provenance(
            [leaked],
            expected_session_execs=1,
            forbidden_sentinels=("SECRET-TOKEN-123",),
        )
        self.assertTrue(any("leaked" in e for e in errs))


if __name__ == "__main__":
    unittest.main()
