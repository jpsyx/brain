"""The parts of the live-ownership runner that need no Brain."""
from __future__ import annotations

import os
import pathlib
import socket
import subprocess
import tempfile
import threading
import unittest

from isolated import verify_outbound_denied_once, wrap_loopback_only
from m3_cases import expected_m3_keys
from m3_computer import Gate, Left, boot_id, left_behind, started_at
from m3_looking import conversation_file
from m3_matrix import select_keys
from m3_window import wait_for

SOON = 5.0


class CaseTests(unittest.TestCase):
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
   20    20 /x/brain __agent-guard /tmp/case-a/home/b.guards/n.lock /tmp/case-a/home/live /bin/sh -c claude
   21    20 claude --resume one
   30    30 somebody else, with a process ID that this case recorded
   31    30 their child
   40    39 /bin/sh /tmp/case-a/tools/open http://127.0.0.1
   50    50 /x/brain __agent-guard /tmp/case-b/home/b.guards/n.lock /tmp/case-b/home/live /bin/sh -c claude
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


if __name__ == "__main__":
    unittest.main()
