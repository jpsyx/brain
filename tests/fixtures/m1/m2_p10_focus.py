"""Genuine public-Brain PTY driver for M2 row P10 (suppressed start, 2 inbound turns, focus preserved)."""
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
        CTRL_B, CTRL_Q, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, query_receiver_deliveries, query_receiver_jobs,
        require_m2_screen, seed_panel_side_db, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY
    from .terminal import observed_case_runs, reset_case_observations, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        CTRL_B, CTRL_Q, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, query_receiver_deliveries, query_receiver_jobs,
        require_m2_screen, seed_panel_side_db, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY
    from terminal import observed_case_runs, reset_case_observations, run_pty


def _durable_turn_settled(
    jobs: list[dict[str, Any]], deliveries: list[dict[str, Any]], expected_count: int
) -> bool:
    """Return True iff SQLite committed `expected_count` done jobs and acknowledged final answers."""
    done_jobs = sum(1 for j in jobs if j.get("state") == "done")
    acked_finals = sum(
        1
        for d in deliveries
        if d.get("response_kind") == "final-answer" and d.get("state") == "acknowledged"
    )
    return done_jobs >= expected_count and acked_finals >= expected_count


def _receiver_conversation_lineage_ok(channel: str, jobs: list[dict[str, Any]]) -> bool:
    """SMS shares one stable conversation; Resend email uses EmailLineage::Uncertain (distinct IDs)."""
    if len(jobs) != 2 or not all(j.get("state") == "done" for j in jobs):
        return False
    conv0 = jobs[0].get("conversation_id")
    conv1 = jobs[1].get("conversation_id")
    if not isinstance(conv0, str) or not conv0 or not isinstance(conv1, str) or not conv1:
        return False
    if channel == "sms":
        return conv0 == conv1
    if channel == "email":
        return conv0 != conv1
    return False


def _handle_p10(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P10: zero manuals, saved side, 2 signed inbound turns with main-view focus preserved, channel-exact conversation lineage, durable acks, 0 notices."""
    started = time.monotonic()
    _, frontend, channel = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, a1 = f"m2p10a{uid}", f"p10-ans1-{frontend}-{uid}"
    n2, a2 = f"m2p10b{uid}", f"p10-ans2-{frontend}-{uid}"
    turns = [TurnSpec(nonce=n1, answer_text=a1), TurnSpec(nonce=n2, answer_text=a2)]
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
        seed_panel_side_db(state_db, "right")
        before_trust = _hash_trust_files(home, frontend)

        g1 = threading.Event()
        model_srv.hold_first_request(n1, g1, abort_held=False)
        st: dict[str, Any] = {
            "stage": "wait_server",
            "t": time.monotonic(),
            "sub": 0,
            "frames": 0,
            "max_seq": 0,
            "ready_ids": set(),
            "suppressed_ok": False,
            "focus_preserved": False,
            "side_ok": False,
            "turn1_ok": False,
            "turn2_ok": False,
            "final_full_ok": False,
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
                    stage = st["stage"]

                    if stage == "wait_server":
                        port = _read_server_port(home)
                        if st["sub"] == 0 and detect_main_view(snap) is not None:
                            st["sub"] = 1; st["t"] = now; return CTRL_B
                        if st["sub"] == 1 and port is not None and detect_main_view(snap) == "search" and dt >= 0.4:
                            st["suppressed_ok"] = cur_side is None
                            if try_send_signed_inbound(
                                st,
                                port=port,
                                channel=channel,
                                provider=provider,
                                msg_id_prefix=f"p10_1_{uid}",
                                body_text=f"Reply concisely to {n1}",
                                subject=f"M2 P10 {uid}",
                            ):
                                st["stage"], st["t"], st["sub"] = "turn1", now, 0
                        return None

                    if stage == "turn1":
                        if cur_side == "right":
                            st["side_ok"] = True
                        if st["sub"] == 0 and model_srv.held_request_seen(n1):
                            st["sub"] = 1; st["t"] = now; return b"m2-note"
                        if st["sub"] == 1 and dt >= 0.6:
                            st["focus_preserved"] = "m2-note" in snap.text() and cur_side == "right"
                            g1.set()
                            st["sub"] = 2
                        if (
                            count_matching_answers(provider, channel, a1) == 1
                            and cur_side is None
                            and _durable_turn_settled(
                                query_receiver_jobs(state_db),
                                query_receiver_deliveries(state_db),
                                1,
                            )
                        ):
                            st["turn1_ok"] = st["side_ok"] and st["focus_preserved"]
                            port = _read_server_port(home)
                            if try_send_signed_inbound(
                                st,
                                port=port,
                                channel=channel,
                                provider=provider,
                                msg_id_prefix=f"p10_2_{uid}",
                                body_text=f"Reply concisely to {n2}",
                                subject=f"Re: M2 P10 {uid}",
                            ):
                                st["stage"], st["t"], st["sub"] = "turn2", now, 0
                        return None

                    if stage == "turn2":
                        if (
                            count_matching_answers(provider, channel, a2) == 1
                            and cur_side is None
                            and _durable_turn_settled(
                                query_receiver_jobs(state_db),
                                query_receiver_deliveries(state_db),
                                2,
                            )
                        ):
                            st["turn2_ok"] = True
                            st["final_full_ok"] = cur_side is None
                            st["stage"], st["t"], st["sub"] = "quit", now, 0
                            return CTRL_Q
                        return None

                    if stage == "quit" and dt >= 0.5:
                        st["t"] = now
                        return CTRL_Q
                    return None

                res = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=85.0,
                    on_chunk=scr.feed,
                    step_send=step_send,
                )
        finally:
            g1.set()

        st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
        ready_cnt = len(st["ready_ids"])
        a1_cnt = count_matching_answers(provider, channel, a1)
        a2_cnt = count_matching_answers(provider, channel, a2)
        cancel_cnt = count_cancel_notices(provider, channel)
        deliv_total = a1_cnt + a2_cnt

        jobs = query_receiver_jobs(state_db)
        delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
        conv_ok = _receiver_conversation_lineage_ok(channel, jobs)
        durable_acks = len(delivs) == 2 and all(d.get("state") == "acknowledged" for d in delivs)
        turn2_verified = st["turn2_ok"] and a2_cnt == 1 and conv_ok and durable_acks and cancel_cnt == 0

        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "suppressed_start": {"ok": st["suppressed_ok"], "measured": True, "detail": f"hidden_at_start={st['suppressed_ok']}"},
            "first_inbound_turn": {"ok": st["turn1_ok"] and a1_cnt == 1, "measured": True, "detail": f"side_right={st['side_ok']} focus_preserved={st['focus_preserved']} a1={a1_cnt}"},
            "second_inbound_turn": {"ok": turn2_verified, "measured": True, "detail": f"a2={a2_cnt} conv_lineage={conv_ok} durable_acks={durable_acks} notices={cancel_cnt} ready={ready_cnt}"},
            "final_full_width": {"ok": st["final_full_ok"], "measured": True, "detail": f"collapsed_after_done={st['final_full_ok']}"},
        }
        ok = (
            not res.timed_out
            and st["suppressed_ok"]
            and st["turn1_ok"]
            and turn2_verified
            and st["final_full_ok"]
            and deliv_total == 2
            and cancel_cnt == 0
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
            geometry_checked=st["suppressed_ok"] and st["side_ok"] and st["final_full_ok"],
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=(
                model_srv.metrics().unauthorized_requests > 0
                or provider.metrics().unauthorized_requests > 0
            ),
            reason=f"stage={st['stage']} a1={a1_cnt} a2={a2_cnt} conv={conv_ok} ack={durable_acks} notices={cancel_cnt} ready={ready_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p10-bg-receiver-{channel}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
            terminal_deliveries=deliv_total,
            notices=cancel_cnt,
            is_receiver=True,
        )


register_row_handler("P10", _handle_p10)
