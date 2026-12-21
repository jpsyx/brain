"""Role-specific positive Codex 0.178.0 runners and ambient Claude 2.1.352 rejection control for P15/P16."""
from __future__ import annotations

import json
import pathlib
import threading
import time
import urllib.request
import uuid
from typing import Any

if __package__:
    from .exec_observer import probe_case_executable
    from .frames import ScreenHelper
    from .isolated import IsolatedContext, resolve_ambient_binary
    from .launcher import CompiledFixtureLauncher
    from .m2_common import (
        ALT_H, ALT_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, detect_brain_panel_side, detect_main_view,
        query_receiver_jobs, run_doctor_isolated, verify_sessions_released,
    )
    from .m2_rx_helpers import (
        count_matching_answers, setup_m2_receiver_workspace, try_send_signed_inbound,
    )
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from .receiver_recovery import (
        _find_brain_pid, _find_receiver_child_pids, _kill_receiver_child, _new_brain_child_pids,
    )
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs
    from .terminal import run_pty
    from .workspace import create_disposable_workspace
else:
    from exec_observer import probe_case_executable
    from frames import ScreenHelper
    from isolated import IsolatedContext, resolve_ambient_binary
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_H, ALT_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, detect_brain_panel_side, detect_main_view,
        query_receiver_jobs, run_doctor_isolated, verify_sessions_released,
    )
    from m2_rx_helpers import (
        count_matching_answers, setup_m2_receiver_workspace, try_send_signed_inbound,
    )
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import _read_server_port, find_verified_ready_launch_ids
    from receiver_recovery import (
        _find_brain_pid, _find_receiver_child_pids, _kill_receiver_child, _new_brain_child_pids,
    )
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import run_pty
    from workspace import create_disposable_workspace


def check_ambient_claude_2_1_352_rejected(
    brain_bin: pathlib.Path,
    ctx: IsolatedContext,
    supported_dir: pathlib.Path,
) -> tuple[bool, dict[str, object] | None, bool, bool]:
    """Verify ambient Claude 2.1.352 is rejected by BOTH doctor and real PTY launch with 0 spawns."""
    try:
        ambient_claude = resolve_ambient_binary("claude", exclude_dirs=[supported_dir])
    except FileNotFoundError:
        return False, None, False, False
    home, ws, ws_id = create_disposable_workspace(
        ctx.base / "amb-claude-ws",
        extra_env={"claude_cmd": str(ambient_claude)},
        machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
    )
    amb_env = build_m2_child_env(
        ctx.env,
        home=home,
        frontend="claude",
        supported_dir=supported_dir,
        include_supported=False,
    )
    probe_ev = probe_case_executable(str(ambient_claude), role="probe", env=amb_env)
    if not probe_ev.version or "2.1.345" in probe_ev.version:
        return False, probe_ev.to_dict(), False, False
    doc_rc, doc_txt = run_doctor_isolated(brain_bin, cwd=ws, env=amb_env, frontend_flag="--claude")
    doc_rejected = doc_rc != 0 and "2.1.345" in doc_txt
    t0 = time.monotonic()
    pty_res = run_pty(
        brain_bin.resolve(),
        ["-w", "m1-fixture", "--claude"],
        cwd=home,
        env=amb_env,
        timeout_seconds=10.0,
        inherit_supported_dir=False,
        step_send=lambda: CTRL_Q if (time.monotonic() - t0) >= 3.0 else None,
    )
    state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
    child_exited = not pty_res.timed_out
    released = verify_sessions_released(state_db, "claude")
    no_spawn = (
        len(_query_brain_sessions(state_db, "claude")) == 0
        and len(pty_res.frontend_children) == 0
        and child_exited
    )
    return (doc_rejected and no_spawn), probe_ev.to_dict(), child_exited, released


def run_p15_role_positive(
    *,
    brain_bin: pathlib.Path,
    role: str,
    stable_bin: pathlib.Path,
    supported_codex: pathlib.Path,
    ambient_codex: pathlib.Path,
    supported_dir: pathlib.Path,
    ctx: IsolatedContext,
    helper_path: pathlib.Path,
) -> tuple[bool, int, int, dict[str, str], bool, int, bool, bool, bool, bool]:
    """Execute role-specific positive Codex 0.178.0 turn (incl. real 300s recovery lease & same-TUI swap check)."""
    uid = uuid.uuid4().hex[:6]
    nonce = f"m2p15{role.replace('-', '')}{uid}"
    ans = f"p15-ok-{role}-{uid}"
    frames = 0
    max_seq = 0
    ready_ids: set[str] = set()
    geom_open_seen = False

    with (
        LoopbackModelServer([TurnSpec(nonce=nonce, answer_text=ans)], api_key=M1_API_KEY) as model_srv,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        if role in ("email", "sms", "email-recovery", "sms-recovery"):
            channel = "email" if role.startswith("email") else "sms"
            is_recovery = role.endswith("-recovery")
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
            gate = threading.Event()
            if is_recovery:
                model_srv.hold_first_request(nonce, gate, abort_held=True)
            s2: dict[str, Any] = {
                "sent": False,
                "interrupted": not is_recovery,
                "brain_pid": None,
                "baseline_pids": set(),
                "orig_conv_id": None,
                "orig_instance": None,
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
                        if is_recovery and not s2["interrupted"]:
                            jobs = query_receiver_jobs(state_db)
                            job = jobs[0] if jobs else {}
                            if (
                                job.get("accepted_at_unix_ms") is not None
                                and job.get("observation_session_id")
                                and model_srv.held_request_seen(nonce)
                            ):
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
                                    gate.set()
                            return None
                        if (
                            s2["interrupted"]
                            and count_matching_answers(provider, channel, ans) == 1
                            and cur_side is None
                            and (time.monotonic() - s2["quit_sent"]) >= 0.5
                        ):
                            s2["quit_sent"] = time.monotonic()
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
                gate.set()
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
                and len(ready_ids) >= 1
            )
            return (
                ok, frames, max_seq, env, before_trust == _hash_trust_files(home, "codex"),
                len(ready_ids), geom_open_seen, child_exited, released, unauth,
            )

        with CompiledFixtureLauncher(
            real_binary=supported_codex,
            binary_name="codex",
            out_dir=ctx.base / f"p15-{role}-launcher",
        ) as launcher:
            atomic_symlink_swap(stable_bin, launcher.launcher_path if role == "skill" else supported_codex)
            extra_env: dict[str, Any] = {"codex_cmd": str(stable_bin)}
            if role == "skill":
                extra_env["skill_sessions"] = [
                    {"title": "P15 Skill", "prompt": f"Reply concisely to {nonce}", "command_label": "Run P15 Skill"}
                ]
            home, _ws, ws_id = create_disposable_workspace(
                ctx.base / f"p15-{role}-ws",
                extra_env=extra_env,
                machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
            )
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
            env = build_m2_child_env(
                ctx.env,
                home=home,
                frontend="codex",
                supported_dir=supported_dir,
                model_srv=model_srv,
                npm_reg=npm_reg,
                include_supported=True,
            )
            before_trust = _hash_trust_files(home, "codex")
            st: dict[str, Any] = {"stage": "open", "t": time.monotonic(), "sub": 0, "same_tui_rev_ok": role == "skill"}
            with ScreenHelper(helper_path, rows=32, cols=120) as scr:
                def step_u() -> bytes | None:
                    nonlocal frames, max_seq, geom_open_seen
                    snap = scr.snapshot()
                    frames += 1
                    max_seq = max(max_seq, snap.seq)
                    ready_ids.update(find_verified_ready_launch_ids(home, ws_id, "codex"))
                    if detect_brain_panel_side(snap)[0] is not None:
                        geom_open_seen = True
                    now = time.monotonic()
                    dt = now - st["t"]
                    if st["stage"] == "open":
                        if role == "main":
                            if st["sub"] == 0 and detect_main_view(snap) is not None:
                                st["sub"] = 1; st["t"] = now; return CTRL_M_KITTY
                            if st["sub"] == 1 and _read_brain_logs(home).count("manual session launch ok") >= 1:
                                st["stage"], st["t"], st["sub"] = "turn", now, 0
                        elif role == "additional":
                            if st["sub"] == 0 and detect_main_view(snap) is not None:
                                st["sub"] = 1; st["t"] = now; return CTRL_P
                            if st["sub"] == 1 and dt >= 0.4: st["sub"] = 2; return b"Start new brain session"
                            if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; return b"\r"
                            if st["sub"] == 3 and _read_brain_logs(home).count("manual session launch ok") >= 1:
                                st["stage"], st["t"], st["sub"] = "turn", now, 0
                        else:
                            if st["sub"] == 0 and detect_main_view(snap) is not None:
                                st["sub"] = 1; st["t"] = now; return CTRL_P
                            if st["sub"] == 1 and dt >= 0.4: st["sub"] = 2; return b"Run P15 Skill"
                            if st["sub"] == 2 and dt >= 0.8: st["sub"] = 3; return b"\r"
                            if st["sub"] == 3 and model_srv.metrics().matched_requests >= 1:
                                cb = launcher.skill_callback()
                                if cb:
                                    req = urllib.request.Request(
                                        cb[0],
                                        data=json.dumps({"token": cb[1]}).encode("utf-8"),
                                        headers={"Content-Type": "application/json"},
                                        method="POST",
                                    )
                                    try:
                                        urllib.request.urlopen(req, timeout=5.0).close()
                                    except Exception:
                                        pass
                                st["stage"], st["t"], st["sub"] = "quit", now, 0
                        return None
                    if st["stage"] == "turn":
                        txt = snap.text()
                        starting = "Starting…" in txt or "Starting..." in txt
                        if st["sub"] == 0 and not starting and dt >= 2.0:
                            st["sub"] = 1; st["t"] = now; return ALT_L
                        if st["sub"] == 1 and dt >= 1.2:
                            st["sub"] = 2; st["t"] = now; return f"Reply concisely to {nonce}".encode()
                        if st["sub"] == 2 and dt >= 1.0:
                            st["sub"] = 3; st["t"] = now; return b"\r"
                        if st["sub"] == 3 and dt >= 4.0 and model_srv.metrics().matched_requests == 0:
                            st["sub"] = 4; st["t"] = now; return b"\r"
                        if st["sub"] == 4 and dt >= 5.0 and model_srv.metrics().matched_requests == 0:
                            st["sub"] = 2; st["t"] = now; return ALT_L + f"Reply concisely to {nonce}".encode()
                        if model_srv.metrics().matched_requests >= 1:
                            # Same-TUI reverse swap: flip stable_bin -> 0.179.0 while live and verify new launch is rejected!
                            atomic_symlink_swap(stable_bin, ambient_codex)
                            st["launches_before_swap"] = _read_brain_logs(home).count("manual session launch ok")
                            st["stage"], st["t"], st["sub"] = "same_tui_reverse", now, 0
                            return ALT_H + CTRL_P
                        return None
                    if st["stage"] == "same_tui_reverse":
                        if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return b"Start new brain session"
                        if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; st["t"] = now; return b"\r"
                        if st["sub"] == 2 and dt >= 2.0:
                            text_l = snap.text().lower()
                            st["same_tui_rev_ok"] = (
                                _read_brain_logs(home).count("manual session launch ok") == st["launches_before_swap"]
                                and ("could not start" in text_l or "0.178.0" in text_l or "show brain logs" in text_l)
                            )
                            atomic_symlink_swap(stable_bin, supported_codex)
                            st["stage"], st["t"], st["sub"] = "quit", now, 0
                            return CTRL_Q
                        return None
                    if st["stage"] == "quit" and dt >= 0.6:
                        st["t"] = now
                        return CTRL_Q
                    return None

                res = run_pty(
                    brain_bin.resolve(),
                    ["-w", "m1-fixture", "--codex", "--no-manual-sessions"],
                    cwd=home,
                    env=env,
                    timeout_seconds=60.0,
                    on_chunk=scr.feed,
                    step_send=step_u,
                )
            ready_ids.update(find_verified_ready_launch_ids(home, ws_id, "codex"))
            child_exited = not res.timed_out
            released = verify_sessions_released(state_db, "codex")
            unauth = model_srv.metrics().unauthorized_requests > 0
            ok = (
                child_exited
                and model_srv.metrics().matched_requests == 1
                and st["same_tui_rev_ok"]
                and released
                and len(ready_ids) >= 1
            )
            return (
                ok, frames, max_seq, env, before_trust == _hash_trust_files(home, "codex"),
                len(ready_ids), geom_open_seen, child_exited, released, unauth,
            )
