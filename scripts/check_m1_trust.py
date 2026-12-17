#!/usr/bin/env python3
"""Entry point for M1 prompt-free trust fixtures and native controls."""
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

from opencode_native import run_opencode_native_controls  # noqa: E402


def _run_fixture_tests() -> int:
    suite = unittest.defaultTestLoader.discover(str(FIXTURE_DIR))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def _verify_positive_assertions(report: dict[str, object]) -> int:
    """Assert the positive product contract (expected RED on unpatched OpenCode 1.19.5)."""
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
    """Exit zero only for the working positive control and both characterized failures."""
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
        ("mini_resume.not_accepted_before_stop (characterized failure)", not mini["accepted_before_stop"]),
        ("mini_resume.observation_revision == 1", mini["observation_revision"] == 1),
        ("mini_resume.observation_phase == completed", mini["observation_phase"] == "completed"),
        ("mini_resume.marker_before_session_updated", bool(mini["marker_before_session_updated"])),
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
        description="Run M1 hermetic PTY/model fixture checks and native controls.",
    )
    parser.add_argument(
        "--selftest",
        action="store_true",
        help="Run the hermetic PTY and loopback model fixture self-tests.",
    )
    parser.add_argument(
        "--native-controls",
        choices=("opencode",),
        help="Run real-binary native controls against isolated fixtures.",
    )
    parser.add_argument(
        "--assert-positive",
        action="store_true",
        help="Assert positive resume expectations (expected RED on unpatched OpenCode 1.19.5).",
    )
    args = parser.parse_args(argv)
    if args.selftest:
        return _run_fixture_tests()
    if args.native_controls == "opencode":
        report = run_opencode_native_controls()
        sys.stdout.write(json.dumps(report, indent=2, sort_keys=True) + "\n")
        if args.assert_positive:
            return _verify_positive_assertions(report)
        return _verify_characterized_controls(report)
    parser.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
