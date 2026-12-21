"""Genuine public-Brain PTY driver for M2 row P14 (provider 429 definite failure + 60s retry, curl-52 ambiguous drop, restart survival, cancel-notice fault)."""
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
        ALT_L, CANCEL_NOTICE_TEXT, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files,
        build_m2_record, collect_m2_execs, detect_brain_panel_side, detect_main_view,
        query_receiver_deliveries, query_receiver_jobs, require_m2_screen, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .ready_gate import advance_cancel_hold
    from .receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY
    from .terminal import observed_case_runs, reset_case_observations, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        ALT_L, CANCEL_NOTICE_TEXT, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files,
        build_m2_record, collect_m2_execs, detect_brain_panel_side, detect_main_view,
        query_receiver_deliveries, query_receiver_jobs, require_m2_screen, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from ready_gate import advance_cancel_hold
    from receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY
    from terminal import observed_case_runs, reset_case_observations, run_pty


def _quit_stage(state: dict[str, Any], now: float, *, outcome: str | None = None, gate: threading.Event | None = None) -> bytes:
    if outcome is not None:
        state["cancel_outcome"] = outcome
    if gate is not None:
        gate.set()
    state["stage"], state["t"] = "quit", now
    return CTRL_Q


def _handle_p14(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P14: 429 definite failure + real 60s retry -> curl-52 ambiguous drop (Twilio ambiguous / Resend retrying) -> restart survival -> cancel-notice fault."""
    started = time.monotonic()
    _, frontend, channel = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, a1 = f"m2p14ret{uid}", f"p14-retry-ok-{frontend}-{uid}"
    n2, a2 = f"m2p14amb{uid}", f"p14-ambig-{frontend}-{uid}"
    n3, a3 = f"m2p14can{uid}", f"p14-can-never-{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=a1),
        TurnSpec(nonce=n2, answer_text=a2),
        TurnSpec(nonce=n3, answer_text=a3),
    ]
    expected_ambig_state = "ambiguous" if channel == "sms" else "retrying"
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

        # HTTP 429 is classified as DefinitelyNotAccepted(TransportUnavailable) for BOTH Twilio & Resend -> 60s retry!
        # Match on `a1` so SMS start notices pass through untouched and the 429 hits Job 1's actual final-answer!
        provider.fail_next_deliveries(1, status=429, match_substring=a1)

        st: dict[str, Any] = {
            "stage": "send1",
            "t": time.monotonic(),
            "d1_id": None,
            "d2_id": None,
            "def_fail_seen": False,
            "retry_ok": False,
            "ambig_l1_ok": False,
        }
        with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
            def step1() -> bytes | None:
                nonlocal total_frames, total_max_seq, geom_open_seen, geom_hidden_seen
                snap = scr1.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
                now = time.monotonic()
                dt = now - st["t"]
                cur_side, _ = detect_brain_panel_side(snap)
                if cur_side is not None:
                    geom_open_seen = True
                stage = st["stage"]

                if stage == "send1":
                    port = _read_server_port(home)
                    if detect_main_view(snap) is not None and try_send_signed_inbound(
                        st, port=port, channel=channel, provider=provider,
                        msg_id_prefix=f"p14_1_{uid}", body_text=f"Reply concisely to {n1}",
                        subject=f"M2 P14 Retry {uid}",
                    ):
                        st["stage"], st["t"] = "wait_retry", now
                    elif dt >= 20.0:
                        return _quit_stage(st, now)
                    return None

                if stage == "wait_retry":
                    failed_att, _ = provider.fault_counts()
                    delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                    if failed_att >= 1 and delivs:
                        if st["d1_id"] is None:
                            st["d1_id"] = delivs[0].get("delivery_id")
                        if delivs[0].get("state") == "retrying" and delivs[0].get("retry_at_unix_ms") is not None:
                            st["def_fail_seen"] = True
                    if (
                        st["def_fail_seen"]
                        and count_matching_answers(provider, channel, a1) == 1
                        and delivs
                        and delivs[0].get("state") == "acknowledged"
                        and delivs[0].get("delivery_id") == st["d1_id"]
                        and int(delivs[0].get("attempt_count", 0)) >= 2
                    ):
                        st["retry_ok"] = True
                        if not st.get("ambig_armed"):
                            provider.drop_next_after_accept(1, match_substring=a2)
                            st["ambig_armed"] = True
                        if try_send_signed_inbound(
                            st, port=_read_server_port(home), channel=channel, provider=provider,
                            msg_id_prefix=f"p14_2_{uid}", body_text=f"Reply concisely to {n2}",
                            subject=f"M2 P14 Ambig {uid}", peer=True,
                        ):
                            st["stage"], st["t"] = "wait_ambig", now
                    elif dt >= 105.0:
                        return _quit_stage(st, now)
                    return None

                if stage == "wait_ambig":
                    _, dropped = provider.fault_counts()
                    delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                    if dropped >= 1 and len(delivs) >= 2 and cur_side is None:
                        geom_hidden_seen = True
                        d2 = delivs[1]
                        if d2.get("state") == expected_ambig_state:
                            st["d2_id"] = d2.get("delivery_id")
                            retry_check = (d2.get("retry_at_unix_ms") is None) if channel == "sms" else (d2.get("retry_at_unix_ms") is not None)
                            st["ambig_l1_ok"] = (
                                retry_check
                                and int(d2.get("attempt_count", 0)) == 1
                                and count_matching_answers(provider, channel, a2) == 1
                                and count_cancel_notices(provider, channel) == 0
                            )
                            return _quit_stage(st, now)
                    elif dt >= 30.0:
                        return _quit_stage(st, now)
                    return None

                if stage == "quit" and dt >= 0.5:
                    st["t"] = now
                    return CTRL_Q
                return None

            res1 = run_pty(
                brain_bin.resolve(),
                ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=160.0,
                on_chunk=scr1.feed,
                step_send=step1,
            )

        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
        # Launch 2: Verify Job 2 ambiguous/retrying state survives restart + exercise cancellation-notice unknown-acceptance fault!
        g3 = threading.Event()
        model_srv.hold_first_request(n3, g3, abort_held=True)
        st2: dict[str, Any] = {
            "stage": "verify_restart",
            "t": time.monotonic(),
            "sub": 0,
            "alt_l_seq": 0,
            "cancel_sent_at": None,
            "cancel_outcome": "pending",
            "prior_job_ids": set(),
            "restart_survived": False,
            "notice_fault_ok": False,
        }
        try:
            with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
                def step2() -> bytes | None:
                    nonlocal total_frames, total_max_seq
                    snap = scr2.snapshot()
                    total_frames += 1
                    total_max_seq = max(total_max_seq, snap.seq)
                    ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
                    now = time.monotonic()
                    dt = now - st2["t"]
                    cur_side, _ = detect_brain_panel_side(snap)
                    stage = st2["stage"]

                    if stage == "verify_restart":
                        port = _read_server_port(home)
                        if detect_main_view(snap) is not None and dt >= 1.5 and port is not None:
                            delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                            d2 = next((d for d in delivs if d.get("delivery_id") == st["d2_id"]), None)
                            st2["restart_survived"] = (
                                d2 is not None and d2.get("state") == expected_ambig_state
                                and d2.get("state") != "acknowledged"
                                and count_matching_answers(provider, channel, a2) == 1
                            )
                            if not st2["prior_job_ids"]:
                                st2["prior_job_ids"] = {str(j["job_id"]) for j in query_receiver_jobs(state_db) if j.get("job_id")}
                            if not st2.get("notice_armed"):
                                provider.drop_next_after_accept(1, match_substring=CANCEL_NOTICE_TEXT)
                                st2["notice_armed"] = True
                            if try_send_signed_inbound(
                                st2, port=port, channel=channel, provider=provider,
                                msg_id_prefix=f"p14_3_{uid}", body_text=f"Reply concisely to {n3}",
                                subject=f"M2 P14 Cancel Fault {uid}",
                            ):
                                st2["stage"], st2["t"], st2["sub"] = "cancel_for_notice_fault", now, 0
                        elif dt >= 15.0:
                            return _quit_stage(st2, now, outcome="restart_timeout", gate=g3)
                        return None

                    if stage == "cancel_for_notice_fault":
                        if st2["sub"] == 0:
                            if model_srv.held_request_seen(n3) and cur_side is not None:
                                st2["sub"], st2["t"], st2["alt_l_seq"] = 1, now, snap.seq
                                return ALT_L
                            if dt >= 25.0:
                                return _quit_stage(st2, now, outcome="hold_not_reached", gate=g3)
                            return None
                        if st2["sub"] == 1 and (snap.seq > st2["alt_l_seq"] or dt >= 0.25):
                            st2["sub"], st2["t"], st2["cancel_sent_at"] = 2, now, now
                            return CTRL_X
                        if st2["sub"] == 2:
                            outcome = advance_cancel_hold(
                                gate=g3, cancel_sent_at=st2["cancel_sent_at"], now=now,
                                deliveries=query_receiver_deliveries(state_db),
                                prior_job_ids=st2["prior_job_ids"],
                                unexpected_answer_count=count_matching_answers(provider, channel, a3),
                                hold_timeout_s=10.0,
                            )
                            if outcome == "canceled":
                                st2["cancel_outcome"], st2["sub"], st2["t"] = outcome, 3, now
                            elif outcome in ("answer_won", "timed_out"):
                                return _quit_stage(st2, now, outcome=outcome)
                            return None
                        if st2["sub"] == 3:
                            a3_cnt = count_matching_answers(provider, channel, a3)
                            if cur_side is None:
                                notices = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "unavailable-notice"]
                                if (
                                    len(notices) == 1 and notices[0].get("state") == expected_ambig_state
                                    and count_cancel_notices(provider, channel) == 1 and a3_cnt == 0
                                ):
                                    st2["notice_fault_ok"] = True
                                    return _quit_stage(st2, now)
                            if a3_cnt > 0 or dt >= 20.0:
                                return _quit_stage(st2, now, outcome="answer_after_cancel" if a3_cnt > 0 else "notice_settle_timeout")
                        return None

                    if stage == "quit" and dt >= 0.5:
                        st2["t"] = now
                        return CTRL_Q
                    return None

                res2 = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=65.0,
                    on_chunk=scr2.feed,
                    step_send=step2,
                )
        finally:
            g3.set()

        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
        ready_cnt = len(ready_ids)
        ack_cnt = sum(
            1
            for d in query_receiver_deliveries(state_db)
            if d.get("response_kind") == "final-answer" and d.get("state") == "acknowledged"
        )
        cancel_cnt = count_cancel_notices(provider, channel)
        failed_att, dropped = provider.fault_counts()
        ambig_all_ok = st["ambig_l1_ok"] and st2["restart_survived"] and st2["notice_fault_ok"] and cancel_cnt == 1
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "definite_failure": {"ok": st["def_fail_seen"], "measured": True, "detail": f"provider_429_count={failed_att}"},
            "retry_window": {"ok": st["retry_ok"] and ack_cnt == 1, "measured": True, "detail": f"same_id_retried_ack={st['retry_ok']} ack_count={ack_cnt}"},
            "ambiguous_preserved": {"ok": ambig_all_ok, "measured": True, "detail": f"state={expected_ambig_state} dropped={dropped} restart={st2['restart_survived']} notice_fault={st2['notice_fault_ok']} cancel={st2['cancel_outcome']} notices={cancel_cnt} ready={ready_cnt}"},
        }
        ok = (
            not (res1.timed_out or res2.timed_out)
            and st["def_fail_seen"]
            and st["retry_ok"]
            and ambig_all_ok
            and ack_cnt == 1
            and cancel_cnt == 1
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
            child_exited=not (res1.timed_out or res2.timed_out),
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=(
                model_srv.metrics().unauthorized_requests > 0
                or provider.metrics().unauthorized_requests > 0
            ),
            reason=f"stage={st['stage']}/{st2['stage']} cancel={st2['cancel_outcome']} fail={st['def_fail_seen']} retry={st['retry_ok']} ambig={ambig_all_ok} ack={ack_cnt} notices={cancel_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p14-delivery-faults-{channel}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
            terminal_deliveries=ack_cnt,
            notices=cancel_cnt,
            is_receiver=True,
        )


register_row_handler("P14", _handle_p14)
