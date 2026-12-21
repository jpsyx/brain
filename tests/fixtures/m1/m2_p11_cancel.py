"""Genuine public-Brain PTY driver for M2 row P11 (held prep/gen cancel via key vs picker, 1 notice, FIFO)."""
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
        ALT_H, ALT_L, CTRL_B, CTRL_P, CTRL_Q, CTRL_X, ESC, FRONTEND_CLI_FLAGS,
        _hash_trust_files, build_m2_record, collect_m2_execs, detect_brain_panel_side,
        detect_main_view, query_receiver_deliveries, query_receiver_jobs, require_m2_screen,
        seed_panel_side_db, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, send_signed_inbound,
        setup_m2_receiver_workspace, try_send_signed_inbound,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import _read_server_port
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _resolve_frontend_binary
    from .terminal import observed_case_runs, reset_case_observations, run_pty
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, build_child_path
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_H, ALT_L, CTRL_B, CTRL_P, CTRL_Q, CTRL_X, ESC, FRONTEND_CLI_FLAGS,
        _hash_trust_files, build_m2_record, collect_m2_execs, detect_brain_panel_side,
        detect_main_view, query_receiver_deliveries, query_receiver_jobs, require_m2_screen,
        seed_panel_side_db, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_rx_helpers import (
        count_cancel_notices, count_matching_answers, send_signed_inbound,
        setup_m2_receiver_workspace, try_send_signed_inbound,
    )
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import _read_server_port
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty


def _send_close_sequence(trigger: str, sub: int, dt: float) -> tuple[int, bytes | None]:
    """Emit either direct `Alt+L -> Ctrl+X` (`key`) or `Ctrl+P -> Close a brain session -> Enter -> Enter` (`picker`)."""
    if trigger == "key":
        if sub == 0:
            return 1, ALT_L
        if sub == 1 and dt >= 0.3:
            return 2, CTRL_X
        return sub, None
    if sub == 0:
        return 1, ALT_H + CTRL_P
    if sub == 1 and dt >= 0.4:
        return 2, b"Close a brain session"
    if sub == 2 and dt >= 0.8:
        return 3, b"\r"
    if sub == 3 and dt >= 1.2:
        return 4, b"\r"
    return sub, None


def _handle_p11(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P11: intentional Close via key vs picker during held preparation & held generation; 1 exact cancel notice, 0 replay, FIFO later job."""
    started = time.monotonic()
    _, frontend, channel, trigger = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n_prep, a_prep = f"m2p11pr{uid}", f"p11-prep-never-{uid}"
    n_gen, a_gen = f"m2p11gn{uid}", f"p11-gen-never-{uid}"
    n_later, a_later = f"m2p11ok{uid}", f"p11-later-ok-{frontend}-{uid}"
    turns = [
        TurnSpec(nonce=n_prep, answer_text=a_prep),
        TurnSpec(nonce=n_gen, answer_text=a_gen),
        TurnSpec(nonce=n_later, answer_text=a_later),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        fe_bin = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[supported_dir]))
        prep_gate = threading.Event()
        gen_gate = threading.Event()
        model_srv.hold_first_request(n_gen, gen_gate, abort_held=True)

        with CompiledFixtureLauncher(
            real_binary=fe_bin,
            binary_name=frontend,
            out_dir=ctx.base / "p11-launcher",
        ) as launcher:
            home, _ws, ws_id, env = setup_m2_receiver_workspace(
                ctx,
                frontend=frontend,
                supported_dir=supported_dir,
                model_srv=model_srv,
                npm_reg=npm_reg,
                provider=provider,
                override_cmd=str(launcher.launcher_path),
            )
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
            before_trust = _hash_trust_files(home, frontend)
            total_frames = 0
            total_max_seq = 0

            # Launch 1: Cancel job 1 during held preparation, then cancel job 2 during held generation + duplicate webhook check!
            st: dict[str, Any] = {
                "stage": "prep_send",
                "t": time.monotonic(),
                "sub": 0,
                "close_sub": 0,
                "close_t": 0.0,
                "closing": False,
                "gen_msg_id": f"p11_gen_{uid}",
                "prep_ok": False,
                "gen_ok": False,
            }
            launcher.hold_next_probe(prep_gate, count=1)
            try:
                with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
                    def step1() -> bytes | None:
                        nonlocal total_frames, total_max_seq
                        snap = scr1.snapshot()
                        total_frames += 1
                        total_max_seq = max(total_max_seq, snap.seq)
                        now = time.monotonic()
                        dt = now - st["t"]
                        cur_side, _ = detect_brain_panel_side(snap)
                        stage = st["stage"]

                        if stage == "prep_send":
                            port = _read_server_port(home)
                            if detect_main_view(snap) is not None and try_send_signed_inbound(
                                st,
                                port=port,
                                channel=channel,
                                provider=provider,
                                msg_id_prefix=f"p11_prep_{uid}",
                                body_text=f"Reply to {n_prep}",
                                subject=f"P11 Prep {uid}",
                            ):
                                st["stage"], st["t"], st["close_sub"], st["closing"] = "prep_cancel", now, 0, False
                            return None

                        if stage == "prep_cancel":
                            if not st["closing"] and cur_side is not None and (launcher.probe_held_seen() or dt >= 1.5):
                                st["closing"] = True
                                st["close_t"] = now
                            if st["closing"]:
                                new_sub, payload = _send_close_sequence(trigger, st["close_sub"], now - st["close_t"])
                                st["close_sub"] = new_sub
                                done = (trigger == "key" and new_sub >= 2) or (trigger == "picker" and new_sub >= 4)
                                if done:
                                    prep_gate.set()
                                    st["stage"], st["t"], st["sub"], st["closing"] = "prep_wait_notice", now, 0, False
                                if payload:
                                    return payload
                            return None

                        if stage == "prep_wait_notice":
                            if count_cancel_notices(provider, channel) >= 1 and cur_side is None:
                                st["prep_ok"] = count_matching_answers(provider, channel, a_prep) == 0
                                port = _read_server_port(home)
                                if try_send_signed_inbound(
                                    st,
                                    port=port,
                                    channel=channel,
                                    provider=provider,
                                    msg_id_prefix=f"p11_gen_{uid}",
                                    body_text=f"Reply to {n_gen}",
                                    subject=f"P11 Gen {uid}",
                                ):
                                    st["gen_msg_id"] = str(st.get("last_accepted_msg_id") or f"p11_gen_{uid}")
                                    st["stage"], st["t"], st["close_sub"], st["closing"] = "gen_cancel", now, 0, False
                            return None

                        if stage == "gen_cancel":
                            if not st["closing"] and model_srv.held_request_seen(n_gen) and cur_side is not None:
                                st["closing"] = True
                                st["close_t"] = now
                            if st["closing"]:
                                new_sub, payload = _send_close_sequence(trigger, st["close_sub"], now - st["close_t"])
                                st["close_sub"] = new_sub
                                done = (trigger == "key" and new_sub >= 2) or (trigger == "picker" and new_sub >= 4)
                                if done:
                                    gen_gate.set()
                                    st["stage"], st["t"], st["sub"], st["closing"] = "gen_wait_notice", now, 0, False
                                if payload:
                                    return payload
                            return None

                        if stage == "gen_wait_notice":
                            if count_cancel_notices(provider, channel) >= 2 and cur_side is None:
                                # Replay duplicate webhook for canceled job 2 -> must NOT replay!
                                port = _read_server_port(home)
                                if port:
                                    send_signed_inbound(
                                        port,
                                        channel=channel,
                                        provider=provider,
                                        msg_id=st["gen_msg_id"],
                                        body_text=f"Reply to {n_gen}",
                                        subject=f"P11 Gen {uid}",
                                    )
                                st["gen_ok"] = count_matching_answers(provider, channel, a_gen) == 0
                                st["stage"], st["t"] = "quit", now
                                return CTRL_Q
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
                        timeout_seconds=75.0,
                        on_chunk=scr1.feed,
                        step_send=step1,
                    )
            finally:
                prep_gate.set()
                gen_gate.set()

            # Launch 2: Restart Brain -> verify zero replay of canceled jobs, then send later FIFO job 3!
            notices_before_l2 = count_cancel_notices(provider, channel)
            st2: dict[str, Any] = {"stage": "send_later", "t": time.monotonic()}
            with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
                def step2() -> bytes | None:
                    nonlocal total_frames, total_max_seq
                    snap = scr2.snapshot()
                    total_frames += 1
                    total_max_seq = max(total_max_seq, snap.seq)
                    now = time.monotonic()
                    dt = now - st2["t"]
                    if st2["stage"] == "send_later":
                        port = _read_server_port(home)
                        if detect_main_view(snap) is not None and dt >= 1.5 and try_send_signed_inbound(
                            st2,
                            port=port,
                            channel=channel,
                            provider=provider,
                            msg_id_prefix=f"p11_later_{uid}",
                            body_text=f"Reply to {n_later}",
                            subject=f"P11 Later {uid}",
                            peer=True,
                        ):
                            st2["stage"], st2["t"] = "wait_later", now
                        return None
                    if st2["stage"] == "wait_later":
                        if count_matching_answers(provider, channel, a_later) == 1 and detect_brain_panel_side(snap)[0] is None:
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

        delivs = query_receiver_deliveries(state_db)
        canceled_jobs_notices = [d for d in delivs if d.get("response_kind") == "unavailable-notice"]
        # Each canceled job must have exactly 1 unavailable-notice and 0 final-answer rows.
        per_job_notice_counts: dict[str, int] = {}
        for d in canceled_jobs_notices:
            jid = str(d.get("job_id", ""))
            per_job_notice_counts[jid] = per_job_notice_counts.get(jid, 0) + 1
        single_notice_per_job = (
            len(per_job_notice_counts) == 2
            and all(c == 1 for c in per_job_notice_counts.values())
            and count_cancel_notices(provider, channel) == 2
            and count_cancel_notices(provider, channel) == notices_before_l2
            and count_matching_answers(provider, channel, a_prep) == 0
            and count_matching_answers(provider, channel, a_gen) == 0
        )
        later_ok = count_matching_answers(provider, channel, a_later) == 1
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "held_preparation_cancel": {"ok": st["prep_ok"], "measured": True, "detail": f"trigger={trigger} prep_canceled_zero_ans={st['prep_ok']}"},
            "held_generation_cancel": {"ok": st["gen_ok"], "measured": True, "detail": f"trigger={trigger} gen_canceled_zero_ans={st['gen_ok']}"},
            "single_notice": {"ok": single_notice_per_job, "measured": True, "detail": f"exact_one_notice_per_canceled_job={single_notice_per_job} total_notices={count_cancel_notices(provider, channel)}"},
            "fifo_later_job": {"ok": later_ok, "measured": True, "detail": f"later_delivered={later_ok}"},
        }
        ok = not (res1.timed_out or res2.timed_out) and st["prep_ok"] and st["gen_ok"] and single_notice_per_job and later_ok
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
            child_exited=not (res1.timed_out or res2.timed_out),
            sessions_released=sessions_released,
            reason=f"stage={st['stage']}/{st2['stage']} prep={st['prep_ok']} gen={st['gen_ok']} notice={single_notice_per_job} later={later_ok}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p11-cancel-{channel}-{trigger}"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry", "disposable-compiled-launcher"],
            terminal_deliveries=1 if later_ok else 0,
            notices=1 if single_notice_per_job else 0,
            is_receiver=True,
        )


register_row_handler("P11", _handle_p11)
