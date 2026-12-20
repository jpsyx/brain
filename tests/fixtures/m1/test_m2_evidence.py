"""Offline mutation tests for M2 case generation and evidence validation."""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from m2_cases import REQUIRED_PHASES, expected_m2_keys
from m2_evidence import validate_suite_report


def _valid_row(case_key: str, rev: str = "deadbeef") -> dict[str, object]:
    row_id = case_key.split(":", 1)[0]
    return {
        "case_key": case_key,
        "revision": rev,
        "binary_sha256": "a" * 64,
        "elapsed_seconds": 0.42,
        "phases": list(REQUIRED_PHASES[row_id]),
        "observed_execs": [
            {
                "role": "session",
                "tool": "claude",
                "executable": "/usr/local/bin/claude",
                "realpath": "/usr/local/bin/claude",
                "version": "2.1.196",
                "identity": {"dev": 1, "ino": 2, "size": 3, "mtime_ns": 4},
            }
        ],
        "measured_session_exec_count": 1,
        "terminal_deliveries": 1,
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": True,
        "reason": "ok",
    }


class TestM2EvidenceValidator(unittest.TestCase):
    def test_valid_151_key_report_passes_and_mutations_fail_closed(self) -> None:
        keys = expected_m2_keys()
        self.assertEqual(len(keys), 151)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            # 1. Valid 151-key report passes.
            valid = root / "valid.jsonl"
            valid.write_text(
                "\n".join(json.dumps(_valid_row(k)) for k in keys) + "\n",
                encoding="utf-8",
            )
            self.assertEqual(
                validate_suite_report(valid, suite="m2", expected_revision="deadbeef"),
                [],
            )

            # 2. Empty report fails.
            empty = root / "empty.jsonl"
            empty.write_text("", encoding="utf-8")
            self.assertTrue(
                validate_suite_report(empty, suite="m2", expected_revision="deadbeef")
            )

            # 3. Omitting one case fails even if all present rows say passed.
            omitted = root / "omitted.jsonl"
            omitted.write_text(
                "\n".join(json.dumps(_valid_row(k)) for k in keys[:-1]) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(omitted, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("missing 1 m2" in e for e in errs), errs)

            # 4. Out-of-order phases fail even when all phase names exist.
            reordered_rows = [_valid_row(k) for k in keys]
            reordered_rows[0]["phases"] = list(reversed(reordered_rows[0]["phases"]))  # type: ignore[arg-type]
            reordered = root / "reordered.jsonl"
            reordered.write_text(
                "\n".join(json.dumps(r) for r in reordered_rows) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(reordered, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("out-of-order" in e for e in errs), errs)

            # 5. Wrong revision fails.
            errs = validate_suite_report(valid, suite="m2", expected_revision="cafebabe")
            self.assertTrue(any("revision mismatch" in e for e in errs), errs)

            # 6. Duplicate JSON object key fails.
            dup_key = root / "dup_key.jsonl"
            dup_key.write_text('{"case_key": "P01:a", "case_key": "P01:b"}\n', encoding="utf-8")
            errs = validate_suite_report(dup_key, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("duplicate JSON object key" in e for e in errs), errs)

            # 7. Duplicate healthy terminal deliveries fail.
            dup_deliv = [_valid_row(k) for k in keys]
            dup_deliv[0]["terminal_deliveries"] = 2
            dup_deliv_path = root / "dup_deliv.jsonl"
            dup_deliv_path.write_text(
                "\n".join(json.dumps(r) for r in dup_deliv) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                dup_deliv_path, suite="m2", expected_revision="deadbeef"
            )
            self.assertTrue(any("duplicate healthy terminal" in e for e in errs), errs)


if __name__ == "__main__":
    unittest.main()
