"""Independent checks of a live-ownership report, on top of the M2 row checks."""
from __future__ import annotations

import pathlib
from typing import Any

from m1_evidence import is_strict_int
from m2_evidence import valid_frame_evidence, validate_m2_row, validate_report
from m3_cases import ANSWERS, KILLED, REQUIRED_PHASES, expected_m3_keys


def validate_m3_row(row: dict[str, Any], **limits: Any) -> list[str]:
    """Violations in one row, without trusting `passed`."""
    errors = validate_m2_row(
        row, required_phases=REQUIRED_PHASES, max_deliveries=ANSWERS,
        receiver_rows=ANSWERS.keys(), **limits,
    )
    case_key = str(row.get("case_key", ""))
    row_id = case_key.split(":", 1)[0]
    if row.get("terminal_deliveries") != ANSWERS.get(row_id, 0):
        errors.append(f"{case_key}: expected {ANSWERS.get(row_id, 0)} delivered answer(s)")
    if not valid_frame_evidence(row.get("frame_evidence"), allow_empty=row_id != "O01"):
        errors.append(f"{case_key}: missing or failing frame_evidence")
    ownership = row.get("ownership_evidence")
    if not isinstance(ownership, dict):
        return [*errors, f"{case_key}: missing ownership_evidence"]
    for field in ("owners_left", "agents_left", "tuis_killed"):
        if not is_strict_int(ownership.get(field)):
            errors.append(f"{case_key}: {field} must be an integer")
    if ownership.get("owners_left") != 0:
        errors.append(f"{case_key}: the ownership record still names an owner")
    if ownership.get("agents_left") != 0:
        errors.append(f"{case_key}: an agent of the case is still running")
    if ownership.get("server_ended") is not True:
        errors.append(f"{case_key}: the shared server did not end")
    if ownership.get("tuis_killed") != KILLED.get(row_id, 0):
        errors.append(f"{case_key}: expected {KILLED.get(row_id, 0)} killed TUI(s)")
    return errors


def validate_m3_report(
    path: pathlib.Path,
    *,
    expected_revision: str,
    expected_binary_sha256: str,
) -> list[str]:
    return validate_report(
        path,
        suite="m3",
        expected=expected_m3_keys(),
        validator=validate_m3_row,
        expected_revision=expected_revision,
        expected_binary_sha256=expected_binary_sha256,
    )
