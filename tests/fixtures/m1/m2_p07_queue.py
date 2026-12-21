"""Genuine public-Brain PTY driver for M2 row P07 (cold + Starting-queued FIFO requests, discard, ordered nonces)."""
from __future__ import annotations

import pathlib
import threading
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext, build_child_path
    from .launcher import CompiledFixtureLauncher
    from .m2_common import (
        ALT_H, CTRL_M_KITTY, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_X, ESC, FRONTEND_CLI_FLAGS,
        _hash_trust_files, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_tasks_csv,
        verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _resolve_frontend_binary
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, build_child_path
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_H, CTRL_M_KITTY, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_X, ESC, FRONTEND_CLI_FLAGS,
        _hash_trust_files, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_tasks_csv,
        verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


HOLD_STEP_S = 0.12
HOLD_SETTLE_S = 0.18
DISCARD_HOLD_TOTAL_S = (3 * HOLD_STEP_S) + HOLD_SETTLE_S
START_QUEUE_HOLD_TOTAL_S = (6 * HOLD_STEP_S) + HOLD_SETTLE_S


def _handle_p07(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P07: Starting-queue discard on Main close, cold request + pending-Starting FIFO queue, canceled modal & focus-only send 0 turns."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n_disc1, n_disc2 = f"m2p07d1{uid}", f"m2p07d2{uid}"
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
        fe_bin = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[supported_dir]))
        discard_gate = threading.Event()
        start_gate = threading.Event()
        q1_gate = threading.Event()
        model_srv.hold_first_request(n1, q1_gate, abort_held=False)

        with CompiledFixtureLauncher(
            real_binary=fe_bin,
            binary_name=frontend,
            out_dir=ctx.base / "p07-launcher",
        ) as launcher:
            home, ws, ws_id = create_disposable_workspace(
                ctx.base / "p07-ws",
                machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
                extra_env={f"{frontend}_cmd": str(launcher.launcher_path)},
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
            launcher.hold_next_probe(discard_gate, count=1, skip_version_help=True)

            st: dict[str, Any] = {
                "stage": "discard_starting",
                "t": time.monotonic(),
                "sub": 0,
                "frames": 0,
                "max_seq": 0,
                "ready_ids": set(),
                "geom_open_seen": False,
                "geom_hidden_seen": False,
                "discard_ok": False,
                "cold_ok": False,
                "queued_during_starting": False,
                "queued_ok": False,
            }
            try:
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

                        if stage == "discard_starting":
                            # Open Main via task prompt -> hold long probe in Starting -> queue 2nd prompt -> close Main (discards both!).
                            if st["sub"] == 0 and detect_main_view(snap) is not None:
                                st["sub"] = 1; st["t"] = now; return CTRL_SHIFT_M_KITTY
                            if st["sub"] == 1 and dt >= 0.4: st["sub"] = 2; return f"Discard {n_disc1}".encode()
                            if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; return b"\r"
                            if st["sub"] == 3 and launcher.probe_held_seen():
                                st["sub"] = 4; st["t"] = now; return ALT_H + CTRL_SHIFT_M_KITTY
                            if st["sub"] == 4 and dt >= HOLD_STEP_S: st["sub"] = 5; return f"Discard {n_disc2}".encode()
                            if st["sub"] == 5 and dt >= 2 * HOLD_STEP_S: st["sub"] = 6; return b"\r"
                            if st["sub"] == 6 and dt >= 3 * HOLD_STEP_S:
                                st["sub"] = 7; st["t"] = now; return CTRL_X
                            if st["sub"] == 7 and dt >= HOLD_SETTLE_S:
                                discard_gate.set()
                                st["sub"] = 8; st["t"] = now
                                return None
                            if st["sub"] == 8 and cur_side is None and dt >= 0.6:
                                st["geom_hidden_seen"] = True
                                st["discard_ok"] = model_srv.metrics().matched_requests == 0
                                launcher.hold_next_probe(start_gate, count=1, skip_version_help=True)
                                st["stage"], st["t"], st["sub"] = "cold_and_starting_queue", now, 0
                                return CTRL_SHIFT_M_KITTY
                            return None

                        if stage == "cold_and_starting_queue":
                            # Submit n1 (cold), hold long probe in Starting, cancel modal + Ctrl+M + queue n2 while STILL Starting!
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return f"Cold task prompt {n1}".encode()
                            if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"\r"
                            if st["sub"] == 2 and launcher.probe_held_seen():
                                st["sub"] = 3; st["t"] = now; return ALT_H + CTRL_SHIFT_M_KITTY
                            if st["sub"] == 3 and dt >= HOLD_STEP_S: st["sub"] = 4; return f"Canceled {n_cancel}".encode()
                            if st["sub"] == 4 and dt >= 2 * HOLD_STEP_S: st["sub"] = 5; return ESC
                            if st["sub"] == 5 and dt >= 3 * HOLD_STEP_S: st["sub"] = 6; return CTRL_M_KITTY
                            if st["sub"] == 6 and dt >= 4 * HOLD_STEP_S: st["sub"] = 7; return ALT_H + CTRL_SHIFT_M_KITTY
                            if st["sub"] == 7 and dt >= 5 * HOLD_STEP_S: st["sub"] = 8; return f"Queued task prompt {n2}".encode()
                            if st["sub"] == 8 and dt >= 6 * HOLD_STEP_S:
                                st["sub"] = 9; st["t"] = now; return b"\r"
                            if st["sub"] == 9 and dt >= HOLD_SETTLE_S:
                                st["queued_during_starting"] = True
                                start_gate.set()
                                st["stage"], st["t"], st["sub"] = "wait_ordered", now, 0
                            return None

                        if stage == "wait_ordered":
                            if st["sub"] == 0 and model_srv.held_request_seen(n1):
                                st["cold_ok"] = True
                                st["sub"] = 1; st["t"] = now
                                q1_gate.set()
                                return None
                            if st["sub"] == 1 and model_srv.metrics().matched_requests >= 2:
                                st["queued_ok"] = st["queued_during_starting"]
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
                        timeout_seconds=65.0,
                        on_chunk=scr.feed,
                        step_send=step_send,
                    )
            finally:
                discard_gate.set()
                start_gate.set()
                q1_gate.set()

            st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
            execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)

        order = model_srv.matched_nonce_order()
        ordered_ok = order == [n1, n2] and model_srv.metrics().duplicate_requests == 0
        cancel_discard_ok = (
            st["discard_ok"]
            and n_disc1 not in order
            and n_disc2 not in order
            and n_cancel not in order
        )
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        ready_cnt = len(st["ready_ids"])
        subchecks = {
            "cold_request": {"ok": st["cold_ok"], "measured": True, "detail": f"cold_n1_held={st['cold_ok']} ready={ready_cnt}"},
            "queued_request": {"ok": st["queued_ok"], "measured": True, "detail": f"queued_during_starting={st['queued_during_starting']} matched={st['queued_ok']}"},
            "cancel_or_uncertain": {"ok": cancel_discard_ok, "measured": True, "detail": f"starting_discard={st['discard_ok']} cancel_unsent={n_cancel not in order}"},
            "single_ordered_nonce": {"ok": ordered_ok, "measured": True, "detail": f"order_exact={ordered_ok} count={len(order)}"},
        }
        ok = (
            not res.timed_out
            and st["cold_ok"]
            and st["queued_ok"]
            and cancel_discard_ok
            and ordered_ok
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
            reason=f"stage={st['stage']} disc={st['discard_ok']} order={order} ready={ready_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p07-queued-task-requests"],
            simulated_components=["local-loopback-model", "loopback-npm-registry", "disposable-compiled-launcher"],
        )


register_row_handler("P07", _handle_p07)
