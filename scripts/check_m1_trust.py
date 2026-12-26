#!/usr/bin/env python3
"""Entry point for M1 prompt-free trust fixtures and public matrix."""
from __future__ import annotations

import argparse
import json
import pathlib
import sys
import unittest

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "m1"
if str(FIXTURE_DIR) not in sys.path:
    sys.path.insert(0, str(FIXTURE_DIR))

from evidence import (  # noqa: E402
    ALL_ROWS,
    validate_matrix_coverage,
    write_sanitized_jsonl,
)
from matrix import run_matrix  # noqa: E402
from runner import ScopedSupportedDir  # noqa: E402


def _run_fixture_tests() -> int:
    suite = unittest.defaultTestLoader.discover(str(FIXTURE_DIR))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run M1 hermetic PTY/model fixture checks and public matrix.",
    )
    parser.add_argument("--selftest", action="store_true", help="Run offline fixture unit tests.")
    parser.add_argument("--brain", type=pathlib.Path, help="Path to the release `brain` executable.")
    parser.add_argument(
        "--lease-brain",
        type=pathlib.Path,
        help="Path to a `test-leases` build for the cases that wait for a recovery lease "
        "(docs/testing.md); without it they run on --brain with the real leases.",
    )
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--matrix", choices=("all",), help="Run all M1 acceptance rows (A01-A04, A06-A10).")
    selection.add_argument("--row", choices=ALL_ROWS, help="Run a single M1 acceptance row (e.g. A02).")
    selection.add_argument("--cases", help="Run comma-separated M1 case keys (e.g. A02:pi,A09:claude).")
    parser.add_argument(
        "--supported-dir",
        type=pathlib.Path,
        help="Optional directory of supported Claude (2.1.345 or later) and Codex (0.178.0 or later) binaries scoped to child PATH.",
    )
    parser.add_argument("--results", type=pathlib.Path, help="Exclusive 0600 JSONL output path outside the repo.")
    args = parser.parse_args(argv)

    if args.selftest:
        return _run_fixture_tests()

    cases = None
    if args.cases is not None:
        cases = tuple(dict.fromkeys(c.strip() for c in args.cases.split(",") if c.strip()))
        if not cases:
            parser.error("--cases names no case")
    if args.matrix == "all" or args.row is not None or cases:
        if args.brain is None:
            sys.stderr.write("error: --brain <path> is required with --matrix, --row or --cases\n")
            return 2
        requested = (args.row,) if args.row is not None else ALL_ROWS
        if args.supported_dir is not None:
            with ScopedSupportedDir(args.supported_dir):
                rows = run_matrix(args.brain, REPO_ROOT, requested, cases, args.lease_brain)
        else:
            rows = run_matrix(args.brain, REPO_ROOT, requested, cases, args.lease_brain)
        errors = validate_matrix_coverage(rows, requested, cases)
        if args.results is not None:
            write_sanitized_jsonl(args.results, rows)
        if errors:
            for err in errors:
                sys.stderr.write(f"MATRIX_ERROR: {err}\n")
            return 1
        failed = [row["case_id"] for row in rows if not row["passed"]]
        if failed:
            sys.stderr.write(f"MATRIX_FAILED: {failed}\n")
            return 1
        sys.stdout.write(f"M1 matrix passed ({len(rows)} cases)\n")
        return 0

    parser.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
