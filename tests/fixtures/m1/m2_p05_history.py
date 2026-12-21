"""Genuine public-Brain PTY driver for M2 row P05 (missing history, unbound close, foreign lock)."""
from __future__ import annotations

import pathlib
import sqlite3
import subprocess
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext, wrap_loopback_only
    from .m2_common import (
        ALT_H, ALT_L, CTRL_D, CTRL_M_KITTY, CTRL_N, CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS,
        _hash_trust_files, _query_brain_sessions, _query_manual_sessions, build_m2_child_env,
        build_m2_record, collect_m2_execs, detect_brain_panel_side, query_locked_sessions,
        require_m2_screen, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, wrap_loopback_only
    from m2_common import (
        ALT_H, ALT_L, CTRL_D, CTRL_M_KITTY, CTRL_N, CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS,
        _hash_trust_files, _query_brain_sessions, _query_manual_sessions, build_m2_child_env,
        build_m2_record, collect_m2_execs, detect_brain_panel_side, query_locked_sessions,
        require_m2_screen, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p05(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P05: missing history fresh under same manual_id, closed-unbound ignores competing recency, foreign lock preserves mapping."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n_fresh, n_unbound = f"m2p05mf{uid}", f"m2p05cu{uid}"
    turns = [
        TurnSpec(nonce=n_fresh, answer_text=f"p05-fresh-{frontend}"),
        TurnSpec(nonce=n_unbound, answer_text=f"p05-cu-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, _ws, ws_id = create_disposable_workspace(
            ctx.base / "p05-ws",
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
        total_frames = 0
        total_max_seq = 0

        # Step A: Initialize DB via clean zero-tab run, then seed a Main mapping pointing to missing native ID.
        with ScreenHelper(helper_path, rows=32, cols=120) as scr0:
            t0 = time.monotonic()
            run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag, "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=12.0,
                on_chunk=scr0.feed,
                step_send=lambda: CTRL_Q if (time.monotonic() - t0) >= 0.8 else None,
            )

        manual_id = f"manual-p05-{uid}"
        missing_native = str(uuid.uuid4())
        now_s = int(time.time())
        conn = sqlite3.connect(state_db)
        try:
            conn.execute("PRAGMA foreign_keys = ON")
            conn.execute(
                "INSERT INTO brain_sessions "
                "(agent_kind, agent_session_id, brain_instance_id, locked_pid, source, workspace_id, actor_id, channel, created_at, last_active_at) "
                "VALUES (?, ?, ?, NULL, 'm2-seed', ?, 'member', 'interactive', ?, ?)",
                (frontend, missing_native, f"inst-seed-{uid}", ws_id, now_s, now_s),
            )
            conn.execute(
                "INSERT INTO manual_sessions "
                "(manual_session_id, agent_kind, agent_session_id, workspace_id, actor_id, channel, title, position, role) "
                "VALUES (?, ?, ?, ?, 'member', 'interactive', 'Brain', 0, 'main')",
                (manual_id, frontend, missing_native, ws_id),
            )
            conn.commit()
        finally:
            conn.close()

        # Phase 1: Missing history opens fresh under the SAME manual_session_id with a NEW native ID!
        p1 = {"stage": "wait", "t": time.monotonic(), "sub": 0}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
            def step1() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr1.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                now = time.monotonic()
                dt = now - p1["t"]
                if p1["stage"] == "wait":
                    if _read_brain_logs(home).count("manual session launch ok") >= 1:
                        p1["stage"], p1["t"], p1["sub"] = "turn", now, 0
                    return None
                if p1["stage"] == "turn":
                    if p1["sub"] == 0 and dt >= 1.2: p1["sub"] = 1; return ALT_L
                    if p1["sub"] == 1 and dt >= 1.8: p1["sub"] = 2; return f"Reply to {n_fresh}".encode()
                    if p1["sub"] == 2 and dt >= 2.4: p1["sub"] = 3; return b"\r"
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
                timeout_seconds=45.0,
                on_chunk=scr1.feed,
                step_send=step1,
            )

        rows_p1 = _query_manual_sessions(state_db, frontend)
        fresh_native = rows_p1[0][2] if rows_p1 else None
        missing_fresh_ok = (
            not res1.timed_out
            and len(rows_p1) == 1
            and rows_p1[0][0] == manual_id
            and bool(fresh_native)
            and fresh_native != missing_native
            and model_srv.metrics().matched_requests == 1
        )

        # Phase 2: Uncertainty / foreign live lock on saved Main preserves mapping without mutating or stealing lock!
        holder = subprocess.Popen(["/bin/sleep", "30"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            conn = sqlite3.connect(state_db)
            try:
                conn.execute(
                    "UPDATE brain_sessions SET locked_pid = ? WHERE agent_session_id = ?",
                    (holder.pid, fresh_native),
                )
                conn.commit()
            finally:
                conn.close()

            p2 = {"t": time.monotonic(), "quit": False}
            with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
                def step2() -> bytes | None:
                    nonlocal total_frames, total_max_seq
                    snap = scr2.snapshot()
                    total_frames += 1
                    total_max_seq = max(total_max_seq, snap.seq)
                    if not p2["quit"] and (time.monotonic() - p2["t"]) >= 3.0:
                        p2["quit"] = True
                        return CTRL_Q
                    return None

                res2 = run_pty(
                    brain_bin.resolve(),
                    ["-w", "m1-fixture", flag],
                    cwd=home,
                    env=env,
                    timeout_seconds=15.0,
                    on_chunk=scr2.feed,
                    step_send=step2,
                )
            rows_p2 = _query_manual_sessions(state_db, frontend)
            locks_p2 = query_locked_sessions(state_db, frontend)
            uncertainty_ok = (
                not res2.timed_out
                and rows_p2 == rows_p1
                and any(sid == fresh_native and pid == holder.pid for sid, pid in locks_p2)
            )
        finally:
            holder.terminate()
            holder.wait(timeout=3.0)

        # Phase 3: Close unbound before binding, then reopen -> ignores competing recent session (`fresh_native`)!
        conn = sqlite3.connect(state_db)
        try:
            conn.execute("DELETE FROM manual_sessions WHERE agent_kind = ?", (frontend,))
            conn.execute("UPDATE brain_sessions SET locked_pid = NULL WHERE agent_kind = ?", (frontend,))
            conn.commit()
        finally:
            conn.close()

        before_l3 = _read_brain_logs(home).count("manual session launch ok")
        p3 = {"stage": "open_and_close_early", "t": time.monotonic(), "sub": 0}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr3:
            def step3() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr3.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                now = time.monotonic()
                dt = now - p3["t"]
                if p3["stage"] == "open_and_close_early":
                    if p3["sub"] == 0 and dt >= 0.4: p3["sub"] = 1; return CTRL_M_KITTY
                    if p3["sub"] == 1 and dt >= 0.65: p3["sub"] = 2; return CTRL_X
                    if p3["sub"] == 2 and dt >= 1.6:
                        p3["stage"], p3["t"], p3["sub"] = "reopen_fresh", now, 0
                        return CTRL_M_KITTY
                    return None
                if p3["stage"] == "reopen_fresh":
                    if p3["sub"] == 0 and _read_brain_logs(home).count("manual session launch ok") > before_l3:
                        p3["sub"] = 1; p3["t"] = now; return None
                    if p3["sub"] == 1 and dt >= 1.4: p3["sub"] = 2; return ALT_L
                    if p3["sub"] == 2 and dt >= 2.0: p3["sub"] = 3; return f"Reply to {n_unbound}".encode()
                    if p3["sub"] == 3 and dt >= 2.6: p3["sub"] = 4; return b"\r"
                    if model_srv.metrics().matched_requests >= 2:
                        p3["stage"], p3["t"], p3["sub"] = "quit", now, 0
                        return ALT_H
                    return None
                if p3["stage"] == "quit" and dt >= 0.5:
                    p3["t"] = now
                    return CTRL_Q
                return None

            res3 = run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag, "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=45.0,
                on_chunk=scr3.feed,
                step_send=step3,
            )

        rows_p3 = _query_manual_sessions(state_db, frontend)
        unbound_native = rows_p3[0][2] if rows_p3 else None
        competing_ignored_ok = (
            not res3.timed_out
            and bool(unbound_native)
            and unbound_native != fresh_native
            and model_srv.metrics().matched_requests == 2
        )
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "missing_history_fresh": {"ok": missing_fresh_ok, "measured": True, "detail": f"same_manual_id={bool(rows_p1 and rows_p1[0][0] == manual_id)} new_native={fresh_native != missing_native}"},
            "competing_recency_ignored": {"ok": competing_ignored_ok, "measured": True, "detail": f"ignored_prior={unbound_native != fresh_native} matched={model_srv.metrics().matched_requests}"},
            "uncertainty_no_mutation": {"ok": uncertainty_ok, "measured": True, "detail": f"foreign_lock_preserved={uncertainty_ok}"},
        }
        ok = missing_fresh_ok and competing_ignored_ok and uncertainty_ok
        return build_m2_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=ok,
            subchecks=subchecks,
            execs=execs,
            session_execs=sess_cnt,
            frames_observed=total_frames,
            max_seq=total_max_seq,
            geometry_checked=total_frames > 0,
            trust_unchanged=trust_unchanged,
            child_exited=not (res1.timed_out or res2.timed_out or res3.timed_out),
            sessions_released=sessions_released,
            reason=f"missing={missing_fresh_ok} competing={competing_ignored_ok} uncert={uncertainty_ok}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p05-unbound-missing-conflict"],
            simulated_components=["local-loopback-model", "loopback-npm-registry"],
        )


register_row_handler("P05", _handle_p05)
