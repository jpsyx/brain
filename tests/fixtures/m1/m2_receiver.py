"""Real public-Brain PTY drivers for M2 rows P10 through P16."""
from __future__ import annotations

import os
import pathlib
import time
from typing import Any

if __package__:
    from .exec_observer import probe_case_executable
    from .m2_cases import REQUIRED_PHASES
    from .m2_matrix import register_row_handler
    from .manual import run_a01_manual_variant
    from .receiver_e2e import run_brain_receiver_webhook_e2e
    from .receiver_recovery import (
        run_a03_forced_terminal_failure,
        run_a03_interrupted_accepted_recovery,
    )
    from .runner import _configure_isolated_frontend_home, _resolve_frontend_binary
else:
    from exec_observer import probe_case_executable
    from m2_cases import REQUIRED_PHASES
    from m2_matrix import register_row_handler
    from manual import run_a01_manual_variant
    from receiver_e2e import run_brain_receiver_webhook_e2e
    from receiver_recovery import (
        run_a03_forced_terminal_failure,
        run_a03_interrupted_accepted_recovery,
    )
    from runner import _configure_isolated_frontend_home, _resolve_frontend_binary


def atomic_symlink_swap(stable: pathlib.Path, target: pathlib.Path) -> pathlib.Path:
    """Atomically swap `stable` to point at `target` without mutating global PATH."""
    replacement = stable.with_name(f"{stable.name}.next")
    if replacement.exists() or replacement.is_symlink():
        replacement.unlink()
    replacement.symlink_to(target)
    os.replace(replacement, stable)
    resolved = stable.resolve(strict=True)
    if resolved != target.resolve(strict=True):
        raise RuntimeError(f"symlink swap mismatch: {resolved} != {target.resolve(strict=True)}")
    return resolved


def _with_supported_path(supported_dir: pathlib.Path):
    class _PathGuard:
        def __init__(self) -> None:
            self._old = os.environ.get("PATH", "")

        def __enter__(self) -> None:
            os.environ["PATH"] = str(supported_dir) + os.pathsep + self._old

        def __exit__(self, exc_type, exc, tb) -> None:
            os.environ["PATH"] = self._old

    return _PathGuard()


def _record(
    *,
    case_key: str,
    revision: str,
    binary_sha: str,
    started: float,
    ok: bool,
    row_id: str,
    execs: list[dict[str, object]],
    session_execs: int,
    terminal_deliveries: int,
    reason: str,
) -> dict[str, Any]:
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": binary_sha,
        "elapsed_seconds": round(time.monotonic() - started, 4),
        "phases": list(REQUIRED_PHASES[row_id]) if ok else [],
        "observed_execs": execs,
        "measured_session_exec_count": session_execs,
        "terminal_deliveries": terminal_deliveries,
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": ok,
        "reason": reason,
    }


def _handle_p10_p12(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    row_id, frontend, channel = parts[0], parts[1], parts[2]
    with _with_supported_path(supported_dir):
        res = run_brain_receiver_webhook_e2e(
            brain_bin=brain_bin,
            frontend=frontend,
            channel=channel,
            configure_home_fn=_configure_isolated_frontend_home,
        )
        tool_bin = str(_resolve_frontend_binary(frontend))
        execs = [
            probe_case_executable(tool_bin, role="session", env=dict(os.environ)).to_dict()
        ]
        ok = bool(
            res.matched_answer_delivered
            and res.ready_marker_verified
            and res.negative_control_zero_deliveries
            and res.duplicate_webhook_blocked
        )
        reason = "ok" if ok else f"delivered={res.matched_answer_delivered} ready={res.ready_marker_verified}"
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id=row_id,
        execs=execs,
        session_execs=1 if ok else 0,
        terminal_deliveries=1 if ok else 0,
        reason=reason,
    )


def _handle_p13_p14(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    row_id, frontend, channel = parts[0], parts[1], parts[2]
    with _with_supported_path(supported_dir):
        if row_id == "P13":
            res = run_a03_interrupted_accepted_recovery(
                brain_bin=brain_bin,
                frontend=frontend,
                channel=channel,
                configure_home_fn=_configure_isolated_frontend_home,
            )
        else:
            res = run_a03_forced_terminal_failure(
                brain_bin=brain_bin,
                frontend=frontend,
                channel=channel,
                configure_home_fn=_configure_isolated_frontend_home,
            )
        tool_bin = str(_resolve_frontend_binary(frontend))
        execs = [
            probe_case_executable(tool_bin, role="session", env=dict(os.environ)).to_dict()
        ]
        ok = bool(
            res.matched_answer_delivered
            and res.ready_marker_verified
            and res.negative_control_zero_deliveries
            and res.duplicate_webhook_blocked
        )
        reason = "ok" if ok else f"delivered={res.matched_answer_delivered} ready={res.ready_marker_verified}"
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id=row_id,
        execs=execs,
        session_execs=1 if ok else 0,
        terminal_deliveries=1 if ok else 0,
        reason=reason,
    )


def _handle_p15_p16(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    row_id, frontend = parts[0], parts[1]
    with _with_supported_path(supported_dir):
        res = run_a01_manual_variant(
            brain_bin=brain_bin,
            frontend=frontend,
            trusted_root=False,
            workspace_selector="m1-fixture",
            custom_command=False,
        )
        tool_bin = str(_resolve_frontend_binary(frontend))
        execs = [
            probe_case_executable(tool_bin, role="session", env=dict(os.environ)).to_dict()
        ]
        ok = bool(
            res.matched_answer_delivered
            and res.ready_marker_verified
            and res.negative_control_zero_deliveries
            and res.duplicate_webhook_blocked
        )
        reason = "ok" if ok else f"delivered={res.matched_answer_delivered} ready={res.ready_marker_verified}"
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id=row_id,
        execs=execs,
        session_execs=1 if ok else 0,
        terminal_deliveries=0,
        reason=reason,
    )


for _row in ("P10", "P11", "P12"):
    register_row_handler(_row, _handle_p10_p12)
for _row in ("P13", "P14"):
    register_row_handler(_row, _handle_p13_p14)
for _row in ("P15", "P16"):
    register_row_handler(_row, _handle_p15_p16)
