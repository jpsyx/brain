"""Launch 1 runner for M2 row P14 with synchronized n1/n2 readiness & child-sampling holds."""
from __future__ import annotations

import pathlib
import threading
import time
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .m2_common import (
        CTRL_Q,
        detect_brain_panel_side,
        detect_main_view,
        query_receiver_deliveries,
    )
    from .m2_rx_helpers import (
        count_cancel_notices,
        count_matching_answers,
        try_send_signed_inbound,
    )
    from .ready_gate import advance_turn_observation_hold, launcher_comms_for_frontend
    from .receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from .terminal import PtyResult, live_observed_frontend_children, run_pty
else:
    from frames import ScreenHelper
    from m2_common import (
        CTRL_Q,
        detect_brain_panel_side,
        detect_main_view,
        query_receiver_deliveries,
    )
    from m2_rx_helpers import (
        count_cancel_notices,
        count_matching_answers,
        try_send_signed_inbound,
    )
    from ready_gate import advance_turn_observation_hold, launcher_comms_for_frontend
    from receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from terminal import PtyResult, live_observed_frontend_children, run_pty


def quit_p14_stage(
    state: dict[str, Any],
    now: float,
    *,
    outcome: str | None = None,
    gate: threading.Event | None = None,
) -> bytes:
    if outcome is not None:
        state["cancel_outcome"] = outcome
    if gate is not None:
        gate.set()
    state["stage"], state["t"] = "quit", now
    return CTRL_Q


def run_p14_launch1(
    *,
    brain_bin: pathlib.Path,
    home: pathlib.Path,
    ws_id: str,
    frontend: str,
    flag: str,
    channel: str,
    uid: str,
    n1: str,
    a1: str,
    n2: str,
    a2: str,
    expected_ambig_state: str,
    env: dict[str, str],
    helper_path: pathlib.Path,
    model_srv: Any,
    provider: Any,
    state_db: pathlib.Path,
    ready_ids: set[str],
) -> tuple[PtyResult, dict[str, Any], int, int, bool, bool]:
    """Run P14 Launch 1 (429 retry + curl-52 ambiguous drop) gating n1 and n2 on real provenance."""
    launcher_comms = launcher_comms_for_frontend(frontend)
    g1 = threading.Event()
    g2 = threading.Event()
    model_srv.hold_first_request(n1, g1, abort_held=False)
    model_srv.hold_first_request(n2, g2, abort_held=False)

    # HTTP 429 is classified as DefinitelyNotAccepted(TransportUnavailable) for BOTH Twilio & Resend -> 60s retry!
    # Match on `a1` so SMS start notices pass through untouched and the 429 hits Job 1's actual final-answer!
    provider.fail_next_deliveries(1, status=429, match_substring=a1)

    frames = 0
    max_seq = 0
    geom_open_seen = False
    geom_hidden_seen = False
    st: dict[str, Any] = {
        "stage": "send1",
        "t": time.monotonic(),
        "d1_id": None,
        "d2_id": None,
        "def_fail_seen": False,
        "retry_ok": False,
        "ambig_l1_ok": False,
        "n1_obs_since": None,
        "n1_obs_state": "waiting",
        "n1_child_pids": set(),
        "n1_ready_count": 0,
        "n2_obs_since": None,
        "n2_obs_state": "waiting",
    }
    try:
        with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
            def step1() -> bytes | None:
                nonlocal frames, max_seq, geom_open_seen, geom_hidden_seen
                snap = scr1.snapshot()
                frames += 1
                max_seq = max(max_seq, snap.seq)
                ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
                live_children = live_observed_frontend_children()
                now = time.monotonic()
                dt = now - st["t"]
                cur_side, _ = detect_brain_panel_side(snap)
                if cur_side is not None:
                    geom_open_seen = True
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
                    elif dt >= 20.0:
                        return quit_p14_stage(st, now)
                    return None

                if stage == "wait_retry":
                    if not g1.is_set():
                        st["n1_obs_since"], obs1 = advance_turn_observation_hold(
                            gate=g1,
                            held_seen=model_srv.held_request_seen(n1),
                            verified_ready_ids=ready_ids,
                            observed_children=live_children,
                            held_since=st["n1_obs_since"],
                            now=now,
                            min_ready_count=1,
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                        st["n1_obs_state"] = obs1
                        if obs1 in ("observed", "timed_out"):
                            st["n1_child_pids"] = {c[0] for c in live_children}
                            st["n1_ready_count"] = len(ready_ids)
                    failed_att, _ = provider.fault_counts()
                    delivs = [
                        d for d in query_receiver_deliveries(state_db)
                        if d.get("response_kind") == "final-answer"
                    ]
                    if failed_att >= 1 and delivs:
                        if st["d1_id"] is None:
                            st["d1_id"] = delivs[0].get("delivery_id")
                        if (
                            delivs[0].get("state") == "retrying"
                            and delivs[0].get("retry_at_unix_ms") is not None
                        ):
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
                            st["n1_child_pids"].update(c[0] for c in live_children)
                            st["n1_ready_count"] = max(int(st["n1_ready_count"]), len(ready_ids))
                            provider.drop_next_after_accept(1, match_substring=a2)
                            st["ambig_armed"] = True
                        if try_send_signed_inbound(
                            st,
                            port=_read_server_port(home),
                            channel=channel,
                            provider=provider,
                            msg_id_prefix=f"p14_2_{uid}",
                            body_text=f"Reply concisely to {n2}",
                            subject=f"M2 P14 Ambig {uid}",
                            peer=True,
                        ):
                            st["stage"], st["t"] = "wait_ambig", now
                    if st["stage"] == "wait_retry" and dt >= 105.0:
                        return quit_p14_stage(st, now)
                    return None

                if stage == "wait_ambig":
                    if not g2.is_set():
                        st["n2_obs_since"], obs2 = advance_turn_observation_hold(
                            gate=g2,
                            held_seen=model_srv.held_request_seen(n2),
                            verified_ready_ids=ready_ids,
                            observed_children=live_children,
                            held_since=st["n2_obs_since"],
                            now=now,
                            min_ready_count=max(2, int(st["n1_ready_count"]) + 1),
                            exclude_child_pids=st["n1_child_pids"],
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                        st["n2_obs_state"] = obs2
                    _, dropped = provider.fault_counts()
                    delivs = [
                        d for d in query_receiver_deliveries(state_db)
                        if d.get("response_kind") == "final-answer"
                    ]
                    if dropped >= 1 and len(delivs) >= 2 and cur_side is None:
                        geom_hidden_seen = True
                        d2 = delivs[1]
                        if d2.get("state") == expected_ambig_state:
                            st["d2_id"] = d2.get("delivery_id")
                            retry_check = (
                                (d2.get("retry_at_unix_ms") is None)
                                if channel == "sms"
                                else (d2.get("retry_at_unix_ms") is not None)
                            )
                            st["ambig_l1_ok"] = (
                                retry_check
                                and int(d2.get("attempt_count", 0)) == 1
                                and count_matching_answers(provider, channel, a2) == 1
                                and count_cancel_notices(provider, channel) == 0
                            )
                            return quit_p14_stage(st, now)
                    elif dt >= 30.0:
                        return quit_p14_stage(st, now)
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
    finally:
        g1.set()
        g2.set()

    ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
    return res1, st, frames, max_seq, geom_open_seen, geom_hidden_seen
