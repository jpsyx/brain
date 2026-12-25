"""Offline tests for the test-lease build: which cases use it, and the proof."""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from evidence import expected_case_keys  # noqa: E402
from lease_build import (  # noqa: E402
    CANARIES,
    COMPONENT,
    MARKER,
    Builds,
    check_build,
    uses_test_leases,
)
from m2_cases import expected_m2_keys  # noqa: E402
from m2_evidence import validate_suite_report  # noqa: E402
from m2_evidence_fixtures import VALID_SHA256, valid_m2_row  # noqa: E402

SHIPPED = "a" * 64
LEASED = "b" * 64


class LeaseCaseTests(unittest.TestCase):
    def test_only_cases_that_wait_for_a_lease_use_the_lease_build(self) -> None:
        keys = expected_case_keys() + expected_m2_keys()
        leased = {key for key in keys if uses_test_leases(key)}
        self.assertEqual({key.split(":")[0] for key in leased}, {"A03", "P13", "P15"})
        self.assertFalse(any("fresh-followup" in key for key in leased))
        self.assertTrue(all(key.endswith("-recovery") for key in leased if key[:3] == "P15"))

    def test_the_canaries_are_real_cases_that_keep_the_shipped_leases(self) -> None:
        self.assertEqual(
            {key.rsplit(":", 1)[-1] for key in CANARIES},
            {"interrupted-recovery", "pre-accept-retry"},
        )
        for key in CANARIES:
            self.assertIn(key, expected_case_keys())
            self.assertFalse(uses_test_leases(key))


class BuildsTests(unittest.TestCase):
    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.shipped = pathlib.Path(scratch.name) / "brain"
        self.shipped.write_bytes(b"\x00shipped\x00")
        self.leased = pathlib.Path(scratch.name) / "lease-brain"
        self.leased.write_bytes(b"\x00" + MARKER + b"\x00")

    def test_each_case_gets_its_build_and_digest(self) -> None:
        builds = Builds.verified(self.shipped, self.leased)
        self.assertEqual(builds.for_case("P13:pi:sms").path, self.leased)
        self.assertEqual(builds.for_case("P01:pi:tasks:left").path, self.shipped)
        self.assertEqual(builds.for_case(CANARIES[0]).path, self.shipped)
        digests = {builds.for_case(key).sha256 for key in ("P13:pi:sms", "P03:pi")}
        self.assertEqual(len(digests), 2)

    def test_without_a_lease_build_every_case_uses_the_shipped_one(self) -> None:
        builds = Builds.verified(self.shipped, None)
        self.assertEqual(builds.for_case("P13:pi:sms").path, self.shipped)

    def test_swapped_or_wrong_builds_are_refused(self) -> None:
        with self.assertRaisesRegex(ValueError, "--brain is a test-lease build"):
            Builds.verified(self.leased, None)
        with self.assertRaisesRegex(ValueError, "--lease-brain is not a test-lease build"):
            Builds.verified(self.shipped, self.shipped)

    def test_the_row_says_which_build_ran(self) -> None:
        builds = Builds.verified(self.shipped, self.leased)
        leased = builds.for_case("P13:pi:sms").label({"simulated_components": ["model"]})
        shipped = builds.for_case("P03:pi").label({"simulated_components": ["model"]})
        self.assertEqual(leased["simulated_components"], ["model", COMPONENT])
        self.assertEqual(shipped["simulated_components"], ["model"])


class CheckBuildTests(unittest.TestCase):
    def check(self, key: str, sha: str, components: list[str], leased: str | None = LEASED):
        row = {"binary_sha256": sha, "simulated_components": components}
        return check_build(row, key, SHIPPED, leased)

    def test_rows_from_the_right_build_pass(self) -> None:
        self.assertEqual(self.check("P13:pi:sms", LEASED, [COMPONENT]), [])
        self.assertEqual(self.check("P03:pi", SHIPPED, ["model"]), [])
        self.assertEqual(self.check("P13:pi:sms", SHIPPED, ["model"], leased=None), [])

    def test_rows_from_the_wrong_build_fail(self) -> None:
        for key, sha, components in (
            ("P13:pi:sms", SHIPPED, ["model"]),
            ("P03:pi", LEASED, [COMPONENT]),
            (CANARIES[0], LEASED, [COMPONENT]),
        ):
            with self.subTest(key=key):
                self.assertIn("binary_sha256 mismatch", self.check(key, sha, components)[0])

    def test_a_row_must_declare_the_build_it_ran(self) -> None:
        for key, sha, components in (
            ("P13:pi:sms", LEASED, ["model"]),
            ("P03:pi", SHIPPED, [COMPONENT]),
        ):
            with self.subTest(key=key):
                self.assertIn(COMPONENT, self.check(key, sha, components)[0])

    def test_a_missing_or_malformed_digest_fails_without_an_expectation(self) -> None:
        for sha in (None, "", "A" * 64, "a" * 63):
            row = {"binary_sha256": sha, "simulated_components": []}
            self.assertIn("64-hex", check_build(row, "P03:pi", None, None)[0])


class SuiteReportTests(unittest.TestCase):
    def test_a_report_is_checked_against_both_builds(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            report = pathlib.Path(scratch) / "m2.jsonl"
            rows = [valid_m2_row(key) for key in expected_m2_keys()]
            for row in rows:
                if uses_test_leases(row["case_key"]):
                    row["binary_sha256"] = LEASED
                    row["simulated_components"] = [*row["simulated_components"], COMPONENT]
            report.write_text("".join(json.dumps(row) + "\n" for row in rows))

            def errors(lease_sha: str | None) -> list[str]:
                return validate_suite_report(
                    report,
                    suite="m2",
                    expected_revision="deadbeef",
                    expected_binary_sha256=VALID_SHA256,
                    expected_lease_sha256=lease_sha,
                )

            self.assertEqual(errors(LEASED), [])
            self.assertTrue(all("binary_sha256 mismatch" in error for error in errors(None)))
            self.assertTrue(errors(None))


if __name__ == "__main__":
    unittest.main()
