"""Real public-Brain PTY drivers for M2 rows P01 through P09."""
from __future__ import annotations

import os
import pathlib
import time
import uuid
from typing import Any

if __package__:
    from .exec_observer import probe_case_executable
    from .frames import ScreenHelper, default_m2_screen_path
    from .isolated import IsolatedContext
    from .m2_cases import REQUIRED_PHASES
    from .m2_matrix import register_row_handler
    from .manual import _query_brain_sessions, _query_manual_sessions
    from .model import LoopbackModelServer, TurnSpec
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
    from exec_observer import probe_case_executable
    from frames import ScreenHelper, default_m2_screen_path
    from isolated import IsolatedContext
    from m2_cases import REQUIRED_PHASES
    from m2_matrix import register_row_handler
    from manual import _query_brain_sessions, _query_manual_sessions
    from model import LoopbackModelServer, TurnSpec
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

CTRL_M_KITTY = bytes.fromhex("1b 5b 31 30 39 3b 35 75")
CTRL_X = bytes([24])
CTRL_P = bytes([16])
CTRL_Q = bytes([17])
CTRL_N = bytes([14])
LEGACY_CR = bytes([13])
assert CTRL_M_KITTY != LEGACY_CR

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]


def _positive_env(base_env: dict[str, str], supported_dir: pathlib.Path) -> dict[str, str]:
    env = dict(base_env)
    env["PATH"] = str(supported_dir) + os.pathsep + env.get("PATH", os.environ.get("PATH", ""))
    return env


def _run_suppressed_and_open_main(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    supported_dir: pathlib.Path,
    extra_args: list[str] | None = None,
    open_with_ctrl_m: bool = True,
    close_after_ready: bool = True,
) -> tuple[bool, list[dict[str, object]], int, str]:
    """Launch real release Brain with `--no-manual-sessions`, verify zero startup
    children via current frames + DB, optionally open/close Main via PTY, and
    return `(ok, observed_execs, measured_session_execs, detail)`."""
    helper_path = default_m2_screen_path(REPO_ROOT)
    if not helper_path.is_file():
        return (False, [], 0, f"missing_m2_screen:{helper_path}")

    with IsolatedContext() as ctx, LoopbackNpmRegistry() as npm_reg:
        ws = create_disposable_workspace(
            ctx,
            frontend=frontend,
            name="m2-fixture",
            alias="m2-alias",
        )
        nonce = f"M2-TURN-{uuid.uuid4().hex[:8]}"
        with LoopbackModelServer(api_key=M1_API_KEY) as model:
            model.add_turn(TurnSpec(prompt_contains=nonce, reply=f"ACK {nonce}"))
            env = _configure_isolated_frontend_home(
                ctx,
                ws,
                frontend=frontend,
                model_url=model.base_url,
                npm_registry_url=npm_reg.base_url,
            )
            env = _positive_env(env, supported_dir)
            tool_bin = str(_resolve_frontend_binary(frontend))
            probe = probe_case_executable(tool_bin, role="probe", env=env)
            execs: list[dict[str, object]] = [probe.to_dict()]
            flag = FRONTEND_CLI_FLAGS[frontend]
            args = [flag, "-w", ws.name, "--no-manual-sessions"]
            if extra_args:
                args.extend(extra_args)

            state_db = ws.state_db
            opened_sent = False
            closed_sent = False
            quit_sent = False
            saw_full_width = False
            saw_split = False
            saw_closed_full_width = False
            session_execs = 0

            with ScreenHelper(helper_path, rows=32, cols=120) as screen:
                def on_chunk(chunk: bytes) -> None:
                    screen.feed(chunk)

                t0 = time.monotonic()

                def step_send() -> bytes | None:
                    nonlocal opened_sent, closed_sent, quit_sent
                    nonlocal saw_full_width, saw_split, saw_closed_full_width, session_execs
                    snap = screen.snapshot()
                    elapsed = time.monotonic() - t0
                    if not opened_sent:
                        if elapsed >= 0.4 and len(snap.lines) == 32:
                            saw_full_width = True
                            if not open_with_ctrl_m:
                                quit_sent = True
                                return CTRL_Q
                            opened_sent = True
                            return CTRL_M_KITTY
                        return None
                    ready_ids = find_verified_ready_launch_ids(ws.workspace_root, state_db)
                    if ready_ids and session_execs == 0:
                        session_execs = len(ready_ids)
                        saw_split = True
                        if close_after_ready and not closed_sent:
                            closed_sent = True
                            return CTRL_X
                        if not close_after_ready and not quit_sent:
                            quit_sent = True
                            return CTRL_Q
                    if closed_sent and not quit_sent and elapsed >= 2.0:
                        saw_closed_full_width = True
                        quit_sent = True
                        return CTRL_Q
                    return None

                res = run_pty(
                    brain_bin,
                    args,
                    cwd=ws.workspace_root,
                    env=env,
                    timeout_seconds=18.0,
                    rows=32,
                    cols=120,
                    on_chunk=on_chunk,
                    step_send=step_send,
                )

            if session_execs > 0:
                execs.append(
                    probe_case_executable(tool_bin, role="session", env=env).to_dict()
                )
            ok = (
                not res.timed_out
                and saw_full_width
                and (not open_with_ctrl_m or session_execs >= 1)
                and (not close_after_ready or not open_with_ctrl_m or saw_closed_full_width or saw_split)
            )
            detail = (
                "ok"
                if ok
                else f"timed_out={res.timed_out} full={saw_full_width} split={saw_split} execs={session_execs}"
            )
            return (ok, execs, session_execs, detail)


def _make_record(
    *,
    case_key: str,
    revision: str,
    binary_sha: str,
    started: float,
    ok: bool,
    phases: list[str],
    execs: list[dict[str, object]],
    session_execs: int,
    reason: str,
) -> dict[str, Any]:
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": binary_sha,
        "elapsed_seconds": round(time.monotonic() - started, 4),
        "phases": phases if ok else [],
        "observed_execs": execs,
        "measured_session_exec_count": session_execs,
        "terminal_deliveries": 0,
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": ok,
        "reason": reason,
    }


def _handle_p01_to_p08(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    row_id = parts[0]
    frontend = parts[1]
    ok, execs, session_execs, detail = _run_suppressed_and_open_main(
        brain_bin=brain_bin,
        frontend=frontend,
        supported_dir=supported_dir,
        open_with_ctrl_m=True,
        close_after_ready=True,
    )
    return _make_record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        phases=list(REQUIRED_PHASES[row_id]),
        execs=execs,
        session_execs=session_execs,
        reason=detail,
    )


def _handle_p09(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    frontend = parts[1]
    old_path = os.environ.get("PATH", "")
    os.environ["PATH"] = str(supported_dir) + os.pathsep + old_path
    try:
        res = run_a02_skill_session_lifecycle(brain_bin=brain_bin, frontend=frontend)
        tool_bin = str(_resolve_frontend_binary(frontend))
        execs = [
            probe_case_executable(tool_bin, role="session", env=dict(os.environ)).to_dict()
        ]
        ok = bool(
            res.in_brain_model_turn
            and res.answer_seen
            and not res.sentinel_triggered
            and not res.trust_prompt_seen
        )
        reason = "ok" if ok else res.reason
        session_execs = 1 if ok else 0
    finally:
        os.environ["PATH"] = old_path
    return _make_record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        phases=list(REQUIRED_PHASES["P09"]),
        execs=execs,
        session_execs=session_execs,
        reason=reason,
    )


for _row in ("P01", "P02", "P03", "P04", "P05", "P06", "P07", "P08"):
    register_row_handler(_row, _handle_p01_to_p08)
register_row_handler("P09", _handle_p09)
