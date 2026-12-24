"""Genuine public-Brain PTY driver for M2 row P04 (Ctrl+N rotate, close vs exit, reservation, singleton)."""
from __future__ import annotations

import pathlib
import subprocess
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext, wrap_loopback_only
    from .m2_common import (
        ALT_H, ALT_L, CTRL_D, CTRL_M_KITTY, CTRL_N, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS,
        _hash_trust_files, _query_brain_sessions, _query_manual_sessions, build_m2_child_env,
        build_m2_record, collect_m2_execs, detect_brain_panel_side, query_locked_sessions,
        require_m2_screen, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, wrap_loopback_only
    from m2_common import (
        ALT_H, ALT_L, CTRL_D, CTRL_M_KITTY, CTRL_N, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS,
        _hash_trust_files, _query_brain_sessions, _query_manual_sessions, build_m2_child_env,
        build_m2_record, collect_m2_execs, detect_brain_panel_side, query_locked_sessions,
        require_m2_screen, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _clean_exit_step(
    frontend: str, *, mode: str, sub: int, dt: float, cur_side: str | None
) -> tuple[int, bytes | None]:
    """Return `(next_sub, payload)` for explicit close or settled normal-exit input."""
    if cur_side is None:
        return (sub, None)
    if mode == "close":
        return (1, CTRL_X) if sub == 0 else (sub, None)
    if frontend == "pi":
        return (1, CTRL_D) if sub == 0 and dt >= 1.5 else (sub, None)
    if sub == 0 and dt >= 1.5:
        return (1, b"/exit")
    if sub == 1 and dt >= 0.9:
        return (2, b"\r")
    return (sub, None)


def _handle_p04(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P04: Ctrl+N rotate + turn -> explicit close or clean exit -> reserved lock + alias singleton refusal -> reopen resumed."""
    started = time.monotonic()
    _, frontend, mode = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2, n3 = f"m2p04t1{uid}", f"m2p04rot{uid}", f"m2p04re{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p04-t1-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p04-rot-{frontend}"),
        TurnSpec(nonce=n3, answer_text=f"p04-re-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, _ws, ws_id = create_disposable_workspace(
            ctx.base / "p04-ws",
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

        st: dict[str, Any] = {
            "stage": "wait_main",
            "t": time.monotonic(),
            "sub": 0,
            "frames": 0,
            "max_seq": 0,
            "ready_ids": set(),
            "geom_open_seen": False,
            "geom_hidden_seen": False,
            "initial_id": None,
            "rotated_id": None,
            "reopened_id": None,
            "rotate_ok": False,
            "closed_ok": False,
            "reserved_ok": False,
            "singleton_refused": False,
            "reopen_ok": False,
            "launches_before_close": 0,
        }

        with ScreenHelper(helper_path, rows=32, cols=120) as scr:
            def step_send() -> bytes | None:
                snap = scr.snapshot()
                st["frames"] += 1
                st["max_seq"] = max(st["max_seq"], snap.seq)
                st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                now = time.monotonic()
                dt = now - st["t"]
                cur_side, _ = detect_brain_panel_side(snap)
                if cur_side is not None:
                    st["geom_open_seen"] = True
                stage = st["stage"]

                if stage == "wait_main":
                    if _read_brain_logs(home).count("manual session launch ok") >= 1 and _query_brain_sessions(state_db, frontend):
                        st["stage"], st["t"], st["sub"] = "turn1", now, 0
                    return None

                if stage == "turn1":
                    text = snap.text()
                    starting = "Starting…" in text or "Starting..." in text
                    oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 4.5
                    if st["sub"] == 0 and not starting and oc_ready:
                        st["sub"] = 1; st["t"] = now; return ALT_L
                    if st["sub"] == 1 and dt >= 0.7: st["sub"] = 2; st["t"] = now; return f"Reply to {n1}".encode()
                    if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; st["t"] = now; return b"\r"
                    if st["sub"] == 3 and dt >= 4.0 and model_srv.metrics().matched_requests == 0:
                        st["sub"] = 4; st["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 1:
                        mrows = _query_manual_sessions(state_db, frontend)
                        st["initial_id"] = mrows[0][2] if mrows else None
                        st["stage"], st["t"], st["sub"] = "rotate", now, 0
                    return None

                if stage == "rotate":
                    text = snap.text()
                    if st["sub"] == 0 and dt >= 2.0:
                        st["sub"] = 1; st["t"] = now; return CTRL_N
                    if frontend == "codex" and st["sub"] == 1 and dt >= 0.7:
                        st["sub"] = 2; st["t"] = now; return b"\r"
                    if st["sub"] in (1, 2) and dt >= 2.5 and (frontend != "opencode" or "Ask anything" in text or dt >= 4.0):
                        st["sub"] = 3; st["t"] = now; return f"Reply to {n2}".encode()
                    if st["sub"] == 3 and dt >= 0.8: st["sub"] = 4; st["t"] = now; return b"\r"
                    if st["sub"] == 4 and dt >= 4.0 and model_srv.metrics().matched_requests < 2:
                        st["sub"] = 5; st["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 2:
                        if st["sub"] < 6:
                            st["sub"] = 6
                            st["t"] = now
                        mrows = _query_manual_sessions(state_db, frontend)
                        cur_id = mrows[0][2] if mrows else None
                        if (cur_id and cur_id != st["initial_id"]) or dt >= 3.5:
                            st["rotated_id"] = cur_id
                            st["rotate_ok"] = bool(st["rotated_id"]) and st["rotated_id"] != st["initial_id"]
                            st["launches_before_close"] = _read_brain_logs(home).count("manual session launch ok")
                            st["stage"], st["t"], st["sub"] = "close_or_exit", now, 0
                            return None
                    return None

                if stage == "close_or_exit":
                    if cur_side is None:
                        if st["sub"] < 99:
                            st["sub"] = 99
                            st["t"] = now
                            return None
                        if dt >= 0.8:
                            st["geom_hidden_seen"] = True
                            st["closed_ok"] = True
                            st["stage"], st["t"], st["sub"] = "reserved_check", now, 0
                        return None
                    next_sub, payload = _clean_exit_step(
                        frontend, mode=mode, sub=st["sub"], dt=dt, cur_side=cur_side
                    )
                    if payload is not None:
                        st["sub"] = next_sub
                        st["t"] = now
                        return payload
                    return None

                if stage == "reserved_check":
                    if dt >= 1.8:
                        no_respawn = _read_brain_logs(home).count("manual session launch ok") == st["launches_before_close"]
                        locked = query_locked_sessions(state_db, frontend)
                        still_locked = any(sid == st["rotated_id"] for sid, _pid in locked)
                        # Verify same-workspace alias singleton refuses concurrent launch with exact refusal stderr.
                        ex, sargs = wrap_loopback_only(brain_bin.resolve(), ["-w", "m1-alias", flag, "--no-manual-sessions"])
                        dup_proc = subprocess.run(
                            [str(ex), *sargs],
                            cwd=home,
                            env=env,
                            stdin=subprocess.DEVNULL,
                            capture_output=True,
                            text=True,
                            timeout=6.0,
                            check=False,
                        )
                        dup_stderr = (dup_proc.stderr + "\n" + dup_proc.stdout).lower()
                        st["singleton_refused"] = dup_proc.returncode != 0 and "already running" in dup_stderr
                        st["reserved_ok"] = cur_side is None and no_respawn and still_locked and st["singleton_refused"]
                        st["stage"], st["t"], st["sub"] = "reopen", now, 0
                        return CTRL_M_KITTY
                    return None

                if stage == "reopen":
                    text = snap.text()
                    starting = "Starting…" in text or "Starting..." in text
                    oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 4.5
                    if st["sub"] == 0 and _read_brain_logs(home).count("manual session launch ok") > st["launches_before_close"] and cur_side is not None:
                        st["sub"] = 1; st["t"] = now; return None
                    if st["sub"] == 1 and not starting and oc_ready and dt >= 0.8:
                        st["sub"] = 2; st["t"] = now; return ALT_L
                    if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; st["t"] = now; return f"Reply to {n3}".encode()
                    if st["sub"] == 3 and dt >= 0.8: st["sub"] = 4; st["t"] = now; return b"\r"
                    if st["sub"] == 4 and dt >= 4.0 and model_srv.metrics().matched_requests < 3:
                        st["sub"] = 5; st["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 3:
                        mrows = _query_manual_sessions(state_db, frontend)
                        st["reopened_id"] = mrows[0][2] if mrows else None
                        st["reopen_ok"] = st["reopened_id"] == st["rotated_id"] and "resumed=true" in _read_brain_logs(home)
                        st["stage"], st["t"], st["sub"] = "quit", now, 0
                        return ALT_H
                    return None

                if stage == "quit" and dt >= 0.5:
                    st["t"] = now
                    return CTRL_Q
                return None

            res = run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=80.0,
                on_chunk=scr.feed,
                step_send=step_send,
            )

        st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
        ready_cnt = len(st["ready_ids"])
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "rotate_and_turn": {"ok": st["rotate_ok"], "measured": True, "detail": f"mode={mode} rotated={st['rotate_ok']}"},
            "close_or_exit": {"ok": st["closed_ok"], "measured": True, "detail": f"mode={mode} collapsed={st['closed_ok']}"},
            "reserved_check": {"ok": st["reserved_ok"], "measured": True, "detail": f"locked_and_singleton_refused={st['reserved_ok']} singleton_msg={st['singleton_refused']}"},
            "reopen_resumed": {"ok": st["reopen_ok"] and ready_cnt >= 1, "measured": True, "detail": f"exact_rotated_resumed={st['reopen_ok']} ready={ready_cnt}"},
        }
        ok = (
            not res.timed_out
            and st["rotate_ok"]
            and st["closed_ok"]
            and st["reserved_ok"]
            and st["reopen_ok"]
            and ready_cnt >= 1
        )
        return build_m2_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=ok,
            subchecks=subchecks,
            execs=execs,
            session_execs=sess_cnt,
            frames_observed=st["frames"],
            max_seq=st["max_seq"],
            geometry_checked=st["geom_open_seen"] and st["geom_hidden_seen"],
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=model_srv.metrics().unauthorized_requests > 0,
            reason=f"stage={st['stage']} rot={st['rotate_ok']} cls={st['closed_ok']} rsv={st['reserved_ok']} re={st['reopen_ok']} ready={ready_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p04-main-{mode}-reservation"],
            simulated_components=["local-loopback-model", "loopback-npm-registry"],
        )


register_row_handler("P04", _handle_p04)
