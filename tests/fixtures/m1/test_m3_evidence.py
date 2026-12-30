"""The live-ownership report is refused when anything in it is missing or wrong."""
from __future__ import annotations

import pathlib
import tempfile
import unittest
from typing import Any, Callable

from m2_evidence_fixtures import VALID_SHA256, write_rows
from m3_cases import expected_m3_keys
from m3_evidence import validate_m3_report, validate_m3_row
from m3_evidence_fixtures import valid_m3_row

Row = dict[str, Any]


class EvidenceTests(unittest.TestCase):
    def errors(self, change: Callable[[list[Row]], None] = lambda rows: None) -> list[str]:
        rows = [valid_m3_row(key) for key in expected_m3_keys()]
        change(rows)
        with tempfile.TemporaryDirectory() as folder:
            return validate_m3_report(
                write_rows(pathlib.Path(folder) / "m3.jsonl", rows),
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )

    def test_there_are_29_cases_and_every_frontend_has_each_shared_one(self) -> None:
        keys = expected_m3_keys()
        self.assertEqual(len(keys), 29)
        for row in ("O01", "O04", "O05", "O06", "O07", "O09"):
            self.assertEqual(
                [key for key in keys if key.startswith(row)],
                [f"{row}:claude", f"{row}:codex", f"{row}:pi"],
            )
        self.assertEqual(sum(key.startswith("O03") for key in keys), 6)

    def test_a_complete_report_passes(self) -> None:
        self.assertEqual(self.errors(), [])

    def test_receiver_deliveries_must_be_measured_and_match_the_expected_count(self) -> None:
        for key, expected in (("O02:codex", 1), ("O03:pi:email", 1), ("O09:claude", 2)):
            good = {"checked": True, "terminal_deliveries": expected, "notices": 0}
            for evidence in (
                None, {}, good | {"checked": False}, good | {"checked": 1},
                good | {"terminal_deliveries": 0}, good | {"terminal_deliveries": -1},
                good | {"terminal_deliveries": True}, good | {"terminal_deliveries": float(expected)},
                good | {"notices": -1}, good | {"notices": False}, good | {"notices": 0.0},
            ):
                with self.subTest(key=key, evidence=evidence):
                    row = valid_m3_row(key)
                    row["delivery_evidence"] = evidence
                    errors = validate_m3_row(row, expected_revision="deadbeef")
                    self.assertTrue(any("delivery_evidence" in error for error in errors), errors)

    def test_frames_require_nonnegative_counts_and_a_retained_sequence(self) -> None:
        row = valid_m3_row("O03:codex:sms")
        empty = {"frames_observed": 0, "max_seq": 0, "geometry_checked": False}
        row["frame_evidence"] = empty
        self.assertEqual(validate_m3_row(row, expected_revision="deadbeef"), [])
        with self.subTest(case="O01 reads the Skill answer from the terminal"):
            reading = valid_m3_row("O01:pi")
            reading["frame_evidence"] = empty
            self.assertTrue(validate_m3_row(reading, expected_revision="deadbeef"))
        for frames in (
            {"frames_observed": -1}, {"frames_observed": 3, "geometry_checked": False},
            empty | {"frames_observed": 3}, empty | {"max_seq": 1}, empty | {"geometry_checked": True},
            empty | {"frames_observed": -1}, empty | {"max_seq": -1},
            empty | {"frames_observed": False}, empty | {"max_seq": 0.0},
            empty | {"max_seq": False}, empty | {"geometry_checked": 0},
            {"frames_observed": 3, "max_seq": 5},
        ):
            with self.subTest(frames=frames):
                row["frame_evidence"] = frames
                errors = validate_m3_row(row, expected_revision="deadbeef")
                self.assertTrue(any("frame_evidence" in error for error in errors), errors)

    def test_ownership_counters_require_exact_integers(self) -> None:
        for field in ("owners_left", "agents_left", "tuis_killed"):
            for value in (False, 0.0, -1, None, "0"):
                with self.subTest(field=field, value=value):
                    row = valid_m3_row("O01:claude")
                    row["ownership_evidence"][field] = value
                    self.assertTrue(validate_m3_row(row, expected_revision="deadbeef"))
        for value in (True, 1.0):
            with self.subTest(tuis_killed=value):
                row = valid_m3_row("O07:pi")
                row["ownership_evidence"]["tuis_killed"] = value
                self.assertTrue(validate_m3_row(row, expected_revision="deadbeef"))

    def test_each_defect_is_named(self) -> None:
        def row(rows: list[Row], key: str) -> Row:
            return next(found for found in rows if found["case_key"] == key)

        defects: dict[str, Callable[[list[Row]], None]] = {
            "missing 1 m3 case(s)": lambda rows: rows.remove(row(rows, "O10:claude")),
            "duplicate case_key: O02:codex": lambda rows: rows.append(row(rows, "O02:codex")),
            "O01:pi: revision mismatch": lambda rows: row(rows, "O01:pi").update(revision="other"),
            "O01:pi: binary_sha256 mismatch": lambda rows: row(rows, "O01:pi").update(
                binary_sha256="b" * 64
            ),
            "O05:codex: missing or out-of-order phase 'previous_reopened'": lambda rows: row(
                rows, "O05:codex"
            )["phases"].remove("previous_reopened"),
            "O09:claude: expected 2 delivered answer(s)": lambda rows: row(
                rows, "O09:claude"
            ).update(terminal_deliveries=1),
            "O07:pi: expected 1 killed TUI(s)": lambda rows: row(rows, "O07:pi")[
                "ownership_evidence"
            ].update(tuis_killed=0),
            "O04:pi: the ownership record still names an owner": lambda rows: row(
                rows, "O04:pi"
            )["ownership_evidence"].update(owners_left=1),
            "O07:codex: an agent of the case is still running": lambda rows: row(
                rows, "O07:codex"
            )["ownership_evidence"].update(agents_left=1),
            "O10:claude: the shared server did not end": lambda rows: row(rows, "O10:claude")[
                "ownership_evidence"
            ].update(server_ended=False),
            "O12:codex: missing ownership_evidence": lambda rows: row(rows, "O12:codex").pop(
                "ownership_evidence"
            )
            and None,
            "O06:claude: sanitized row must not contain personal home paths": lambda rows: row(
                rows, "O06:claude"
            ).update(reason="/Users/someone/brain"),
        }
        for expected, change in defects.items():
            with self.subTest(expected):
                found = self.errors(change)
                self.assertTrue(any(expected in error for error in found), found)


if __name__ == "__main__":
    unittest.main()
