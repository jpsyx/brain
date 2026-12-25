"""Offline tests for the live-matrix scheduler: progress, reruns, and crashes."""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import m2_matrix  # noqa: E402
import matrix  # noqa: E402
from evidence import (  # noqa: E402
    REQUIRED_ROW_FIELDS,
    has_disallowed_personal_home_path,
    validate_matrix_coverage,
    validate_row,
)
from lease_build import COMPONENT  # noqa: E402
from lease_build_fixtures import write_brain  # noqa: E402
from m1_evidence import validate_m1_row  # noqa: E402
from m2_evidence import validate_m2_row  # noqa: E402
from runner import ScopedSupportedDir, current_supported_dir  # noqa: E402
from schedule import (  # noqa: E402
    RERUN_LIMIT,
    RERUNS,
    Batch,
    check_flake_record,
    describe_flakes,
    run_cases,
)


class FakeCases:
    """Cases whose successive outcomes are scripted; unscripted runs pass."""

    def __init__(self, **outcomes: list[bool]) -> None:
        self.outcomes = {key: list(value) for key, value in outcomes.items()}
        self.calls: list[str] = []
        self.most_at_once = 0
        self._running = 0
        self._lock = threading.Lock()

    def run(self, key: str) -> dict[str, object]:
        with self._lock:
            self.calls.append(key)
            attempt = self.calls.count(key)
            script = self.outcomes.get(key, [])
            passed = script.pop(0) if script else True
            self._running += 1
            self.most_at_once = max(self.most_at_once, self._running)
        time.sleep(0.01)
        with self._lock:
            self._running -= 1
        return {
            "case_key": key,
            "passed": passed,
            "reason": "ok" if passed else f"broke on run {attempt}",
        }


def run(cases: FakeCases, *batches: Batch) -> tuple[dict[str, dict], list[str]]:
    lines: list[str] = []
    results = run_cases(batches, cases.run, report=lines.append)
    return results, lines


class RunCasesTests(unittest.TestCase):
    def test_a_finished_case_is_reported_while_others_still_run(self) -> None:
        reported = threading.Event()

        def run_one(key: str) -> dict[str, object]:
            passed = key == "quick" or reported.wait(10)
            return {"case_key": key, "passed": passed, "reason": "no line for the quick case"}

        results = run_cases(
            [Batch(("slow", "quick"), 2)], run_one, report=lambda _line: reported.set()
        )
        self.assertTrue(results["slow"]["passed"])

    def test_a_batch_runs_no_more_cases_at_once_than_its_workers(self) -> None:
        for workers in (1, 3):
            with self.subTest(workers=workers):
                cases = FakeCases()
                run(cases, Batch(tuple("abcdefghi"), workers))
                self.assertLessEqual(cases.most_at_once, workers)

    def test_an_interrupt_drops_the_queued_cases(self) -> None:
        cases = FakeCases()

        def interrupt(_line: str) -> None:
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            run_cases([Batch(tuple("abcdefghi"), 1)], cases.run, report=interrupt)
        self.assertLess(len(cases.calls), 5)

    def test_every_case_runs_once_and_is_counted(self) -> None:
        cases = FakeCases()
        results, lines = run(cases, Batch(("a", "b"), 1), Batch(("c",), 4))
        self.assertEqual(sorted(cases.calls), ["a", "b", "c"])
        self.assertTrue(all(row["passed"] for row in results.values()))
        self.assertRegex(lines[0], r"^\[1/3\] PASS a \d+\.\d s$")
        self.assertRegex(lines[2], r"^\[3/3\] PASS c \d+\.\d s$")
        self.assertEqual(len(lines), 3)

    def test_a_case_that_then_passes_three_times_is_recorded_as_flaked(self) -> None:
        cases = FakeCases(b=[False, True, True, True])
        results, lines = run(cases, Batch(("a", "b"), 2))
        self.assertEqual(cases.calls.count("b"), 1 + RERUNS)
        self.assertTrue(results["b"]["passed"])
        self.assertEqual(
            results["b"]["flaked"],
            {"first_reason": "broke on run 1", "consecutive_passes": RERUNS},
        )
        self.assertNotIn("flaked", results["a"])
        self.assertIn("FAIL b", "\n".join(lines))
        self.assertIn("broke on run 1", "\n".join(lines))

    def test_reruns_are_alone_and_after_everything_else(self) -> None:
        cases = FakeCases(a=[False], c=[False])
        run(cases, Batch(("a", "b"), 1), Batch(("c", "d"), 1))
        self.assertEqual(sorted(cases.calls[:4]), ["a", "b", "c", "d"])
        self.assertEqual(cases.calls[4:], ["a"] * RERUNS + ["c"] * RERUNS)
        self.assertEqual(cases.most_at_once, 1)

    def test_one_failure_during_the_reruns_fails_the_case(self) -> None:
        cases = FakeCases(a=[False, True, False])
        results, _ = run(cases, Batch(("a",), 1))
        self.assertEqual(cases.calls, ["a"] * 3)
        self.assertFalse(results["a"]["passed"])
        self.assertEqual(results["a"]["reason"], "broke on run 3")

    def test_many_failures_are_a_real_problem_and_are_not_rerun(self) -> None:
        keys = tuple(f"k{n}" for n in range(RERUN_LIMIT + 1))
        cases = FakeCases(**{key: [False] for key in keys})
        results, lines = run(cases, Batch(keys, 1))
        self.assertEqual(len(cases.calls), len(keys))
        self.assertFalse(any(row["passed"] for row in results.values()))
        self.assertIn("not rerunning", lines[-1])

    def test_a_flake_record_holds_no_home_path(self) -> None:
        crashes = iter([FileNotFoundError(2, "missing", "/Users/someone/brain")])

        def crash_once(key: str) -> dict[str, object]:
            for error in crashes:
                raise error
            return {"case_key": key, "passed": True, "reason": "ok"}

        row = run_cases([Batch(("a",), 1)], crash_once, report=lambda _line: None)["a"]
        self.assertIn("'~/brain'", row["flaked"]["first_reason"])
        self.assertFalse(has_disallowed_personal_home_path(row))

    def test_a_failure_is_reported_with_its_reason(self) -> None:
        keys = tuple(f"k{n}" for n in range(RERUN_LIMIT + 1))
        _, lines = run(FakeCases(**{key: [False] for key in keys}), Batch(keys, 1))
        self.assertRegex(lines[0], r"^\[1/6\] FAIL k0 \d+\.\d s: broke on run 1$")

    def test_a_crashing_case_fails_alone(self) -> None:
        def crash(key: str) -> dict[str, object]:
            if key == "a":
                raise RuntimeError("no terminal")
            return {"case_key": key, "passed": True, "reason": "ok"}

        results = run_cases([Batch(("a", "b"), 1)], crash, report=lambda _line: None)
        self.assertTrue(results["b"]["passed"])
        self.assertFalse(results["a"]["passed"])
        self.assertEqual((results["a"]["case_key"], results["a"]["case_id"]), ("a", "a"))
        self.assertEqual(results["a"]["reason"], "handler_error:RuntimeError:no terminal")


class FlakeRecordTests(unittest.TestCase):
    def test_a_row_without_a_flake_or_with_a_complete_one_is_fine(self) -> None:
        self.assertEqual(check_flake_record({}, "a"), [])
        good = {"flaked": {"first_reason": "timeout", "consecutive_passes": RERUNS}}
        self.assertEqual(check_flake_record(good, "a"), [])

    def test_an_incomplete_flake_record_is_an_error(self) -> None:
        for bad in (
            True,
            {},
            {"first_reason": " ", "consecutive_passes": RERUNS},
            {"first_reason": "timeout", "consecutive_passes": RERUNS - 1},
            {"first_reason": "timeout", "consecutive_passes": True},
        ):
            with self.subTest(bad=bad):
                self.assertEqual(len(check_flake_record({"flaked": bad}, "a")), 1)

    def test_flakes_are_named_with_their_first_reason(self) -> None:
        flaked = {"first_reason": "timeout", "consecutive_passes": RERUNS}
        rows = [{"case_key": "a"}, {"case_key": "b", "flaked": flaked}]
        self.assertEqual(describe_flakes(rows[:1]), [])
        self.assertEqual(
            describe_flakes(rows), [f"b flaked (timeout), then passed {RERUNS} times alone"]
        )

    def test_every_validator_checks_the_flake_record(self) -> None:
        row = {"case_id": "A02:pi", "case_key": "A02:pi", "flaked": True}
        complete = dict.fromkeys(REQUIRED_ROW_FIELDS, {})
        complete |= {"real_components": [], "simulated_components": [], "passed": False}
        found = {
            "m1 report": validate_m1_row(row, expected_revision="r"),
            "m2 report": validate_m2_row(row, expected_revision="r"),
            "m1 run": validate_row(complete | row),
        }
        for name, errors in found.items():
            with self.subTest(validator=name):
                self.assertTrue(any("consecutive passes" in error for error in errors), errors)


class RunnerWiringTests(unittest.TestCase):
    """Both matrices drive the scheduler: reruns, lease builds and named cases."""

    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.dir = pathlib.Path(scratch.name)
        self.brain = write_brain(self.dir / "brain")
        quiet = mock.patch("sys.stderr")
        quiet.start()
        self.addCleanup(quiet.stop)

    def test_the_m2_matrix_reruns_a_flaky_case(self) -> None:
        cases = FakeCases(**{"P03:pi": [False]})
        handlers = {"P03": lambda key, *_: cases.run(key)}
        results = self.dir / "m2.jsonl"
        with mock.patch.object(m2_matrix, "_HANDLERS", handlers):
            counts = m2_matrix.run_m2_matrix(
                brain_bin=self.brain, supported_dir=self.dir, results_path=results, row="P03"
            )
        rows = [json.loads(line) for line in results.read_text().splitlines()]
        self.assertEqual(counts, (3, 0))
        self.assertEqual([row["case_key"] for row in rows if "flaked" in row], ["P03:pi"])

    def test_the_m1_matrix_reruns_a_flaky_case(self) -> None:
        cases = FakeCases(**{"A02:pi": [False]})
        with (
            mock.patch.object(matrix, "probe_installed_versions"),
            mock.patch.object(matrix, "_execute_case", lambda _b, _r, _v, key: cases.run(key)),
            mock.patch.object(matrix, "_attach_per_case_provenance", lambda row, **_: row),
        ):
            rows = matrix.run_matrix(self.brain, matrix_repo_root(), ("A02",))
        self.assertEqual([row["case_key"] for row in rows], ["A02:claude", "A02:codex", "A02:pi"])
        self.assertEqual([row["case_key"] for row in rows if "flaked" in row], ["A02:pi"])

    def test_both_matrices_run_lease_cases_on_the_lease_build(self) -> None:
        leased = write_brain(self.dir / "lease-brain", leased=True)
        used: dict[str, pathlib.Path] = {}

        def run_case(key: str, brain: pathlib.Path) -> dict[str, object]:
            used[key] = brain
            return {"case_key": key, "passed": True, "simulated_components": []}

        m1_cases = ("A02:pi", "A03:pi:email:forced-failure")
        with (
            mock.patch.object(matrix, "probe_installed_versions"),
            mock.patch.object(matrix, "_execute_case", lambda brain, _r, _v, key: run_case(key, brain)),
            mock.patch.object(matrix, "_attach_per_case_provenance", lambda row, **_: row),
        ):
            rows = matrix.run_matrix(
                self.brain, matrix_repo_root(), cases=m1_cases, lease_brain=leased
            )
        results = self.dir / "m2.jsonl"
        handlers = dict.fromkeys(("P03", "P13"), lambda key, brain, *_: run_case(key, brain))
        with mock.patch.object(m2_matrix, "_HANDLERS", handlers):
            m2_matrix.run_m2_matrix(
                brain_bin=self.brain,
                supported_dir=self.dir,
                results_path=results,
                cases=("P03:pi", "P13:pi:sms"),
                lease_brain=leased,
            )
        rows += [json.loads(line) for line in results.read_text().splitlines()]
        lease_keys = {"A03:pi:email:forced-failure", "P13:pi:sms"}
        self.assertEqual({key for key, path in used.items() if path.name == "lease-brain"}, lease_keys)
        self.assertEqual(
            {row["case_key"] for row in rows if COMPONENT in row["simulated_components"]}, lease_keys
        )

    def test_every_m1_case_sees_the_supported_tools_directory(self) -> None:
        seen: dict[str, pathlib.Path | None] = {}

        def run_case(key: str) -> dict[str, object]:
            seen[key] = current_supported_dir()
            return {"case_key": key, "passed": True}

        m1_cases = ("A02:pi", "A01:pi:restart-palette", "A03:pi:email:forced-failure")
        with (
            ScopedSupportedDir(self.dir),
            mock.patch.object(matrix, "probe_installed_versions"),
            mock.patch.object(matrix, "_execute_case", lambda _b, _r, _v, key: run_case(key)),
            mock.patch.object(matrix, "_attach_per_case_provenance", lambda row, **_: row),
        ):
            matrix.run_matrix(self.brain, matrix_repo_root(), cases=m1_cases)
        self.assertEqual(seen, dict.fromkeys(m1_cases, self.dir))

    def test_the_m1_matrix_can_run_named_cases_only(self) -> None:
        cases = FakeCases()
        with (
            mock.patch.object(matrix, "probe_installed_versions"),
            mock.patch.object(matrix, "_execute_case", lambda _b, _r, _v, key: cases.run(key)),
            mock.patch.object(matrix, "_attach_per_case_provenance", lambda row, **_: row),
        ):
            matrix.run_matrix(self.brain, matrix_repo_root(), cases=("A02:pi", "A09:claude"))
            with self.assertRaisesRegex(ValueError, "A02:nobody"):
                matrix.run_matrix(self.brain, matrix_repo_root(), cases=("A02:nobody",))
        self.assertEqual(sorted(cases.calls), ["A02:pi", "A09:claude"])

    def test_named_cases_are_the_expected_coverage_of_their_run(self) -> None:
        missing = validate_matrix_coverage([], cases=("A02:pi",))
        self.assertEqual(missing, ["missing expected cases: ['A02:pi']"])


def matrix_repo_root() -> pathlib.Path:
    return pathlib.Path(__file__).resolve().parents[3]


if __name__ == "__main__":
    unittest.main()
