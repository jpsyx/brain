"""Shared expected-case registry, row validator, and sanitized JSONL writer for M1."""
from __future__ import annotations

import json
import os
import pathlib
from typing import Any

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent.parent
ALL_ROWS: tuple[str, ...] = tuple(f"A{i:02d}" for i in range(1, 11))
FRONTENDS: tuple[str, ...] = ("claude", "codex", "opencode", "pi")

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
    """Single source of truth for expected acceptance case IDs."""
    keys: list[str] = []
    for row in rows:
        if row in ("A01", "A02", "A03", "A04", "A06", "A07", "A08"):
            for frontend in FRONTENDS:
                keys.append(f"{row}:{frontend}")
        elif row == "A05":
            keys.append("A05:opencode")
        elif row == "A09":
            keys.append("A09:claude")
        elif row == "A10":
            keys.append("A10:all")
        else:
            raise ValueError(f"unknown M1 row: {row}")
    return keys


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

    # Forged-pass guards: positive rows cannot claim pass without real evidence.
    if row["passed"]:
        if checks.get("sentinel_triggered", False):
            errors.append("passed row cannot have sentinel_triggered=True")
        if checks.get("trust_prompt_seen", False):
            errors.append("passed row cannot have trust_prompt_seen=True")
        if row["row"] in ("A01", "A02", "A03", "A04", "A05"):
            if counts.get("frontend_turns", 0) < 1:
                errors.append("positive row requires counts.frontend_turns >= 1")
        if row["row"] == "A03":
            if counts.get("final_deliveries", 0) != 1:
                errors.append("A03 requires counts.final_deliveries == 1")
            if not checks.get("accepted_before_stop", False):
                errors.append("A03 requires checks.accepted_before_stop == True")

    # Never retain personal home paths in serialized evidence.
    serialized = json.dumps(row, sort_keys=True)
    if "/Users/" in serialized or "/home/" in serialized:
        errors.append("sanitized row must not contain personal home paths")
    return errors


def validate_matrix_coverage(
    rows: list[dict[str, Any]],
    requested_rows: tuple[str, ...] = ALL_ROWS,
) -> list[str]:
    """Verify exact expected case keys with zero duplicates, zero skips, and valid rows."""
    errors: list[str] = []
    expected = expected_case_keys(requested_rows)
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
