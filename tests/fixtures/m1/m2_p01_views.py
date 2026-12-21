"""Genuine public-Brain PTY driver for M2 row P01 (3 views x 2 sides x 4 frontends)."""
from __future__ import annotations

import pathlib
import time
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .m2_common import (
        ALT_D, ALT_H, ALT_L, ALT_U, CTRL_B, CTRL_H, CTRL_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, CTRL_T,
        CTRL_X, DOWN_ARROW, ESC, FRONTEND_CLI_FLAGS, PGDN, PGUP, UP_ARROW, _hash_trust_files,
        _query_brain_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_panel_side_db,
        seed_tasks_csv, seed_workspace_notes, verify_sessions_released,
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
        ALT_D, ALT_H, ALT_L, ALT_U, CTRL_B, CTRL_H, CTRL_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, CTRL_T,
        CTRL_X, DOWN_ARROW, ESC, FRONTEND_CLI_FLAGS, PGDN, PGUP, UP_ARROW, _hash_trust_files,
        _query_brain_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_panel_side_db,
        seed_tasks_csv, seed_workspace_notes, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p01(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P01: 3 views (tasks/search/logs) x 2 sides (left/right) x 4 frontends with real scroll/view-retention/ready checks."""
    started = time.monotonic()
    _, frontend, view, side = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    nonce = f"m2p01{frontend}{view}{side}{uuid.uuid4().hex[:6]}"
    reset_case_observations()

    with (
        LoopbackModelServer([TurnSpec(nonce=nonce, answer_text=f"p01-ans-{frontend}")], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        home, ws, ws_id = create_disposable_workspace(
            ctx.base / "p01-ws",
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
        seed_tasks_csv(ws, count=36)
        seed_workspace_notes(ws, count=36)
        state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        seed_panel_side_db(state_db, side)
        env = build_m2_child_env(
            ctx.env,
            home=home,
            frontend=frontend,
            supported_dir=supported_dir,
            model_srv=model_srv,
            npm_reg=npm_reg,
        )
        before_trust = _hash_trust_files(home, frontend)

        st: dict[str, Any] = {
            "stage": "nav",
            "t": time.monotonic(),
            "sub": 0,
            "frames": 0,
            "max_seq": 0,
            "ready_ids": set(),
            "resize_sent": False,
            "resized_at": None,
            "suppressed_ok": False,
            "observed_view": None,
            "observed_side": None,
            "key_split_ok": False,
            "key_close_ok": False,
            "palette_reopen_ok": False,
            "scroll_before": None,
            "scroll_changed": False,
            "view_switch_away_seen": False,
            "view_retained": False,
            "resize_scroll_ok": False,
            "palette_close_ok": False,
            "next_key_ok": False,
        }

        with ScreenHelper(helper_path, rows=32, cols=120) as screen:
            def step_resize() -> tuple[int, int] | None:
                if st["stage"] == "resize_scroll" and not st["resize_sent"]:
                    st["resize_sent"] = True
                    st["resized_at"] = time.monotonic()
                    screen.resize(36, 132)
                    return (36, 132)
                return None

            def step_send() -> bytes | None:
                snap = screen.snapshot()
                st["frames"] += 1
                st["max_seq"] = max(st["max_seq"], snap.seq)
                st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                now = time.monotonic()
                dt = now - st["t"]
                cur_side, _ = detect_brain_panel_side(snap)
                cur_view = detect_main_view(snap)
                stage = st["stage"]

                if stage == "nav":
                    if cur_view is None:
                        return None
                    if st["sub"] == 0:
                        st["sub"] = 1
                        st["t"] = now
                        if view == "tasks":
                            return CTRL_T
                        if view == "search":
                            return CTRL_B
                        return CTRL_B + CTRL_L
                    if cur_view == view and dt >= 0.5:
                        st["observed_view"] = cur_view
                        db_rows = _query_brain_sessions(state_db, frontend)
                        st["suppressed_ok"] = len(db_rows) == 0 and cur_side is None
                        st["stage"], st["t"], st["sub"] = "open_key", now, 0
                        return CTRL_M_KITTY
                    if dt >= 15.0:
                        st["stage"], st["t"], st["sub"] = "quit", now, 0
                    return None

                if stage == "open_key":
                    launch_ok = _read_brain_logs(home).count("manual session launch ok") >= 1
                    panel_text = snap.text()
                    starting = "Starting…" in panel_text or "Starting..." in panel_text
                    oc_ready = frontend != "opencode" or "Ask anything" in panel_text or dt >= 5.0
                    pre_turn_ready = frontend in ("codex", "opencode") or bool(st["ready_ids"])
                    if st["sub"] == 0 and launch_ok and cur_side == side and not starting and oc_ready and pre_turn_ready:
                        st["observed_side"] = cur_side
                        st["sub"] = 1
                        st["t"] = now
                        return ALT_L
                    if st["sub"] == 1 and dt >= 0.8:
                        st["sub"] = 2
                        st["t"] = now
                        return f"Say ok {nonce}".encode("utf-8")
                    if st["sub"] == 2 and dt >= 0.8:
                        st["sub"] = 3
                        st["t"] = now
                        return b"\r"
                    if st["sub"] == 3 and dt >= 4.0 and model_srv.metrics().matched_requests == 0:
                        st["sub"] = 4
                        st["t"] = now
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 1 and cur_side == side and bool(st["ready_ids"]):
                        st["key_split_ok"] = True
                        st["stage"], st["t"], st["sub"] = "close_key", now, 0
                        return CTRL_X
                    return None

                if stage == "close_key":
                    if cur_side is None and dt >= 0.5:
                        st["key_close_ok"] = True
                        st["stage"], st["t"], st["sub"] = "reopen_palette", now, 0
                        return CTRL_P
                    return None

                if stage == "reopen_palette":
                    if st["sub"] == 0 and dt >= 0.4:
                        st["sub"] = 1
                        return b"Reopen Main"
                    if st["sub"] == 1 and dt >= 0.8:
                        st["sub"] = 2
                        return b"\r"
                    if (
                        st["sub"] == 2
                        and cur_side == side
                        and _read_brain_logs(home).count("manual session launch ok") >= 2
                        and "Starting…" not in snap.text()
                        and dt >= 1.5
                    ):
                        st["observed_side"] = cur_side
                        st["palette_reopen_ok"] = True
                        st["stage"], st["t"], st["sub"] = "resize_scroll", now, 0
                        return ALT_H
                    return None

                if stage == "resize_scroll":
                    if st["resize_sent"] and st["resized_at"] is not None:
                        rdt = now - st["resized_at"]
                        if st["sub"] == 0 and rdt >= 0.5 and snap.rows == 36 and snap.cols == 132:
                            st["scroll_before"] = tuple(snap.lines[1:-1])
                            st["sub"] = 1
                            st["t"] = now
                            # Logs starts at bottom (u16::MAX), so scroll UP first; tasks/search start at top.
                            return ALT_H + ((PGUP + ALT_U) if view == "logs" else (PGDN + DOWN_ARROW))
                        if st["sub"] == 1 and (tuple(snap.lines[1:-1]) != st["scroll_before"] or dt >= 2.0):
                            mid = tuple(snap.lines[1:-1])
                            st["scroll_changed"] = mid != st["scroll_before"]
                            st["sub"] = 2
                            st["t"] = now
                            return (PGDN + ALT_D) if view == "logs" else (PGUP + UP_ARROW)
                        if st["sub"] == 2 and dt >= 0.6:
                            # Switch away to a neighbor view, then back to prove view retention.
                            st["sub"] = 3
                            st["t"] = now
                            return ALT_H + CTRL_L
                        if st["sub"] == 3 and ((cur_view is not None and cur_view != view) or dt >= 2.5):
                            if cur_view is not None and cur_view != view:
                                st["view_switch_away_seen"] = True
                            st["sub"] = 4
                            st["t"] = now
                            return ALT_H + CTRL_H
                        if st["sub"] == 4 and (cur_view == view or dt >= 2.5):
                            st["view_retained"] = st["view_switch_away_seen"] and cur_view == view
                            if cur_view is not None:
                                st["observed_view"] = cur_view
                            if cur_side is not None:
                                st["observed_side"] = cur_side
                            st["resize_scroll_ok"] = (
                                snap.rows == 36
                                and snap.cols == 132
                                and cur_side == side
                                and cur_view == view
                                and st["scroll_changed"]
                                and st["view_retained"]
                            )
                            st["stage"], st["t"], st["sub"] = "close_palette", now, 0
                            return CTRL_P
                    return None

                if stage == "close_palette":
                    if st["sub"] == 0 and dt >= 0.4:
                        st["sub"] = 1
                        return b"Close a brain session"
                    if st["sub"] == 1 and dt >= 0.8:
                        st["sub"] = 2
                        return b"\r"
                    if st["sub"] == 2 and dt >= 1.2:
                        st["sub"] = 3
                        return b"\r"
                    if st["sub"] == 3 and cur_side is None and dt >= 1.8:
                        st["palette_close_ok"] = cur_view == view
                        st["stage"], st["t"], st["sub"] = "verify_next_key", now, 0
                        if view == "search":
                            return b"m2-note"
                        if view == "tasks":
                            return b"/Fixture"
                        return b"/"
                    return None

                if stage == "verify_next_key":
                    if dt >= 0.6:
                        text = snap.text()
                        if view == "search":
                            st["next_key_ok"] = "m2-note" in text and cur_side is None
                        elif view == "tasks":
                            st["next_key_ok"] = "Fixture" in text and cur_side is None
                        else:
                            st["next_key_ok"] = cur_side is None and detect_main_view(snap) == "logs"
                        st["stage"], st["t"], st["sub"] = "quit", now, 0
                        return ESC
                    return None

                if stage == "quit" and dt >= 0.4:
                    st["t"] = now
                    return CTRL_Q
                return None

            res = run_pty(
                brain_bin.resolve(),
                [flag, "-w", "m1-fixture", "--no-manual-sessions"],
                cwd=ws,
                env=env,
                timeout_seconds=50.0,
                rows=32,
                cols=120,
                loopback_only=True,
                on_chunk=screen.feed,
                step_send=step_send,
                step_resize=step_resize,
            )

        st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
        ready_cnt = len(st["ready_ids"])
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        split_ok = st["key_split_ok"] and st["key_close_ok"] and st["palette_reopen_ok"] and ready_cnt >= 1
        close_full_ok = st["palette_close_ok"] and st["next_key_ok"]
        subchecks = {
            "start_suppressed": {
                "ok": st["suppressed_ok"],
                "measured": True,
                "detail": f"observed_view={st['observed_view']} zero_sessions={st['suppressed_ok']}",
            },
            "open_split": {
                "ok": split_ok,
                "measured": True,
                "detail": f"side={st['observed_side']} key_split={st['key_split_ok']} key_close={st['key_close_ok']} pal_reopen={st['palette_reopen_ok']} ready={ready_cnt}",
            },
            "resize_and_scroll": {
                "ok": st["resize_scroll_ok"],
                "measured": True,
                "detail": f"scroll_changed={st['scroll_changed']} view_retained={st['view_retained']} resized={st['resize_scroll_ok']}",
            },
            "close_full_width": {
                "ok": close_full_ok,
                "measured": True,
                "detail": f"pal_close={st['palette_close_ok']} next_key={st['next_key_ok']}",
            },
        }
        ok = (
            not res.timed_out
            and st["suppressed_ok"]
            and split_ok
            and st["resize_scroll_ok"]
            and close_full_ok
            and st["observed_view"] == view
            and st["observed_side"] == side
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
            geometry_checked=st["observed_side"] == side and st["resize_scroll_ok"],
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=model_srv.metrics().unauthorized_requests > 0,
            reason=f"stage={st['stage']} to={res.timed_out} sup={st['suppressed_ok']} split={split_ok} rsz={st['resize_scroll_ok']} cls={close_full_ok} obs={st['observed_view']}/{st['observed_side']}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p01-views-geometry"],
            simulated_components=["local-loopback-model", "loopback-npm-registry"],
            frame_extra={"view": st["observed_view"], "side": st["observed_side"]},
        )


register_row_handler("P01", _handle_p01)
