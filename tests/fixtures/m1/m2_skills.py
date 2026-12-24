"""Genuine public-Brain PTY driver for M2 row P09 (skill session close vs complete + unmet require + stale token replay)."""
from __future__ import annotations

import json
import pathlib
import time
import urllib.error
import urllib.request
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext, build_child_path
    from .launcher import CompiledFixtureLauncher
    from .m2_common import (
        CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, _query_manual_sessions,
        build_m2_child_env, build_m2_record, collect_m2_execs, detect_brain_panel_side,
        detect_main_view, require_m2_screen, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _count_receiver_bindings, _resolve_frontend_binary
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, build_child_path
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        CTRL_P, CTRL_Q, CTRL_X, FRONTEND_CLI_FLAGS, _hash_trust_files, _query_manual_sessions,
        build_m2_child_env, build_m2_record, collect_m2_execs, detect_brain_panel_side,
        detect_main_view, require_m2_screen, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _count_receiver_bindings, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _post_done(url: str, payload: dict[str, Any]) -> int:
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5.0) as resp:
            return int(resp.status)
    except urllib.error.HTTPError as err:
        code = int(err.code)
        err.close()
        return code
    except OSError:
        return 0


def _signal_files(home: pathlib.Path, ws_id: str) -> set[str]:
    sig_dir = home / ".cache" / "brain" / "workspaces" / ws_id / "signals"
    if not sig_dir.is_dir():
        return set()
    return {p.name for p in sig_dir.iterdir()}


def _handle_p09(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P09: two configured skills loaded at startup, unmet require gate, close vs complete, stale token replay, strict cb2 auto-close."""
    started = time.monotonic()
    _, frontend, mode = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n1, n2 = f"m2p09s1{uid}", f"m2p09s2{uid}"
    turns = [
        TurnSpec(nonce=n1, answer_text=f"p09-s1-{frontend}"),
        TurnSpec(nonce=n2, answer_text=f"p09-s2-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        fe_bin = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[supported_dir]))
        req_file = ctx.base / "required-artifact.txt"
        with CompiledFixtureLauncher(
            real_binary=fe_bin,
            binary_name=frontend,
            out_dir=ctx.base / "p09-launcher",
        ) as launcher:
            home, _ws, ws_id = create_disposable_workspace(
                ctx.base / "p09-ws",
                machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
                extra_env={
                    f"{frontend}_cmd": str(launcher.launcher_path),
                    "skill_sessions": [
                        {
                            "title": "M2 Gate Skill One",
                            "prompt": f"Reply concisely to {n1}",
                            "command_label": "Run M2 Gate Skill One",
                        },
                        {
                            "title": "M2 Gate Skill Two",
                            "prompt": f"Reply concisely to {n2}",
                            "command_label": "Run M2 Gate Skill Two",
                        },
                    ],
                },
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

            st: dict[str, Any] = {
                "stage": "start_run1",
                "t": time.monotonic(),
                "sub": 0,
                "frames": 0,
                "max_seq": 0,
                "cb1": None,
                "cb2": None,
                "ready_ids": set(),
                "geom_open_seen": False,
                "geom_hidden_seen": False,
                "bad_400": False,
                "unmet_held": False,
                "close_or_complete_ok": False,
                "replayed_files_ok": False,
                "stale_rejected_ok": False,
                "run2_auto_closed": False,
            }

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

                    if stage == "start_run1":
                        if st["sub"] == 0 and detect_main_view(snap) is not None:
                            st["sub"] = 1; st["t"] = now; return CTRL_P
                        if st["sub"] == 1 and dt >= 0.4: st["sub"] = 2; return b"Run M2 Gate Skill One"
                        if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; return b"\r"
                        cb = launcher.skill_callback()
                        if st["sub"] == 3 and cb is not None and cur_side is not None and model_srv.metrics().matched_requests >= 1:
                            st["cb1"] = cb
                            st["bad_400"] = _post_done(cb[0], {}) == 400
                            _post_done(cb[0], {"token": cb[1], "require": [str(req_file)]})
                            st["stage"], st["t"], st["sub"] = "check_unmet", now, 0
                        return None

                    if stage == "check_unmet":
                        if dt >= 1.2:
                            st["unmet_held"] = cur_side is not None and st["bad_400"]
                            st["stage"], st["t"], st["sub"] = "finish_run1", now, 0
                            if mode == "complete":
                                req_file.write_text("ready\n", encoding="utf-8")
                                return None
                            return CTRL_X
                        return None

                    if stage == "finish_run1":
                        if cur_side is None and dt >= 0.6:
                            st["geom_hidden_seen"] = True
                            st["close_or_complete_ok"] = True
                            st["stage"], st["t"], st["sub"] = "start_run2", now, 0
                            return CTRL_P
                        return None

                    if stage == "start_run2":
                        if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return b"Run M2 Gate Skill Two"
                        if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"\r"
                        cb2 = launcher.skill_callback()
                        if (
                            st["sub"] == 2
                            and cb2 is not None
                            and cb2 != st["cb1"]
                            and cur_side is not None
                            and model_srv.metrics().matched_requests >= 2
                        ):
                            st["cb2"] = cb2
                            before_sigs = _signal_files(home, ws_id)
                            replay_status = _post_done(st["cb1"][0], {"token": st["cb1"][1]})
                            after_sigs = _signal_files(home, ws_id)
                            st["replayed_files_ok"] = replay_status == 200 and after_sigs == before_sigs
                            st["stage"], st["t"], st["sub"] = "verify_stale", now, 0
                        return None

                    if stage == "verify_stale":
                        if dt >= 1.2:
                            # Successor tab must STILL be open after stale token replay!
                            st["stale_rejected_ok"] = cur_side is not None and st["replayed_files_ok"]
                            if st["cb2"] is not None:
                                st["cb2_status"] = _post_done(st["cb2"][0], {"token": st["cb2"][1]})
                            st["stage"], st["t"], st["sub"] = "wait_final_full", now, 0
                        return None

                    if stage == "wait_final_full":
                        # Fail closed if cb2 does not auto-close Run 2 (no silent CTRL_X fallback!).
                        if cur_side is None and dt >= 0.6:
                            st["run2_auto_closed"] = st.get("cb2_status") == 200
                            st["stage"], st["t"], st["sub"] = "quit", now, 0
                            return CTRL_Q
                        if dt >= 8.0:
                            st["stage"], st["t"], st["sub"] = "quit", now, 0
                            return CTRL_Q
                        return None

                    if stage == "quit" and dt >= 0.5:
                        st["t"] = now
                        return CTRL_Q
                    return None

                res = run_pty(
                    brain_bin.resolve(),
                    ["-w", "m1-fixture", flag, "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=75.0,
                    on_chunk=scr.feed,
                    step_send=step_send,
                )

            st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
            execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)

        ready_cnt = len(st["ready_ids"])
        no_bindings = len(_query_manual_sessions(state_db, frontend)) == 0 and _count_receiver_bindings(state_db) == 0
        run2_turn_ok = (
            model_srv.metrics().matched_requests == 2
            and model_srv.metrics().duplicate_requests == 0
            and model_srv.matched_nonce_order() == [n1, n2]
        )
        skill_start_ok = st["cb1"] is not None and ready_cnt >= 1 and no_bindings
        stale_full_ok = st["stale_rejected_ok"] and run2_turn_ok and st["run2_auto_closed"]
        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        subchecks = {
            "skill_start": {"ok": skill_start_ok, "measured": True, "detail": f"mode={mode} ready={ready_cnt} no_bindings={no_bindings}"},
            "unmet_gate": {"ok": st["unmet_held"], "measured": True, "detail": f"bad_400={st['bad_400']} held_open={st['unmet_held']}"},
            "close_or_complete": {"ok": st["close_or_complete_ok"], "measured": True, "detail": f"mode={mode} collapsed={st['close_or_complete_ok']}"},
            "stale_token_rejected": {"ok": stale_full_ok, "measured": True, "detail": f"stale_ignored={st['stale_rejected_ok']} run2_turn={run2_turn_ok} run2_auto_closed={st['run2_auto_closed']}"},
        }
        ok = (
            not res.timed_out
            and skill_start_ok
            and st["unmet_held"]
            and st["close_or_complete_ok"]
            and stale_full_ok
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
            unauthorized_network=model_srv.metrics().unauthorized_requests > 0,
            reason=f"stage={st['stage']} start={skill_start_ok} unmet={st['unmet_held']} done={st['close_or_complete_ok']} stale={stale_full_ok} matched={model_srv.metrics().matched_requests}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", f"p09-skill-{mode}-signal-slot"],
            simulated_components=["local-loopback-model", "loopback-npm-registry", "disposable-compiled-launcher"],
        )


register_row_handler("P09", _handle_p09)
