"""The parts of the live-ownership runner that need no Brain."""
from __future__ import annotations

import contextlib
import hashlib
import os
import pathlib
import socket
import sqlite3
import subprocess
import tempfile
import threading
import unittest
from types import SimpleNamespace

import m3_conversations
from isolated import verify_outbound_denied_once, wrap_loopback_only
from m3_cases import AXES, expected_m3_keys
from m3_computer import Gate, Left, boot_id, left_behind, started_at
from m3_looking import conversation_file
from m3_matrix import handlers, select_keys
from m3_update import installed_hooks
from m3_window import wait_for
from m3_windows import is_server_start

SOON = 5.0


class CaseTests(unittest.TestCase):
    def test_every_row_has_one_handler(self) -> None:
        self.assertEqual(sorted(handlers()), sorted(AXES))

    def test_a_run_is_all_cases_one_row_or_named_cases(self) -> None:
        self.assertEqual(select_keys(None, None), expected_m3_keys())
        self.assertEqual(select_keys("O02", None), ["O02:codex"])
        self.assertEqual(select_keys(None, ["O05:pi"]), ["O05:pi"])
        for row, cases in (("O13", None), (None, ["O05:nobody"])):
            with self.subTest(row=row, cases=cases), self.assertRaises(ValueError):
                select_keys(row, cases)

    def test_a_gate_lets_the_first_through_and_holds_the_rest(self) -> None:
        gate = Gate(passes=1)
        self.addCleanup(gate.close)
        went_on: list[int] = []

        def caller(number: int) -> None:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as waiting:
                waiting.settimeout(SOON)
                waiting.connect(str(gate.path))
                waiting.sendall(b"ready")
                if waiting.recv(1):
                    went_on.append(number)

        first = threading.Thread(target=caller, args=(1,))
        first.start()
        first.join(SOON)
        self.assertEqual(went_on, [1])
        second = threading.Thread(target=caller, args=(2,))
        second.start()
        wait_for("the second caller", lambda: gate.arrived == 2, SOON)
        second.join(0.1)
        self.assertEqual(went_on, [1])
        gate.open()
        second.join(SOON)
        self.assertEqual(went_on, [1, 2])

    def test_the_sandbox_lets_brain_read_start_times_and_still_has_no_network(self) -> None:
        program, arguments = wrap_loopback_only("/bin/ps", ["-o", "lstart=", "-p", str(os.getpid())])
        inside = subprocess.run(
            [str(program), *arguments], capture_output=True, text=True, timeout=10, check=False,
            env={"LC_ALL": "C", "TZ": "UTC"},
        )
        self.assertEqual((inside.returncode, inside.stderr), (0, ""))
        self.assertEqual(inside.stdout.strip(), started_at(os.getpid()))
        self.assertTrue(verify_outbound_denied_once())

    def test_only_what_names_the_case_may_be_killed(self) -> None:
        listing = """\
    1     1 /sbin/launchd
   20    20 /x/brain __agent-guard /tmp/case-a/brain-home/b.guards/n.lock /tmp/case-a/brain-home/live /bin/sh -c claude
   21    20 claude --resume one
   30    30 somebody else, with a process ID that this case recorded
   31    30 their child
   40    39 /bin/sh /tmp/case-a/tools/open http://127.0.0.1
   50    50 /x/brain __agent-guard /tmp/case-b/brain-home/b.guards/n.lock /tmp/case-b/brain-home/live /bin/sh -c claude
   51    50 claude
"""
        left = left_behind(listing, "case-a", {20, 30})
        self.assertEqual(left, Left(seen=[20, 21, 30, 31, 40], ours=[20, 21, 40]))

    def test_a_conversation_is_found_by_its_whole_id(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            kept = pathlib.Path(folder) / "sessions" / "rollout-one-0199-aa.jsonl"
            kept.parent.mkdir()
            kept.write_text("{}\n", encoding="utf-8")
            self.assertEqual(conversation_file(pathlib.Path(folder), "0199-aa"), kept)
            self.assertIsNone(conversation_file(pathlib.Path(folder), "0199-bb"))
            self.assertIsNone(conversation_file(pathlib.Path(folder), ""))

    def test_the_boot_has_a_name(self) -> None:
        self.assertRegex(boot_id(), r"^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$")

    def test_update_snapshot_hashes_only_installed_workspace_hooks(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            base = pathlib.Path(folder)
            home = base / "home"
            workspaces = {name: SimpleNamespace(root=base / name) for name in ("brain", "family")}
            computer = SimpleNamespace(home=home, workspaces=workspaces)
            expected = {}
            for name, workspace in workspaces.items():
                for relative in (
                    ".brain/hooks/agent_session_start_hook.py",
                    ".brain/hooks/agent_session_stop_hook.py",
                    ".brain/hooks/receiver_observation_bridge.py",
                    ".brain/hooks/pi_brain_extension.ts",
                    ".claude/brain-hooks/agent_session_start_hook.py",
                    ".claude/brain-hooks/agent_turn_complete_hook.py",
                    ".claude/brain-hooks/claude_session_start_hook.py",
                    ".claude/brain-hooks/claude_stop_hook.py",
                    ".claude/settings.json",
                    ".codex/hooks.json",
                ):
                    path = workspace.root / relative
                    path.parent.mkdir(parents=True, exist_ok=True)
                    contents = f"{name}/{relative}\r\n".encode()
                    path.write_bytes(contents)
                    expected[str(path)] = hashlib.sha256(contents).hexdigest()

            launch = home / ".cache/brain/workspaces/id/launches/nonce/lifecycle"
            for directory in (launch, base / "brain/projects/unrelated"):
                directory.mkdir(parents=True)
                (directory / "agent_session_start_hook.py").write_bytes(b"private copy")
            self.assertEqual(installed_hooks(computer), expected)

    def test_a_server_start_is_told_from_other_lines(self) -> None:
        self.assertTrue(is_server_start("server generation 1b started on port 8787 background=false"))
        self.assertFalse(is_server_start("server generation 1b stopped reason=idle"))

    def test_codex_resume_only_recognizes_a_single_one_time_directory_choice(self) -> None:
        header = "Working directory · resume\n"
        original = "  › 1. Use session directory (/fixture/brain)"
        current = "  › 2. Use current directory (/fixture/family)"
        choice = m3_conversations.codex_resume_choice
        self.assertEqual(choice(header + original), "session")
        self.assertEqual(choice(header + current), "current")
        for panel in (
            current, header, header + "› 4. Always use current directory",
            header + original + "\n" + current, header + current + "\nTrust this folder?",
        ):
            with self.subTest(panel=panel):
                self.assertIsNone(choice(panel))

    def test_codex_adoption_across_midnight_keeps_one_unmodified_rollout(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            home = pathlib.Path(folder)
            sessions = home / ".codex/sessions/2026/12"
            original = sessions / "29/rollout-shared.jsonl"
            other = sessions / "30/rollout-own.jsonl"
            for path in (original, other):
                path.parent.mkdir(parents=True)
            original.write_text('{"cwd":"/brain"}\n', encoding="utf-8")
            other.write_text('{"cwd":"/family"}\n', encoding="utf-8")
            family = SimpleNamespace(root="/family", state_db=home / "state.db")
            workspaces = {"brain": SimpleNamespace(root="/brain"), "family": family}
            computer = SimpleNamespace(home=home, workspaces=workspaces)
            scene = SimpleNamespace(frontend="codex", computer=computer)
            tables = ("brain_sessions", "manual_sessions")
            with contextlib.closing(sqlite3.connect(family.state_db)) as db:
                with db:
                    for table in tables:
                        db.execute(f"CREATE TABLE {table} (agent_session_id TEXT)")
                        db.execute(f"INSERT INTO {table} VALUES ('own')")
                m3_conversations.adopt(scene, "own", "shared")
                for table in tables:
                    self.assertEqual(db.execute(f"SELECT * FROM {table}").fetchall(), [("shared",)])
            self.assertEqual(list(sessions.rglob("rollout-shared.jsonl")), [original])
            self.assertEqual(original.read_text(encoding="utf-8"), '{"cwd":"/brain"}\n')


if __name__ == "__main__":
    unittest.main()
