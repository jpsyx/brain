"""Strict independent validator for M1 (56-key) and M2 (88-key) JSONL evidence."""
from __future__ import annotations

import json
import pathlib
from typing import Any, Callable, Collection, Mapping, Sequence

if __package__:
    from .agent_build import CLAUDE, CODEX
    from .evidence import expected_case_keys, has_disallowed_personal_home_path
    from .exec_observer import canonical_tool_name, validate_exec_provenance
    from .lease_build import check_build
    from .m1_evidence import (
        check_component_lists,
        is_strict_int,
        scan_forbidden_keys,
        validate_m1_row,
    )
    from .m2_cases import REQUIRED_PHASES, expected_m2_keys
    from .schedule import check_flake_record
else:
    from agent_build import CLAUDE, CODEX
    from evidence import expected_case_keys, has_disallowed_personal_home_path
    from exec_observer import canonical_tool_name, validate_exec_provenance
    from lease_build import check_build
    from m1_evidence import (
        check_component_lists,
        is_strict_int,
        scan_forbidden_keys,
        validate_m1_row,
    )
    from m2_cases import REQUIRED_PHASES, expected_m2_keys
    from schedule import check_flake_record

__all__ = [
    "load_strict_jsonl",
    "valid_frame_evidence",
    "validate_m1_row",
    "validate_m2_row",
    "validate_report",
    "validate_suite_report",
]

_RECEIVER_ROWS: frozenset[str] = frozenset({"P10", "P11", "P12", "P13", "P14"})
_FRAME_CHECKED_ROWS: frozenset[str] = frozenset(
    {"P01", "P02", "P03", "P04", "P06", "P07", "P08", "P09", "P10", "P11", "P12"}
)
_ZERO_SESSION_ALLOWED_ROWS: frozenset[str] = frozenset()


def _no_duplicate_keys_hook(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    obj: dict[str, Any] = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON object key: {key!r}")
        obj[key] = value
    return obj


def load_strict_jsonl(path: pathlib.Path) -> list[dict[str, Any]]:
    """Parse JSONL rejecting blank-only files, non-objects, and duplicate keys."""
    if not path.is_file():
        raise FileNotFoundError(f"evidence file missing: {path}")
    records: list[dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as handle:
        for lineno, raw in enumerate(handle, start=1):
            stripped = raw.strip()
            if not stripped:
                continue
            try:
                parsed = json.loads(stripped, object_pairs_hook=_no_duplicate_keys_hook)
            except ValueError as exc:
                raise ValueError(f"{path}:{lineno}: {exc}") from exc
            if not isinstance(parsed, dict):
                raise ValueError(f"{path}:{lineno}: expected JSON object")
            records.append(parsed)
    return records


def valid_frame_evidence(frames: object, *, allow_empty: bool) -> bool:
    """Status-only cases may observe zero frames, but still record both counters."""
    if not isinstance(frames, dict) or not isinstance(frames.get("geometry_checked"), bool):
        return False
    observed, sequence = frames.get("frames_observed"), frames.get("max_seq")
    if not is_strict_int(observed) or not is_strict_int(sequence):
        return False
    if allow_empty and not frames["geometry_checked"] and observed == sequence == 0:
        return True
    return observed > 0 and sequence > 0


def validate_m2_row(
    row: dict[str, Any],
    *,
    expected_revision: str,
    expected_binary_sha256: str | None = None,
    expected_lease_sha256: str | None = None,
    forbidden_sentinels: tuple[str, ...] = (),
    required_phases: Mapping[str, tuple[str, ...]] = REQUIRED_PHASES,
    max_deliveries: Mapping[str, int] = {"P10": 2},
    receiver_rows: Collection[str] = _RECEIVER_ROWS,
) -> list[str]:
    """Independently verify one M2 JSONL row without trusting `passed`.

    Another suite of real terminals passes its own phases and delivery limits.
    """
    errors: list[str] = []
    case_key = str(row.get("case_key", ""))
    row_id = case_key.split(":", 1)[0] if case_key else ""
    parts = case_key.split(":")

    for bad in scan_forbidden_keys(row):
        errors.append(f"{case_key}: forbidden raw data key {bad!r}")

    if row.get("revision") != expected_revision:
        errors.append(
            f"{case_key}: revision mismatch ({row.get('revision')} != {expected_revision})"
        )
    errors.extend(check_build(row, case_key, expected_binary_sha256, expected_lease_sha256))

    elapsed = row.get("elapsed_seconds")
    if not isinstance(elapsed, (int, float)) or isinstance(elapsed, bool) or elapsed <= 0:
        errors.append(f"{case_key}: invalid non-positive elapsed_seconds ({elapsed!r})")

    if row.get("unauthorized_network") is not False:
        errors.append(f"{case_key}: unauthorized_network must be explicitly false")
    if row.get("persistent_trust_changed") is not False:
        errors.append(f"{case_key}: persistent_trust_changed must be explicitly false")
    if row.get("passed") is not True:
        errors.append(f"{case_key}: outcome not passed ({row.get('reason', 'unknown')})")
    errors.extend(check_component_lists(row, case_key))
    errors.extend(check_flake_record(row, case_key))

    required = required_phases.get(row_id, ())
    observed_phases = row.get("phases")
    if not isinstance(observed_phases, list):
        errors.append(f"{case_key}: missing phases list")
    else:
        cursor = 0
        for req in required:
            found = False
            while cursor < len(observed_phases):
                if observed_phases[cursor] == req:
                    found = True
                    cursor += 1
                    break
                cursor += 1
            if not found:
                errors.append(f"{case_key}: missing or out-of-order phase {req!r}")

    subchecks = row.get("subchecks")
    if not isinstance(subchecks, dict):
        errors.append(f"{case_key}: missing measured subchecks dict")
    else:
        for req in required:
            entry = subchecks.get(req)
            if (
                not isinstance(entry, dict)
                or entry.get("ok") is not True
                or entry.get("measured") is not True
                or not isinstance(entry.get("detail"), str)
                or not str(entry.get("detail")).strip()
            ):
                errors.append(f"{case_key}: phase {req!r} missing verified measured subchecks entry")

    execs = row.get("observed_execs")
    expected_execs = row.get("measured_session_exec_count")
    expected_frontend = (
        parts[1]
        if len(parts) > 1 and parts[1] in ("claude", "codex", "pi")
        else None
    )
    if not isinstance(execs, list) or not is_strict_int(expected_execs):
        errors.append(f"{case_key}: missing observed_execs or measured_session_exec_count")
    else:
        if not execs:
            errors.append(f"{case_key}: observed_execs must be non-empty")
        if row_id not in _ZERO_SESSION_ALLOWED_ROWS and int(expected_execs) < 1:
            errors.append(
                f"{case_key}: measured_session_exec_count must be >= 1 (got {expected_execs})"
            )
        errors.extend(
            f"{case_key}: {err}"
            for err in validate_exec_provenance(
                execs,
                expected_session_execs=int(expected_execs),
                expected_frontend=expected_frontend,
                forbidden_sentinels=forbidden_sentinels,
            )
        )
        if row_id == "P15":
            probes = [e for e in execs if isinstance(e, dict) and e.get("role") == "probe"]
            has_old_codex = any(
                canonical_tool_name(e.get("tool"), e.get("executable"), e.get("realpath")) == "codex"
                and CODEX.is_too_old(e.get("version"))
                for e in probes
            )
            has_old_claude = any(
                canonical_tool_name(e.get("tool"), e.get("executable"), e.get("realpath")) == "claude"
                and CLAUDE.is_too_old(e.get("version"))
                for e in probes
            )
            if not has_old_codex:
                errors.append(f"{case_key}: P15 missing too-old codex rejection probe")
            if not has_old_claude:
                errors.append(f"{case_key}: P15 missing too-old claude rejection probe")
        elif row_id == "P16" and expected_frontend == "claude":
            probes = [e for e in execs if isinstance(e, dict) and e.get("role") == "probe"]
            has_old_claude = any(
                canonical_tool_name(e.get("tool"), e.get("executable"), e.get("realpath")) == "claude"
                and CLAUDE.is_too_old(e.get("version"))
                for e in probes
            )
            if not has_old_claude:
                errors.append(f"{case_key}: P16:claude missing too-old claude rejection probe")

    ready_ev = row.get("readiness_evidence")
    if (
        not isinstance(ready_ev, dict)
        or ready_ev.get("checked") is not True
        or ready_ev.get("ready_marker_verified") is not True
        or not is_strict_int(ready_ev.get("verified_launch_count"))
        or int(ready_ev["verified_launch_count"]) < 1
    ):
        errors.append(f"{case_key}: missing or failing readiness_evidence")

    trust_ev = row.get("trust_evidence")
    if (
        not isinstance(trust_ev, dict)
        or trust_ev.get("checked") is not True
        or trust_ev.get("persistent_trust_changed") is not False
    ):
        errors.append(f"{case_key}: missing or failing trust_evidence")

    net_ev = row.get("network_evidence")
    if (
        not isinstance(net_ev, dict)
        or net_ev.get("outbound_denied_verified") is not True
        or net_ev.get("unauthorized_network") is not False
    ):
        errors.append(f"{case_key}: missing or failing network_evidence")

    cleanup_ev = row.get("cleanup_evidence")
    if (
        not isinstance(cleanup_ev, dict)
        or cleanup_ev.get("checked") is not True
        or cleanup_ev.get("child_exited") is not True
        or cleanup_ev.get("sessions_released") is not True
    ):
        errors.append(f"{case_key}: missing or failing cleanup_evidence (sessions_released/child_exited)")

    if row_id in _FRAME_CHECKED_ROWS:
        frame_ev = row.get("frame_evidence")
        if not valid_frame_evidence(frame_ev, allow_empty=False) or not frame_ev["geometry_checked"]:
            errors.append(f"{case_key}: missing or failing frame_evidence")
        elif row_id == "P01" and len(parts) == 4:
            if frame_ev.get("view") != parts[2]:
                errors.append(
                    f"{case_key}: frame_evidence.view {frame_ev.get('view')!r} != {parts[2]!r}"
                )
            if frame_ev.get("side") != parts[3]:
                errors.append(
                    f"{case_key}: frame_evidence.side {frame_ev.get('side')!r} != {parts[3]!r}"
                )

    deliveries = row.get("terminal_deliveries")
    if not is_strict_int(deliveries) or int(deliveries) < 0:
        errors.append(f"{case_key}: invalid terminal_deliveries ({deliveries!r})")
    else:
        max_allowed = max_deliveries.get(row_id, 1)
        if int(deliveries) > max_allowed:
            errors.append(f"{case_key}: duplicate healthy terminal deliveries ({deliveries})")

    if row_id in receiver_rows:
        deliv_ev = row.get("delivery_evidence")
        if not isinstance(deliv_ev, dict) or deliv_ev.get("checked") is not True:
            errors.append(f"{case_key}: missing or unchecked delivery_evidence")
        else:
            measured = deliv_ev.get("terminal_deliveries")
            if not is_strict_int(measured) or measured < 0:
                errors.append(f"{case_key}: invalid delivery_evidence.terminal_deliveries")
            elif measured != deliveries:
                errors.append(
                    f"{case_key}: delivery_evidence.terminal_deliveries disagrees with row terminal_deliveries"
                )
            notices = deliv_ev.get("notices")
            if not is_strict_int(notices) or int(notices) < 0:
                errors.append(f"{case_key}: invalid delivery_evidence.notices ({notices!r})")
            if row_id == "P10":
                if deliveries != 2:
                    errors.append(f"{case_key}: P10 requires 2 healthy terminal deliveries (got {deliveries!r})")
                if notices != 0:
                    errors.append(f"{case_key}: P10 requires 0 cancellation notices (got {notices!r})")
            elif row_id == "P11":
                if notices != 2:
                    errors.append(f"{case_key}: P11 cancellation requires exactly 2 notices (1 per canceled job, got {notices!r})")
                if not is_strict_int(deliveries) or int(deliveries) < 1:
                    errors.append(f"{case_key}: P11 requires FIFO later job delivery >= 1 (got {deliveries!r})")
            elif row_id == "P12":
                if deliveries != 1:
                    errors.append(f"{case_key}: P12 requires 1 preserved answer delivery (got {deliveries!r})")
                if notices != 0:
                    errors.append(f"{case_key}: P12 requires 0 cancellation notices (got {notices!r})")
            elif row_id == "P13":
                if not is_strict_int(notices) or int(notices) < 1:
                    errors.append(f"{case_key}: P13 requires recovery cancellation notice >= 1 (got {notices!r})")
                if not is_strict_int(deliveries) or int(deliveries) < 1:
                    errors.append(f"{case_key}: P13 requires later job delivery >= 1 (got {deliveries!r})")
            elif row_id == "P14":
                if not is_strict_int(deliveries) or int(deliveries) < 1:
                    errors.append(f"{case_key}: P14 requires retry-window delivery >= 1 (got {deliveries!r})")
                if notices != 1:
                    errors.append(f"{case_key}: P14 requires 1 cancellation-notice fault delivery (got {notices!r})")

    if has_disallowed_personal_home_path(row):
        errors.append(f"{case_key}: sanitized row must not contain personal home paths")

    serialized = json.dumps(row, sort_keys=True)
    for sentinel in forbidden_sentinels:
        if sentinel and sentinel in serialized:
            errors.append(f"{case_key}: leaked forbidden sentinel")
    return errors


def validate_suite_report(
    path: pathlib.Path,
    *,
    suite: str,
    expected_revision: str,
    expected_binary_sha256: str | None = None,
    expected_lease_sha256: str | None = None,
    forbidden_sentinels: tuple[str, ...] = (),
) -> list[str]:
    """Validate an entire M1 (56-key) or M2 (88-key) JSONL report."""
    if suite == "m1":
        expected, validator = expected_case_keys(), validate_m1_row
    elif suite == "m2":
        expected, validator = expected_m2_keys(), validate_m2_row
    else:
        return [f"unknown suite: {suite!r}"]
    return validate_report(
        path,
        suite=suite,
        expected=expected,
        validator=validator,
        expected_revision=expected_revision,
        expected_binary_sha256=expected_binary_sha256,
        expected_lease_sha256=expected_lease_sha256,
        forbidden_sentinels=forbidden_sentinels,
    )


def validate_report(
    path: pathlib.Path,
    *,
    suite: str,
    expected: Sequence[str],
    validator: Callable[..., list[str]],
    **limits: Any,
) -> list[str]:
    """Check that a report holds each expected case once, and every row of it."""
    try:
        rows = load_strict_jsonl(path)
    except (OSError, ValueError) as exc:
        return [str(exc)]
    if not rows:
        return [f"{suite} report is empty: {path}"]

    errors: list[str] = []
    seen: set[str] = set()
    for row in rows:
        key = str(row.get("case_key") or row.get("case_id") or "")
        if not key:
            errors.append("row missing case_key")
            continue
        if key in seen:
            errors.append(f"duplicate case_key: {key}")
            continue
        seen.add(key)
        errors.extend(validator(row, **limits))

    expected_set = set(expected)
    missing = sorted(expected_set - seen)
    unexpected = sorted(seen - expected_set)
    if missing:
        errors.append(f"missing {len(missing)} {suite} case(s): {missing[:5]}")
    if unexpected:
        errors.append(f"unexpected {len(unexpected)} {suite} case(s): {unexpected[:5]}")
    return errors
