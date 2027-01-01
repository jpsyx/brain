"""A live acceptance check must reject a conversation attributed to another owner."""
from __future__ import annotations

import unittest
from types import SimpleNamespace
from unittest.mock import patch

from m3_computer import Left, left_behind
from m3_live_state import exact_binding, running_tabs
from m3_scene import Scene


class BindingTests(unittest.TestCase):
    def test_guardless_descendant_is_counted_but_never_targeted_after_quit(self) -> None:
        computer = SimpleNamespace(agents=set(), workspaces={"family": SimpleNamespace(id="family-id")})
        scene = SimpleNamespace(computer=computer, frontend="claude")
        window = SimpleNamespace(pid=321, wait=lambda _what, ready: ready())
        row = {
            "workspace_id": "family-id", "tui_pid": 321, "tui_id": "tui-a",
            "frontend": "claude", "role": "main", "native_id": "native-a",
            "claim_frontend": "claude", "claim_id": "native-a", "state": "running",
            "launch": "launch-a", "agent_pid": 456, "agent_started": "start-a",
        }
        with (
            patch("m3_live_state.bindings", return_value=[row]),
            patch("m3_live_state.live_guard", return_value=True),
        ):
            running_tabs(scene, window, "family", {"main": "native-a"})

        # The launch row and guard are gone. Only the child's group connects
        # it to the case, which is enough to fail cleanup but never to signal.
        listing = "  457   456 child\n  601   600 unrelated\n"
        self.assertEqual(left_behind(listing, "case-a", computer.agents), Left([457], []))

    def test_a_running_owner_is_read_once_its_start_time_is_recorded(self) -> None:
        # Brain records the process first and its start time in a second write.
        early = {"native_id": "native-a", "state": "running", "agent_pid": 456, "agent_started": None}
        reads = iter([[early], [early | {"agent_started": "start-a"}]])
        scene = SimpleNamespace(computer=SimpleNamespace(owners=lambda _workspace: next(reads)))

        def wait(_what, ready):
            return ready() or ready()

        found = Scene.owned(scene, SimpleNamespace(wait=wait), "brain", "native-a")
        self.assertEqual(found["agent_started"], "start-a")

    def test_every_binding_field_belongs_to_the_opened_window_and_saved_tab(self) -> None:
        expected = {
            "workspace_id": "workspace-a", "tui_pid": 321, "tui_id": "tui-a",
            "frontend": "pi", "role": "additional", "native_id": "native-a",
        }
        row = expected | {
            "claim_frontend": "pi", "claim_id": "native-a", "state": "running",
            "launch": "launch-a", "agent_pid": 456, "agent_started": "start-a",
        }
        self.assertTrue(exact_binding([row], expected))
        self.assertFalse(exact_binding([], expected))
        self.assertFalse(exact_binding([row, row], expected))
        for field, value in {
            "workspace_id": "workspace-b", "tui_pid": 322, "tui_id": "tui-b",
            "frontend": "codex", "role": "main", "native_id": "native-b",
            "claim_frontend": "codex", "claim_id": "native-b", "state": "reserved",
            "launch": "", "agent_pid": None, "agent_started": None,
        }.items():
            with self.subTest(field=field):
                self.assertFalse(exact_binding([row | {field: value}], expected))


if __name__ == "__main__":
    unittest.main()
