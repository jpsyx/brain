"""Genuine public-Brain PTY driver for M2 row P07 (cold + queued FIFO requests, cancel, ordered nonces)."""
from __future__ import annotations

import json
import pathlib
import threading
import time
import urllib.request
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .launcher import CompiledFixtureLauncher
    from .m2_common import (
        ALT_1, ALT_9, ALT_H, ALT_L, ALT_LBRACKET, ALT_RBRACKET, CTRL_B, CTRL_L, CTRL_M_KITTY,
        CTRL_N, CTRL_P, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_T, CTRL_X, DOWN_ARROW, ESC,
        FRONTEND_CLI_FLAGS, LEGACY_CR, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_tasks_csv,
        seed_workspace_notes, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import (
        M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_TWILIO_FROM, _install_curl_shim,
        _post_signed_sms, _read_server_port,
    )
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_1, ALT_9, ALT_H, ALT_L, ALT_LBRACKET, ALT_RBRACKET, CTRL_B, CTRL_L, CTRL_M_KITTY,
        CTRL_N, CTRL_P, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_T, CTRL_X, DOWN_ARROW, ESC,
        FRONTEND_CLI_FLAGS, LEGACY_CR, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_tasks_csv,
        seed_workspace_notes, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import (
        M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_TWILIO_FROM, _install_curl_shim,
        _post_signed_sms, _read_server_port,
    )
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p07(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P07: cold targeted task request from zero, queued FIFO request while busy, canceled modal & focus-only send 0 turns."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2, n_cancel = f"m2p07q1{uid}", f"m2p07q2{uid}", f"m2p07cancel{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p07-a1-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p07-a2-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, ws, ws_id = create_disposable_workspace(
            ctx.base / "p07-ws",
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
        seed_tasks_csv(ws, count=4)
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
        q1_gate = threading.Event()
        model_srv.hold_first_request(n1, q1_gate, abort_held=False)

        st: dict[str, Any] = {
            "stage": "cold_request",
            "t": time.monotonic(),
            "sub": 0,
            "frames": 0,
            "max_seq": 0,
            "cold_ok": False,
            "queued_ok": False,
            "cancel_ok": False,
        }
        try:
            with ScreenHelper(helper_path, rows=32, cols=120) as scr:
                def step_send() -> bytes | None:
                    snap = scr.snapshot()
                    st["frames"] += 1
                    st["max_seq"] = max(st["max_seq"], snap.seq)
                    now = time.monotonic()
                    dt = now - st["t"]
                    stage = st["stage"]

                    if stage == "cold_request":
                        # From zero manuals in Tasks view: Ctrl+Shift+M opens Message brain about task modal.
                        if st["sub"] == 0 and detect_main_view(snap) is not None:
                            st["sub"] = 1
                            st["t"] = now
                            return CTRL_SHIFT_M_KITTY
                        if st["sub"] == 1 and dt >= 0.5: st["sub"] = 2; return f"Cold task prompt {n1}".encode()
                        if st["sub"] == 2 and dt >= 1.0: st["sub"] = 3; return b"\r"
                        if st["sub"] == 3 and model_srv.held_request_seen(n1):
                            st["cold_ok"] = True
                            st["stage"], st["t"], st["sub"] = "queued_request", now, 0
                        return None

                    if stage == "queued_request":
                        # Queue distinct n2 while n1 is held, plus a canceled modal (Esc) and focus-only Ctrl+M.
                        if st["sub"] == 0 and dt >= 0.3: st["sub"] = 1; return ALT_H + CTRL_SHIFT_M_KITTY
                        if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return f"Canceled {n_cancel}".encode()
                        if st["sub"] == 2 and dt >= 1.2: st["sub"] = 3; return ESC
                        if st["sub"] == 3 and dt >= 1.6: st["sub"] = 4; return CTRL_M_KITTY
                        if st["sub"] == 4 and dt >= 2.0: st["sub"] = 5; return ALT_H + CTRL_SHIFT_M_KITTY
                        if st["sub"] == 5 and dt >= 2.5: st["sub"] = 6; return f"Queued task prompt {n2}".encode()
                        if st["sub"] == 6 and dt >= 3.0:
                            st["sub"] = 7
                            q1_gate.set()
                            return b"\r"
                        if st["sub"] == 7 and model_srv.metrics().matched_requests >= 2:
                            st["queued_ok"] = True
                            st["cancel_ok"] = model_srv.metrics().duplicate_requests == 0
                            st["stage"], st["t"], st["sub"] = "quit", now, 0
                            return ALT_H
                        return None

                    if stage == "quit" and dt >= 0.5:
                        st["t"] = now
                        return CTRL_Q
                    return None

                res = run_pty(
                    brain_bin.resolve(),
                    ["-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=55.0,
                    on_chunk=scr.feed,
                    step_send=step_send,
                )
        finally:
            q1_gate.set()

        order = model_srv.matched_nonce_order()
        ordered_ok = order == [n1, n2] and model_srv.metrics().duplicate_requests == 0
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "cold_request": {"ok": st["cold_ok"], "measured": True, "detail": f"cold_n1_held={st['cold_ok']}"},
            "queued_request": {"ok": st["queued_ok"], "measured": True, "detail": f"queued_n2_matched={st['queued_ok']}"},
            "cancel_or_uncertain": {"ok": st["cancel_ok"] and n_cancel not in order, "measured": True, "detail": f"cancel_never_sent={n_cancel not in order}"},
            "single_ordered_nonce": {"ok": ordered_ok, "measured": True, "detail": f"order_exact={ordered_ok} count={len(order)}"},
        }
        ok = not res.timed_out and st["cold_ok"] and st["queued_ok"] and ordered_ok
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
            geometry_checked=st["frames"] > 0,
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            reason=f"stage={st['stage']} order={order}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p07-queued-task-requests"],
            simulated_components=["local-loopback-model", "loopback-npm-registry"],
        )


register_row_handler("P07", _handle_p07)
