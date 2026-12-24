"""Receiver positive Codex 0.178.0 role runner (ordinary + 300s recovery) for P15."""
from __future__ import annotations

import pathlib
import threading
import time
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .m2_common import (
        CTRL_Q,
        _hash_trust_files,
        atomic_symlink_swap,
        detect_brain_panel_side,
        detect_main_view,
        query_receiver_jobs,
        verify_sessions_released,
    )
    from .m2_rx_helpers import (
        count_matching_answers,
        setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from .ready_gate import advance_turn_observation_hold, attempt_observation_ready
    from .receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from .receiver_recovery import (
        _find_brain_pid,
        _find_receiver_child_pids,
        _kill_receiver_child,
        _new_brain_child_pids,
    )
    from .terminal import live_observed_frontend_children, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        CTRL_Q,
        _hash_trust_files,
        atomic_symlink_swap,
        detect_brain_panel_side,
        detect_main_view,
        query_receiver_jobs,
        verify_sessions_released,
    )
    from m2_rx_helpers import (
        count_matching_answers,
        setup_m2_receiver_workspace,
        try_send_signed_inbound,
    )
    from ready_gate import advance_turn_observation_hold, attempt_observation_ready
    from receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from receiver_recovery import (
        _find_brain_pid,
        _find_receiver_child_pids,
        _kill_receiver_child,
        _new_brain_child_pids,
    )
    from terminal import live_observed_frontend_children, run_pty

_CODEX_LAUNCHER_COMMS: tuple[str, ...] = ("node", "nodejs")


def run_p15_receiver_role(
    *,
    brain_bin: pathlib.Path,
    role: str,
    uid: str,
    nonce: str,
    ans: str,
    stable_bin: pathlib.Path,
    supported_codex: pathlib.Path,
    supported_dir: pathlib.Path,
    ctx: IsolatedContext,
    helper_path: pathlib.Path,
    model_srv: Any,
    provider: Any,
    npm_reg: Any,
) -> tuple[bool, int, int, dict[str, str], bool, int, bool, bool, bool, bool]:
    """Execute P15 Codex 0.178.0 receiver role with synchronized readiness & child sampling."""
    channel = "email" if role.startswith("email") else "sms"
    is_recovery = role.endswith("-recovery")
    frames = 0
    max_seq = 0
    ready_ids: set[str] = set()
    geom_open_seen = False

    atomic_symlink_swap(stable_bin, supported_codex)
    home, _ws, ws_id, env = setup_m2_receiver_workspace(
        ctx,
        frontend="codex",
        supported_dir=supported_dir,
        model_srv=model_srv,
        npm_reg=npm_reg,
        provider=provider,
        override_cmd=str(stable_bin),
        include_supported=True,
    )
    state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
    before_trust = _hash_trust_files(home, "codex")
    gate1 = threading.Event()
    gate2 = threading.Event()
    # Hold Attempt 1 for both ordinary (non-aborting) and recovery (aborting before SIGKILL).
    model_srv.hold_first_request(nonce, gate1, abort_held=is_recovery)
    s2: dict[str, Any] = {
        "sent": False,
        "interrupted": not is_recovery,
        "brain_pid": None,
        "baseline_pids": set(),
        "orig_conv_id": None,
        "orig_instance": None,
        "ord_obs_since": None,
        "att1_obs_since": None,
        "att1_child_pids": set(),
        "att1_ready_count": 0,
        "att2_obs_since": None,
        "quit_sent": 0.0,
    }
    try:
        with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
            def step_r2() -> bytes | None:
                nonlocal frames, max_seq, geom_open_seen
                snap = scr2.snapshot()
                frames += 1
                max_seq = max(max_seq, snap.seq)
                ready_ids.update(find_verified_ready_launch_ids(home, ws_id, "codex"))
                live_children = live_observed_frontend_children()
                now = time.monotonic()
                cur_side, _ = detect_brain_panel_side(snap)
                if cur_side is not None:
                    geom_open_seen = True
                port = _read_server_port(home)

                if not s2["sent"] and detect_main_view(snap) is not None and port is not None:
                    if is_recovery and s2["brain_pid"] is None:
                        bpid = _find_brain_pid(home)
                        s2["brain_pid"] = bpid
                        s2["baseline_pids"] = set(_new_brain_child_pids(bpid, set()))
                    if try_send_signed_inbound(
                        s2,
                        port=port,
                        channel=channel,
                        provider=provider,
                        msg_id_prefix=f"p15_{uid}",
                        body_text=f"Reply to {nonce}",
                    ):
                        s2["sent"] = True
                    return None

                if not is_recovery:
                    if s2["sent"] and not gate1.is_set():
                        s2["ord_obs_since"], _ = advance_turn_observation_hold(
                            gate=gate1,
                            held_seen=model_srv.held_request_seen(nonce),
                            verified_ready_ids=ready_ids,
                            observed_children=live_children,
                            held_since=s2["ord_obs_since"],
                            now=now,
                            min_ready_count=1,
                            exclude_launcher_comms=_CODEX_LAUNCHER_COMMS,
                            timeout_s=5.0,
                        )
                elif not s2["interrupted"]:
                    jobs = query_receiver_jobs(state_db)
                    job = jobs[0] if jobs else {}
                    if (
                        job.get("accepted_at_unix_ms") is not None
                        and job.get("observation_session_id")
                        and model_srv.held_request_seen(nonce)
                    ):
                        s2["att1_obs_since"], obs_state = attempt_observation_ready(
                            verified_ready_ids=ready_ids,
                            observed_children=live_children,
                            accepted_since=s2["att1_obs_since"],
                            now=now,
                            min_ready_count=1,
                            exclude_launcher_comms=_CODEX_LAUNCHER_COMMS,
                            timeout_s=5.0,
                        )
                        if obs_state == "pending":
                            return None
                        s2["att1_child_pids"] = {c[0] for c in live_children}
                        s2["att1_ready_count"] = len(ready_ids)
                        s2["orig_conv_id"] = job.get("conversation_id")
                        s2["orig_instance"] = job.get("observation_instance")
                        kids = _find_receiver_child_pids(
                            str(job["job_token"]),
                            instance_id=str(s2["orig_instance"]) if s2["orig_instance"] else None,
                        )
                        for epid in _new_brain_child_pids(s2["brain_pid"], s2["baseline_pids"]):
                            if all(p != epid for p, _ in kids):
                                kids.append((epid, s2["orig_instance"]))
                        for kpid, _ in kids:
                            if _kill_receiver_child(kpid):
                                s2["interrupted"] = True
                        if s2["interrupted"]:
                            # Re-arm non-aborting hold for Recovery Attempt 2 BEFORE releasing gate1.
                            model_srv.hold_first_request(nonce, gate2, abort_held=False)
                            gate1.set()
                    return None
                elif not gate2.is_set():
                    jobs = query_receiver_jobs(state_db)
                    rec_active = bool(jobs and jobs[0].get("attempt_kind") == "recovery")
                    s2["att2_obs_since"], _ = advance_turn_observation_hold(
                        gate=gate2,
                        held_seen=(rec_active and model_srv.held_request_seen(nonce)),
                        verified_ready_ids=ready_ids,
                        observed_children=live_children,
                        held_since=s2["att2_obs_since"],
                        now=now,
                        min_ready_count=max(2, int(s2["att1_ready_count"]) + 1),
                        exclude_child_pids=s2["att1_child_pids"],
                        exclude_launcher_comms=_CODEX_LAUNCHER_COMMS,
                        timeout_s=5.0,
                    )

                jobs_now = query_receiver_jobs(state_db)
                job_settled = bool(jobs_now) and all(j.get("state") == "done" for j in jobs_now)
                if (
                    s2["interrupted"]
                    and count_matching_answers(provider, channel, ans) == 1
                    and cur_side is None
                    and job_settled
                    and (now - s2["quit_sent"]) >= 0.5
                ):
                    s2["quit_sent"] = now
                    return CTRL_Q
                return None

            res2 = run_pty(
                brain_bin.resolve(),
                ["--with-receiver", "-w", "m1-fixture", "--codex", "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=370.0 if is_recovery else 60.0,
                on_chunk=scr2.feed,
                step_send=step_r2,
            )
    finally:
        gate1.set()
        gate2.set()

    ready_ids.update(find_verified_ready_launch_ids(home, ws_id, "codex"))
    jobs_final = query_receiver_jobs(state_db)
    rec_verified = (
        not is_recovery
        or bool(
            jobs_final
            and jobs_final[0].get("attempt_kind") == "recovery"
            and jobs_final[0].get("conversation_id") == s2["orig_conv_id"]
        )
    )
    child_exited = not res2.timed_out
    released = verify_sessions_released(state_db, "codex")
    unauth = (
        model_srv.metrics().unauthorized_requests > 0
        or provider.metrics().unauthorized_requests > 0
    )
    ok = (
        child_exited
        and s2["interrupted"]
        and rec_verified
        and count_matching_answers(provider, channel, ans) == 1
        and released
        and len(ready_ids) >= (2 if is_recovery else 1)
    )
    return (
        ok, frames, max_seq, env, before_trust == _hash_trust_files(home, "codex"),
        len(ready_ids), geom_open_seen, child_exited, released, unauth,
    )
