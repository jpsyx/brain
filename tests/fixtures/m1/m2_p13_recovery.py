"""Genuine public-Brain PTY driver for M2 row P13 (interrupted recovery, cancel recovery, restart survival)."""
from __future__ import annotations

import pathlib
import threading
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .m2_common import (
        ALT_L, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record,
        collect_m2_execs, detect_brain_panel_side, detect_main_view, query_receiver_deliveries,
        query_receiver_jobs, require_m2_screen, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import _read_server_port
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY
    from .terminal import observed_case_runs, reset_case_observations, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        ALT_L, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record,
        collect_m2_execs, detect_brain_panel_side, detect_main_view, query_receiver_deliveries,
        query_receiver_jobs, require_m2_screen, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import _read_server_port
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY
    from terminal import observed_case_runs, reset_case_observations, run_pty


def _handle_p13(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P13: interrupt accepted run (no Close) -> verify recovery starts -> cancel recovery via Ctrl+X -> survives restart -> later job succeeds."""
    started = time.monotonic()
    _, frontend, channel = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, a1 = f"m2p13rec{uid}", f"p13-never-{uid}"
    n2, a2 = f"m2p13ok{uid}", f"p13-later-ok-{frontend}-{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=a1),
        TurnSpec(nonce=n2, answer_text=a2),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, _ws, ws_id, env = setup_m2_receiver_workspace(
            ctx,
            frontend=frontend,
            supported_dir=supported_dir,
            model_srv=model_srv,
            npm_reg=npm_reg,
            provider=provider,
        )
        state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        before_trust = _hash_trust_files(home, frontend)
        total_frames = 0
        total_max_seq = 0

        # Launch 1: Hold job 1 at model until durably accepted, then interrupt via Ctrl+Q (NOT intentional Close!).
        g_init = threading.Event()
        model_srv.hold_first_request(n1, g_init, abort_held=True)
        st1 = {"stage": "send", "t": time.monotonic(), "accepted": False}
        try:
            with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
                def step1() -> bytes | None:
                    nonlocal total_frames, total_max_seq
                    snap = scr1.snapshot()
                    total_frames += 1
                    total_max_seq = max(total_max_seq, snap.seq)
                    now = time.monotonic()
                    dt = now - st1["t"]
                    if st1["stage"] == "send":
                        port = _read_server_port(home)
                        if detect_main_view(snap) is not None and try_send_signed_inbound(
                            st1,
                            port=port,
                            channel=channel,
                            provider=provider,
                            msg_id_prefix=f"p13_1_{uid}",
                            body_text=f"Reply concisely to {n1}",
                            subject=f"M2 P13 {uid}",
                        ):
                            st1["stage"], st1["t"] = "wait_accepted", now
                        return None
                    if st1["stage"] == "wait_accepted":
                        jobs = query_receiver_jobs(state_db)
                        acc = bool(jobs and jobs[0].get("accepted_at_unix_ms") is not None)
                        if acc and model_srv.held_request_seen(n1):
                            st1["accepted"] = True
                            st1["stage"], st1["t"] = "quit", now
                            return CTRL_Q  # Orderly quit interrupts accepted run without Close!
                        return None
                    if st1["stage"] == "quit" and dt >= 0.5:
                        st1["t"] = now
                        return CTRL_Q
                    return None

                res1 = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=45.0,
                    on_chunk=scr1.feed,
                    step_send=step1,
                )
        finally:
            g_init.set()

        # Verify job 1 is NOT canceled after Launch 1 quit (recoverable interruption!).
        jobs_after_l1 = query_receiver_jobs(state_db)
        interrupted_ok = (
            st1["accepted"]
            and len(jobs_after_l1) == 1
            and count_cancel_notices(provider, channel) == 0
            and count_matching_answers(provider, channel, a1) == 0
        )

        # Launch 2: Brain recovers job 1 in same session -> hold recovery turn -> intentionally Close (Ctrl+X) -> verify 1 cancel notice!
        g_rec = threading.Event()
        model_srv.hold_first_request(n1, g_rec, abort_held=True)
        st2 = {"stage": "wait_recovery", "t": time.monotonic(), "sub": 0, "canceled": False}
        try:
            with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
                def step2() -> bytes | None:
                    nonlocal total_frames, total_max_seq
                    snap = scr2.snapshot()
                    total_frames += 1
                    total_max_seq = max(total_max_seq, snap.seq)
                    now = time.monotonic()
                    dt = now - st2["t"]
                    cur_side, _ = detect_brain_panel_side(snap)
                    if st2["stage"] == "wait_recovery":
                        if cur_side is not None and (model_srv.held_request_seen(n1) or dt >= 2.5):
                            st2["stage"], st2["t"], st2["sub"] = "cancel_rec", now, 0
                            return ALT_L
                        return None
                    if st2["stage"] == "cancel_rec":
                        if st2["sub"] == 0 and dt >= 0.3:
                            st2["sub"] = 1
                            g_rec.set()
                            return CTRL_X
                        if st2["sub"] == 1 and count_cancel_notices(provider, channel) == 1 and cur_side is None:
                            st2["canceled"] = True
                            st2["stage"], st2["t"] = "quit", now
                            return CTRL_Q
                        return None
                    if st2["stage"] == "quit" and dt >= 0.5:
                        st2["t"] = now
                        return CTRL_Q
                    return None

                res2 = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=55.0,
                    on_chunk=scr2.feed,
                    step_send=step2,
                )
        finally:
            g_rec.set()

        # Launch 3: Restart Brain after cancellation -> verify 0 replay of job 1, then send later job 2!
        notices_before_l3 = count_cancel_notices(provider, channel)
        st3 = {"stage": "wait_no_replay", "t": time.monotonic(), "survives": False, "later_ok": False}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr3:
            def step3() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr3.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                now = time.monotonic()
                dt = now - st3["t"]
                if st3["stage"] == "wait_no_replay":
                    port = _read_server_port(home)
                    if detect_main_view(snap) is not None and dt >= 2.0:
                        st3["survives"] = (
                            detect_brain_panel_side(snap)[0] is None
                            and count_cancel_notices(provider, channel) == notices_before_l3
                            and count_matching_answers(provider, channel, a1) == 0
                        )
                        if try_send_signed_inbound(
                            st3,
                            port=port,
                            channel=channel,
                            provider=provider,
                            msg_id_prefix=f"p13_2_{uid}",
                            body_text=f"Reply concisely to {n2}",
                            subject=f"M2 P13 Later {uid}",
                            peer=True,
                        ):
                            st3["stage"], st3["t"] = "wait_later", now
                    return None
                if st3["stage"] == "wait_later":
                    if count_matching_answers(provider, channel, a2) == 1 and detect_brain_panel_side(snap)[0] is None:
                        st3["later_ok"] = True
                        st3["stage"], st3["t"] = "quit", now
                        return CTRL_Q
                    return None
                if st3["stage"] == "quit" and dt >= 0.5:
                    st3["t"] = now
                    return CTRL_Q
                return None

            res3 = run_pty(
                brain_bin.resolve(),
                ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=55.0,
                on_chunk=scr3.feed,
                step_send=step3,
            )

        cancel_cnt = count_cancel_notices(provider, channel)
        later_cnt = count_matching_answers(provider, channel, a2)
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env, session_role="recovery")
        subchecks = {
            "interrupted_recovery": {"ok": interrupted_ok, "measured": True, "detail": f"accepted_interrupted_no_cancel={interrupted_ok}"},
            "cancel_recovery": {"ok": st2["canceled"] and cancel_cnt == 1, "measured": True, "detail": f"recovery_canceled={st2['canceled']} notices={cancel_cnt}"},
            "survives_restart": {"ok": st3["survives"], "measured": True, "detail": f"zero_replay_after_restart={st3['survives']}"},
            "later_job_succeeds": {"ok": st3["later_ok"] and later_cnt == 1, "measured": True, "detail": f"later_delivered={later_cnt}"},
        }
        ok = not (res1.timed_out or res2.timed_out or res3.timed_out) and interrupted_ok and st2["canceled"] and st3["survives"] and st3["later_ok"]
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
            reason=f"int={interrupted_ok} crec={st2['canceled']} surv={st3['survives']} later={st3['later_ok']}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p13-recovery-cancel-{channel}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
            terminal_deliveries=later_cnt,
            notices=cancel_cnt,
            is_receiver=True,
        )


register_row_handler("P13", _handle_p13)
