#!/usr/bin/env python3
"""Runs the live-ownership cases on a real Brain, or validates their report."""
from __future__ import annotations

import argparse
import pathlib
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO_ROOT / "tests" / "fixtures" / "m1"))

from m2_evidence import load_strict_jsonl
from m3_evidence import validate_m3_report
from m3_matrix import run_m3_matrix
from schedule import describe_flakes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--validate", type=pathlib.Path, help="Check an existing report")
    parser.add_argument("--revision", help="The commit that report must name")
    parser.add_argument("--binary-sha256", help="The release binary that report must name")
    parser.add_argument("--brain", type=pathlib.Path, help="The release binary to test")
    parser.add_argument("--older-brain", type=pathlib.Path, help="A Brain 0.124.0 binary, for O12")
    parser.add_argument("--supported-dir", type=pathlib.Path, help="A folder with claude and codex")
    parser.add_argument("--results", type=pathlib.Path, help="Where to write the report. It must not exist.")
    chosen = parser.add_mutually_exclusive_group()
    chosen.add_argument("--row", help="One row, such as O05")
    chosen.add_argument("--cases", help="Case keys separated by commas, such as O05:codex")
    chosen.add_argument("--matrix", choices=("all",), help="All 29 cases")
    options = parser.parse_args(argv)

    if options.validate:
        if not options.revision or not options.binary_sha256:
            parser.error("--validate needs --revision and --binary-sha256")
        errors = validate_m3_report(
            options.validate,
            expected_revision=options.revision,
            expected_binary_sha256=options.binary_sha256,
        )
        for error in errors:
            print(f"FAIL: {error}", file=sys.stderr)
        if errors:
            return 1
        print(f"OK: M3 evidence validated ({options.validate})")
        for line in describe_flakes(load_strict_jsonl(options.validate)):
            print(f"FLAKE: {line}")
        return 0

    if not (options.brain and options.older_brain and options.supported_dir and options.results):
        parser.error("a run needs --brain, --older-brain, --supported-dir and --results")
    if not (options.row or options.cases or options.matrix):
        parser.error("choose --row, --cases or --matrix all")
    passed, failed = run_m3_matrix(
        brain=options.brain,
        older_brain=options.older_brain,
        supported_dir=options.supported_dir,
        results=options.results,
        repo_root=REPO_ROOT,
        row=options.row,
        cases=options.cases.split(",") if options.cases else None,
    )
    print(f"M3 run complete: passed={passed} failed={failed} results={options.results}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
