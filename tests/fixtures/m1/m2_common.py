"""Shared keys, vt100 parsers, and record builder for M2 public PTY drivers."""
from __future__ import annotations

import pathlib
import time
import unicodedata
from typing import Any, Mapping

if __package__:
    from .frames import FrameSnapshot, default_m2_screen_path
    from .isolated import verify_outbound_denied_once
    from .m2_cases import REQUIRED_PHASES
    from .m2_state import (
        atomic_symlink_swap,
        build_m2_child_env,
        collect_m2_execs,
        query_locked_sessions,
        query_receiver_deliveries,
        query_receiver_jobs,
        run_doctor_isolated,
        seed_panel_side_db,
        seed_tasks_csv,
        seed_workspace_notes,
        verify_sessions_released,
    )
    from .manual import _hash_trust_files, _query_brain_sessions, _query_manual_sessions
    from .runner import FRONTEND_CLI_FLAGS
    from .terminal import observed_case_runs
else:
    from frames import FrameSnapshot, default_m2_screen_path
    from isolated import verify_outbound_denied_once
    from m2_cases import REQUIRED_PHASES
    from m2_state import (
        atomic_symlink_swap,
        build_m2_child_env,
        collect_m2_execs,
        query_locked_sessions,
        query_receiver_deliveries,
        query_receiver_jobs,
        run_doctor_isolated,
        seed_panel_side_db,
        seed_tasks_csv,
        seed_workspace_notes,
        verify_sessions_released,
    )
    from manual import _hash_trust_files, _query_brain_sessions, _query_manual_sessions
    from runner import FRONTEND_CLI_FLAGS
    from terminal import observed_case_runs

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]

CTRL_B = bytes([2])
CTRL_C = bytes([3])
CTRL_D = bytes([4])
CTRL_H = bytes([8])
CTRL_L = bytes([12])
CTRL_M_KITTY = bytes.fromhex("1b 5b 31 30 39 3b 35 75")
CTRL_SHIFT_M_KITTY = bytes.fromhex("1b 5b 31 30 39 3b 36 75")
CTRL_N = bytes([14])
CTRL_P = bytes([16])
CTRL_Q = bytes([17])
CTRL_T = bytes([20])
CTRL_X = bytes([24])
LEGACY_CR = bytes([13])
ESC = bytes([27])
ALT_H = b"\x1bh"
ALT_L = b"\x1bl"
ALT_U = b"\x1bu"
ALT_D = b"\x1bd"
ALT_LBRACKET = b"\x1b[91;3u"
ALT_RBRACKET = b"\x1b[93;3u"
ALT_1 = b"\x1b1"
ALT_2 = b"\x1b2"
ALT_3 = b"\x1b3"
ALT_9 = b"\x1b9"
PGDN = b"\x1b[6~"
PGUP = b"\x1b[5~"
DOWN_ARROW = b"\x1b[B"
UP_ARROW = b"\x1b[A"
assert CTRL_M_KITTY != LEGACY_CR

CANCEL_NOTICE_TEXT = (
    "This request was canceled in Brain. Please send it again if you still need help."
)


def _display_width(ch: str) -> int:
    if unicodedata.combining(ch) or unicodedata.category(ch) == "Cf":
        return 0
    return 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1


def _char_at_display_col(line: str, target_col: int) -> str | None:
    col = 0
    for ch in line:
        if col == target_col:
            return ch
        col += _display_width(ch)
        if col > target_col:
            return None
    return None


def detect_brain_panel_side(snap: FrameSnapshot) -> tuple[str | None, int | None]:
    """Detect rendered Brain panel side (`left`, `right`, or `None` when hidden)."""
    if len(snap.lines) < 10 or snap.cols < 20:
        return (None, None)
    top = snap.lines[0]
    col = 0
    for ch in top:
        corner_col = col
        col += _display_width(ch)
        if ch not in ("┌", "╭", "┏"):
            continue
        border_rows = sum(
            1
            for row in snap.lines[1:9]
            if _char_at_display_col(row, corner_col) in ("│", "┃")
        )
        if border_rows >= 6:
            if corner_col <= 2:
                return ("left", corner_col)
            if corner_col >= (snap.cols // 2) - 4:
                return ("right", corner_col)
    return (None, None)


def detect_main_view(snap: FrameSnapshot) -> str | None:
    """Detect active rendered main view (`tasks`, `search`, `logs`) from visible header cells."""
    if not snap.lines:
        return None
    for text in (snap.lines[0], "\n".join(snap.lines[:3])):
        if "Brain TUI logs" in text or "Receiver logs" in text:
            return "logs"
        if "BRAIN · search" in text or "BRAIN · tree" in text or ("BRAIN" in text and "search" in text):
            return "search"
        if "TASKS" in text:
            return "tasks"
    return None


def require_m2_screen() -> pathlib.Path:
    helper = default_m2_screen_path(REPO_ROOT)
    if not helper.is_file():
        raise FileNotFoundError(f"missing m2_screen helper: {helper}")
    return helper


def build_m2_record(
    *,
    case_key: str,
    revision: str,
    binary_sha: str,
    started: float,
    ok: bool,
    subchecks: dict[str, dict[str, Any]],
    execs: list[dict[str, object]],
    session_execs: int,
    frames_observed: int,
    max_seq: int,
    geometry_checked: bool,
    trust_unchanged: bool,
    child_exited: bool,
    sessions_released: bool,
    reason: str,
    real_components: list[str],
    simulated_components: list[str],
    ready_launch_count: int = 0,
    terminal_deliveries: int = 0,
    notices: int = 0,
    is_receiver: bool = False,
    frame_extra: dict[str, Any] | None = None,
    outbound_denied_verified: bool | None = None,
    unauthorized_network: bool = False,
    required_phases: Mapping[str, tuple[str, ...]] = REQUIRED_PHASES,
) -> dict[str, Any]:
    row_id = case_key.split(":", 1)[0]
    required = required_phases[row_id]
    phases = [p for p in required if subchecks.get(p, {}).get("ok") is True]
    elapsed = max(0.001, round(time.monotonic() - started, 4))
    runs = observed_case_runs()
    eff_outbound_denied = (
        outbound_denied_verified
        if outbound_denied_verified is not None
        else (verify_outbound_denied_once() and all(r.loopback_only for r in runs))
    )
    frame_ev: dict[str, Any] = {
        "frames_observed": frames_observed,
        "max_seq": max_seq,
        "geometry_checked": geometry_checked,
    }
    if frame_extra:
        frame_ev.update(frame_extra)
    passed = (
        ok
        and len(phases) == len(required)
        and trust_unchanged
        and child_exited
        and sessions_released
        and session_execs >= 1
        and ready_launch_count >= 1
        and eff_outbound_denied
        and not unauthorized_network
    )
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": binary_sha,
        "elapsed_seconds": elapsed,
        "real_components": real_components,
        "simulated_components": simulated_components,
        "phases": phases,
        "subchecks": subchecks,
        "observed_execs": execs,
        "measured_session_exec_count": session_execs,
        "terminal_deliveries": terminal_deliveries,
        "frame_evidence": frame_ev,
        "readiness_evidence": {
            "checked": True,
            "ready_marker_verified": ready_launch_count >= 1,
            "verified_launch_count": ready_launch_count,
        },
        "trust_evidence": {"checked": True, "persistent_trust_changed": not trust_unchanged},
        "network_evidence": {
            "outbound_denied_verified": eff_outbound_denied,
            "unauthorized_network": unauthorized_network,
        },
        "delivery_evidence": {
            "checked": is_receiver,
            "terminal_deliveries": terminal_deliveries,
            "notices": notices,
        },
        "cleanup_evidence": {
            "checked": True,
            "child_exited": child_exited,
            "sessions_released": sessions_released,
        },
        "unauthorized_network": unauthorized_network,
        "persistent_trust_changed": not trust_unchanged,
        "passed": passed,
        "reason": "ok" if passed else reason,
    }


__all__ = [
    "ALT_1", "ALT_2", "ALT_9", "ALT_D", "ALT_H", "ALT_L", "ALT_LBRACKET", "ALT_RBRACKET", "ALT_U",
    "CANCEL_NOTICE_TEXT", "CTRL_B", "CTRL_C", "CTRL_D", "CTRL_H", "CTRL_L", "CTRL_M_KITTY",
    "CTRL_N", "CTRL_P", "CTRL_Q", "CTRL_SHIFT_M_KITTY", "CTRL_T", "CTRL_X", "DOWN_ARROW",
    "ESC", "FRONTEND_CLI_FLAGS", "LEGACY_CR", "PGDN", "PGUP", "REPO_ROOT", "UP_ARROW",
    "_hash_trust_files", "_query_brain_sessions", "_query_manual_sessions",
    "atomic_symlink_swap", "build_m2_child_env", "build_m2_record", "collect_m2_execs",
    "detect_brain_panel_side", "detect_main_view", "query_locked_sessions",
    "query_receiver_deliveries", "query_receiver_jobs", "require_m2_screen",
    "run_doctor_isolated", "seed_panel_side_db", "seed_tasks_csv", "seed_workspace_notes",
    "verify_sessions_released",
]
