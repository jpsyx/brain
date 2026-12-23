"""Failed manual-lifecycle rows must keep content-free launch diagnostics."""
from __future__ import annotations

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from diagnostics import launch_diagnostics

_LOGS = """\
2026-12-23T10:00:00-0500 hook event=session-start reason=ready frontend=claude
2026-12-23T10:00:01-0500 hook event=session-start reason=db-OperationalError frontend=claude
2026-12-23T10:00:02-0500 hook event=session-start reason=db-OperationalError frontend=claude
10:00:03 manual session restore complete restored=2 failed=0
10:00:04 manual session launch ok target=main resumed=true
10:00:05 manual session launch ok target=additional
10:00:06 launch readiness failed target=Main state=Starting category=AbsentEvent
10:00:07 pending launch failed target=Main generation=3 error=/Users/someone/secret
10:00:08 manual session launch failed: /Users/someone/secret prompt text
"""


class LaunchDiagnosticsTests(unittest.TestCase):
    def test_counts_hook_reasons_and_brain_launch_outcomes(self) -> None:
        self.assertEqual(
            launch_diagnostics(_LOGS),
            "hook[session-start:db-OperationalError=2|session-start:ready=1]"
            ";brain[launch_ok=2|launch_failed=1|pending_failed=1"
            "|readiness_failed:AbsentEvent=1|restore:2/0=1]",
        )

    def test_never_carries_free_text_from_the_logs(self) -> None:
        report = launch_diagnostics(_LOGS)
        for leaked in ("secret", "/Users", "prompt text"):
            self.assertNotIn(leaked, report)

    def test_empty_logs_report_nothing_observed(self) -> None:
        self.assertEqual(
            launch_diagnostics(""),
            "hook[];brain[launch_ok=0|launch_failed=0|pending_failed=0]",
        )


if __name__ == "__main__":
    unittest.main()
