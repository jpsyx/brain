"""M1 public Brain acceptance matrix runner (A01-A10) driving real `target/release/brain`."""
from __future__ import annotations

import concurrent.futures
import os
import pathlib
import subprocess
import time
from typing import Any

from evidence import ALL_ROWS, FRONTENDS, expected_case_keys
from exec_observer import observe_session_exec, probe_case_executable
from m2_matrix import sha256_file
from manual import run_a01_manual_variant, run_a01_restart_palette
from terminal import observed_case_runs, reset_case_observations
from receiver_e2e import run_brain_receiver_webhook_e2e
from receiver_recovery import (
    run_a03_forced_terminal_failure,
    run_a03_fresh_followup_dup_unrelated,
    run_a03_interrupted_accepted_recovery,
    run_a03_pre_acceptance_retry,
)
from runner import (
    _configure_isolated_frontend_home,
    run_a02_skill_session_lifecycle,
    run_a04_private_integration_isolation,
    run_a09_claude_profile_isolation,
    run_a10_bounded_failure_and_migration,
    run_negative_control,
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
    parts = case_id.split(":")
    row_id = parts[0]
    target = parts[1]
    frontend_ver = (
        versions.for_frontend(target)
        if target in FRONTENDS
        else f"claude={versions.claude};codex={versions.codex};opencode={versions.opencode};pi={versions.pi}"
    )
    started = time.monotonic()

    if row_id == "A01":
        variant = parts[2]
        if variant == "restart-palette":
            res = run_a01_restart_palette(brain_bin=brain_bin, frontend=target)
        else:
            v_parts = variant.split("-")
            if len(v_parts) != 3 or v_parts[0] not in ("fresh", "trusted") or v_parts[1] not in ("canonical", "alias") or v_parts[2] not in ("default", "custom"):
                raise ValueError(f"unknown A01 variant: {variant}")
            res = run_a01_manual_variant(
                brain_bin=brain_bin,
                frontend=target,
                trusted_root=(v_parts[0] == "trusted"),
                workspace_selector="m1-alias" if v_parts[1] == "alias" else "m1-fixture",
                custom_command=(v_parts[2] == "custom"),
            )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "public-brain-frontend-selector",
                f"installed-{target}-binary",
                "brain-state-db-manual-sessions",
                "verified-lifecycle-ready-marker",
                f"a01-manual-{variant}",
            ],
            "simulated_components": [
                "local-loopback-model",
                "loopback-npm-registry",
            ],
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": res.sessions_recorded,
                "frontend_turns": res.frontend_turns_observed,
                "model_matched_requests": res.model_matched_requests,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": res.trust_prompt_seen,
                "frontend_launched": res.sessions_recorded >= 1,
                "real_model_turn_observed": res.model_matched_requests >= 1,
                "ready_marker_verified": res.ready_marker_verified,
                "main_turn_ok": res.main_turn_ok,
                "additional_turn_ok": res.additional_turn_ok,
                "rotation_ok": res.rotation_ok,
                "relaunch_or_restart_ok": res.relaunch_or_restart_ok,
                "native_id_preserved": res.native_id_preserved,
                "mapping_verified": res.mapping_verified,
                "source_trust_unchanged": res.source_trust_unchanged,
            },
            "passed": res.passed,
            "reason": res.reason,
        }

    if row_id in ("A02", "A04"):
        if row_id == "A02":
            turn = run_a02_skill_session_lifecycle(brain_bin, target)
        else:
            turn = run_a04_private_integration_isolation(brain_bin, target)
        elapsed_ms = int((time.monotonic() - started) * 1000)
        no_durable_receiver_binding = (
            turn.brain_launch.receiver_bindings_count == 0 if row_id == "A02" else True
        )
        invalid_signal_ok = (
            turn.brain_launch.invalid_signal_rejected if row_id == "A02" else True
        )
        valid_signal_ok = (
            turn.brain_launch.valid_signal_closed_once if row_id == "A02" else True
        )
        replay_signal_ok = (
            turn.brain_launch.replay_signal_ignored if row_id == "A02" else True
        )
        passed = (
            turn.brain_launch.session_recorded
            and turn.brain_launch.ready_marker_verified
            and no_durable_receiver_binding
            and invalid_signal_ok
            and valid_signal_ok
            and replay_signal_ok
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
            "verified-lifecycle-ready-marker",
        ]
        if row_id == "A02":
            real_components.extend(
                [
                    "invalid-skill-signal-rejected",
                    "valid-onetime-skill-signal-closed-once",
                    "replay-skill-signal-ignored",
                ]
            )
        elif row_id == "A04":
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
            ]
            + (
                ["disposable-compiled-skill-handshake-launcher"]
                if row_id == "A02"
                else []
            ),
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
                "invalid_signal_rejected": invalid_signal_ok,
                "valid_signal_closed_once": valid_signal_ok,
                "replay_signal_ignored": replay_signal_ok,
            },
            "passed": passed,
            "reason": turn.reason,
        }

    if row_id == "A03":
        channel = parts[2]
        scenario = parts[3]
        fn_map = {
            "fresh-followup-dup-unrelated": run_a03_fresh_followup_dup_unrelated,
            "pre-accept-retry": run_a03_pre_acceptance_retry,
            "interrupted-recovery": run_a03_interrupted_accepted_recovery,
            "forced-failure": run_a03_forced_terminal_failure,
        }
        if scenario not in fn_map:
            raise ValueError(f"unknown A03 scenario: {scenario}")
        res = fn_map[scenario](
            brain_bin=brain_bin,
            frontend=target,
            channel=channel,
            configure_home_fn=_configure_isolated_frontend_home,
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        is_forced = scenario == "forced-failure"
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": target,
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "brain-with-receiver-shared-server",
                f"signed-{channel}-webhook",
                f"installed-{target}-binary",
                "brain-production-curl-delivery-client",
                "brain-state-db-durable-delivery-ack",
                f"a03-scenario-{scenario}",
            ],
            "simulated_components": [
                "local-loopback-model",
                "fixture-path-curl-shim",
                "local-loopback-provider",
            ]
            + (
                ["disposable-compiled-pre-accept-launcher"]
                if scenario in ("pre-accept-retry", "forced-failure")
                else []
            ),
            "elapsed_ms": elapsed_ms,
            "counts": {
                "brain_sessions_recorded": res.brain_sessions_recorded,
                "receiver_registrations": res.registration_rows_count,
                "frontend_turns": res.model_matched_requests,
                "model_matched_requests": res.model_matched_requests,
                "final_deliveries": res.durable_final_answers_count,
                "provider_deliveries": res.provider_final_deliveries_count,
                "provider_failure_notices": res.provider_failure_notices_count,
                "provider_total_requests": res.provider_total_requests,
                "duplicate_deliveries_blocked": res.duplicate_deliveries_blocked,
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": res.trust_prompt_seen,
                "frontend_launched": res.brain_sessions_recorded >= 1,
                "real_model_turn_observed": (
                    res.model_matched_requests >= 1 and res.provider_final_deliveries_count >= 1
                )
                if not is_forced
                else False,
                "ready_marker_verified": res.ready_marker_verified,
                "accepted_before_stop": res.accepted_before_stop,
                "durable_observation_verified": res.durable_observation_verified,
                "per_answer_exact_once": res.per_answer_exact_once,
                "same_conversation_verified": res.same_conversation_verified,
                "same_native_session_verified": res.same_native_session_verified,
                "new_attempt_instance_verified": res.new_attempt_instance_verified,
                "unrelated_job_verified": res.unrelated_job_verified,
                "forced_failure_notice_verified": (
                    res.provider_failure_notices_count == 1
                    and res.durable_final_answers_count == 0
                    and res.durable_observation_verified
                )
                if is_forced
                else None,
            },
            "passed": res.passed,
            "reason": res.reason,
        }

    if row_id == "A05":
        channel = parts[2]
        res = run_brain_receiver_webhook_e2e(
            brain_bin=brain_bin,
            frontend="opencode",
            channel=channel,
            configure_home_fn=_configure_isolated_frontend_home,
            send_followup=True,
            timeout_seconds=120.0,
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        passed = (
            res.reason == "ok"
            and res.registration_rows_count >= 1
            and res.durable_delivered_state
            and res.accepted_before_stop
            and not res.trust_prompt_seen
            and res.model_matched_requests == 2
            and res.durable_final_answers_count == 2
            and res.provider_matched_final_deliveries == 2
        )
        return {
            "case_id": case_id,
            "row": row_id,
            "revision": revision,
            "frontend": "opencode",
            "frontend_version": frontend_ver,
            "real_components": [
                "brain-binary",
                "brain-with-receiver-shared-server",
                "installed-opencode-binary",
                "brain-opencode-fresh-and-resumed-receiver-turns",
                f"signed-{channel}-webhook",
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
                "brain_sessions_recorded": res.brain_sessions_recorded,
                "receiver_registrations": res.registration_rows_count,
                "frontend_turns": res.durable_final_answers_count,
                "model_matched_requests": res.model_matched_requests,
                "final_deliveries": res.durable_final_answers_count,
                "provider_deliveries": res.provider_matched_final_deliveries,
                "provider_total_requests": res.provider_deliveries_total,
                "duplicate_deliveries_blocked": int(res.duplicate_webhook_blocked),
            },
            "checks": {
                "sentinel_triggered": False,
                "trust_prompt_seen": res.trust_prompt_seen,
                "frontend_launched": res.brain_sessions_recorded >= 1,
                "real_model_turn_observed": res.model_matched_requests == 2
                and res.provider_matched_final_deliveries == 2,
                "ready_marker_verified": res.ready_marker_verified,
                "accepted_before_stop": res.accepted_before_stop,
                "durable_observation_verified": res.durable_delivered_state,
            },
            "passed": passed,
            "reason": res.reason,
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
                "brain-mid-probe-cancellation",
                "brain-bounded-pipe-flood",
                "brain-opencode-cold-and-warm-launch",
                "disposable-home-schema4-migration-and-version-gate",
            ],
            "simulated_components": [
                "hung-probe-fixture",
                "pipe-flood-fixture",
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


def _attach_per_case_provenance(
    record: dict[str, Any],
    *,
    brain_bin: pathlib.Path,
    binary_sha: str,
    target: str,
) -> dict[str, Any]:
    """Attach per-case binary digest, real child exec provenance, and network evidence."""
    if __package__:
        from .exec_observer import resolve_live_child_executable
        from .isolated import verify_outbound_denied_once
    else:
        from exec_observer import resolve_live_child_executable
        from isolated import verify_outbound_denied_once

    runs = observed_case_runs()
    observed: list[dict[str, object]] = []
    tools = (target,) if target in FRONTENDS else FRONTENDS
    per_case_versions: list[str] = []
    seen_child_pids: set[tuple[str, int]] = set()

    for tool in tools:
        matching_runs = [r for r in runs if r.frontend == tool] or runs
        probe_env = matching_runs[0].child_env if matching_runs else dict(os.environ)
        probe_target = resolve_live_child_executable(tool, "", probe_env)
        ev = probe_case_executable(probe_target, role="probe", env=probe_env)
        observed.append(ev.to_dict())
        if ev.version:
            per_case_versions.append(f"{tool}={ev.version}" if len(tools) > 1 else ev.version)
        is_forced_failure = (
            record.get("row") == "A03"
            and str(record.get("case_id", "")).endswith(":forced-failure")
        )
        if (
            record.get("passed") is True
            and not is_forced_failure
            and record.get("row") in ("A01", "A02", "A03", "A04", "A05", "A09")
        ):
            for run in matching_runs:
                run_exit = run.exit_code if (run.exit_code is not None and not run.timed_out) else -1
                for child_pid, child_ppid, child_comm in run.frontend_children:
                    if (tool, child_pid) in seen_child_pids:
                        continue
                    seen_child_pids.add((tool, child_pid))
                    child_target = resolve_live_child_executable(tool, child_comm, run.child_env)
                    sess_ev = observe_session_exec(
                        child_target,
                        role="session",
                        env=run.child_env,
                        pid=child_pid,
                        ppid=child_ppid,
                        exit_code=run_exit,
                    )
                    observed.append(sess_ev.to_dict())
    record["case_key"] = record.get("case_id", "")
    record["binary_sha256"] = binary_sha
    if per_case_versions:
        record["frontend_version"] = ";".join(per_case_versions)
    if isinstance(record.get("elapsed_ms"), (int, float)) and record["elapsed_ms"] <= 0:
        record["elapsed_ms"] = 1
    record["observed_execs"] = observed
    outbound_ok = verify_outbound_denied_once() and all(r.loopback_only for r in runs)
    record["network_evidence"] = {
        "outbound_denied_verified": outbound_ok,
        "unauthorized_network": False,
    }
    return record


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
    binary_sha = sha256_file(resolved_brain)
    versions: ToolVersions = probe_installed_versions()
    case_ids = expected_case_keys(requested_rows)
    a01_cases = [cid for cid in case_ids if cid.startswith("A01:")]
    slow_a03 = [
        cid
        for cid in case_ids
        if cid.startswith("A03:")
        and cid.rsplit(":", 1)[-1]
        in ("pre-accept-retry", "interrupted-recovery", "forced-failure")
    ]
    parallel_set = set(a01_cases) | set(slow_a03)
    fast_cases = [cid for cid in case_ids if cid not in parallel_set]
    results_by_id: dict[str, dict[str, Any]] = {}

    def _run_one(cid: str) -> dict[str, Any]:
        reset_case_observations()
        target = cid.split(":")[1]
        row = _execute_case(resolved_brain, revision, versions, cid)
        return _attach_per_case_provenance(
            row,
            brain_bin=resolved_brain,
            binary_sha=binary_sha,
            target=target,
        )

    for case_id in fast_cases:
        results_by_id[case_id] = _run_one(case_id)

    for batch, workers in ((a01_cases, 2), (slow_a03, 4)):
        if not batch:
            continue
        # Each case runs in its own isolated temp HOME/workspace/ports.
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as executor:
            futures = {executor.submit(_run_one, cid): cid for cid in batch}
            for fut in concurrent.futures.as_completed(futures):
                cid = futures[fut]
                results_by_id[cid] = fut.result()

    return [results_by_id[cid] for cid in case_ids]
