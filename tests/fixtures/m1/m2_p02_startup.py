"""Genuine public-Brain PTY driver for M2 row P02 (startup views x empty/populated tasks)."""
from __future__ import annotations

import os
import pathlib
import shutil
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .m2_common import (
        ALT_D, ALT_H, ALT_L, ALT_U, CTRL_B, CTRL_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, CTRL_T, CTRL_X,
        FRONTEND_CLI_FLAGS, PGDN, PGUP, _hash_trust_files, _query_brain_sessions,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, query_locked_sessions, require_m2_screen,
        seed_panel_side_db, seed_tasks_csv, seed_workspace_notes, verify_sessions_released,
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
        ALT_D, ALT_H, ALT_L, ALT_U, CTRL_B, CTRL_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, CTRL_T, CTRL_X,
        FRONTEND_CLI_FLAGS, PGDN, PGUP, _hash_trust_files, _query_brain_sessions,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, query_locked_sessions, require_m2_screen,
        seed_panel_side_db, seed_tasks_csv, seed_workspace_notes, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _expected_startup_view(startup_pref: str, task_pop: str) -> str:
    if startup_pref == "brain_dir":
        return "search"
    return "tasks" if task_pop == "populated" else "search"


def _handle_p02(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P02: startup_view x empty/populated tasks; seed Main+2 Additionals, bare/delegated suppression + restart, plain restore."""
    started = time.monotonic()
    _, frontend, startup_pref, task_pop = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2, n3, n4 = f"m2p02m{uid}", f"m2p02a1{uid}", f"m2p02a2{uid}", f"m2p02res{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p02-m-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p02-a1-{frontend}"),
        TurnSpec(nonce=n3, answer_text=f"p02-a2-{frontend}"),
        TurnSpec(nonce=n4, answer_text=f"p02-res-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        iso_bin_dir = ctx.base / "iso-brain"
        iso_bin_dir.mkdir(parents=True, exist_ok=True)
        iso_brain = iso_bin_dir / "brain"
        shutil.copy2(brain_bin.resolve(), iso_brain)
        os.chmod(iso_brain, 0o755)

        machine_env: dict[str, str] = {"markdown_to_pdf_path": "/usr/bin/true"}
        if startup_pref != "unset":
            machine_env["default_tui_view"] = startup_pref
        home, ws, ws_id = create_disposable_workspace(ctx.base / "p02-ws", machine_env=machine_env)
        seed_workspace_notes(ws, count=4)
        if task_pop == "populated":
            seed_tasks_csv(ws, count=5)
        state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        env = build_m2_child_env(
            ctx.env,
            home=home,
            frontend=frontend,
            supported_dir=supported_dir,
            model_srv=model_srv,
            npm_reg=npm_reg,
            extra_prepend=[iso_bin_dir],
        )
        before_trust = _hash_trust_files(home, frontend)
        total_frames = 0
        total_max_seq = 0

        # Phase 1: Seed Main + 2 named Additionals with real turns and orderly quit.
        p1 = {"stage": "wait_main", "t": time.monotonic(), "sub": 0, "opened_adds": 0}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr1:
            def step1() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr1.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                now = time.monotonic()
                dt = now - p1["t"]
                st = p1["stage"]
                if st == "wait_main":
                    if _read_brain_logs(home).count("manual session launch ok") >= 1 and _query_brain_sessions(state_db, frontend):
                        p1["stage"], p1["t"], p1["sub"] = "turn_main", now, 0
                    return None
                if st == "turn_main":
                    if p1["sub"] == 0 and dt >= 1.0: p1["sub"] = 1; return ALT_L
                    if p1["sub"] == 1 and dt >= 1.6: p1["sub"] = 2; return f"Reply to {n1}".encode()
                    if p1["sub"] == 2 and dt >= 2.2: p1["sub"] = 3; return b"\r"
                    if model_srv.metrics().matched_requests >= 1:
                        p1["stage"], p1["t"], p1["sub"] = "open_add1", now, 0
                    return None
                if st in ("open_add1", "open_add2"):
                    target_ok = 2 if st == "open_add1" else 3
                    target_match = 2 if st == "open_add1" else 3
                    nonce_cur = n2 if st == "open_add1" else n3
                    if p1["sub"] == 0 and dt >= 0.6: p1["sub"] = 1; return ALT_H
                    if p1["sub"] == 1 and dt >= 1.0: p1["sub"] = 2; return CTRL_P
                    if p1["sub"] == 2 and dt >= 1.4: p1["sub"] = 3; return b"Start new brain session"
                    if p1["sub"] == 3 and dt >= 1.8: p1["sub"] = 4; return b"\r"
                    if p1["sub"] == 4 and _read_brain_logs(home).count("manual session launch ok") >= target_ok:
                        p1["sub"] = 5; p1["t"] = now; return None
                    if p1["sub"] == 5 and dt >= 1.4: p1["sub"] = 6; return ALT_L
                    if p1["sub"] == 6 and dt >= 2.0: p1["sub"] = 7; return f"Reply to {nonce_cur}".encode()
                    if p1["sub"] == 7 and dt >= 2.6: p1["sub"] = 8; return b"\r"
                    if model_srv.metrics().matched_requests >= target_match:
                        p1["stage"] = "open_add2" if st == "open_add1" else "quit"
                        p1["t"], p1["sub"] = now, 0
                    return None
                if st == "quit":
                    if p1["sub"] == 0 and dt >= 0.6: p1["sub"] = 1; return ALT_H
                    if p1["sub"] >= 1 and dt >= 1.0: p1["t"] = now; return CTRL_Q
                return None

            res1 = run_pty(
                iso_brain,
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=75.0,
                on_chunk=scr1.feed,
                step_send=step1,
            )

        seeded_rows = _query_manual_sessions(state_db, frontend)
        seed_ok = (
            not res1.timed_out
            and len(seeded_rows) == 3
            and model_srv.metrics().matched_requests == 3
            and verify_sessions_released(state_db, frontend)
        )

        # Phase 2: Suppressed bare + Restart brain preserving --no-manual-sessions.
        expected_view = _expected_startup_view(startup_pref, task_pop)
        before_logs_bare = _read_brain_logs(home).count("manual session launch ok")
        p2 = {"stage": "check_initial", "t": time.monotonic(), "sub": 0, "init_view": None, "init_hidden": False, "post_restart_hidden": False}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr2:
            def step2() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr2.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                now = time.monotonic()
                dt = now - p2["t"]
                cur_side, _ = detect_brain_panel_side(snap)
                if p2["stage"] == "check_initial":
                    if detect_main_view(snap) is not None and dt >= 0.8:
                        p2["init_view"] = detect_main_view(snap)
                        p2["init_hidden"] = cur_side is None and len(query_locked_sessions(state_db, frontend)) == 0
                        p2["stage"], p2["t"], p2["sub"] = "restart", now, 0
                        return CTRL_P
                    return None
                if p2["stage"] == "restart":
                    if p2["sub"] == 0 and dt >= 0.4: p2["sub"] = 1; return b"Restart brain"
                    if p2["sub"] == 1 and dt >= 0.8: p2["sub"] = 2; return b"\r"
                    if p2["sub"] == 2 and dt >= 2.2:
                        p2["post_restart_hidden"] = cur_side is None and len(query_locked_sessions(state_db, frontend)) == 0
                        p2["stage"], p2["t"] = "quit", now
                        return CTRL_Q
                    return None
                if p2["stage"] == "quit" and dt >= 0.6:
                    p2["t"] = now
                    return CTRL_Q
                return None

            res2 = run_pty(
                iso_brain,
                ["-w", "m1-fixture", flag, "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=20.0,
                on_chunk=scr2.feed,
                step_send=step2,
            )

        bare_ok = (
            seed_ok
            and not res2.timed_out
            and p2["init_view"] == expected_view
            and p2["init_hidden"]
            and p2["post_restart_hidden"]
            and _read_brain_logs(home).count("manual session launch ok") == before_logs_bare
            and _query_manual_sessions(state_db, frontend) == seeded_rows
        )

        # Phase 3: Suppressed delegated (`brain tasks --no-manual-sessions`).
        p3 = {"t": time.monotonic(), "hidden": False, "quit": False}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr3:
            def step3() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr3.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                dt = time.monotonic() - p3["t"]
                cur_side, _ = detect_brain_panel_side(snap)
                if not p3["quit"] and detect_main_view(snap) is not None and dt >= 0.8:
                    p3["hidden"] = cur_side is None and len(query_locked_sessions(state_db, frontend)) == 0
                    p3["quit"] = True
                    return CTRL_Q
                if p3["quit"] and dt >= 1.8:
                    p3["t"] = time.monotonic()
                    return CTRL_Q
                return None

            res3 = run_pty(
                iso_brain,
                ["-w", "m1-fixture", flag, "tasks", "--no-manual-sessions"],
                cwd=home,
                env=env,
                timeout_seconds=15.0,
                on_chunk=scr3.feed,
                step_send=step3,
            )

        delegated_ok = (
            bare_ok
            and not res3.timed_out
            and p3["hidden"]
            and _read_brain_logs(home).count("manual session launch ok") == before_logs_bare
            and _query_manual_sessions(state_db, frontend) == seeded_rows
        )

        # Phase 4: Plain restore opens all 3 ordered sessions with exact IDs + resumed turn.
        before_restore_ok = _read_brain_logs(home).count("manual session launch ok")
        p4 = {"stage": "wait_restore", "t": time.monotonic(), "sub": 0}
        with ScreenHelper(helper_path, rows=32, cols=120) as scr4:
            def step4() -> bytes | None:
                nonlocal total_frames, total_max_seq
                snap = scr4.snapshot()
                total_frames += 1
                total_max_seq = max(total_max_seq, snap.seq)
                now = time.monotonic()
                dt = now - p4["t"]
                if p4["stage"] == "wait_restore":
                    if _read_brain_logs(home).count("manual session launch ok") >= before_restore_ok + 3:
                        p4["stage"], p4["t"], p4["sub"] = "turn", now, 0
                    return None
                if p4["stage"] == "turn":
                    if p4["sub"] == 0 and dt >= 1.2: p4["sub"] = 1; return ALT_L
                    if p4["sub"] == 1 and dt >= 1.8: p4["sub"] = 2; return f"Reply to {n4}".encode()
                    if p4["sub"] == 2 and dt >= 2.4: p4["sub"] = 3; return b"\r"
                    if model_srv.metrics().matched_requests >= 4:
                        p4["stage"], p4["t"], p4["sub"] = "quit", now, 0
                    return None
                if p4["stage"] == "quit":
                    if p4["sub"] == 0 and dt >= 0.5: p4["sub"] = 1; return ALT_H
                    if p4["sub"] >= 1 and dt >= 0.9: p4["t"] = now; return CTRL_Q
                return None

            res4 = run_pty(
                iso_brain,
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=60.0,
                on_chunk=scr4.feed,
                step_send=step4,
            )

        restored_rows = _query_manual_sessions(state_db, frontend)
        restore_ok = (
            delegated_ok
            and not res4.timed_out
            and restored_rows == seeded_rows
            and model_srv.metrics().matched_requests == 4
            and "resumed=true" in _read_brain_logs(home)
        )
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "seed_saved_set": {"ok": seed_ok, "measured": True, "detail": f"seeded={len(seeded_rows)} matched={model_srv.metrics().matched_requests}"},
            "suppressed_bare": {"ok": bare_ok, "measured": True, "detail": f"pref={startup_pref} pop={task_pop} view={p2['init_view']}=={expected_view} restart_hidden={p2['post_restart_hidden']}"},
            "suppressed_delegated": {"ok": delegated_ok, "measured": True, "detail": f"delegated_hidden={p3['hidden']}"},
            "plain_restore": {"ok": restore_ok, "measured": True, "detail": f"restored_exact={restored_rows == seeded_rows} matched={model_srv.metrics().matched_requests}"},
        }
        return build_m2_record(
            case_key=case_key,
            revision=revision,
            binary_sha=binary_sha,
            started=started,
            ok=seed_ok and bare_ok and delegated_ok and restore_ok,
            subchecks=subchecks,
            execs=execs,
            session_execs=sess_cnt,
            frames_observed=total_frames,
            max_seq=total_max_seq,
            geometry_checked=total_frames > 0 and bare_ok and delegated_ok,
            trust_unchanged=trust_unchanged,
            child_exited=not (res1.timed_out or res2.timed_out or res3.timed_out or res4.timed_out),
            sessions_released=sessions_released,
            reason=f"seed={seed_ok} bare={bare_ok} del={delegated_ok} rest={restore_ok}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p02-startup-suppression-and-restart"],
            simulated_components=["local-loopback-model", "loopback-npm-registry"],
        )


register_row_handler("P02", _handle_p02)
