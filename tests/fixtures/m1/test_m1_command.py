"""Offline tests for the `scripts/check_m1_trust.py` command line."""
from __future__ import annotations

import contextlib
import io
import pathlib
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[3] / "scripts"))

import check_m1_trust  # noqa: E402


class M1CommandTests(unittest.TestCase):
    def requested(self, *args: str) -> list[tuple[object, object]]:
        """The rows and cases each matrix run got, for a command that is accepted."""
        runs: list[tuple[object, object]] = []

        def run_matrix(_brain, _root, rows, cases, _lease_brain) -> list[dict[str, object]]:
            runs.append((rows, cases))
            return []

        with (
            mock.patch.object(check_m1_trust, "run_matrix", run_matrix),
            mock.patch.object(check_m1_trust, "validate_matrix_coverage", lambda *_: []),
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            check_m1_trust.main(["--brain", "brain", *args])
        return runs

    def test_each_selection_runs_what_it_names(self) -> None:
        self.assertEqual(self.requested("--matrix", "all"), [(check_m1_trust.ALL_ROWS, None)])
        self.assertEqual(self.requested("--row", "A02"), [(("A02",), None)])
        self.assertEqual(
            self.requested("--cases", "A02:pi, A09:claude,A02:pi")[0][1], ("A02:pi", "A09:claude")
        )

    def test_selections_that_conflict_or_name_nothing_are_refused(self) -> None:
        for args in (
            ("--matrix", "all", "--row", "A02"),
            ("--matrix", "all", "--cases", "A02:pi"),
            ("--row", "A02", "--cases", "A09:claude"),
            ("--cases", ","),
            ("--cases", ""),
        ):
            with self.subTest(args=args), self.assertRaises(SystemExit) as refused:
                self.requested(*args)
            self.assertEqual(refused.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
