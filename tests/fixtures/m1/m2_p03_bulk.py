"""Genuine public-Brain PTY driver for M2 row P03 (restore, bulk preserve, Additional-first, delete)."""
from __future__ import annotations

import pathlib
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .m2_common import (
        ALT_H, ALT_L, CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, query_locked_sessions, require_m2_screen,
        verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from m2_common import (
        ALT_H, ALT_L, CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, query_locked_sessions, require_m2_screen,
        verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p03(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P03: restore from zero, bulk preserve, Additional-first with no Main, individual Additional deletion."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2, n3 = f"m2p03a1{uid}", f"m2p03m{uid}", f"m2p03a2{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p03-a1-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p03-m-{frontend}"),
        TurnSpec(nonce=n3, answer_text=f"p03-a2-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, _ws, ws_id = create_disposable_workspace(
            ctx.base / "p03-ws",
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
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
        total_frames = 0
        total_max_seq = 0
        ready_ids: set[str] = set()
        geom_open_seen = False
        geom_hidden_seen = False

        st: dict[str, Any] = {
            "stage": "add_first",
            "t": time.monotonic(),
            "sub": 0,
            "add_first_ok": False,
            "bulk_preserve_ok": False,
            "restore_zero_ok": False,
            "deleted_id": None,
            "kept_rows": [],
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
                elif detect_main_view(snap) is not None:
                    geom_hidden_seen = True
                text = snap.text()
                starting = "Starting…" in text or "Starting..." in text
                oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 5.0
                stage = st["stage"]

                if stage == "add_first":
                    if st["sub"] == 0 and detect_main_view(snap) is not None:
                        st["sub"] = 1; st["t"] = now; return CTRL_P
                    if st["sub"] == 1 and dt >= 0.4: st["sub"] = 2; return b"Start new brain session"
                    if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; return b"\r"
                    if st["sub"] == 3 and _read_brain_logs(home).count("manual session launch ok") >= 1 and cur_side is not None:
                        st["sub"] = 4; st["t"] = now; return None
                    if st["sub"] == 4 and not starting and oc_ready and dt >= 0.8:
                        st["sub"] = 5; st["t"] = now; return ALT_L
                    if st["sub"] == 5 and dt >= 0.8: st["sub"] = 6; st["t"] = now; return f"Reply to {n1}".encode()
                    if st["sub"] == 6 and dt >= 0.8: st["sub"] = 7; st["t"] = now; return b"\r"
                    if st["sub"] == 7 and dt >= 4.0 and model_srv.metrics().matched_requests < 1:
                        st["sub"] = 8; st["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 1:
                        mrows = _query_manual_sessions(state_db, frontend)
                        st["add_first_ok"] = len(mrows) == 1 and mrows[0][4] == "additional"
                        st["stage"], st["t"], st["sub"] = "bulk_preserve", now, 0
                    return None

                if stage == "bulk_preserve":
                    if st["sub"] == 0 and dt >= 0.6: st["sub"] = 1; return ALT_H
                    if st["sub"] == 1 and dt >= 1.0: st["sub"] = 2; return CTRL_P
                    if st["sub"] == 2 and dt >= 1.4: st["sub"] = 3; return b"Close all manual sessions"
                    if st["sub"] == 3 and dt >= 1.8: st["sub"] = 4; return b"\r"
                    if st["sub"] == 4 and cur_side is None and dt >= 2.4:
                        mrows = _query_manual_sessions(state_db, frontend)
                        st["bulk_preserve_ok"] = len(mrows) == 1 and len(query_locked_sessions(state_db, frontend)) == 0
                        st["stage"], st["t"], st["sub"] = "restore_zero", now, 0
                    return None

                if stage == "restore_zero":
                    if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return CTRL_P
                    if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"Restore manual sessions"
                    if st["sub"] == 2 and dt >= 1.2: st["sub"] = 3; return b"\r"
                    if st["sub"] == 3 and _read_brain_logs(home).count("manual session launch ok") >= 3 and cur_side is not None:
                        st["sub"] = 4; st["t"] = now; return None
                    if st["sub"] == 4 and not starting and oc_ready and dt >= 0.8:
                        st["sub"] = 5; st["t"] = now; return ALT_L
                    if st["sub"] == 5 and dt >= 0.8: st["sub"] = 6; st["t"] = now; return f"Reply to {n2}".encode()
                    if st["sub"] == 6 and dt >= 0.8: st["sub"] = 7; st["t"] = now; return b"\r"
                    if st["sub"] == 7 and dt >= 4.0 and model_srv.metrics().matched_requests < 2:
                        st["sub"] = 8; st["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 2:
                        mrows = _query_manual_sessions(state_db, frontend)
                        titles = [r[1] for r in mrows]
                        positions = [r[3] for r in mrows]
                        st["restore_zero_ok"] = len(mrows) == 2 and len(set(titles)) == 2 and len(set(positions)) == 2
                        st["stage"], st["t"], st["sub"] = "open_second_add", now, 0
                    return None

                if stage == "open_second_add":
                    if st["sub"] == 0 and dt >= 0.6: st["sub"] = 1; return ALT_H
                    if st["sub"] == 1 and dt >= 1.0: st["sub"] = 2; return CTRL_P
                    if st["sub"] == 2 and dt >= 1.4: st["sub"] = 3; return b"Start new brain session"
                    if st["sub"] == 3 and dt >= 1.8: st["sub"] = 4; return b"\r"
                    if st["sub"] == 4 and _read_brain_logs(home).count("manual session launch ok") >= 4:
                        st["sub"] = 5; st["t"] = now; return None
                    if st["sub"] == 5 and not starting and oc_ready and dt >= 0.8:
                        st["sub"] = 6; st["t"] = now; return ALT_L
                    if st["sub"] == 6 and dt >= 0.8: st["sub"] = 7; st["t"] = now; return f"Reply to {n3}".encode()
                    if st["sub"] == 7 and dt >= 0.8: st["sub"] = 8; st["t"] = now; return b"\r"
                    if st["sub"] == 8 and dt >= 4.0 and model_srv.metrics().matched_requests < 3:
                        st["sub"] = 9; st["t"] = now; return b"\r"
                    if model_srv.metrics().matched_requests >= 3:
                        mrows = _query_manual_sessions(state_db, frontend)
                        if len(mrows) == 3:
                            st["deleted_id"] = mrows[2][0]
                            st["kept_rows"] = [mrows[0][0], mrows[1][0]]
                        st["stage"], st["t"], st["sub"] = "delete_selected", now, 0
                        return CTRL_X
                    return None

                if stage == "delete_selected":
                    if dt >= 1.2:
                        st["stage"], st["t"], st["sub"] = "quit", now, 0
                        return ALT_H
                    return None

                if stage == "quit" and dt >= 0.5:
                    st["t"] = now
                    return CTRL_Q
                return None

            res1 = run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag, "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=90.0,
                on_chunk=scr1.feed,
                step_send=step1,
            )

        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
        # Launch 2 (plain): verify only the individually closed Additional is gone and surviving 2 restore!
        before_l2 = _read_brain_logs(home).count("manual session launch ok")
        p2 = {"t": time.monotonic(), "quit": False}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
            def step2() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr2.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
                if not p2["quit"] and _read_brain_logs(home).count("manual session launch ok") >= before_l2 + 2:
                    p2["quit"] = True
                    return ALT_H + CTRL_Q
                if p2["quit"] and (time.monotonic() - p2["t"]) >= 1.5:
                    p2["t"] = time.monotonic()
                    return CTRL_Q
                return None

            res2 = run_pty(
                brain_bin.resolve(),
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=35.0,
                on_chunk=scr2.feed,
                step_send=step2,
            )

        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, frontend))
        final_rows = _query_manual_sessions(state_db, frontend)
        final_ids = [r[0] for r in final_rows]
        indiv_del_ok = (
            not res2.timed_out
            and st["deleted_id"] is not None
            and st["deleted_id"] not in final_ids
            and final_ids == st["kept_rows"]
        )
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "restore_zero": {"ok": st["restore_zero_ok"], "measured": True, "detail": f"restore_zero={st['restore_zero_ok']}"},
            "bulk_preserve": {"ok": st["bulk_preserve_ok"], "measured": True, "detail": f"bulk_preserve={st['bulk_preserve_ok']}"},
            "additional_first": {"ok": st["add_first_ok"], "measured": True, "detail": f"additional_first_no_main={st['add_first_ok']}"},
            "individual_delete": {"ok": indiv_del_ok, "measured": True, "detail": f"final_count={len(final_ids)} deleted_absent={st['deleted_id'] not in final_ids} ready={len(ready_ids)}"},
        }
        ok = (
            not res1.timed_out
            and st["add_first_ok"]
            and st["bulk_preserve_ok"]
            and st["restore_zero_ok"]
            and indiv_del_ok
            and len(ready_ids) >= 1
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
            ready_launch_count=len(ready_ids),
            unauthorized_network=model_srv.metrics().unauthorized_requests > 0,
            reason=f"stage={st['stage']} add1={st['add_first_ok']} bulk={st['bulk_preserve_ok']} rest={st['restore_zero_ok']} del={indiv_del_ok} ready={len(ready_ids)}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p03-bulk-preserve-and-delete"],
            simulated_components=["local-loopback-model", "loopback-npm-registry"],
        )


register_row_handler("P03", _handle_p03)
