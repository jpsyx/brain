"""A live acceptance check must reject a conversation attributed to another owner."""
from __future__ import annotations

import unittest

from m3_live_state import exact_binding


class BindingTests(unittest.TestCase):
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
