"""Genuine public-Brain PTY driver for M2 row P08 (initial fail, cross-view remedy, repair/retry, probe close)."""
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
        ALT_H, ALT_L, CTRL_B, CTRL_L, CTRL_P, CTRL_Q, CTRL_T, CTRL_X, FRONTEND_CLI_FLAGS,
        _hash_trust_files, _query_brain_sessions, _query_manual_sessions, atomic_symlink_swap,
        build_m2_child_env, build_m2_record, collect_m2_execs, detect_brain_panel_side,
        detect_main_view, require_m2_screen, seed_tasks_csv, seed_workspace_notes,
        verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, build_child_path
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_H, ALT_L, CTRL_B, CTRL_L, CTRL_P, CTRL_Q, CTRL_T, CTRL_X, FRONTEND_CLI_FLAGS,
        _hash_trust_files, _query_brain_sessions, _query_manual_sessions, atomic_symlink_swap,
        build_m2_child_env, build_m2_record, collect_m2_execs, detect_brain_panel_side,
        detect_main_view, require_m2_screen, seed_tasks_csv, seed_workspace_notes,
        verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p08(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P08: initial pre-spawn fail -> remedy across all 3 views -> atomic repair & Retry -> deterministic probe close + DB count == 2."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2 = f"m2p08r1{uid}", f"m2p08r2{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p08-r1-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p08-r2-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        fe_bin = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[supported_dir]))
        stable_bin = ctx.base / f"{frontend}-p08-stable"
        missing_target = ctx.base / f"nonexistent-{frontend}-{uid}"
        stable_bin.symlink_to(missing_target)

        with CompiledFixtureLauncher(
            real_binary=fe_bin,
            binary_name=frontend,
            out_dir=ctx.base / "p08-launcher",
        ) as launcher:
            home, ws, ws_id = create_disposable_workspace(
                ctx.base / "p08-ws",
                machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
                extra_env={f"{frontend}_cmd": str(stable_bin)},
            )
            seed_tasks_csv(ws, count=4)
            seed_workspace_notes(ws, count=4)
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
            probe_gate = threading.Event()

            st: dict[str, Any] = {
                "stage": "initial_fail",
                "t": time.monotonic(),
                "sub": 0,
                "frames": 0,
                "max_seq": 0,
                "ready_ids": set(),
                "geom_hidden_seen": False,
                "geom_open_seen": False,
                "fail_ok": False,
                "remedy_views": set(),
                "retry_ok": False,
                "probe_held": False,
                "close_probe_ok": False,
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
                        text = snap.text()
                        cur_side, _ = detect_brain_panel_side(snap)
                        if cur_side is not None:
                            st["geom_open_seen"] = True
                        stage = st["stage"]

                        if stage == "initial_fail":
                            has_err = any(
                                k in text.lower()
                                for k in ("could not start", "unavailable", "show brain logs")
                            )
                            if st["sub"] == 0 and detect_main_view(snap) is not None and has_err:
                                st["fail_ok"] = cur_side is None and len(_query_brain_sessions(state_db, frontend)) == 0
                                if cur_side is None:
                                    st["geom_hidden_seen"] = True
                                st["stage"], st["t"], st["sub"] = "remedy_views", now, 0
                            return None

                        if stage == "remedy_views":
                            has_err = any(
                                k in text.lower()
                                for k in ("could not start", "unavailable", "show brain logs")
                            )
                            v = detect_main_view(snap)
                            if v and has_err:
                                st["remedy_views"].add(v)
                            if st["sub"] == 0 and dt >= 0.3: st["sub"] = 1; return CTRL_T
                            if st["sub"] == 1 and dt >= 0.7: st["sub"] = 2; return CTRL_B
                            if st["sub"] == 2 and dt >= 1.1: st["sub"] = 3; return CTRL_B + CTRL_L
                            if st["sub"] == 3 and dt >= 1.6:
                                atomic_symlink_swap(stable_bin, launcher.launcher_path)
                                st["stage"], st["t"], st["sub"] = "repair_retry", now, 0
                                return CTRL_P
                            return None

                        if stage == "repair_retry":
                            starting = "Starting…" in text or "Starting..." in text
                            oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 5.0
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return b"Retry failed session"
                            if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"\r"
                            if st["sub"] == 2 and _read_brain_logs(home).count("manual session launch ok") >= 1 and cur_side is not None and not starting and oc_ready:
                                st["sub"] = 3; st["t"] = now; return ALT_L
                            if st["sub"] == 3 and dt >= 1.0: st["sub"] = 4; st["t"] = now; return f"Reply to {n1}".encode()
                            if st["sub"] == 4 and dt >= 0.8: st["sub"] = 5; st["t"] = now; return b"\r"
                            if st["sub"] == 5 and dt >= 4.0 and model_srv.metrics().matched_requests == 0:
                                st["sub"] = 6; st["t"] = now; return b"\r"
                            if model_srv.metrics().matched_requests >= 1:
                                st["retry_ok"] = True
                                st["stage"], st["t"], st["sub"] = "close_probe", now, 0
                                launcher.hold_next_probe(probe_gate, count=1)
                                return ALT_H + CTRL_P
                            return None

                        if stage == "close_probe":
                            starting = "Starting…" in text or "Starting..." in text
                            oc_ready = frontend != "opencode" or "Ask anything" in text or dt >= 5.0
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return b"Start new brain session"
                            if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"\r"
                            if st["sub"] == 2 and launcher.probe_held_seen():
                                st["probe_held"] = True
                                st["sub"] = 3; st["t"] = now; return CTRL_X
                            if st["sub"] == 3 and dt >= 0.6:
                                probe_gate.set()
                                st["sub"] = 4; st["t"] = now
                                return ALT_H + CTRL_P
                            if st["sub"] == 4 and dt >= 0.5: st["sub"] = 5; return b"Start new brain session"
                            if st["sub"] == 5 and dt >= 0.9: st["sub"] = 6; return b"\r"
                            if st["sub"] == 6 and _read_brain_logs(home).count("manual session launch ok") >= 2 and not starting and oc_ready:
                                st["sub"] = 7; st["t"] = now; return ALT_L
                            if st["sub"] == 7 and dt >= 1.0: st["sub"] = 8; st["t"] = now; return f"Reply to {n2}".encode()
                            if st["sub"] == 8 and dt >= 0.8: st["sub"] = 9; st["t"] = now; return b"\r"
                            if st["sub"] == 9 and dt >= 4.0 and model_srv.metrics().matched_requests < 2:
                                st["sub"] = 10; st["t"] = now; return b"\r"
                            if model_srv.metrics().matched_requests >= 2:
                                surviving_rows = _query_manual_sessions(state_db, frontend)
                                st["close_probe_ok"] = st["probe_held"] and len(surviving_rows) == 2
                                st["stage"], st["t"], st["sub"] = "quit", now, 0
                                return ALT_H
                            return None

                        if stage == "quit" and dt >= 0.5:
                            st["t"] = now
                            return CTRL_Q
                        return None

                    res = run_pty(
                        brain_bin.resolve(),
                        ["-w", "m1-fixture", flag],
                        cwd=home,
                        env=env,
                        timeout_seconds=75.0,
                        on_chunk=scr.feed,
                        step_send=step_send,
                    )
            finally:
                probe_gate.set()

            st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
            execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)

        remedy_ok = len(st["remedy_views"]) == 3
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        ready_cnt = len(st["ready_ids"])
        subchecks = {
            "initial_fail": {"ok": st["fail_ok"], "measured": True, "detail": f"zero_sessions_and_banner={st['fail_ok']}"},
            "remedy_visible": {"ok": remedy_ok, "measured": True, "detail": f"views={sorted(st['remedy_views'])}"},
            "repair_and_retry": {"ok": st["retry_ok"], "measured": True, "detail": f"repaired_turn_ok={st['retry_ok']} ready={ready_cnt}"},
            "close_during_probe": {"ok": st["close_probe_ok"], "measured": True, "detail": f"probe_held={st['probe_held']} surviving_db_eq_2={st['close_probe_ok']}"},
        }
        ok = (
            not res.timed_out
            and st["fail_ok"]
            and remedy_ok
            and st["retry_ok"]
            and st["close_probe_ok"]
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
            geometry_checked=st["geom_hidden_seen"] and st["geom_open_seen"],
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=model_srv.metrics().unauthorized_requests > 0,
            reason=f"stage={st['stage']} fail={st['fail_ok']} rem={sorted(st['remedy_views'])} retry={st['retry_ok']} cprobe={st['close_probe_ok']}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p08-failure-retry-probe-cancel"],
            simulated_components=["local-loopback-model", "loopback-npm-registry", "disposable-compiled-launcher"],
        )


register_row_handler("P08", _handle_p08)
