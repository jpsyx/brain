#!/usr/bin/env python3
"""Entry point for M1 prompt-free trust fixtures and native controls."""
from __future__ import annotations

import argparse
import pathlib
import sys
import unittest

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "m1"


def _run_fixture_tests() -> int:
    suite = unittest.defaultTestLoader.discover(str(FIXTURE_DIR))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run M1 hermetic PTY/model fixture checks and native controls.",
    )
    parser.add_argument(
        "--selftest",
        action="store_true",
        help="Run the hermetic PTY and loopback model fixture self-tests.",
    )
    args = parser.parse_args(argv)
    if args.selftest:
        return _run_fixture_tests()
    parser.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
