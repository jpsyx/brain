"""Strict independent validator for M1 (68-key) JSONL rows."""
from __future__ import annotations

import json
import re
from typing import Any

if __package__:
    from .evidence import has_disallowed_personal_home_path
    from .exec_observer import FORBIDDEN_EXEC_KEYS, validate_exec_provenance
    from .schedule import check_flake_record
else:
    from evidence import has_disallowed_personal_home_path
    from exec_observer import FORBIDDEN_EXEC_KEYS, validate_exec_provenance
    from schedule import check_flake_record

_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_FORBIDDEN_ROW_KEYS: frozenset[str] = frozenset(FORBIDDEN_EXEC_KEYS)


def is_strict_int(val: object) -> bool:
    return isinstance(val, int) and not isinstance(val, bool)


def scan_forbidden_keys(obj: object, prefix: str = "") -> list[str]:
    found: list[str] = []
    if isinstance(obj, dict):
        for key, value in obj.items():
            if key in _FORBIDDEN_ROW_KEYS:
                found.append(f"{prefix}{key}")
            found.extend(scan_forbidden_keys(value, f"{prefix}{key}."))
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            found.extend(scan_forbidden_keys(item, f"{prefix}[{idx}]."))
    return found


def check_binary_digest(
    row: dict[str, Any],
    case_key: str,
    expected_binary_sha256: str | None,
) -> list[str]:
    errors: list[str] = []
    digest = row.get("binary_sha256")
    if not isinstance(digest, str) or not _SHA256_RE.match(digest):
        errors.append(f"{case_key}: invalid or missing 64-hex binary_sha256 ({digest!r})")
    elif expected_binary_sha256 is not None and digest != expected_binary_sha256:
        errors.append(
            f"{case_key}: binary_sha256 mismatch ({digest} != {expected_binary_sha256})"
        )
    return errors


def check_component_lists(row: dict[str, Any], case_key: str) -> list[str]:
    errors: list[str] = []
    for field in ("real_components", "simulated_components"):
        val = row.get(field)
        if (
            not isinstance(val, list)
            or not val
            or not all(isinstance(x, str) and x.strip() for x in val)
        ):
            errors.append(f"{case_key}: missing non-empty {field} list")
    return errors


def validate_m1_row(
    row: dict[str, Any],
    *,
    expected_revision: str,
    expected_binary_sha256: str | None = None,
    forbidden_sentinels: tuple[str, ...] = (),
) -> list[str]:
    """Independently verify one M1 JSONL row without trusting `passed`."""
    errors: list[str] = []
    case_key = str(row.get("case_key") or row.get("case_id") or "")
    row_id = case_key.split(":", 1)[0] if case_key else ""

    for bad in scan_forbidden_keys(row):
        errors.append(f"{case_key}: forbidden raw data key {bad!r}")

    if row.get("revision") != expected_revision:
        errors.append(
            f"{case_key}: revision mismatch ({row.get('revision')} != {expected_revision})"
        )
    errors.extend(check_binary_digest(row, case_key, expected_binary_sha256))

    elapsed_ms = row.get("elapsed_ms")
    if not isinstance(elapsed_ms, (int, float)) or isinstance(elapsed_ms, bool) or elapsed_ms <= 0:
        errors.append(f"{case_key}: invalid non-positive elapsed_ms ({elapsed_ms!r})")

    if not isinstance(row.get("frontend_version"), str) or not str(row.get("frontend_version")).strip():
        errors.append(f"{case_key}: missing frontend_version")
    errors.extend(check_component_lists(row, case_key))
    errors.extend(check_flake_record(row, case_key))

    counts = row.get("counts")
    if not isinstance(counts, dict) or not counts:
        errors.append(f"{case_key}: missing measured counts object")

    checks = row.get("checks")
    is_forced_failure = row_id == "A03" and case_key.endswith(":forced-failure")
    if not isinstance(checks, dict) or not checks:
        errors.append(f"{case_key}: missing measured checks object")
    else:
        if checks.get("sentinel_triggered") is True:
            errors.append(f"{case_key}: sentinel_triggered was true")
        if checks.get("trust_prompt_seen") is True:
            errors.append(f"{case_key}: trust_prompt_seen was true")
        if checks.get("source_trust_unchanged") is False:
            errors.append(f"{case_key}: persistent trust state mutated")
        if row_id in ("A01", "A02", "A03", "A04", "A05") and not is_forced_failure:
            if checks.get("ready_marker_verified") is not True:
                errors.append(f"{case_key}: missing verified ready_marker_verified=true")

    net_ev = row.get("network_evidence")
    if (
        not isinstance(net_ev, dict)
        or net_ev.get("outbound_denied_verified") is not True
        or net_ev.get("unauthorized_network") is not False
    ):
        errors.append(f"{case_key}: missing or failing network_evidence")

    execs = row.get("observed_execs")
    if not isinstance(execs, list) or not execs:
        errors.append(f"{case_key}: missing observed_execs")
    else:
        session_count = sum(
            1 for e in execs if isinstance(e, dict) and e.get("role") in ("session", "retry", "recovery")
        )
        m1_parts = case_key.split(":")
        m1_frontend = (
            m1_parts[1]
            if len(m1_parts) > 1 and m1_parts[1] in ("claude", "codex", "opencode", "pi")
            else None
        )
        errors.extend(
            f"{case_key}: {err}"
            for err in validate_exec_provenance(
                execs,
                expected_session_execs=session_count,
                expected_frontend=m1_frontend,
                forbidden_sentinels=forbidden_sentinels,
            )
        )
        if is_forced_failure and session_count > 0:
            errors.append(
                f"{case_key}: forced-failure case must not record positive session execs (got {session_count})"
            )
        if row_id in ("A01", "A02", "A03", "A04", "A05", "A09") and not is_forced_failure and session_count < 1:
            errors.append(f"{case_key}: expected at least 1 observed session exec")
        if isinstance(counts, dict):
            ft = counts.get("frontend_turns")
            if is_strict_int(ft) and ft >= 1 and session_count < 1:
                errors.append(f"{case_key}: frontend_turns={ft} requires >= 1 observed session exec")

    if row.get("passed") is not True:
        errors.append(f"{case_key}: M1 outcome not passed ({row.get('reason', 'unknown')})")

    if has_disallowed_personal_home_path(row):
        errors.append(f"{case_key}: sanitized row must not contain personal home paths")

    serialized = json.dumps(row, sort_keys=True)
    for sentinel in forbidden_sentinels:
        if sentinel and sentinel in serialized:
            errors.append(f"{case_key}: leaked forbidden sentinel")
    return errors
