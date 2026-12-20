"""Strict independent validator for M1 (92-key) and M2 (151-key) JSONL evidence."""
from __future__ import annotations

import json
import pathlib
from typing import Any

if __package__:
    from .evidence import expected_case_keys
    from .exec_observer import validate_exec_provenance
    from .m2_cases import REQUIRED_PHASES, expected_m2_keys
else:
    from evidence import expected_case_keys
    from exec_observer import validate_exec_provenance
    from m2_cases import REQUIRED_PHASES, expected_m2_keys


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


def validate_m2_row(
    row: dict[str, Any],
    *,
    expected_revision: str,
    forbidden_sentinels: tuple[str, ...] = (),
) -> list[str]:
    """Independently verify one M2 JSONL row without trusting `passed`."""
    errors: list[str] = []
    case_key = str(row.get("case_key", ""))
    row_id = case_key.split(":", 1)[0] if case_key else ""
    if row.get("revision") != expected_revision:
        errors.append(
            f"{case_key}: revision mismatch ({row.get('revision')} != {expected_revision})"
        )
    if not row.get("binary_sha256"):
        errors.append(f"{case_key}: missing release binary_sha256")
    elapsed = row.get("elapsed_seconds")
    if not isinstance(elapsed, (int, float)) or elapsed < 0:
        errors.append(f"{case_key}: invalid elapsed_seconds")
    if row.get("unauthorized_network"):
        errors.append(f"{case_key}: unauthorized network activity observed")
    if row.get("persistent_trust_changed"):
        errors.append(f"{case_key}: persistent trust state mutated")
    if row.get("passed") is not True:
        errors.append(f"{case_key}: outcome not passed ({row.get('reason', 'unknown')})")

    # Enforce ordered phase occurrence (not mere set membership).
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

    # Independently cross-check exec provenance.
    execs = row.get("observed_execs")
    expected_execs = row.get("measured_session_exec_count")
    if not isinstance(execs, list) or not isinstance(expected_execs, int):
        errors.append(f"{case_key}: missing observed_execs or measured_session_exec_count")
    else:
        errors.extend(
            f"{case_key}: {err}"
            for err in validate_exec_provenance(
                execs,
                expected_session_execs=expected_execs,
                forbidden_sentinels=forbidden_sentinels,
            )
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
                    forbidden_sentinels=forbidden_sentinels,
                )
            )
        else:
            if row.get("passed") is not True:
                errors.append(f"{key}: M1 case did not pass")

    expected_set = set(expected)
    missing = sorted(expected_set - seen)
    unexpected = sorted(seen - expected_set)
    if missing:
        errors.append(f"missing {len(missing)} {suite} case(s): {missing[:5]}")
    if unexpected:
        errors.append(f"unexpected {len(unexpected)} {suite} case(s): {unexpected[:5]}")
    return errors
