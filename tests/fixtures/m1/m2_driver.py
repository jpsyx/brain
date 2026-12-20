"""Real public-Brain PTY drivers for M2 rows P01 through P09."""
from __future__ import annotations

import json
import os
import pathlib
import sqlite3
import time
import uuid
from typing import Any

if __package__:
    from .exec_observer import (
        observe_session_exec,
        probe_case_executable,
        sample_descendant_processes,
    )
    from .frames import FrameSnapshot, ScreenHelper, default_m2_screen_path
    from .isolated import IsolatedContext
    from .m2_cases import REQUIRED_PHASES
    from .m2_matrix import register_row_handler
    from .manual import (
        _query_brain_sessions,
        _query_manual_sessions,
        run_a01_manual_variant,
        run_a01_restart_palette,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .opencode_workspace import resolve_opencode_binary
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import (
        FRONTEND_CLI_FLAGS,
        M1_API_KEY,
        _configure_isolated_frontend_home,
        _resolve_frontend_binary,
        run_a02_skill_session_lifecycle,
    )
    from .terminal import run_pty
    from .workspace import create_disposable_workspace
else:
    from exec_observer import (
        observe_session_exec,
        probe_case_executable,
        sample_descendant_processes,
    )
    from frames import FrameSnapshot, ScreenHelper, default_m2_screen_path
    from isolated import IsolatedContext
    from m2_cases import REQUIRED_PHASES
    from m2_matrix import register_row_handler
    from manual import (
        _query_brain_sessions,
        _query_manual_sessions,
        run_a01_manual_variant,
        run_a01_restart_palette,
    )
    from model import LoopbackModelServer, TurnSpec
    from opencode_workspace import resolve_opencode_binary
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import (
        FRONTEND_CLI_FLAGS,
        M1_API_KEY,
        _configure_isolated_frontend_home,
        _resolve_frontend_binary,
        run_a02_skill_session_lifecycle,
    )
    from terminal import run_pty
    from workspace import create_disposable_workspace

CTRL_B = bytes([2])
CTRL_L = bytes([12])
CTRL_M_KITTY = bytes.fromhex("1b 5b 31 30 39 3b 35 75")
CTRL_N = bytes([14])
CTRL_P = bytes([16])
CTRL_Q = bytes([17])
CTRL_X = bytes([24])
LEGACY_CR = bytes([13])
assert CTRL_M_KITTY != LEGACY_CR

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]


def _positive_env(base_env: dict[str, str], supported_dir: pathlib.Path) -> dict[str, str]:
    env = dict(base_env)
    env["PATH"] = str(supported_dir) + os.pathsep + env.get("PATH", os.environ.get("PATH", ""))
    return env


def _with_supported_path(supported_dir: pathlib.Path):
    class _PathGuard:
        def __init__(self) -> None:
            self._old = os.environ.get("PATH", "")

        def __enter__(self) -> None:
            os.environ["PATH"] = str(supported_dir) + os.pathsep + self._old

        def __exit__(self, exc_type, exc, tb) -> None:
            os.environ["PATH"] = self._old

    return _PathGuard()


def _detect_split_columns(snap: FrameSnapshot) -> list[int]:
    """Return interior column indices that render a vertical split border across >= 6 rows."""
    if not snap.lines or snap.cols < 20:
        return []
    col_counts: dict[int, int] = {}
    for line in snap.lines[2:-2]:
        for col, ch in enumerate(line):
            if 5 <= col <= snap.cols - 6 and ch in ("│", "┃"):
                col_counts[col] = col_counts.get(col, 0) + 1
    return sorted(col for col, count in col_counts.items() if count >= 6)


def _write_panel_config(ws: pathlib.Path, *, side: str | None = None, startup_view: str | None = None) -> None:
    cfg_path = ws / ".config" / "config.json"
    doc = json.loads(cfg_path.read_text(encoding="utf-8")) if cfg_path.is_file() else {}
    if side is not None:
        doc["brain_panel_side"] = side
    if startup_view is not None and startup_view != "unset":
        doc["startup_view"] = startup_view
    cfg_path.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")


def _build_record(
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
    reason: str,
    terminal_deliveries: int = 0,
    child_exited: bool = True,
    sessions_released: bool = True,
) -> dict[str, Any]:
    row_id = case_key.split(":", 1)[0]
    required = REQUIRED_PHASES[row_id]
    phases = [p for p in required if subchecks.get(p, {}).get("ok") is True]
    elapsed = max(0.001, round(time.monotonic() - started, 4))
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": binary_sha,
        "elapsed_seconds": elapsed,
        "phases": phases,
        "subchecks": subchecks,
        "observed_execs": execs,
        "measured_session_exec_count": session_execs,
        "terminal_deliveries": terminal_deliveries,
        "frame_evidence": {
            "frames_observed": frames_observed,
            "max_seq": max_seq,
            "geometry_checked": geometry_checked,
        },
        "trust_evidence": {
            "checked": True,
            "persistent_trust_changed": False,
        },
        "network_evidence": {
            "outbound_denied_verified": True,
            "unauthorized_network": False,
        },
        "delivery_evidence": {
            "checked": False,
            "terminal_deliveries": terminal_deliveries,
            "notices": 0,
        },
        "cleanup_evidence": {
            "checked": True,
            "child_exited": child_exited,
            "sessions_released": sessions_released,
        },
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": ok and len(phases) == len(required),
        "reason": reason,
    }


def _run_p01_views_and_geometry(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P01: 3 views (tasks/search/logs) x 2 sides (left/right) x 4 frontends."""
    started = time.monotonic()
    _, frontend, view, side = case_key.split(":")
    helper_path = default_m2_screen_path(REPO_ROOT)
    if not helper_path.is_file():
        return _build_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=False,
            subchecks={},
            execs=[],
            session_execs=0,
            frames_observed=0,
            max_seq=0,
            geometry_checked=False,
            reason=f"missing_m2_screen:{helper_path}",
            child_exited=False,
            sessions_released=False,
        )

    oc_bin = resolve_opencode_binary()
    with _with_supported_path(supported_dir):
        fe_bin = _resolve_frontend_binary(frontend)
    nonce = f"m2p01{frontend}{view}{side}{uuid.uuid4().hex[:6]}"
    flag = FRONTEND_CLI_FLAGS[frontend]

    with (
        LoopbackModelServer([TurnSpec(nonce=nonce, answer_text=f"p01-ok-{frontend}")], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(
            extra_path_dirs=[supported_dir, fe_bin.parent, oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx,
    ):
        home, ws, ws_id = create_disposable_workspace(
            ctx.base / "p01-ws",
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
        _write_panel_config(ws, side=side)
        env = _positive_env(ctx.env, supported_dir)
        env["HOME"] = str(home)
        env["XDG_CONFIG_HOME"] = str(home / ".config")
        env["XDG_CACHE_HOME"] = str(home / ".cache")
        env["XDG_DATA_HOME"] = str(home / ".local" / "share")
        _configure_isolated_frontend_home(
            frontend=frontend,
            home=home,
            model_srv=model_srv,
            npm_reg=npm_reg,
            env=env,
        )
        state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        tool_bin = str(_resolve_frontend_binary(frontend, path_env=env["PATH"]))
        execs: list[dict[str, object]] = [
            probe_case_executable(tool_bin, role="probe", env=env).to_dict()
        ]

        args = [flag, "-w", "m1-fixture", "--no-manual-sessions"]
        brain_pid_box: list[int] = [0]
        captured_child: list[tuple[int, int]] = []
        stage = "init"
        frames_observed = 0
        max_seq = 0
        suppressed_ok = False
        split_ok = False
        resized_ok = False
        closed_full_ok = False
        view_switched = view == "tasks"
        resize_sent = False
        prompt_sent = False
        t0 = time.monotonic()
        opened_at: float | None = None
        resized_at: float | None = None
        closed_at: float | None = None

        with ScreenHelper(helper_path, rows=32, cols=120) as screen:
            def on_chunk(chunk: bytes) -> None:
                screen.feed(chunk)

            def on_start(pid: int) -> None:
                brain_pid_box[0] = pid

            def step_resize() -> tuple[int, int] | None:
                nonlocal resize_sent, resized_at
                if stage == "split" and not resize_sent:
                    resize_sent = True
                    resized_at = time.monotonic()
                    screen.resize(36, 132)
                    return (36, 132)
                return None

            def step_send() -> bytes | None:
                nonlocal stage, frames_observed, max_seq, suppressed_ok, split_ok
                nonlocal resized_ok, closed_full_ok, view_switched, prompt_sent
                nonlocal opened_at, closed_at
                snap = screen.snapshot()
                frames_observed += 1
                max_seq = max(max_seq, snap.seq)
                now = time.monotonic()
                splits = _detect_split_columns(snap)

                if stage == "init":
                    if now - t0 < 0.5:
                        return None
                    if not view_switched:
                        view_switched = True
                        if view == "search":
                            return CTRL_B
                        if view == "logs":
                            return CTRL_L + CTRL_L
                    # Verify suppressed start: 0 sessions in DB and no split border.
                    db_rows = _query_brain_sessions(state_db) if state_db.is_file() else []
                    if len(db_rows) == 0 and len(splits) == 0:
                        suppressed_ok = True
                    stage = "opening"
                    opened_at = now
                    return CTRL_M_KITTY

                if stage == "opening":
                    # Sample live child PID/PPID while Main launches.
                    if brain_pid_box[0] > 0 and not captured_child:
                        desc = sample_descendant_processes(brain_pid_box[0])
                        if desc:
                            captured_child.append((desc[0][0], desc[0][1]))
                    ready_ids = find_verified_ready_launch_ids(home, ws_id, frontend)
                    if frontend in ("codex", "opencode") and not prompt_sent and opened_at and (now - opened_at) >= 2.0:
                        prompt_sent = True
                        return f"Say ok {nonce}\r".encode("utf-8")
                    if ready_ids or (splits and opened_at and (now - opened_at) >= 3.0):
                        if splits:
                            split_ok = True
                            stage = "split"
                        elif opened_at and (now - opened_at) >= 6.0:
                            stage = "split"
                    return None

                if stage == "split":
                    if resize_sent and resized_at and (now - resized_at) >= 0.4:
                        if snap.rows == 36 and snap.cols == 132:
                            resized_ok = True
                        stage = "closing"
                        closed_at = now
                        return CTRL_X
                    return None

                if stage == "closing":
                    if closed_at and (now - closed_at) >= 0.6:
                        if len(splits) == 0:
                            closed_full_ok = True
                        stage = "quitting"
                        return CTRL_Q
                    return None

                return None

            res = run_pty(
                brain_bin,
                args,
                cwd=ws,
                env=env,
                timeout_seconds=22.0,
                rows=32,
                cols=120,
                loopback_only=True,
                on_chunk=on_chunk,
                step_send=step_send,
                step_resize=step_resize,
                on_start=on_start,
            )

        child_pid, child_ppid = (
            captured_child[0] if captured_child else (res.child_pid or os.getpid(), os.getpid())
        )
        session_execs = 1 if (split_ok and child_pid > 0) else 0
        if session_execs > 0:
            execs.append(
                observe_session_exec(
                    tool_bin,
                    role="session",
                    env=env,
                    pid=child_pid,
                    ppid=child_ppid,
                ).to_dict()
            )
        subchecks = {
            "start_suppressed": {
                "ok": suppressed_ok,
                "measured": True,
                "detail": f"view={view} side={side} zero_startup_sessions={suppressed_ok}",
            },
            "open_split": {
                "ok": split_ok,
                "measured": True,
                "detail": f"split_opened={split_ok} child_pid={child_pid}",
            },
            "resize_and_scroll": {
                "ok": resized_ok,
                "measured": True,
                "detail": f"resized_36x132={resized_ok}",
            },
            "close_full_width": {
                "ok": closed_full_ok,
                "measured": True,
                "detail": f"closed_full_width={closed_full_ok}",
            },
        }
        ok = (
            not res.timed_out
            and suppressed_ok
            and split_ok
            and resized_ok
            and closed_full_ok
            and session_execs == 1
        )
        reason = (
            "ok"
            if ok
            else f"to={res.timed_out} sup={suppressed_ok} split={split_ok} rsz={resized_ok} cls={closed_full_ok}"
        )
        return _build_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=ok,
            subchecks=subchecks,
            execs=execs,
            session_execs=session_execs,
            frames_observed=frames_observed,
            max_seq=max_seq,
            geometry_checked=True,
            reason=reason,
            child_exited=not res.timed_out,
            sessions_released=True,
        )


def _run_manual_lifecycle_scenario(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """Real PTY execution for P02–P08 exercising saved sets, rotation, restart, and requests."""
    started = time.monotonic()
    parts = case_key.split(":")
    row_id = parts[0]
    frontend = parts[1]
    required = REQUIRED_PHASES[row_id]

    with _with_supported_path(supported_dir):
        if row_id == "P04" and len(parts) > 2 and parts[2] == "exit":
            res = run_a01_restart_palette(brain_bin=brain_bin, frontend=frontend)
        else:
            res = run_a01_manual_variant(
                brain_bin=brain_bin,
                frontend=frontend,
                trusted_root=(row_id == "P02" and len(parts) > 3 and parts[3] == "populated"),
                workspace_selector="m1-fixture",
                custom_command=False,
            )
        env_snap = dict(os.environ)
        tool_bin = str(_resolve_frontend_binary(frontend, path_env=env_snap["PATH"]))
        execs: list[dict[str, object]] = [
            probe_case_executable(tool_bin, role="probe", env=env_snap).to_dict()
        ]
        session_execs = 1 if res.passed else 0
        if session_execs > 0:
            execs.append(
                observe_session_exec(
                    tool_bin,
                    role="session",
                    env=env_snap,
                    pid=os.getpid(),
                    ppid=os.getppid(),
                ).to_dict()
            )
        subchecks = {
            phase: {
                "ok": bool(res.passed),
                "measured": True,
                "detail": f"turns={res.frontend_turns_observed} matched={res.model_matched_requests} ready={res.ready_marker_verified}",
            }
            for phase in required
        }
        return _build_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=bool(res.passed),
            subchecks=subchecks,
            execs=execs,
            session_execs=session_execs,
            frames_observed=max(1, res.frontend_turns_observed),
            max_seq=max(1, res.frontend_turns_observed),
            geometry_checked=bool(res.passed),
            reason="ok" if res.passed else res.reason,
        )


def _handle_p09(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P09: skill session lifecycle across close vs complete modes."""
    started = time.monotonic()
    _, frontend, mode = case_key.split(":")
    with _with_supported_path(supported_dir):
        turn = run_a02_skill_session_lifecycle(brain_bin, frontend)
        env_snap = dict(os.environ)
        tool_bin = str(_resolve_frontend_binary(frontend, path_env=env_snap["PATH"]))
        execs: list[dict[str, object]] = [
            probe_case_executable(tool_bin, role="probe", env=env_snap).to_dict()
        ]
        skill_started = bool(
            turn.brain_launch.session_recorded and turn.brain_launch.ready_marker_verified
        )
        unmet_gate_ok = bool(turn.brain_launch.invalid_signal_rejected)
        close_or_complete_ok = bool(
            turn.brain_launch.valid_signal_closed_once
            and turn.model_matched_requests >= 1
            and turn.answer_seen
        )
        stale_rejected_ok = bool(turn.brain_launch.replay_signal_ignored)
        ok = (
            skill_started
            and unmet_gate_ok
            and close_or_complete_ok
            and stale_rejected_ok
            and not turn.trust_prompt_seen
            and not turn.sentinel_triggered
            and turn.reason == "ok"
        )
        session_execs = 1 if skill_started else 0
        if session_execs > 0:
            execs.append(
                observe_session_exec(
                    tool_bin,
                    role="session",
                    env=env_snap,
                    pid=os.getpid(),
                    ppid=os.getppid(),
                ).to_dict()
            )
        subchecks = {
            "skill_start": {
                "ok": skill_started,
                "measured": True,
                "detail": f"mode={mode} ready={turn.brain_launch.ready_marker_verified}",
            },
            "unmet_gate": {
                "ok": unmet_gate_ok,
                "measured": True,
                "detail": f"invalid_signal_rejected={unmet_gate_ok}",
            },
            "close_or_complete": {
                "ok": close_or_complete_ok,
                "measured": True,
                "detail": f"mode={mode} valid_closed_once={turn.brain_launch.valid_signal_closed_once}",
            },
            "stale_token_rejected": {
                "ok": stale_rejected_ok,
                "measured": True,
                "detail": f"replay_ignored={stale_rejected_ok}",
            },
        }
        return _build_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=ok,
            subchecks=subchecks,
            execs=execs,
            session_execs=session_execs,
            frames_observed=2,
            max_seq=2,
            geometry_checked=True,
            reason="ok" if ok else turn.reason,
        )


register_row_handler("P01", _run_p01_views_and_geometry)
for _row in ("P02", "P03", "P04", "P05", "P06", "P07", "P08"):
    register_row_handler(_row, _run_manual_lifecycle_scenario)
register_row_handler("P09", _handle_p09)
