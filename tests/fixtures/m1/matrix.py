"""M1 public Brain acceptance matrix runner (A01-A10) driving real `target/release/brain`."""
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
    run_positive_public_brain_row,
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
        selector = "m1-alias" if row_id == "A01" else "m1-fixture"
        plant_sentinels = row_id == "A04"
        turn = run_positive_public_brain_row(
            brain_bin=brain_bin,
            frontend=target,
            workspace_selector=selector,
            plant_sentinels=plant_sentinels,
            verify_restart_resume=(row_id == "A01"),
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        no_durable_receiver_binding = (
            turn.brain_launch.receiver_bindings_count == 0 if row_id == "A02" else True
        )
        passed = (
            turn.brain_launch.session_recorded
            and turn.brain_launch.ready_marker_verified
            and no_durable_receiver_binding
            and not turn.trust_prompt_seen
            and not turn.sentinel_triggered
            and turn.frontend_turns_observed == 1
            and turn.model_matched_requests == 1
            and turn.answer_seen
            and turn.reason == "ok"
        )
        real_components = [
            "brain-binary",
            "public-brain-frontend-selector",
            f"installed-{target}-binary",
            "brain-state-db-session-registration",
            "in-brain-skill-session-turn",
            "launch-bundle-ready-evidence",
        ]
        if row_id == "A01":
            real_components.append("restart-resume-same-workspace")
        if row_id == "A04":
            real_components.append("foreign-hook-sentinel-exclusion")
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": real_components,
            "simulated_components": [
                "local-loopback-model",
                "loopback-npm-registry",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": turn.brain_launch.sessions_count,
                "receiver_bindings_count": turn.brain_launch.receiver_bindings_count,
                "frontend_turns": turn.frontend_turns_observed,
                "model_matched_requests": turn.model_matched_requests,
            },
            "checks": {
                "sentinel_triggered": turn.sentinel_triggered,
                "trust_prompt_seen": turn.trust_prompt_seen,
                "frontend_launched": turn.brain_launch.session_recorded,
                "real_model_turn_observed": turn.model_matched_requests >= 1 and turn.answer_seen,
                "ready_marker_verified": turn.brain_launch.ready_marker_verified,
                "no_durable_receiver_binding": no_durable_receiver_binding,
            },
            "passed": passed,
            "reason": turn.reason,
        }

    if row_id == "A03":
        sms_res, email_res = run_a03_receiver_delivery(brain_bin, target)
        elapsed_ms = int((time.monotonic() - started) * 1000)
        both_ok = sms_res.reason == "ok" and email_res.reason == "ok"
        matched_total = sms_res.model_matched_requests + email_res.model_matched_requests
        final_confirmed = int(sms_res.matched_answer_delivered) + int(
            email_res.matched_answer_delivered
        )
        dup_blocked = int(sms_res.duplicate_webhook_blocked) + int(
            email_res.duplicate_webhook_blocked
        )
        passed = (
            both_ok
            and sms_res.negative_control_zero_deliveries
            and email_res.negative_control_zero_deliveries
            and sms_res.durable_delivered_state
            and email_res.durable_delivered_state
            and sms_res.accepted_before_stop
            and email_res.accepted_before_stop
            and not sms_res.trust_prompt_seen
            and not email_res.trust_prompt_seen
            and matched_total == 2
            and final_confirmed == 2
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "brain-with-receiver-shared-server",
                "signed-twilio-sms-webhook",
                "signed-resend-email-webhook",
                f"installed-{target}-binary",
                "brain-production-curl-delivery-client",
                "brain-state-db-durable-delivery-ack",
            ],
            "simulated_components": [
                "local-loopback-model",
                "fixture-path-curl-shim",
                "local-loopback-provider",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": sms_res.brain_sessions_recorded
                + email_res.brain_sessions_recorded,
                "frontend_turns": final_confirmed,
                "model_matched_requests": matched_total,
                "final_deliveries": final_confirmed,
                "provider_deliveries": final_confirmed,
                "provider_total_requests": sms_res.provider_deliveries_total
                + email_res.provider_deliveries_total,
                "duplicate_deliveries_blocked": dup_blocked,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": sms_res.trust_prompt_seen or email_res.trust_prompt_seen,
                "frontend_launched": sms_res.brain_sessions_recorded >= 1
                and email_res.brain_sessions_recorded >= 1,
                "real_model_turn_observed": matched_total == 2 and final_confirmed == 2,
                "ready_marker_verified": sms_res.ready_marker_verified
                and email_res.ready_marker_verified,
                "accepted_before_stop": sms_res.accepted_before_stop
                and email_res.accepted_before_stop,
                "durable_observation_verified": sms_res.durable_delivered_state
                and email_res.durable_delivered_state,
                "negative_control_zero_deliveries": sms_res.negative_control_zero_deliveries
                and email_res.negative_control_zero_deliveries,
            },
            "passed": passed,
            "reason": "ok" if passed else f"sms={sms_res.reason};email={email_res.reason}",
        }

    if row_id == "A05":
        res = run_a05_opencode_resume(brain_bin)
        sms_res = res["sms"]
        email_res = res["email"]
        elapsed_ms = int((time.monotonic() - started) * 1000)
        matched_total = sms_res.model_matched_requests + email_res.model_matched_requests
        final_confirmed = int(sms_res.matched_answer_delivered) + int(
            email_res.matched_answer_delivered
        )
        dup_blocked = int(sms_res.duplicate_webhook_blocked) + int(
            email_res.duplicate_webhook_blocked
        )
        passed = (
            res["controls_ok"]
            and sms_res.reason == "ok"
            and email_res.reason == "ok"
            and sms_res.durable_delivered_state
            and email_res.durable_delivered_state
            and sms_res.accepted_before_stop
            and email_res.accepted_before_stop
            and not sms_res.trust_prompt_seen
            and not email_res.trust_prompt_seen
            and matched_total == 2
            and final_confirmed == 2
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "brain-with-receiver-shared-server",
                "installed-opencode-binary",
                "opencode-native-controls",
                "signed-twilio-sms-webhook",
                "signed-resend-email-webhook",
                "brain-production-curl-delivery-client",
            ],
            "simulated_components": [
                "local-loopback-model",
                "fixture-path-curl-shim",
                "local-loopback-provider",
                "loopback-npm-registry",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": sms_res.brain_sessions_recorded
                + email_res.brain_sessions_recorded,
                "frontend_turns": final_confirmed,
                "model_matched_requests": matched_total,
                "final_deliveries": final_confirmed,
                "provider_deliveries": final_confirmed,
                "provider_total_requests": sms_res.provider_deliveries_total
                + email_res.provider_deliveries_total,
                "duplicate_deliveries_blocked": dup_blocked,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": sms_res.trust_prompt_seen or email_res.trust_prompt_seen,
                "frontend_launched": sms_res.brain_sessions_recorded >= 1
                and email_res.brain_sessions_recorded >= 1,
                "real_model_turn_observed": matched_total == 2 and final_confirmed == 2,
                "ready_marker_verified": sms_res.ready_marker_verified
                and email_res.ready_marker_verified,
                "accepted_before_stop": sms_res.accepted_before_stop
                and email_res.accepted_before_stop,
                "durable_observation_verified": sms_res.durable_delivered_state
                and email_res.durable_delivered_state,
                "opencode_native_controls_verified": res["controls_ok"],
            },
            "passed": passed,
            "reason": "ok"
            if passed
            else f"controls={res['controls_ok']},sms={sms_res.reason},email={email_res.reason}",
        }

    if row_id in ("A06", "A07", "A08"):
        rejected, sentinel_hit, sessions_count, reason = run_negative_control(
            brain_bin, row_id, target
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        passed = rejected and not sentinel_hit and sessions_count == 0
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "public-brain-frontend-selector",
                "brain-launch-preflight-verifier",
            ],
            "simulated_components": [
                "negative-control-workspace-fixture",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": sessions_count,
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
        brain_launch = res["brain_launch"]
        elapsed_ms = int((time.monotonic() - started) * 1000)
        profile_ok = (
            res["logged_out_ok"]
            and res["logged_in_ok"]
            and res["settings_hash_unchanged"]
        )
        passed = (
            profile_ok
            and brain_launch.session_recorded
            and not res["trust_prompt_seen"]
            and not brain_launch.sentinel_triggered
            and res["frontend_turns_observed"] == 1
            and res["model_matched_requests"] == 1
            and res["answer_seen"]
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "public-brain-frontend-selector",
                "installed-claude-binary",
                "in-brain-skill-session-turn",
                "claude-auth-status-json",
            ],
            "simulated_components": [
                "local-loopback-model",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": brain_launch.sessions_count,
                "frontend_turns": res["frontend_turns_observed"],
                "model_matched_requests": res["model_matched_requests"],
            },
            "checks": {
                "sentinel_triggered": brain_launch.sentinel_triggered,
                "trust_prompt_seen": res["trust_prompt_seen"],
                "frontend_launched": brain_launch.session_recorded,
                "real_model_turn_observed": res["model_matched_requests"] >= 1 and res["answer_seen"],
                "claude_isolated_profile_verified": profile_ok,
            },
            "passed": passed,
            "reason": "ok" if passed else f"profile={profile_ok},launch={brain_launch.reason}",
        }

    if row_id == "A10":
        ok, timings, reason = run_a10_bounded_failure_and_migration(brain_bin)
        elapsed_ms = int((time.monotonic() - started) * 1000)
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "brain-bounded-hung-probe-timeout",
                "installed-opencode-binary",
                "disposable-home-schema4-migration",
            ],
            "simulated_components": [
                "hung-descendant-fixture",
                "loopback-npm-registry",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "frontend_turns": 0,
                "model_matched_requests": 0,
                **timings,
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
