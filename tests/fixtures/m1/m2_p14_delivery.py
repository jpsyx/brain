"""Genuine public-Brain PTY driver for M2 row P14 (provider definite failure, retry window, ambiguous drop)."""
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


def _handle_p14(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P14: inject definite provider 500 failure -> verify durable retry succeeds on same ID -> inject ambiguous drop-after-accept -> verify preserved without duplicate send or fabricated success."""
    started = time.monotonic()
    _, frontend, channel = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, a1 = f"m2p14ret{uid}", f"p14-retry-ok-{frontend}-{uid}"
    n2, a2 = f"m2p14amb{uid}", f"p14-ambig-{frontend}-{uid}"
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

        # Fail the first outbound provider attempt with HTTP 500 so Brain exercises its durable retry window!
        provider.fail_next_deliveries(1, status=500)

        st: dict[str, Any] = {
            "stage": "send1",
            "t": time.monotonic(),
            "frames": 0,
            "max_seq": 0,
            "def_fail_seen": False,
            "retry_ok": False,
            "ambig_ok": False,
        }
        with ScreenHelper(helper_path, rows=32, cols=120) as scr:
            def step_send() -> bytes | None:
                snap = scr.snapshot()
                st["frames"] += 1
                st["max_seq"] = max(st["max_seq"], snap.seq)
                now = time.monotonic()
                dt = now - st["t"]
                stage = st["stage"]

                if stage == "send1":
                    port = _read_server_port(home)
                    if detect_main_view(snap) is not None and try_send_signed_inbound(
                        st,
                        port=port,
                        channel=channel,
                        provider=provider,
                        msg_id_prefix=f"p14_1_{uid}",
                        body_text=f"Reply concisely to {n1}",
                        subject=f"M2 P14 Retry {uid}",
                    ):
                        st["stage"], st["t"] = "wait_retry", now
                    return None

                if stage == "wait_retry":
                    failed_att, _ = provider.fault_counts()
                    if failed_att >= 1:
                        st["def_fail_seen"] = True
                    delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                    if (
                        st["def_fail_seen"]
                        and count_matching_answers(provider, channel, a1) == 1
                        and delivs
                        and delivs[0].get("state") == "acknowledged"
                    ):
                        st["retry_ok"] = int(delivs[0].get("attempt_count", 0)) >= 2
                        if not st.get("ambig_armed"):
                            provider.drop_next_after_accept(1)
                            st["ambig_armed"] = True
                        port = _read_server_port(home)
                        if try_send_signed_inbound(
                            st,
                            port=port,
                            channel=channel,
                            provider=provider,
                            msg_id_prefix=f"p14_2_{uid}",
                            body_text=f"Reply concisely to {n2}",
                            subject=f"M2 P14 Ambig {uid}",
                            peer=True,
                        ):
                            st["stage"], st["t"] = "wait_ambig", now
                    return None

                if stage == "wait_ambig":
                    _, dropped = provider.fault_counts()
                    if dropped >= 1 and dt >= 3.0:
                        delivs = [d for d in query_receiver_deliveries(state_db) if d.get("response_kind") == "final-answer"]
                        # Second delivery must NOT be fabricated as acknowledged and must NOT trigger a second send or notice!
                        if len(delivs) >= 2:
                            d2 = delivs[1]
                            st["ambig_ok"] = (
                                d2.get("state") != "acknowledged"
                                and count_matching_answers(provider, channel, a2) == 1
                                and count_cancel_notices(provider, channel) == 0
                            )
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
                timeout_seconds=85.0,
                on_chunk=scr.feed,
                step_send=step_send,
            )

        ack_cnt = sum(
            1
            for d in query_receiver_deliveries(state_db)
            if d.get("response_kind") == "final-answer" and d.get("state") == "acknowledged"
        )
        failed_att, dropped = provider.fault_counts()
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "definite_failure": {"ok": st["def_fail_seen"], "measured": True, "detail": f"provider_500_count={failed_att}"},
            "retry_window": {"ok": st["retry_ok"] and ack_cnt == 1, "measured": True, "detail": f"retried_ack={st['retry_ok']} ack_count={ack_cnt}"},
            "ambiguous_preserved": {"ok": st["ambig_ok"], "measured": True, "detail": f"dropped_after_accept={dropped} preserved_no_dup={st['ambig_ok']}"},
        }
        ok = not res.timed_out and st["def_fail_seen"] and st["retry_ok"] and st["ambig_ok"] and ack_cnt == 1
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
            reason=f"stage={st['stage']} fail={st['def_fail_seen']} retry={st['retry_ok']} ambig={st['ambig_ok']} ack={ack_cnt}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p14-delivery-faults-{channel}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
            terminal_deliveries=ack_cnt,
            notices=0,
            is_receiver=True,
        )


register_row_handler("P14", _handle_p14)
