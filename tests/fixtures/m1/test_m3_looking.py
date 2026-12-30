"""Bad public reports must fail the real O01 and O03 checks."""
from __future__ import annotations

import json
import pathlib
import sqlite3
import tempfile
import unittest
from unittest.mock import Mock

from m3_computer import Computer, Ran, Workspace
from m3_looking import busy_and_idle, every_role
from m3_scene import Scene
from m3_window import Stuck


MAIN = "1142fb44-5370-4a3c-a073-83d536f65314"
ADDITIONAL = "ab117672-b69c-4201-8b96-95b807e3db20"
SKILL = "ce1ccb27-1382-4c58-957a-5476b19de075"
OTHER = "bbbf1c12-7d91-45c7-b4dc-03564399a301"
BRAIN = "41bd1683-a44d-431b-96a4-b4d04df82bb9"
FAMILY = "9963ca70-a5cb-4215-a957-8bca7ac90874"

REPORT = f"""Brain server  running
Process       5000
Live TUIs     2

brain
  TUI 41bd1683  process 5120, Brain 0.128.7
    Receiver    off
    Main        claude  {MAIN}  running
    Additional  claude  {ADDITIONAL}  running   "Extra"
    Skill       claude  {SKILL}  running   "Daily look"

family
  TUI 9963ca70  process 5121, Brain 0.128.7
    Receiver    off
    Main        claude  {OTHER}  running
"""
BUSY = """Brain server  running
Process       5000
Live TUIs     2

brain
  TUI 41bd1683  process 5120, Brain 0.128.7
    Receiver    on, answering an email
    Email       claude  not known yet  running

family
  TUI 9963ca70  process 5121, Brain 0.128.7
    Receiver    on, idle
    No open sessions
"""
ACTIVE = "Owner     TUI 41bd1683\nActivity  answering an email\n"
IDLE = "Owner     TUI 9963ca70\nActivity  idle\n"


def session(role: str, native_id: str) -> dict[str, str]:
    return {"role": role, "session_id": native_id, "frontend": "claude", "state": "running"}


class LookingTests(unittest.TestCase):
    def setUp(self) -> None:
        base = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.computer = Mock(spec=Computer)
        self.computer.home = base / "home"
        self.computer.home.mkdir()
        self.computer.workspaces = {
            name: Workspace(name, base / name, name + "-id", base / name / "state.db")
            for name in ("brain", "family")
        }
        self.computer.record_file.return_value = base / "record.db"
        connection = sqlite3.connect(base / "record.db")
        with connection:
            connection.execute("CREATE TABLE tuis (workspace_name, workspace_id, pid, tui_id)")
            connection.executemany(
                "INSERT INTO tuis VALUES (?, ?, ?, ?)",
                [("brain", "brain-id", 5120, BRAIN), ("family", "family-id", 5121, FAMILY)],
            )
        connection.close()
        self.computer.logs.return_value = ""
        self.windows = {"brain": Mock(pid=5120), "family": Mock(pid=5121)}
        self.computer.open.side_effect = lambda name, *args: self.windows[name]

    def run_roles(
        self, text: str = REPORT, *, change=lambda brain, family: None,
        probe: str = "", code: int = 0, stderr: str = "",
    ) -> None:
        for native, answer in ((MAIN, "answer-main"), (SKILL, "answer-m3o01skill")):
            data = {"type": "assistant", "sessionId": native, "message": {"content": [{"text": answer}]}}
            (self.computer.home / f"{native}.jsonl").write_text(json.dumps(data) + "\n")
        brain = dict(workspace="brain", workspace_id="brain-id", pid=5120, tui_id=BRAIN,
                     receiver="off", registered=True, sessions=[
                         session("main", MAIN), session("additional", ADDITIONAL), session("skill", SKILL),
                     ])
        family = dict(workspace="family", workspace_id="family-id", pid=5121, tui_id=FAMILY,
                      receiver="off", registered=True, sessions=[session("main", OTHER)])
        change(brain, family)
        report = {"server": {"state": "running"}, "tuis": [brain, family], "needs_attention": []}

        def command(*args: str) -> Ran:
            which = "json" if "--json" in args else "plain"
            out = json.dumps(report) if which == "json" else text
            return Ran(code, out, stderr) if probe == which else Ran(0, out, "")

        self.computer.brain.side_effect = command
        scene = Scene(Mock(), "O01:claude", self.computer, Mock(), Mock())
        scene.model.matched_nonce_order.return_value = ["m3main", "m3extra", "m3o01skill", "m3other"]
        scene.open_saved = Mock(side_effect=[(self.windows["brain"], MAIN), (self.windows["family"], OTHER)])
        scene.add_tab = Mock(return_value=ADDITIONAL)
        every_role(scene)

    def test_roles_are_bound_to_the_right_window_frontend_and_full_conversation(self) -> None:
        self.run_roles()
        for text in (
            REPORT.replace("claude", "codex", 1),
            REPORT.replace("Additional", "Skill"),
            REPORT.replace("41bd1683", "9963ca70"),
            REPORT.replace(MAIN, "swap").replace(OTHER, MAIN).replace("swap", OTHER),
            REPORT.replace(SKILL, SKILL + "-extra"),
        ):
            with self.subTest(text=text), self.assertRaises(Stuck):
                self.run_roles(text)
        for change in (
            lambda b, f: b["sessions"][1].update(frontend="codex"),
            lambda b, f: f["sessions"][0].update(session_id=MAIN),
            lambda b, f: f["sessions"].append(session("main", OTHER)),
            lambda b, f: f.update(tui_id=BRAIN),
        ):
            with self.subTest(change=change), self.assertRaises(Stuck):
                self.run_roles(change=change)

    def test_skill_identity_cannot_be_borrowed_from_another_transcript(self) -> None:
        with self.assertRaises(Stuck):
            self.run_roles(REPORT.replace(SKILL, MAIN), change=lambda b, f: b["sessions"][2].update(session_id=MAIN))

    def test_private_paths_in_either_report_or_logs_fail_without_echoing_them(self) -> None:
        for path in (self.computer.home, *(workspace.root for workspace in self.computer.workspaces.values())):
            for location in ("text", "json", "log"):
                with self.subTest(location=location, path=path):
                    text = REPORT.replace("Extra", str(path)) if location == "text" else REPORT
                    self.computer.logs.return_value = str(path) if location == "log" else ""
                    with self.assertRaisesRegex(Stuck, "nothing_private") as failure:
                        self.run_roles(text, change=lambda b, f: b.update(note=str(path) if location == "json" else ""))
                    self.assertNotIn(str(path), str(failure.exception))

    def test_a_failed_status_probe_cannot_echo_private_stderr(self) -> None:
        for probe in ("plain", "json"):
            with self.subTest(probe=probe):
                with self.assertRaises(Stuck) as failure:
                    self.run_roles(probe=probe, code=1, stderr="sensitive stderr")
                self.assertNotIn("sensitive stderr", str(failure.exception))

    def test_successful_status_stderr_is_scanned_for_private_values(self) -> None:
        for probe in ("plain", "json"):
            for secret in ("m3-planted-secret", str(self.computer.home), str(self.computer.workspaces["family"].root)):
                with self.subTest(probe=probe, secret=secret):
                    with self.assertRaisesRegex(Stuck, "nothing_private") as failure:
                        self.run_roles(probe=probe, stderr=f"warning {secret}")
                    self.assertNotIn(secret, str(failure.exception))

    def test_only_preexisting_startup_path_lines_are_exempt(self) -> None:
        root = self.computer.workspaces["brain"].root
        startup = f"2026-12-30T00:00:00-05:00 tasks csv {root}/tasks/tasks.csv\n"
        self.computer.logs.return_value = startup
        self.run_roles()
        self.computer.logs.side_effect = [startup, startup + startup]
        with self.assertRaisesRegex(Stuck, "nothing_private"):
            self.run_roles()

    def run_receivers(self, server: str = BUSY, brain: str = ACTIVE, family: str = IDLE) -> None:
        scene = Scene(Mock(), "O03:claude:email", self.computer, Mock(), Mock())
        scene.deliver, scene.answers = Mock(), Mock(return_value=1)

        def held() -> bool:
            return scene.deliver.called and not scene.model.hold_first_request.call_args.args[1].is_set()

        def status() -> dict:
            active = held()
            return {"server": {"state": "running"}, "needs_attention": [], "tuis": [
                dict(workspace="brain", workspace_id="brain-id", pid=5120, tui_id=BRAIN,
                     registered=True, receiver="answering-email" if active else "idle",
                     sessions=[session("email", MAIN)] if active else []),
                dict(workspace="family", workspace_id="family-id", pid=5121, tui_id=FAMILY,
                     registered=True, receiver="idle", sessions=[]),
            ]}

        def command(*args: str) -> Ran:
            outputs = {
                ("server", "status"): server,
                ("receiver", "status", "-w", "brain"): brain,
                ("receiver", "status", "-w", "family"): family,
                ("receiver", "--json"): json.dumps({"workspaces": [
                    {"workspace": "brain", "owner": BRAIN, "activity": "answering-email"},
                    {"workspace": "family", "owner": FAMILY, "activity": "idle"},
                ]}),
            }
            return Ran(0, outputs[args] if held() else "", "")

        self.computer.status.side_effect = status
        self.computer.tui.side_effect = lambda name: next(t for t in status()["tuis"] if t["workspace"] == name)
        self.computer.brain.side_effect = command
        busy_and_idle(scene)

    def test_held_answer_checks_both_owners_and_activities_in_each_plain_command(self) -> None:
        self.run_receivers()
        for change in (
            {"server": BUSY.replace("41bd1683", "9963ca70")},
            {"server": BUSY.replace("idle", "answering an email")},
            {"brain": ACTIVE.replace("Owner", "Other")},
            {"family": IDLE.replace("9963ca70", "41bd1683")},
            {"family": IDLE.replace("idle", "answering an email")},
        ):
            with self.subTest(change=change), self.assertRaises(Stuck):
                self.run_receivers(**change)
