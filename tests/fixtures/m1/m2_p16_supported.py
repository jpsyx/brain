"""Genuine public-Brain PTY driver for M2 row P16 (4-frontend doctor, fresh, resumed, verified turns)."""
from __future__ import annotations

import pathlib
import time
import uuid
from typing import Any

if __package__:
    from .agent_build import CLAUDE, CODEX
    from .exec_observer import probe_case_executable
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .m2_common import (
        ALT_H, ALT_L, CTRL_Q, FRONTEND_CLI_FLAGS, _hash_trust_files, _query_brain_sessions,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, require_m2_screen, run_doctor_isolated, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_p15_roles import check_too_old_claude_rejected
    from .model import LoopbackModelServer, TurnSpec
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, USER_RULE, USER_SKILL, _read_brain_logs
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from agent_build import CLAUDE, CODEX
    from exec_observer import probe_case_executable
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        ALT_H, ALT_L, CTRL_Q, FRONTEND_CLI_FLAGS, _hash_trust_files, _query_brain_sessions,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, require_m2_screen, run_doctor_isolated, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_p15_roles import check_too_old_claude_rejected
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, USER_RULE, USER_SKILL, _read_brain_logs
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p16(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P16: supported doctor with exact version string + fresh launch + resumed launch + verified turns (+ the too-old control on Claude)."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    label = {"claude": "Claude", "codex": "Codex", "opencode": "OpenCode", "pi": "pi"}[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2 = f"m2p16f{uid}", f"m2p16r{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p16-f-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p16-r-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, ws, ws_id = create_disposable_workspace(
            ctx.base / "p16-ws",
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
        state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        env = build_m2_child_env(
            ctx.env,
            home=home,
            frontend=frontend,
            supported_dir=supported_dir,
            model_srv=model_srv,
            npm_reg=npm_reg,
        )
        before_trust = _hash_trust_files(home, frontend)
        extra_probes: list[dict[str, object]] = []
        claude_amb_exited = True
        claude_amb_released = True

        # 1. Doctor supported (assert exact version for Claude/Codex + the too-old rejection on Claude).
        _, doc_text = run_doctor_isolated(brain_bin, cwd=ws, env=env, frontend_flag=flag)
        doctor_ok = f"{label} compatibility: ready" in doc_text and f"{label} compatibility: needs repair" not in doc_text
        for build in (CLAUDE, CODEX):
            if frontend == build.command:
                installed = probe_case_executable(frontend, role="probe", env=env).version
                doctor_ok = doctor_ok and build.is_supported(installed)
                doctor_ok = doctor_ok and f"{label} compatibility: ready ({build.version_of(installed)})" in doc_text
        if frontend == "claude":
            amb_cl_ok, cl_probe, claude_amb_exited, claude_amb_released = check_too_old_claude_rejected(
                brain_bin, ctx, supported_dir
            )
            if cl_probe:
                extra_probes.append(cl_probe)
            doctor_ok = doctor_ok and amb_cl_ok

        reset_case_observations()
        frames = 0
        max_seq = 0
        geom_open_seen = False

        # 2. Fresh launch + Turn 1 + clean quit.
        p1: dict[str, Any] = {"stage": "wait", "t": time.monotonic(), "sub": 0, "ready_ids": set()}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
            def step1() -> bytes | None:
                nonlocal frames, max_seq, geom_open_seen
                snap = scr1.snapshot()
                frames += 1
                max_seq = max(max_seq, snap.seq)
                p1["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                if detect_brain_panel_side(snap)[0] is not None:
                    geom_open_seen = True
                now = time.monotonic()
                dt = now - p1["t"]
                text = snap.text()
                starting = "Starting…" in text or "Starting..." in text
                oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 5.0
                if p1["stage"] == "wait":
                    if _read_brain_logs(home).count("manual session launch ok") >= 1 and _query_brain_sessions(state_db, frontend):
                        p1["stage"], p1["t"], p1["sub"] = "turn", now, 0
                    return None
                if p1["stage"] == "turn":
                    if p1["sub"] == 0 and not starting and oc_ready and dt >= 0.8:
                        p1["sub"] = 1; p1["t"] = now; return ALT_L
                    if p1["sub"] == 1 and dt >= 0.8: p1["sub"] = 2; p1["t"] = now; return f"Reply concisely to {n1}".encode()
                    if p1["sub"] == 2 and dt >= 0.8: p1["sub"] = 3; p1["t"] = now; return b"\r"
                    if p1["sub"] == 3 and dt >= 4.0 and model_srv.metrics().matched_requests == 0:
                        p1["sub"] = 4; p1["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 1:
                        p1["stage"], p1["t"], p1["sub"] = "quit", now, 0
                        return ALT_H
                    return None
                if p1["stage"] == "quit" and dt >= 0.5:
                    p1["t"] = now
                    return CTRL_Q
                return None

            res1 = run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=50.0,
                on_chunk=scr1.feed,
                step_send=step1,
            )

        ids_before = set(p1["ready_ids"]) | find_verified_ready_launch_ids(home, ws_id, frontend)
        rows_l1 = _query_manual_sessions(state_db, frontend)
        fresh_ok = not res1.timed_out and bool(ids_before) and len(rows_l1) == 1 and model_srv.metrics().matched_requests == 1

        # 3. Resumed launch + Turn 2 + clean quit.
        before_l2 = _read_brain_logs(home).count("manual session launch ok")
        p2: dict[str, Any] = {"stage": "wait", "t": time.monotonic(), "sub": 0, "ready_ids": set()}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
            def step2() -> bytes | None:
                nonlocal frames, max_seq, geom_open_seen
                snap = scr2.snapshot()
                frames += 1
                max_seq = max(max_seq, snap.seq)
                p2["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                if detect_brain_panel_side(snap)[0] is not None:
                    geom_open_seen = True
                now = time.monotonic()
                dt = now - p2["t"]
                text = snap.text()
                starting = "Starting…" in text or "Starting..." in text
                oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 5.0
                if p2["stage"] == "wait":
                    if _read_brain_logs(home).count("manual session launch ok") > before_l2:
                        p2["stage"], p2["t"], p2["sub"] = "turn", now, 0
                    return None
                if p2["stage"] == "turn":
                    if p2["sub"] == 0 and not starting and oc_ready and dt >= 0.8:
                        p2["sub"] = 1; p2["t"] = now; return ALT_L
                    if p2["sub"] == 1 and dt >= 0.8: p2["sub"] = 2; p2["t"] = now; return f"Reply concisely to {n2}".encode()
                    if p2["sub"] == 2 and dt >= 0.8: p2["sub"] = 3; p2["t"] = now; return b"\r"
                    if p2["sub"] == 3 and dt >= 4.0 and model_srv.metrics().matched_requests < 2:
                        p2["sub"] = 4; p2["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 2:
                        p2["stage"], p2["t"], p2["sub"] = "quit", now, 0
                        return ALT_H
                    return None
                if p2["stage"] == "quit" and dt >= 0.5:
                    p2["t"] = now
                    return CTRL_Q
                return None

            res2 = run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=50.0,
                on_chunk=scr2.feed,
                step_send=step2,
            )

        ids_after = (set(p2["ready_ids"]) | find_verified_ready_launch_ids(home, ws_id, frontend)) - ids_before
        rows_l2 = _query_manual_sessions(state_db, frontend)
        same_native = len(rows_l1) == 1 and len(rows_l2) == 1 and rows_l1[0][2] == rows_l2[0][2]
        resumed_ok = (
            not res2.timed_out
            and bool(ids_after)
            and same_native
            and "resumed=true" in _read_brain_logs(home)
        )
        verified_turn_ok = model_srv.metrics().matched_requests == 2
        # The user's own rules and skills reach the model (an unrestricted workspace).
        user_setup_ok = frontend != "claude" or model_srv.every_matched_turn_carried(USER_RULE, USER_SKILL)
        all_ready = ids_before | ids_after
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend) and claude_amb_released
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env, extra_probes=extra_probes)
        subchecks = {
            "doctor_supported": {"ok": doctor_ok, "measured": True, "detail": f"frontend={frontend} doctor_ok={doctor_ok}"},
            "fresh_launch": {"ok": fresh_ok, "measured": True, "detail": f"ready_ids={len(ids_before)} fresh_ok={fresh_ok}"},
            "resumed_launch": {"ok": resumed_ok, "measured": True, "detail": f"new_ready_ids={len(ids_after)} same_native={same_native}"},
            "verified_turn": {
                "ok": verified_turn_ok and user_setup_ok,
                "measured": True,
                "detail": f"matched={model_srv.metrics().matched_requests} user_setup={user_setup_ok}",
            },
        }
        ok = doctor_ok and fresh_ok and resumed_ok and verified_turn_ok and user_setup_ok
        return build_m2_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=ok,
            subchecks=subchecks,
            execs=execs,
            session_execs=sess_cnt,
            frames_observed=frames,
            max_seq=max_seq,
            geometry_checked=geom_open_seen,
            trust_unchanged=trust_unchanged,
            child_exited=(not res1.timed_out) and (not res2.timed_out) and claude_amb_exited,
            sessions_released=sessions_released,
            ready_launch_count=len(all_ready),
            unauthorized_network=model_srv.metrics().unauthorized_requests > 0,
            reason=f"doc={doctor_ok} fresh={fresh_ok} res={resumed_ok} turn={verified_turn_ok} setup={user_setup_ok}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p16-supported-{frontend}"],
            simulated_components=[
                "local-loopback-model",
                "loopback-npm-registry",
                *(["too-old-claude-stand-in"] if frontend == "claude" else []),
            ],
        )


register_row_handler("P16", _handle_p16)
