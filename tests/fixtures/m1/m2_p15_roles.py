"""Role-specific positive Codex 0.178.0 runners and the too-old Claude rejection control for P15/P16."""
from __future__ import annotations

import json
import pathlib
import threading
import time
import urllib.request
import uuid
from typing import Any

if __package__:
    from .claude_build import MINIMUM, TOO_OLD, is_too_old, write_too_old_claude
    from .exec_observer import probe_case_executable
    from .frames import ScreenHelper
    from .isolated import IsolatedContext
    from .launcher import CompiledFixtureLauncher
    from .m2_common import (
        ALT_H, ALT_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, detect_brain_panel_side, detect_main_view,
        run_doctor_isolated, verify_sessions_released,
    )
    from .m2_p15_receiver_role import run_p15_receiver_role
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .ready_gate import advance_turn_observation_hold, launcher_comms_for_frontend
    from .receiver_e2e import find_verified_ready_launch_ids
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs
    from .terminal import live_observed_frontend_children, run_pty
    from .workspace import create_disposable_workspace
else:
    from claude_build import MINIMUM, TOO_OLD, is_too_old, write_too_old_claude
    from exec_observer import probe_case_executable
    from frames import ScreenHelper
    from isolated import IsolatedContext
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_H, ALT_L, CTRL_M_KITTY, CTRL_P, CTRL_Q, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, detect_brain_panel_side, detect_main_view,
        run_doctor_isolated, verify_sessions_released,
    )
    from m2_p15_receiver_role import run_p15_receiver_role
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from ready_gate import advance_turn_observation_hold, launcher_comms_for_frontend
    from receiver_e2e import find_verified_ready_launch_ids
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs
    from terminal import live_observed_frontend_children, run_pty
    from workspace import create_disposable_workspace


def _same_tui_reverse_rejected(
    *,
    snap_text: str,
    logs_text: str,
    logs_before_swap: str,
    launches_before_swap: int,
) -> bool:
    """Return True only when Brain genuinely rejected the swapped 0.179.0 launch as incompatible."""
    text_l = snap_text.lower()
    if logs_text.startswith(logs_before_swap):
        log_delta = logs_text[len(logs_before_swap):]
    else:
        prior_lines = set(logs_before_swap.splitlines())
        log_delta = "\n".join(
            line for line in logs_text.splitlines() if line not in prior_lines
        )
    delta_l = log_delta.lower()
    has_launch_failed = (
        "manual session launch failed" in delta_l
        or "pending launch failed" in delta_l
    )
    has_version_incompat = "0.179.0" in delta_l and (
        "not supported" in delta_l or "incompatible" in delta_l
    )
    return (
        logs_text.count("manual session launch ok") == launches_before_swap
        and has_launch_failed
        and has_version_incompat
        and "could not start" in text_l
    )


def check_too_old_claude_rejected(
    brain_bin: pathlib.Path,
    ctx: IsolatedContext,
    supported_dir: pathlib.Path,
) -> tuple[bool, dict[str, object] | None, bool, bool]:
    """Verify a Claude below the minimum is rejected by BOTH doctor and real PTY launch with 0 spawns."""
    old_claude = write_too_old_claude(ctx.base / "too-old-claude")
    home, ws, ws_id = create_disposable_workspace(
        ctx.base / "old-claude-ws",
        extra_env={"claude_cmd": str(old_claude)},
        machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
    )
    old_env = build_m2_child_env(
        ctx.env,
        home=home,
        frontend="claude",
        supported_dir=supported_dir,
        include_supported=False,
    )
    probe_ev = probe_case_executable(str(old_claude), role="probe", env=old_env)
    if not is_too_old(probe_ev.version):
        return False, probe_ev.to_dict(), False, False
    doc_rc, doc_txt = run_doctor_isolated(brain_bin, cwd=ws, env=old_env, frontend_flag="--claude")
    minimum = ".".join(map(str, MINIMUM))
    doc_rejected = (
        doc_rc != 0 and f"version {TOO_OLD} is too old" in doc_txt and f"{minimum} or later" in doc_txt
    )
    t0 = time.monotonic()
    pty_res = run_pty(
        brain_bin.resolve(),
        ["-w", "m1-fixture", "--claude"],
        cwd=home,
        env=old_env,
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
            return run_p15_receiver_role(
                brain_bin=brain_bin,
                role=role,
                uid=uid,
                nonce=nonce,
                ans=ans,
                stable_bin=stable_bin,
                supported_codex=supported_codex,
                supported_dir=supported_dir,
                ctx=ctx,
                helper_path=helper_path,
                model_srv=model_srv,
                provider=provider,
                npm_reg=npm_reg,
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
            turn_gate = threading.Event()
            codex_launcher_comms = launcher_comms_for_frontend("codex")
            model_srv.hold_first_request(nonce, turn_gate, abort_held=False)
            st: dict[str, Any] = {
                "stage": "open",
                "t": time.monotonic(),
                "sub": 0,
                "obs_since": None,
                "same_tui_rev_ok": role == "skill",
            }
            try:
                with ScreenHelper(helper_path, rows=32, cols=120) as scr:
                    def step_u() -> bytes | None:
                        nonlocal frames, max_seq, geom_open_seen
                        snap = scr.snapshot()
                        frames += 1
                        max_seq = max(max_seq, snap.seq)
                        ready_ids.update(find_verified_ready_launch_ids(home, ws_id, "codex"))
                        live_children = live_observed_frontend_children()
                        if detect_brain_panel_side(snap)[0] is not None:
                            geom_open_seen = True
                        now = time.monotonic()
                        if not turn_gate.is_set():
                            st["obs_since"], _ = advance_turn_observation_hold(
                                gate=turn_gate,
                                held_seen=model_srv.held_request_seen(nonce),
                                verified_ready_ids=ready_ids,
                                observed_children=live_children,
                                held_since=st["obs_since"],
                                now=now,
                                min_ready_count=1,
                                exclude_launcher_comms=codex_launcher_comms,
                                timeout_s=5.0,
                            )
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
                            if (
                                st["sub"] == 3
                                and dt >= 4.0
                                and model_srv.metrics().matched_requests == 0
                                and not model_srv.held_request_seen(nonce)
                            ):
                                st["sub"] = 4; st["t"] = now; return b"\r"
                            if (
                                st["sub"] == 4
                                and dt >= 5.0
                                and model_srv.metrics().matched_requests == 0
                                and not model_srv.held_request_seen(nonce)
                            ):
                                st["sub"] = 2; st["t"] = now; return ALT_L + f"Reply concisely to {nonce}".encode()
                            if model_srv.metrics().matched_requests >= 1:
                                # Same-TUI reverse swap: flip stable_bin -> 0.179.0 while live and verify new launch is rejected!
                                atomic_symlink_swap(stable_bin, ambient_codex)
                                logs_before = _read_brain_logs(home)
                                st["logs_before_swap"] = logs_before
                                st["launches_before_swap"] = logs_before.count("manual session launch ok")
                                st["stage"], st["t"], st["sub"] = "same_tui_reverse", now, 0
                                return ALT_H + CTRL_P
                            return None
                        if st["stage"] == "same_tui_reverse":
                            txt = snap.text()
                            if st["sub"] == 0 and ("Command palette" in txt or dt >= 2.0):
                                st["sub"] = 1; st["t"] = now; return b"Start new brain session"
                            if st["sub"] == 1 and ("> Start new brain session" in txt or dt >= 2.0):
                                st["sub"] = 2; st["t"] = now; return b"\r"
                            if st["sub"] == 2:
                                logs_now = _read_brain_logs(home)
                                rejected = _same_tui_reverse_rejected(
                                    snap_text=txt,
                                    logs_text=logs_now,
                                    logs_before_swap=st["logs_before_swap"],
                                    launches_before_swap=st["launches_before_swap"],
                                )
                                if rejected or dt >= 15.0:
                                    st["same_tui_rev_ok"] = rejected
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
            finally:
                turn_gate.set()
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
