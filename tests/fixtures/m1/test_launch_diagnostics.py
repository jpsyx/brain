"""Failed manual-lifecycle rows must keep content-free launch diagnostics."""
from __future__ import annotations

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from diagnostics import launch_diagnostics

_LOGS = """\
2026-12-23T10:00:00-0500 hook event=session-start reason=recorded frontend=claude
2026-12-23T10:00:01-0500 hook event=session-start reason=db-connect-OperationalError frontend=claude
2026-12-23T10:00:02-0500 hook event=session-start reason=db-connect-OperationalError frontend=claude
10:00:03 manual session restore complete restored=2 failed=0
10:00:04 manual session launch ok target=main resumed=true
10:00:05 manual session launch ok target=additional
10:00:06 launch readiness failed target=Main state=TimedOut category=absent-event
10:00:07 pending launch failed target=Main generation=3 error=/Users/someone/secret
10:00:08 manual session launch failed: /Users/someone/secret prompt text
"""


class LaunchDiagnosticsTests(unittest.TestCase):
    def test_counts_hook_reasons_and_brain_launch_outcomes(self) -> None:
        self.assertEqual(
            launch_diagnostics(_LOGS),
            "hook[session-start:db-connect=2|session-start:recorded=1]"
            ";brain[launch_ok=2|launch_errors=1|pending_failed=1"
            "|readiness_failed:absent-event=1|restore:2/0=1]",
        )

    def test_never_carries_free_text_from_the_logs(self) -> None:
        report = launch_diagnostics(_LOGS)
        for leaked in ("secret", "/Users", "prompt text"):
            self.assertNotIn(leaked, report)

    def test_empty_logs_report_nothing_observed(self) -> None:
        self.assertEqual(
            launch_diagnostics(""),
            "hook[];brain[launch_ok=0|launch_errors=0|pending_failed=0]",
        )

    def test_unknown_hook_and_category_tokens_collapse_to_other(self) -> None:
        forged = (
            "x error=bad hook event=user-prompt reason=sk-ant-SECRET123 frontend=x\n"
            "t hook event=session-start reason=test-only-m1-key frontend=claude\n"
            "t launch readiness failed state=TimedOut category=absent-event category=TopSecret\n"
        )
        self.assertEqual(
            launch_diagnostics(forged),
            "hook[other:other=1|session-start:other=1]"
            ";brain[launch_ok=0|launch_errors=0|pending_failed=0|readiness_failed:other=1]",
        )

    def test_exception_and_exit_suffixes_keep_only_their_family(self) -> None:
        logs = "".join(
            f"t hook event={event} reason={reason} frontend=claude\n"
            for event, reason in (
                ("session-start", "db-connect-OperationalError"),
                ("observation", "db-lock-SECRETVALUE"),
                ("stop-bridge", "exit-15551234567"),
                ("opencode", "session_start_bridge-ok"),
                ("pi", "session_stop_bridge-SECRETVALUE"),
            )
        )
        self.assertEqual(
            launch_diagnostics(logs).split(";")[0],
            "hook[observation:db-lock=1|opencode:session_start_bridge-ok=1"
            "|pi:session_stop_bridge-error=1|session-start:db-connect=1|stop-bridge:exit=1]",
        )

    def test_every_plugin_lookup_and_receiver_reason_is_named(self) -> None:
        reasons = (
            "session_lookup",
            "session_lookup_response",
            "message_lookup",
            "message_lookup_response",
            "receiver_acceptance_bridge-ok",
            "receiver_progress_bridge-failed",
            "accepted",
            "progressing",
            "completed",
        )
        logs = "".join(f"t hook event=opencode reason={r} frontend=opencode\n" for r in reasons)
        self.assertNotIn("other", launch_diagnostics(logs))

    def test_oversized_restore_numbers_are_not_reported(self) -> None:
        report = launch_diagnostics(
            "t manual session restore complete restored=15551234567 failed=4111111111111111\n"
        )
        self.assertNotIn("restore", report)


if __name__ == "__main__":
    unittest.main()
