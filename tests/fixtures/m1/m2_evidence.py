"""Strict independent validator for M1 (92-key) and M2 (151-key) JSONL evidence."""
from __future__ import annotations

import json
import pathlib
import re
from typing import Any

if __package__:
    from .evidence import expected_case_keys
    from .exec_observer import FORBIDDEN_EXEC_KEYS, validate_exec_provenance
    from .m2_cases import REQUIRED_PHASES, expected_m2_keys
else:
    from evidence import expected_case_keys
    from exec_observer import FORBIDDEN_EXEC_KEYS, validate_exec_provenance
    from m2_cases import REQUIRED_PHASES, expected_m2_keys

_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_FORBIDDEN_ROW_KEYS: frozenset[str] = frozenset(FORBIDDEN_EXEC_KEYS)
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


def _scan_forbidden_keys(obj: object, prefix: str = "") -> list[str]:
    found: list[str] = []
    if isinstance(obj, dict):
        for key, value in obj.items():
            if key in _FORBIDDEN_ROW_KEYS:
                found.append(f"{prefix}{key}")
            found.extend(_scan_forbidden_keys(value, f"{prefix}{key}."))
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            found.extend(_scan_forbidden_keys(item, f"{prefix}[{idx}]."))
    return found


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


def _check_binary_digest(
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

    for bad in _scan_forbidden_keys(row):
        errors.append(f"{case_key}: forbidden raw data key {bad!r}")

    if row.get("revision") != expected_revision:
        errors.append(
            f"{case_key}: revision mismatch ({row.get('revision')} != {expected_revision})"
        )
    errors.extend(_check_binary_digest(row, case_key, expected_binary_sha256))

    elapsed_ms = row.get("elapsed_ms")
    if (
        not isinstance(elapsed_ms, (int, float))
        or isinstance(elapsed_ms, bool)
        or elapsed_ms <= 0
    ):
        errors.append(f"{case_key}: invalid non-positive elapsed_ms ({elapsed_ms!r})")

    if not isinstance(row.get("frontend_version"), str) or not str(row.get("frontend_version")).strip():
        errors.append(f"{case_key}: missing frontend_version")

    counts = row.get("counts")
    if not isinstance(counts, dict) or not counts:
        errors.append(f"{case_key}: missing measured counts object")

    checks = row.get("checks")
    if not isinstance(checks, dict) or not checks:
        errors.append(f"{case_key}: missing measured checks object")
    else:
        if checks.get("sentinel_triggered") is True:
            errors.append(f"{case_key}: sentinel_triggered was true")
        if checks.get("trust_prompt_seen") is True:
            errors.append(f"{case_key}: trust_prompt_seen was true")
        if checks.get("source_trust_unchanged") is False:
            errors.append(f"{case_key}: persistent trust state mutated")
        is_codex_forced_failure = (
            row_id == "A03"
            and ":codex:" in case_key
            and case_key.endswith(":forced-failure")
        )
        if row_id in ("A01", "A02", "A03", "A04", "A05") and not is_codex_forced_failure:
            if checks.get("ready_marker_verified") is not True:
                errors.append(f"{case_key}: missing verified ready_marker_verified=true")

    net_ev = row.get("network_evidence")
    if not isinstance(net_ev, dict) or net_ev.get("outbound_denied_verified") is not True or net_ev.get("unauthorized_network") is not False:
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
        if row_id in ("A01", "A02", "A03", "A04", "A05", "A09") and session_count < 1:
            errors.append(f"{case_key}: expected at least 1 observed session exec")

    if row.get("passed") is not True:
        errors.append(f"{case_key}: M1 outcome not passed ({row.get('reason', 'unknown')})")

    serialized = json.dumps(row, sort_keys=True)
    for sentinel in forbidden_sentinels:
        if sentinel and sentinel in serialized:
            errors.append(f"{case_key}: leaked forbidden sentinel")

    return errors


def validate_m2_row(
    row: dict[str, Any],
    *,
    expected_revision: str,
    expected_binary_sha256: str | None = None,
    forbidden_sentinels: tuple[str, ...] = (),
) -> list[str]:
    """Independently verify one M2 JSONL row without trusting `passed`."""
    errors: list[str] = []
    case_key = str(row.get("case_key", ""))
    row_id = case_key.split(":", 1)[0] if case_key else ""

    for bad in _scan_forbidden_keys(row):
        errors.append(f"{case_key}: forbidden raw data key {bad!r}")

    if row.get("revision") != expected_revision:
        errors.append(
            f"{case_key}: revision mismatch ({row.get('revision')} != {expected_revision})"
        )
    errors.extend(_check_binary_digest(row, case_key, expected_binary_sha256))

    elapsed = row.get("elapsed_seconds")
    if (
        not isinstance(elapsed, (int, float))
        or isinstance(elapsed, bool)
        or elapsed <= 0
    ):
        errors.append(f"{case_key}: invalid non-positive elapsed_seconds ({elapsed!r})")

    if row.get("unauthorized_network") is not False:
        errors.append(f"{case_key}: unauthorized_network must be explicitly false")
    if row.get("persistent_trust_changed") is not False:
        errors.append(f"{case_key}: persistent_trust_changed must be explicitly false")
    if row.get("passed") is not True:
        errors.append(f"{case_key}: outcome not passed ({row.get('reason', 'unknown')})")

    # Enforce ordered phase occurrence AND measured subchecks per required phase.
    required = REQUIRED_PHASES.get(row_id, ())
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
            ):
                errors.append(
                    f"{case_key}: phase {req!r} missing verified measured subchecks entry"
                )

    # Independently cross-check exec provenance.
    execs = row.get("observed_execs")
    expected_execs = row.get("measured_session_exec_count")
    parts = case_key.split(":")
    expected_frontend = (
        parts[1]
        if len(parts) > 1 and parts[1] in ("claude", "codex", "opencode", "pi")
        else None
    )
    if (
        not isinstance(execs, list)
        or not isinstance(expected_execs, int)
        or isinstance(expected_execs, bool)
    ):
        errors.append(f"{case_key}: missing observed_execs or measured_session_exec_count")
    else:
        if not execs:
            errors.append(f"{case_key}: observed_execs must be non-empty")
        if row_id not in _ZERO_SESSION_ALLOWED_ROWS and expected_execs < 1:
            errors.append(
                f"{case_key}: measured_session_exec_count must be >= 1 (got {expected_execs})"
            )
        errors.extend(
            f"{case_key}: {err}"
            for err in validate_exec_provenance(
                execs,
                expected_session_execs=expected_execs,
                expected_frontend=expected_frontend,
                forbidden_sentinels=forbidden_sentinels,
            )
        )

    # Security, trust, network, frame, delivery, and cleanup evidence blocks.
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
        if (
            not isinstance(frame_ev, dict)
            or not isinstance(frame_ev.get("frames_observed"), int)
            or int(frame_ev["frames_observed"]) < 1
            or frame_ev.get("geometry_checked") is not True
        ):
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

    if row_id in _RECEIVER_ROWS:
        deliv_ev = row.get("delivery_evidence")
        if not isinstance(deliv_ev, dict) or deliv_ev.get("checked") is not True:
            errors.append(f"{case_key}: missing or unchecked delivery_evidence")
        else:
            if deliv_ev.get("terminal_deliveries") != row.get("terminal_deliveries"):
                errors.append(
                    f"{case_key}: delivery_evidence.terminal_deliveries disagrees with row terminal_deliveries"
                )
            if row_id == "P11":
                if deliv_ev.get("notices") != 1:
                    errors.append(
                        f"{case_key}: P11 cancellation requires exactly 1 notice (got {deliv_ev.get('notices')!r})"
                    )
                if not isinstance(row.get("terminal_deliveries"), int) or int(row["terminal_deliveries"]) < 1:
                    errors.append(
                        f"{case_key}: P11 requires FIFO later job delivery >= 1 (got {row.get('terminal_deliveries')!r})"
                    )

    # Terminal delivery uniqueness guard.
    deliveries = row.get("terminal_deliveries")
    if isinstance(deliveries, int) and deliveries > 1:
        errors.append(f"{case_key}: duplicate healthy terminal deliveries ({deliveries})")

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
    forbidden_sentinels: tuple[str, ...] = (),
) -> list[str]:
    """Validate an entire M1 (92-key) or M2 (151-key) JSONL report."""
    try:
        rows = load_strict_jsonl(path)
    except (OSError, ValueError) as exc:
        return [str(exc)]
    if not rows:
        return [f"{suite} report is empty: {path}"]

    if suite == "m1":
        expected = expected_case_keys()
        key_field = "case_key"
    elif suite == "m2":
        expected = expected_m2_keys()
        key_field = "case_key"
    else:
        return [f"unknown suite: {suite!r}"]

    errors: list[str] = []
    seen: set[str] = set()
    for row in rows:
        key = str(row.get(key_field) or row.get("case_id") or "")
        if not key:
            errors.append("row missing case_key")
            continue
        if key in seen:
            errors.append(f"duplicate case_key: {key}")
            continue
        seen.add(key)
        if suite == "m2":
            errors.extend(
                validate_m2_row(
                    row,
                    expected_revision=expected_revision,
                    expected_binary_sha256=expected_binary_sha256,
                    forbidden_sentinels=forbidden_sentinels,
                )
            )
        else:
            errors.extend(
                validate_m1_row(
                    row,
                    expected_revision=expected_revision,
                    expected_binary_sha256=expected_binary_sha256,
                    forbidden_sentinels=forbidden_sentinels,
                )
            )

    expected_set = set(expected)
    missing = sorted(expected_set - seen)
    unexpected = sorted(seen - expected_set)
    if missing:
        errors.append(f"missing {len(missing)} {suite} case(s): {missing[:5]}")
    if unexpected:
        errors.append(f"unexpected {len(unexpected)} {suite} case(s): {unexpected[:5]}")
    return errors
