#!/usr/bin/env python3
"""M2 public PTY acceptance runner and independent evidence validator."""
from __future__ import annotations

import argparse
import pathlib
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURES = REPO_ROOT / "tests" / "fixtures" / "m1"
if str(FIXTURES) not in sys.path:
    sys.path.insert(0, str(FIXTURES))

from m2_evidence import load_strict_jsonl, validate_suite_report
from m2_matrix import run_m2_matrix
from schedule import describe_flakes

# Register scenario handlers when available.
for _mod in ("m2_driver", "m2_receiver"):
    try:
        __import__(_mod)
    except ImportError:
        pass


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="M2 Brain PTY acceptance and validation")
    parser.add_argument("--validate", type=pathlib.Path, help="Validate an existing JSONL report")
    parser.add_argument("--suite", choices=("m1", "m2"), help="Suite to validate (m1 or m2)")
    parser.add_argument("--revision", help="Expected Git revision SHA for --validate")
    parser.add_argument(
        "--binary-sha256",
        help="Expected 64-hex release binary SHA-256 (required with --validate)",
    )

    parser.add_argument(
        "--lease-binary-sha256",
        help="Expected SHA-256 of the `test-leases` build, when the validated run used one",
    )

    parser.add_argument("--brain", type=pathlib.Path, help="Path to release brain binary")
    parser.add_argument(
        "--lease-brain",
        type=pathlib.Path,
        help="Path to a `test-leases` build for the cases that wait for a recovery lease "
        "(docs/testing.md); without it they run on --brain with the real leases.",
    )
    parser.add_argument(
        "--supported-dir",
        type=pathlib.Path,
        help="Combined directory of supported Claude (2.1.345 or later) and Codex (0.178.0 or later) binaries",
    )
    parser.add_argument("--results", type=pathlib.Path, help="Exclusive output JSONL path")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--row", help="Run one M2 row (e.g. P01)")
    group.add_argument("--cases", help="Run comma-separated M2 case keys (preflight subset)")
    group.add_argument("--matrix", choices=("all",), help="Run full 88-key M2 matrix")

    args = parser.parse_args(argv)

    if args.validate is not None:
        if not args.suite or not args.revision or not args.binary_sha256:
            parser.error("--validate requires --suite (m1|m2), --revision <sha>, and --binary-sha256 <hex>")
        errors = validate_suite_report(
            args.validate,
            suite=args.suite,
            expected_revision=args.revision,
            expected_binary_sha256=args.binary_sha256,
            expected_lease_sha256=args.lease_binary_sha256,
        )
        if errors:
            for err in errors:
                print(f"FAIL: {err}", file=sys.stderr)
            return 1
        print(f"OK: {args.suite} evidence validated ({args.validate})")
        for line in describe_flakes(load_strict_jsonl(args.validate)):
            print(f"FLAKE: {line}")
        return 0

    if not args.brain or not args.supported_dir or not args.results:
        parser.error("run mode requires --brain, --supported-dir, and --results")
    if not args.row and not args.cases and not args.matrix:
        parser.error("run mode requires either --row Pnn, --cases k1,k2, or --matrix all")

    case_list = [c.strip() for c in args.cases.split(",") if c.strip()] if args.cases else None
    passed, failed = run_m2_matrix(
        brain_bin=args.brain,
        supported_dir=args.supported_dir,
        results_path=args.results,
        row=args.row,
        cases=case_list,
        repo_root=REPO_ROOT,
        lease_brain=args.lease_brain,
    )
    print(f"M2 run complete: passed={passed} failed={failed} results={args.results}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
