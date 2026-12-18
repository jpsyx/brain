"""M1 public Brain acceptance matrix runner (A01-A10) with measured real/simulated evidence."""
from __future__ import annotations

import pathlib
import subprocess
import time
from typing import Any

from evidence import ALL_ROWS, FRONTENDS, expected_case_keys
from runner import (
    run_a03_receiver_delivery,
    run_a05_opencode_resume,
    run_a09_claude_profile_isolation,
    run_a10_bounded_failure_and_migration,
    run_negative_control,
    run_real_frontend_turn,
)
from workspace import ToolVersions, probe_installed_versions


def _git_head(repo_root: pathlib.Path) -> str:
    proc = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=True,
    )
    return proc.stdout.strip()


def _execute_case(
    brain_bin: pathlib.Path,
    revision: str,
    versions: ToolVersions,
    case_id: str,
) -> dict[str, Any]:
    row_id, target = case_id.split(":", 1)
    frontend_ver = (
        versions.for_frontend(target)
        if target in FRONTENDS
        else f"claude={versions.claude};codex={versions.codex};opencode={versions.opencode};pi={versions.pi}"
    )
    started = time.monotonic()

    if row_id in ("A01", "A02", "A04"):
        turn = run_real_frontend_turn(
            brain_bin=brain_bin,
            frontend=target,
            plant_sentinels=True,
            with_receiver_observation=False,
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        passed = (
            turn.launched
            and turn.exit_code == 0
            and not turn.timed_out
            and not turn.trust_prompt_seen
            and not turn.sentinel_triggered
            and turn.answer_seen
            and turn.model_matched_requests == 1
            and turn.ready_marker_verified
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                f"installed-{target}-binary",
                "brain-lifecycle-hooks",
                "disposable-home-schema4-migration",
            ],
            "simulated_components": [
                "local-loopback-model",
                "loopback-npm-registry",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": turn.model_matched_requests,
                "model_matched_requests": turn.model_matched_requests,
            },
            "checks": {
                "sentinel_triggered": turn.sentinel_triggered,
                "trust_prompt_seen": turn.trust_prompt_seen,
                "frontend_launched": turn.launched,
                "real_model_turn_observed": turn.model_matched_requests >= 1 and turn.answer_seen,
                "ready_marker_verified": turn.ready_marker_verified,
            },
            "passed": passed,
            "reason": turn.reason,
        }

    if row_id == "A03":
        turn, provider_deliveries, dup_blocked = run_a03_receiver_delivery(
            brain_bin, target
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        passed = (
            turn.launched
            and turn.exit_code == 0
            and not turn.timed_out
            and not turn.trust_prompt_seen
            and not turn.sentinel_triggered
            and turn.answer_seen
            and turn.model_matched_requests == 1
            and turn.ready_marker_verified
            and turn.accepted_before_stop
            and turn.durable_observation_verified
            and provider_deliveries == 1
            and dup_blocked == 1
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                f"installed-{target}-binary",
                "brain-lifecycle-hooks",
                "receiver-observation-bridge",
            ],
            "simulated_components": [
                "local-loopback-model",
                "local-loopback-provider",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": turn.model_matched_requests,
                "model_matched_requests": turn.model_matched_requests,
                "final_deliveries": provider_deliveries,
                "provider_deliveries": provider_deliveries,
                "duplicate_deliveries_blocked": dup_blocked,
            },
            "checks": {
                "sentinel_triggered": turn.sentinel_triggered,
                "trust_prompt_seen": turn.trust_prompt_seen,
                "frontend_launched": turn.launched,
                "real_model_turn_observed": turn.model_matched_requests >= 1 and turn.answer_seen,
                "ready_marker_verified": turn.ready_marker_verified,
                "accepted_before_stop": turn.accepted_before_stop,
                "durable_observation_verified": turn.durable_observation_verified,
            },
            "passed": passed,
            "reason": turn.reason if passed else f"{turn.reason}:deliveries={provider_deliveries}",
        }

    if row_id == "A05":
        res = run_a05_opencode_resume(brain_bin)
        turn = res["turn"]
        provider_deliveries = res["provider_deliveries"]
        dup_blocked = res["dup_blocked"]
        elapsed_ms = int((time.monotonic() - started) * 1000)
        passed = (
            res["controls_ok"]
            and turn.launched
            and turn.exit_code == 0
            and not turn.timed_out
            and not turn.trust_prompt_seen
            and not turn.sentinel_triggered
            and turn.answer_seen
            and turn.model_matched_requests == 1
            and turn.ready_marker_verified
            and turn.accepted_before_stop
            and turn.durable_observation_verified
            and provider_deliveries == 1
            and dup_blocked == 1
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "installed-opencode-binary",
                "brain-lifecycle-hooks",
                "opencode-native-controls",
            ],
            "simulated_components": [
                "local-loopback-model",
                "local-loopback-provider",
                "loopback-npm-registry",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": turn.model_matched_requests,
                "model_matched_requests": turn.model_matched_requests,
                "final_deliveries": provider_deliveries,
                "provider_deliveries": provider_deliveries,
                "duplicate_deliveries_blocked": dup_blocked,
            },
            "checks": {
                "sentinel_triggered": turn.sentinel_triggered,
                "trust_prompt_seen": turn.trust_prompt_seen,
                "frontend_launched": turn.launched,
                "real_model_turn_observed": turn.model_matched_requests >= 1 and turn.answer_seen,
                "ready_marker_verified": turn.ready_marker_verified,
                "accepted_before_stop": turn.accepted_before_stop,
                "durable_observation_verified": turn.durable_observation_verified,
                "opencode_native_controls_verified": res["controls_ok"],
            },
            "passed": passed,
            "reason": "ok" if passed else f"controls={res['controls_ok']},turn={turn.reason}",
        }

    if row_id in ("A06", "A07", "A08"):
        rejected, sentinel_hit, reason = run_negative_control(brain_bin, row_id, target)
        elapsed_ms = int((time.monotonic() - started) * 1000)
        passed = rejected and not sentinel_hit
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "disposable-home-schema4-migration",
            ],
            "simulated_components": [
                "negative-control-workspace-fixture",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": 0,
                "model_matched_requests": 0,
            },
            "checks": {
                "sentinel_triggered": sentinel_hit,
                "trust_prompt_seen": False,
                "negative_control_rejected": rejected,
            },
            "passed": passed,
            "reason": reason,
        }

    if row_id == "A09":
        res = run_a09_claude_profile_isolation(brain_bin)
        turn = res["turn"]
        elapsed_ms = int((time.monotonic() - started) * 1000)
        profile_ok = (
            res["logged_out_ok"]
            and res["logged_in_ok"]
            and res["settings_hash_unchanged"]
        )
        passed = (
            profile_ok
            and turn.launched
            and turn.exit_code == 0
            and not turn.timed_out
            and not turn.trust_prompt_seen
            and not turn.sentinel_triggered
            and turn.answer_seen
            and turn.model_matched_requests == 1
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "installed-claude-binary",
                "claude-auth-status-json",
            ],
            "simulated_components": [
                "local-loopback-model",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": turn.model_matched_requests,
                "model_matched_requests": turn.model_matched_requests,
            },
            "checks": {
                "sentinel_triggered": turn.sentinel_triggered,
                "trust_prompt_seen": turn.trust_prompt_seen,
                "frontend_launched": turn.launched,
                "real_model_turn_observed": turn.model_matched_requests >= 1 and turn.answer_seen,
                "claude_isolated_profile_verified": profile_ok,
            },
            "passed": passed,
            "reason": "ok" if passed else f"profile={profile_ok},turn={turn.reason}",
        }

    if row_id == "A10":
        ok, reason = run_a10_bounded_failure_and_migration(brain_bin)
        elapsed_ms = int((time.monotonic() - started) * 1000)
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "pty-process-group-reaper",
                "disposable-home-schema4-migration",
            ],
            "simulated_components": [
                "hung-descendant-fixture",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": 0,
                "model_matched_requests": 0,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": False,
                "nonblocking_and_recovery_verified": ok,
            },
            "passed": ok,
            "reason": reason,
        }

    raise ValueError(f"unknown M1 row: {row_id}")


def run_matrix(
    brain_bin: pathlib.Path,
    repo_root: pathlib.Path,
    requested_rows: tuple[str, ...] = ALL_ROWS,
) -> list[dict[str, Any]]:
    """Execute requested M1 rows against the release Brain binary and installed frontends."""
    resolved_brain = brain_bin.resolve()
    if not resolved_brain.is_file():
        raise RuntimeError(f"Brain binary not found: {resolved_brain}")
    revision = _git_head(repo_root)
    versions: ToolVersions = probe_installed_versions()
    rows: list[dict[str, Any]] = []

    for case_id in expected_case_keys(requested_rows):
        rows.append(_execute_case(resolved_brain, revision, versions, case_id))
    return rows
