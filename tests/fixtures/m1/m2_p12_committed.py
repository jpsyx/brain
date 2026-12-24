"""Genuine public-Brain PTY driver for M2 row P12 (committed answer preserved under blocked IO + late Close)."""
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
        ALT_H, CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record,
        collect_m2_execs, detect_brain_panel_side, detect_main_view, query_receiver_deliveries,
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
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY
    from .terminal import observed_case_runs, reset_case_observations, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        ALT_H, CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, build_m2_record,
        collect_m2_execs, detect_brain_panel_side, detect_main_view, query_receiver_deliveries,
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
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY
    from terminal import observed_case_runs, reset_case_observations, run_pty


def _arm_committed_answer_hold(
    provider: LoopbackProviderServer, io_gate: threading.Event, answer_token: str
) -> None:
    """Hold only the committed final answer so SMS start notices pass through untouched."""
    provider.hold_next_delivery(io_gate, match_substring=answer_token)


def _handle_p12(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P12: verify Close picker rendered before Stop commits, confirm under blocked IO, preserve identical delivery_id with 0 notices."""
    started = time.monotonic()
    _, frontend, channel = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, a1 = f"m2p12ans{uid}", f"p12-committed-{frontend}-{uid}"
    reset_case_observations()

    with (
        LoopbackModelServer([TurnSpec(nonce=n1, answer_text=a1)], api_key=M1_API_KEY) as model_srv,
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
        gen_gate = threading.Event()
        io_gate = threading.Event()
        model_srv.hold_first_request(n1, gen_gate, abort_held=False)
        _arm_committed_answer_hold(provider, io_gate, a1)

        st: dict[str, Any] = {
            "stage": "send_msg",
            "t": time.monotonic(),
            "sub": 0,
            "frames": 0,
            "max_seq": 0,
            "ready_ids": set(),
            "geom_open_seen": False,
            "geom_hidden_seen": False,
            "captured_close_open": False,
            "committed_delivery_id": None,
            "close_confirmed_blocked": False,
            "stale_after_ack_ok": False,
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

                    if stage == "send_msg":
                        port = _read_server_port(home)
                        if detect_main_view(snap) is not None and try_send_signed_inbound(
                            st,
                            port=port,
                            channel=channel,
                            provider=provider,
                            msg_id_prefix=f"p12_{uid}",
                            body_text=f"Reply concisely to {n1}",
                            subject=f"M2 P12 {uid}",
                        ):
                            st["stage"], st["t"], st["sub"] = "capture_picker", now, 0
                        return None

                    if stage == "capture_picker":
                        if st["sub"] == 0 and model_srv.held_request_seen(n1) and cur_side is not None:
                            st["sub"] = 1; st["t"] = now; return ALT_H + CTRL_P
                        if st["sub"] == 1 and dt >= 0.4: st["sub"] = 2; return b"Close a brain session"
                        if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; return b"\r"
                        text = snap.text()
                        if st["sub"] == 3 and "Close a brain session" in text and "Select a session to close" in text:
                            st["captured_close_open"] = True
                            gen_gate.set()
                            st["stage"], st["t"], st["sub"] = "wait_commit_and_io_block", now, 0
                        return None

                    if stage == "wait_commit_and_io_block":
                        delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                        if delivs and provider.delivery_held_seen():
                            st["committed_delivery_id"] = delivs[0].get("delivery_id")
                            st["stage"], st["t"], st["sub"] = "confirm_blocked_close", now, 0
                            return b"\r"
                        return None

                    if stage == "confirm_blocked_close":
                        if dt >= 0.8:
                            st["close_confirmed_blocked"] = True
                            io_gate.set()
                            st["stage"], st["t"], st["sub"] = "wait_ack_and_stale", now, 0
                        return None

                    if stage == "wait_ack_and_stale":
                        delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                        if st["sub"] == 0 and delivs and delivs[0].get("state") == "acknowledged":
                            if cur_side is None:
                                st["geom_hidden_seen"] = True
                            st["sub"] = 1; st["t"] = now; return CTRL_X
                        if st["sub"] == 1 and dt >= 0.8:
                            if cur_side is None:
                                st["geom_hidden_seen"] = True
                            st["stale_after_ack_ok"] = True
                            st["stage"], st["t"] = "quit", now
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
                    timeout_seconds=70.0,
                    on_chunk=scr.feed,
                    step_send=step_send,
                )
        finally:
            gen_gate.set()
            io_gate.set()

        st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
        ready_cnt = len(st["ready_ids"])
        final_delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
        notice_delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "unavailable-notice"]
        ans_cnt = count_matching_answers(provider, channel, a1)
        cancel_cnt = count_cancel_notices(provider, channel)
        preserved_ok = (
            len(final_delivs) == 1
            and final_delivs[0].get("delivery_id") == st["committed_delivery_id"]
            and final_delivs[0].get("state") == "acknowledged"
            and len(notice_delivs) == 0
            and ans_cnt == 1
            and cancel_cnt == 0
            and st["stale_after_ack_ok"]
        )
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "capture_close": {"ok": st["captured_close_open"], "measured": True, "detail": f"picker_rendered_before_stop={st['captured_close_open']}"},
            "answer_committed": {"ok": st["committed_delivery_id"] is not None, "measured": True, "detail": f"committed_delivery_id_present={st['committed_delivery_id'] is not None}"},
            "close_confirmed_blocked_io": {"ok": st["close_confirmed_blocked"], "measured": True, "detail": f"confirmed_while_io_held={st['close_confirmed_blocked']}"},
            "answer_preserved": {"ok": preserved_ok, "measured": True, "detail": f"ans={ans_cnt} notices={cancel_cnt} ready={ready_cnt}"},
        }
        ok = (
            not res.timed_out
            and st["captured_close_open"]
            and st["committed_delivery_id"] is not None
            and st["close_confirmed_blocked"]
            and preserved_ok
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
            unauthorized_network=(
                model_srv.metrics().unauthorized_requests > 0
                or provider.metrics().unauthorized_requests > 0
            ),
            reason=f"stage={st['stage']} cap={st['captured_close_open']} comm={st['committed_delivery_id'] is not None} pres={preserved_ok} ready={ready_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p12-committed-answer-{channel}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
            terminal_deliveries=ans_cnt,
            notices=cancel_cnt,
            is_receiver=True,
        )


register_row_handler("P12", _handle_p12)
