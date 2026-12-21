"""Genuine public-Brain PTY driver for M2 row P13 (real-lease interrupted recovery, cancel recovery, restart survival)."""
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
        collect_m2_execs, detect_brain_panel_side, detect_main_view, query_receiver_jobs,
        require_m2_screen, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from .receiver_recovery import (
        _find_brain_pid, _find_receiver_child_pids, _kill_receiver_child, _new_brain_child_pids,
    )
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY
    from .terminal import observed_case_runs, reset_case_observations, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        ALT_L, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record,
        collect_m2_execs, detect_brain_panel_side, detect_main_view, query_receiver_jobs,
        require_m2_screen, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from receiver_recovery import (
        _find_brain_pid, _find_receiver_child_pids, _kill_receiver_child, _new_brain_child_pids,
    )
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
    """P13: interrupt accepted run -> wait real 300s progress lease -> verify same-session recovery -> cancel recovery -> survives restart -> later job succeeds."""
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
        ready_ids: set[str] = set()
        geom_open_seen = False
        geom_hidden_seen = False

        # Launch 1: Hold job 1 until durably accepted, kill ONLY the receiver frontend child so Brain stays alive,
        # wait out Brain's real 300s RECEIVER_PROGRESS_LEASE_MS -> verify same-session recovery -> cancel recovery via Ctrl+X!
        g_init = threading.Event()
        g_rec = threading.Event()
        model_srv.hold_first_request(n1, g_init, abort_held=True)
        st1: dict[str, Any] = {
            "stage": "send",
            "t": time.monotonic(),
            "sub": 0,
            "brain_pid": None,
            "baseline_pids": set(),
            "accepted": False,
            "interrupted": False,
            "orig_conv_id": None,
            "orig_instance": None,
            "same_session_recovery": False,
            "canceled": False,
        }
        try:
            with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
                def step1() -> bytes | None:
                    nonlocal total_frames, total_max_seq, geom_open_seen, geom_hidden_seen
                    snap = scr1.snapshot()
                    total_frames += 1
                    total_max_seq = max(total_max_seq, snap.seq)
                    ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
                    now = time.monotonic()
                    dt = now - st1["t"]
                    cur_side, _ = detect_brain_panel_side(snap)
                    if cur_side is not None:
                        geom_open_seen = True
                    stage = st1["stage"]

                    if stage == "send":
                        port = _read_server_port(home)
                        if detect_main_view(snap) is not None and port is not None:
                            if st1["brain_pid"] is None:
                                bpid = _find_brain_pid(home)
                                st1["brain_pid"] = bpid
                                st1["baseline_pids"] = set(_new_brain_child_pids(bpid, set()))
                            if try_send_signed_inbound(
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

                    if stage == "wait_accepted":
                        jobs = query_receiver_jobs(state_db)
                        job = jobs[0] if jobs else {}
                        acc = bool(
                            job.get("accepted_at_unix_ms") is not None
                            and job.get("progress_expires_at_unix_ms") is not None
                            and job.get("observation_session_id")
                        )
                        if acc and model_srv.held_request_seen(n1):
                            st1["accepted"] = True
                            st1["orig_conv_id"] = job.get("conversation_id")
                            st1["orig_instance"] = job.get("observation_instance")
                            kids = _find_receiver_child_pids(
                                str(job["job_token"]),
                                instance_id=str(st1["orig_instance"]) if st1["orig_instance"] else None,
                            )
                            for epid in _new_brain_child_pids(st1["brain_pid"], st1["baseline_pids"]):
                                if all(p != epid for p, _ in kids):
                                    kids.append((epid, st1["orig_instance"]))
                            for kpid, _ in kids:
                                if _kill_receiver_child(kpid):
                                    st1["interrupted"] = True
                            if st1["interrupted"]:
                                model_srv.hold_first_request(n1, g_rec, abort_held=True)
                                g_init.set()
                                st1["stage"], st1["t"] = "wait_recovery", now
                        return None

                    if stage == "wait_recovery":
                        jobs = query_receiver_jobs(state_db)
                        job = jobs[0] if jobs else {}
                        if (
                            cur_side is not None
                            and job.get("attempt_kind") == "recovery"
                            and model_srv.held_request_seen(n1)
                        ):
                            st1["same_session_recovery"] = bool(
                                job.get("conversation_id") == st1["orig_conv_id"]
                                and job.get("observation_instance") != st1["orig_instance"]
                            )
                            st1["stage"], st1["t"], st1["sub"] = "cancel_rec", now, 0
                            return ALT_L
                        return None

                    if stage == "cancel_rec":
                        if st1["sub"] == 0 and dt >= 0.3:
                            st1["sub"] = 1; st1["t"] = now; return CTRL_X
                        if st1["sub"] == 1 and dt >= 0.4:
                            st1["sub"] = 2; st1["t"] = now
                            g_rec.set()
                            return None
                        if st1["sub"] == 2 and count_cancel_notices(provider, channel) == 1 and cur_side is None:
                            geom_hidden_seen = True
                            st1["canceled"] = st1["same_session_recovery"]
                            st1["stage"], st1["t"] = "quit", now
                            return CTRL_Q
                        return None

                    if stage == "quit" and dt >= 0.5:
                        st1["t"] = now
                        return CTRL_Q
                    return None

                res1 = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=370.0,
                    on_chunk=scr1.feed,
                    step_send=step1,
                )
        finally:
            g_init.set()
            g_rec.set()

        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
        interrupted_ok = (
            st1["accepted"]
            and st1["interrupted"]
            and count_matching_answers(provider, channel, a1) == 0
        )

        # Launch 2: Restart Brain after cancellation -> verify 0 replay of job 1, then send later job 2!
        notices_before_l3 = count_cancel_notices(provider, channel)
        st3: dict[str, Any] = {"stage": "wait_no_replay", "t": time.monotonic(), "survives": False, "later_ok": False}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr3:
            def step3() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr3.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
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
                timeout_seconds=60.0,
                on_chunk=scr3.feed,
                step_send=step3,
            )

        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
        ready_cnt = len(ready_ids)
        cancel_cnt = count_cancel_notices(provider, channel)
        later_cnt = count_matching_answers(provider, channel, a2)
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(
            frontend,
            observed_case_runs(),
            probe_env=env,
            role_by_child_index=("session", "recovery", "session"),
        )
        subchecks = {
            "interrupted_recovery": {"ok": interrupted_ok, "measured": True, "detail": f"accepted_child_interrupted={interrupted_ok}"},
            "cancel_recovery": {"ok": st1["canceled"] and cancel_cnt == 1, "measured": True, "detail": f"same_session={st1['same_session_recovery']} canceled={st1['canceled']} notices={cancel_cnt}"},
            "survives_restart": {"ok": st3["survives"], "measured": True, "detail": f"zero_replay_after_restart={st3['survives']}"},
            "later_job_succeeds": {"ok": st3["later_ok"] and later_cnt == 1, "measured": True, "detail": f"later_delivered={later_cnt} ready={ready_cnt}"},
        }
        ok = (
            not (res1.timed_out or res3.timed_out)
            and interrupted_ok
            and st1["canceled"]
            and st3["survives"]
            and st3["later_ok"]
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
            frames_observed=total_frames,
            max_seq=total_max_seq,
            geometry_checked=geom_open_seen and geom_hidden_seen,
            trust_unchanged=trust_unchanged,
            child_exited=not (res1.timed_out or res3.timed_out),
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=(
                model_srv.metrics().unauthorized_requests > 0
                or provider.metrics().unauthorized_requests > 0
            ),
            reason=f"int={interrupted_ok} crec={st1['canceled']} surv={st3['survives']} later={st3['later_ok']} ready={ready_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p13-recovery-cancel-{channel}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
            terminal_deliveries=later_cnt,
            notices=cancel_cnt,
            is_receiver=True,
        )


register_row_handler("P13", _handle_p13)
