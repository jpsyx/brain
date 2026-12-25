"""Shared expected-case registry, strict anti-forgery validator, and sanitized JSONL writer for M1."""
from __future__ import annotations

import json
import os
import pathlib
from typing import Any

if __package__:
    from .schedule import check_flake_record
else:
    from schedule import check_flake_record

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent.parent
ALL_ROWS: tuple[str, ...] = tuple(f"A{i:02d}" for i in range(1, 11) if i != 5)
FRONTENDS: tuple[str, ...] = ("claude", "codex", "pi")
A01_VARIANTS: tuple[str, ...] = (
    "fresh-canonical-default",
    "fresh-canonical-custom",
    "fresh-alias-default",
    "fresh-alias-custom",
    "trusted-canonical-default",
    "trusted-canonical-custom",
    "trusted-alias-default",
    "trusted-alias-custom",
    "restart-palette",
)
A03_CHANNELS: tuple[str, ...] = ("sms", "email")
A03_SCENARIOS: tuple[str, ...] = (
    "fresh-followup-dup-unrelated",
    "pre-accept-retry",
    "interrupted-recovery",
    "forced-failure",
)

POSITIVE_TURN_ROWS: frozenset[str] = frozenset({"A01", "A02", "A03", "A04"})
RECEIVER_DELIVERY_ROWS: frozenset[str] = frozenset({"A03"})
NEGATIVE_CONTROL_ROWS: frozenset[str] = frozenset({"A06", "A07", "A08"})

REQUIRED_ROW_FIELDS: frozenset[str] = frozenset(
    {
        "case_id",
        "row",
        "revision",
        "frontend",
        "frontend_version",
        "real_components",
        "simulated_components",
        "elapsed_ms",
        "counts",
        "checks",
        "passed",
        "reason",
    }
)


def expected_case_keys(rows: tuple[str, ...] = ALL_ROWS) -> list[str]:
    """Single source of truth for expected per-case acceptance IDs."""
    keys: list[str] = []
    for row in rows:
        if row == "A01":
            for frontend in FRONTENDS:
                for variant in A01_VARIANTS:
                    keys.append(f"A01:{frontend}:{variant}")
        elif row == "A03":
            for frontend in FRONTENDS:
                for channel in A03_CHANNELS:
                    for scenario in A03_SCENARIOS:
                        keys.append(f"A03:{frontend}:{channel}:{scenario}")
        elif row in ("A02", "A04", "A06", "A07", "A08"):
            for frontend in FRONTENDS:
                keys.append(f"{row}:{frontend}")
        elif row == "A09":
            keys.append("A09:claude")
        elif row == "A10":
            keys.append("A10:all")
        else:
            raise ValueError(f"unknown M1 row: {row}")
    return keys


_OBSERVED_EXEC_PATH_FIELDS: frozenset[str] = frozenset(
    {"executable", "realpath", "native_realpath"}
)


def _is_single_line_abs_path(value: object) -> bool:
    return (
        isinstance(value, str)
        and os.path.isabs(value)
        and "\n" not in value
        and "\r" not in value
    )


def has_disallowed_personal_home_path(row: dict[str, Any]) -> bool:
    """Return True if any non-exempt field in `row` leaks `/Users/` or `/home/`.

    Only verified single-line absolute executable-path string fields
    (`executable`, `realpath`, `native_realpath`) inside dict elements of a
    list `observed_execs` are exempt; all other fields and non-list values are
    scanned strictly.
    """
    scrubbed: dict[str, Any] = {}
    for key, value in row.items():
        if key == "observed_execs" and isinstance(value, list):
            cleaned_events: list[Any] = []
            for item in value:
                if isinstance(item, dict):
                    cleaned_events.append(
                        {
                            field: val
                            for field, val in item.items()
                            if not (
                                field in _OBSERVED_EXEC_PATH_FIELDS
                                and _is_single_line_abs_path(val)
                            )
                        }
                    )
                else:
                    cleaned_events.append(item)
            scrubbed[key] = cleaned_events
        else:
            scrubbed[key] = value
    serialized = json.dumps(scrubbed, sort_keys=True)
    return "/Users/" in serialized or "/home/" in serialized


def validate_row(row: dict[str, Any]) -> list[str]:
    """Return a list of schema/integrity violations for one M1 evidence row."""
    errors: list[str] = []
    missing = REQUIRED_ROW_FIELDS - set(row.keys())
    if missing:
        errors.append(f"missing required fields: {sorted(missing)}")
        return errors

    if not isinstance(row["passed"], bool):
        errors.append("`passed` must be a bool")
    checks = row["checks"]
    counts = row["counts"]
    if not isinstance(checks, dict) or not isinstance(counts, dict):
        errors.append("`checks` and `counts` must be dicts")
        return errors
    if not isinstance(row["real_components"], list) or not isinstance(
        row["simulated_components"], list
    ):
        errors.append("`real_components` and `simulated_components` must be lists")
        return errors

    # Forged-pass guards: positive rows cannot claim pass without measured real evidence.
    if row["passed"]:
        if checks.get("sentinel_triggered", False):
            errors.append("passed row cannot have sentinel_triggered=True")
        if checks.get("trust_prompt_seen", False):
            errors.append("passed row cannot have trust_prompt_seen=True")

        row_id = row["row"]
        case_id = str(row.get("case_id", ""))
        is_forced_failure = row_id == "A03" and case_id.endswith(":forced-failure")

        if is_forced_failure:
            if not checks.get("frontend_launched", False):
                errors.append("forced-failure row requires checks.frontend_launched == True")
            if counts.get("final_deliveries", -1) != 0:
                errors.append("forced-failure row requires counts.final_deliveries == 0")
            if counts.get("provider_failure_notices", 0) != 1:
                errors.append("forced-failure row requires counts.provider_failure_notices == 1")
            if not checks.get("forced_failure_notice_verified", False):
                errors.append(
                    "forced-failure row requires checks.forced_failure_notice_verified == True"
                )
            if "brain-binary" not in row["real_components"]:
                errors.append("forced-failure row must declare brain-binary in real_components")
        elif row_id in POSITIVE_TURN_ROWS:
            if not checks.get("frontend_launched", False):
                errors.append("positive row requires checks.frontend_launched == True")
            if not checks.get("real_model_turn_observed", False):
                errors.append("positive row requires checks.real_model_turn_observed == True")
            if not checks.get("ready_marker_verified", False):
                errors.append("positive row requires checks.ready_marker_verified == True")
            matched = counts.get("model_matched_requests", 0)
            turns = counts.get("frontend_turns", 0)
            if not isinstance(matched, int) or matched < 1:
                errors.append("positive row requires counts.model_matched_requests >= 1")
            if not isinstance(turns, int) or turns < 1:
                errors.append("positive row requires counts.frontend_turns >= 1")
            if isinstance(matched, int) and isinstance(turns, int) and turns != matched:
                errors.append(
                    f"forged counts: frontend_turns ({turns}) != model_matched_requests ({matched})"
                )
            if "local-loopback-model" not in row["simulated_components"]:
                errors.append(
                    "positive row must declare local-loopback-model in simulated_components"
                )
            if "brain-binary" not in row["real_components"]:
                errors.append("positive row must declare brain-binary in real_components")

        if row_id == "A01":
            if not checks.get("native_id_preserved", False):
                errors.append("A01 requires checks.native_id_preserved == True")
            if not checks.get("source_trust_unchanged", False):
                errors.append("A01 requires checks.source_trust_unchanged == True")
            if not checks.get("mapping_verified", False):
                errors.append("A01 requires checks.mapping_verified == True")

        if row_id == "A02":
            if not checks.get("invalid_signal_rejected", False):
                errors.append("A02 requires checks.invalid_signal_rejected == True")
            if not checks.get("valid_signal_closed_once", False):
                errors.append("A02 requires checks.valid_signal_closed_once == True")
            if not checks.get("replay_signal_ignored", False):
                errors.append("A02 requires checks.replay_signal_ignored == True")

        if row_id in RECEIVER_DELIVERY_ROWS and not is_forced_failure:
            provider_deliveries = counts.get("provider_deliveries", 0)
            final_deliveries = counts.get("final_deliveries", 0)
            if not isinstance(provider_deliveries, int) or provider_deliveries < 1:
                errors.append(f"{row_id} requires counts.provider_deliveries >= 1")
            if final_deliveries != provider_deliveries:
                errors.append(
                    f"forged counts: final_deliveries ({final_deliveries}) != provider_deliveries ({provider_deliveries})"
                )
            if not checks.get("accepted_before_stop", False):
                errors.append(f"{row_id} requires checks.accepted_before_stop == True")
            if not checks.get("durable_observation_verified", False):
                errors.append(f"{row_id} requires checks.durable_observation_verified == True")

        if row_id in NEGATIVE_CONTROL_ROWS:
            if not checks.get("negative_control_rejected", False):
                errors.append(f"{row_id} requires checks.negative_control_rejected == True")

        if row_id == "A09":
            if not checks.get("claude_isolated_profile_verified", False):
                errors.append("A09 requires checks.claude_isolated_profile_verified == True")
            if not checks.get("frontend_launched", False):
                errors.append("A09 requires checks.frontend_launched == True")
            if counts.get("model_matched_requests", 0) < 1:
                errors.append("A09 requires counts.model_matched_requests >= 1")

        if row_id == "A10":
            if not checks.get("nonblocking_and_recovery_verified", False):
                errors.append("A10 requires checks.nonblocking_and_recovery_verified == True")

    # Never retain personal home paths in serialized evidence outside verified
    # executable-path fields inside observed_execs list elements.
    if has_disallowed_personal_home_path(row):
        errors.append("sanitized row must not contain personal home paths")
    errors.extend(check_flake_record(row, str(row["case_id"])))
    return errors


def validate_matrix_coverage(
    rows: list[dict[str, Any]],
    requested_rows: tuple[str, ...] = ALL_ROWS,
    cases: tuple[str, ...] | None = None,
) -> list[str]:
    """Verify exact expected case keys with zero duplicates, zero skips, and valid rows."""
    errors: list[str] = []
    expected = expected_case_keys(requested_rows) if cases is None else list(cases)
    seen: list[str] = []
    for row in rows:
        case_id = str(row.get("case_id", ""))
        if case_id in seen:
            errors.append(f"duplicate case_id: {case_id}")
        seen.append(case_id)
        for err in validate_row(row):
            errors.append(f"{case_id}: {err}")
    missing = sorted(set(expected) - set(seen))
    extra = sorted(set(seen) - set(expected))
    if missing:
        errors.append(f"missing expected cases: {missing}")
    if extra:
        errors.append(f"unexpected extra cases: {extra}")
    return errors


def write_sanitized_jsonl(results_path: pathlib.Path, rows: list[dict[str, Any]]) -> None:
    """Write sanitized JSONL exclusively with mode 0600 outside the repository."""
    resolved = results_path.resolve()
    try:
        resolved.relative_to(REPO_ROOT.resolve())
        raise ValueError("results path must be outside the repository worktree")
    except ValueError as err:
        if "outside the repository" in str(err):
            raise
    resolved.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(
        str(resolved),
        os.O_WRONLY | os.O_CREAT | os.O_EXCL,
        0o600,
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            for row in rows:
                handle.write(json.dumps(row, sort_keys=True) + "\n")
    except Exception:
        try:
            os.unlink(resolved)
        except OSError:
            pass
        raise
