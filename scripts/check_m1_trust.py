#!/usr/bin/env python3
"""Entry point for M1 prompt-free trust fixtures, native controls, and public matrix."""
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
from opencode_native import run_opencode_native_controls  # noqa: E402
from runner import ScopedSupportedDir  # noqa: E402


def _run_fixture_tests() -> int:
    suite = unittest.defaultTestLoader.discover(str(FIXTURE_DIR))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def _verify_positive_assertions(report: dict[str, object]) -> int:
    full = report["full_resume"]
    mini = report["mini_resume"]
    assert isinstance(full, dict) and isinstance(mini, dict)
    failures: list[str] = []
    if full["new_requests"] != 1:
        failures.append(
            f"full_resume positive assertion failed: expected new_requests == 1, observed {full['new_requests']}"
        )
    if not mini["accepted_before_stop"]:
        failures.append(
            "mini_resume positive assertion failed: expected accepted_before_stop == True, "
            f"observed {mini['accepted_before_stop']} (revision={mini['observation_revision']}, "
            f"phase={mini['observation_phase']})"
        )
    if failures:
        for line in failures:
            sys.stderr.write(f"RED: {line}\n")
        return 1
    return 0


def _verify_characterized_controls(report: dict[str, object]) -> int:
    fresh = report["fresh"]
    full = report["full_resume"]
    mini = report["mini_resume"]
    cold_warm = report["cold_warm"]
    assert isinstance(fresh, dict) and isinstance(full, dict)
    assert isinstance(mini, dict) and isinstance(cold_warm, dict)

    checks = [
        ("opencode_version == 1.19.5", report.get("opencode_version") == "1.19.5"),
        ("outbound_denied_preflight", bool(report.get("outbound_denied"))),
        ("fresh.new_requests == 1", fresh["new_requests"] == 1),
        ("fresh.response_published", bool(fresh["response_published"])),
        ("fresh.accepted_before_stop", bool(fresh["accepted_before_stop"])),
        ("fresh.no_trust_banner", not fresh["trust_banner"]),
        ("fresh.session_id_recorded", bool(fresh["session_id_recorded"])),
        ("full_resume.new_requests == 0 (characterized failure)", full["new_requests"] == 0),
        ("full_resume.history_loaded", bool(full["history_loaded"])),
        ("full_resume.no_trust_banner", not full["trust_banner"]),
        ("mini_resume.new_requests == 1", mini["new_requests"] == 1),
        ("mini_resume.response_published", bool(mini["response_published"])),
        ("cold_warm.pure_discovery.ok", cold_warm["pure_discovery"]["exit_code"] == 0 and cold_warm["pure_discovery"]["json_list"]),
        ("cold_warm.pure_discovery.zero_registry_requests", cold_warm["pure_discovery"]["registry_requests"] == 0),
        ("cold_warm.hanging_registry.timed_out", bool(cold_warm["cold_hanging_registry"]["timed_out"])),
        ("cold_warm.hanging_registry.no_trust_banner", not cold_warm["cold_hanging_registry"]["trust_banner"]),
        ("cold_warm.hanging_registry.plugin_request_seen", cold_warm["cold_hanging_registry"]["plugin_package_requests"] >= 1),
        ("cold_warm.fast_404.ok", cold_warm["cold_fast_404"]["exit_code"] == 0 and not cold_warm["cold_fast_404"]["timed_out"]),
        ("cold_warm.fast_404.plugin_loaded", bool(cold_warm["cold_fast_404"]["plugin_loaded"])),
        ("cold_warm.fast_404.no_trust_banner", not cold_warm["cold_fast_404"]["trust_banner"]),
        ("cold_warm.warm_retry.ok", cold_warm["warm_retry"]["exit_code"] == 0 and not cold_warm["warm_retry"]["timed_out"]),
        ("cold_warm.warm_retry.plugin_loaded", bool(cold_warm["warm_retry"]["plugin_loaded"])),
    ]
    failed = [name for name, ok in checks if not ok]
    if failed:
        for name in failed:
            sys.stderr.write(f"CONTROL_MISMATCH: {name}\n")
        return 1
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run M1 hermetic PTY/model fixture checks, native controls, and public matrix.",
    )
    parser.add_argument("--selftest", action="store_true", help="Run offline fixture unit tests.")
    parser.add_argument("--native-controls", choices=("opencode",), help="Run real-binary native controls.")
    parser.add_argument("--assert-positive", action="store_true", help="Assert positive resume contract.")
    parser.add_argument("--brain", type=pathlib.Path, help="Path to the release `brain` executable.")
    parser.add_argument("--matrix", choices=("all",), help="Run all M1 acceptance rows (A01-A10).")
    parser.add_argument("--row", choices=ALL_ROWS, help="Run a single M1 acceptance row (e.g. A02).")
    parser.add_argument(
        "--supported-dir",
        type=pathlib.Path,
        help="Optional directory of supported Claude (2.1.345) / Codex (0.178.0) binaries scoped to child PATH.",
    )
    parser.add_argument("--results", type=pathlib.Path, help="Exclusive 0600 JSONL output path outside the repo.")
    args = parser.parse_args(argv)

    if args.selftest:
        return _run_fixture_tests()

    if args.native_controls == "opencode":
        report = run_opencode_native_controls()
        if args.results is not None:
            write_sanitized_jsonl(args.results, [report])
        sys.stdout.write(json.dumps(report, indent=2, sort_keys=True) + "\n")
        if args.assert_positive:
            return _verify_positive_assertions(report)
        return _verify_characterized_controls(report)

    if args.matrix == "all" or args.row is not None:
        if args.brain is None:
            sys.stderr.write("error: --brain <path> is required with --matrix or --row\n")
            return 2
        requested = ALL_ROWS if args.matrix == "all" else (args.row,)
        if args.supported_dir is not None:
            with ScopedSupportedDir(args.supported_dir):
                rows = run_matrix(args.brain, REPO_ROOT, requested)
        else:
            rows = run_matrix(args.brain, REPO_ROOT, requested)
        errors = validate_matrix_coverage(rows, requested)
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
