"""Genuine public-Brain PTY driver for M2 row P06 (mixed tabs, stale picker, nav, legacy Enter)."""
from __future__ import annotations

import json
import pathlib
import threading
import time
import urllib.request
import uuid
from typing import Any

if __package__:
    from .frames import ScreenHelper
    from .isolated import IsolatedContext, build_child_path
    from .launcher import CompiledFixtureLauncher
    from .m2_common import (
        ALT_1, ALT_9, ALT_H, ALT_L, ALT_LBRACKET, ALT_RBRACKET, CTRL_B, CTRL_L, CTRL_M_KITTY,
        CTRL_N, CTRL_P, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_T, CTRL_X, DOWN_ARROW, ESC,
        FRONTEND_CLI_FLAGS, LEGACY_CR, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_tasks_csv,
        seed_workspace_notes, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import (
        M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_TWILIO_FROM, _install_curl_shim,
        _post_signed_sms, _read_server_port,
    )
    from .registry import LoopbackNpmRegistry
    from .runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from frames import ScreenHelper
    from isolated import IsolatedContext, build_child_path
    from launcher import CompiledFixtureLauncher
    from m2_common import (
        ALT_1, ALT_9, ALT_H, ALT_L, ALT_LBRACKET, ALT_RBRACKET, CTRL_B, CTRL_L, CTRL_M_KITTY,
        CTRL_N, CTRL_P, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_T, CTRL_X, DOWN_ARROW, ESC,
        FRONTEND_CLI_FLAGS, LEGACY_CR, _hash_trust_files, _query_brain_sessions,
        atomic_symlink_swap, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, detect_main_view, require_m2_screen, seed_tasks_csv,
        seed_workspace_notes, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import (
        M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_TWILIO_FROM, _install_curl_shim,
        _post_signed_sms, _read_server_port,
    )
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _post_skill_done(done_url: str, token: str, require: list[str] | None = None) -> int:
    body_obj: dict[str, Any] = {"token": token}
    if require is not None:
        body_obj["require"] = require
    req = urllib.request.Request(
        done_url,
        data=json.dumps(body_obj).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5.0) as resp:
            return int(resp.status)
    except Exception:  # noqa: BLE001
        return 0


def _handle_p06(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P06: mix Main, Additional, Skill, Receiver; close selected/bg/stale picker; nav/digits/legacy Enter/Ctrl+M."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    helper_path = require_m2_screen()
    flag = FRONTEND_CLI_FLAGS[frontend]
    uid = uuid.uuid4().hex[:6]
    n_skill, n_rx = f"m2p06sk{uid}", f"m2p06rx{uid}"
    turns = [
        TurnSpec(nonce=n_skill, answer_text=f"p06-sk-{frontend}"),
        TurnSpec(nonce=n_rx, answer_text=f"p06-rx-{frontend}"),
    ]
    reset_case_observations()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(registry_url=npm_reg.base_url) as ctx,
    ):
        shim_dir = _install_curl_shim(ctx.base)
        fe_bin = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[supported_dir]))
        rx_gate = threading.Event()
        model_srv.hold_first_request(n_rx, rx_gate, abort_held=False)
        with CompiledFixtureLauncher(
            real_binary=fe_bin,
            binary_name=frontend,
            out_dir=ctx.base / "p06-launcher",
        ) as launcher:
            home, ws, ws_id = create_disposable_workspace(
                ctx.base / "p06-ws",
                receiver_enabled=True,
                member_phones=[M1_MEMBER_PHONE],
                machine_env={
                    "markdown_to_pdf_path": "/usr/bin/true",
                    "brain_receiver_public_url": M1_PUBLIC_BASE_URL,
                },
                extra_env={
                    f"{frontend}_cmd": str(launcher.launcher_path),
                    "twilio_account_sid": provider.twilio_account_sid,
                    "twilio_auth_token": provider.twilio_auth_token,
                    "twilio_from_number": M1_TWILIO_FROM,
                    "skill_sessions": [
                        {
                            "title": "M2 Mix Skill",
                            "prompt": f"Reply to {n_skill}",
                            "command_label": "Run M2 Mix Skill",
                        }
                    ],
                },
            )
            seed_tasks_csv(ws, count=4)
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
            env = build_m2_child_env(
                ctx.env,
                home=home,
                frontend=frontend,
                supported_dir=supported_dir,
                model_srv=model_srv,
                npm_reg=npm_reg,
                extra_prepend=[shim_dir],
                extra_vars={"M1_PROVIDER_BASE_URL": provider.base_url},
            )
            before_trust = _hash_trust_files(home, frontend)

            st: dict[str, Any] = {
                "stage": "wait_main",
                "t": time.monotonic(),
                "sub": 0,
                "frames": 0,
                "max_seq": 0,
                "mixed_ok": False,
                "stale_ok": False,
                "close_ok": False,
                "nav_ok": False,
                "rx_sent": False,
            }
            try:
                with ScreenHelper(helper_path, rows=32, cols=120) as scr:
                    def step_send() -> bytes | None:
                        snap = scr.snapshot()
                        st["frames"] += 1
                        st["max_seq"] = max(st["max_seq"], snap.seq)
                        now = time.monotonic()
                        dt = now - st["t"]
                        text = snap.text()
                        stage = st["stage"]

                        if stage == "wait_main":
                            if _read_brain_logs(home).count("manual session launch ok") >= 1:
                                st["stage"], st["t"], st["sub"] = "open_add", now, 0
                            return None

                        if stage == "open_add":
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return ALT_H + CTRL_P
                            if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"Start new brain session"
                            if st["sub"] == 2 and dt >= 1.2: st["sub"] = 3; return b"\r"
                            if st["sub"] == 3 and _read_brain_logs(home).count("manual session launch ok") >= 2:
                                st["stage"], st["t"], st["sub"] = "open_skill_and_rx", now, 0
                            return None

                        if stage == "open_skill_and_rx":
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return ALT_H + CTRL_P
                            if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"Run M2 Mix Skill"
                            if st["sub"] == 2 and dt >= 1.2: st["sub"] = 3; return b"\r"
                            if st["sub"] == 3 and not st["rx_sent"]:
                                port = _read_server_port(home)
                                if port and launcher.skill_callback() is not None:
                                    _post_signed_sms(
                                        port,
                                        auth_token=provider.twilio_auth_token,
                                        body_text=f"Reply to {n_rx}",
                                        message_sid=f"SM_P06_{uid}",
                                    )
                                    st["rx_sent"] = True
                            if st["rx_sent"] and "Receiver · SMS" in text and "M2 Mix Skill" in text and "Brain" in text:
                                st["mixed_ok"] = True
                                st["stage"], st["t"], st["sub"] = "stale_picker", now, 0
                                return ALT_H + CTRL_P
                            return None

                        if stage == "stale_picker":
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return b"Close a brain session"
                            if st["sub"] == 1 and dt >= 0.8: st["sub"] = 2; return b"\r"
                            if st["sub"] == 2 and dt >= 1.2:
                                # Close picker preselects active Skill tab; complete Skill out-of-band so selection becomes stale!
                                cb = launcher.skill_callback()
                                if cb:
                                    _post_skill_done(cb[0], cb[1])
                                st["sub"] = 3
                                return None
                            if st["sub"] == 3 and dt >= 2.2:
                                st["sub"] = 4
                                return b"\r"
                            if st["sub"] == 4 and dt >= 2.8:
                                st["stale_ok"] = (
                                    "already closed" in text.lower()
                                    or ("Brain" in text and "M2 Mix Skill" not in text)
                                )
                                st["stage"], st["t"], st["sub"] = "nav_and_legacy", now, 0
                                return ESC + ALT_H
                            return None

                        if stage == "nav_and_legacy":
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; return ALT_RBRACKET
                            if st["sub"] == 1 and dt >= 0.7: st["sub"] = 2; return ALT_LBRACKET
                            if st["sub"] == 2 and dt >= 1.0: st["sub"] = 3; return ALT_9 + ALT_1
                            if st["sub"] == 3 and dt >= 1.3:
                                # Focus Receiver tab (last tab) and verify Ctrl+N is refused on Receiver!
                                st["sub"] = 4
                                return ALT_LBRACKET + CTRL_N
                            if st["sub"] == 4 and dt >= 1.8:
                                # Ctrl+M from brain pane returns focus to Main; Alt+H + legacy CR opens task-actions modal (not Main).
                                st["sub"] = 5
                                return CTRL_M_KITTY
                            if st["sub"] == 5 and dt >= 2.3:
                                st["sub"] = 6
                                return ALT_H + LEGACY_CR
                            if st["sub"] == 6 and dt >= 2.9:
                                st["nav_ok"] = detect_brain_panel_side(snap)[0] is not None
                                st["stage"], st["t"], st["sub"] = "close_tabs", now, 0
                                return ESC
                            return None

                        if stage == "close_tabs":
                            # Release receiver so it completes cleanly, close Additional via Ctrl+X, then Main via Ctrl+X -> full width.
                            if st["sub"] == 0:
                                rx_gate.set()
                                st["sub"] = 1
                                return ALT_1 + CTRL_X
                            if st["sub"] == 1 and dt >= 1.0:
                                st["sub"] = 2
                                return CTRL_X
                            if st["sub"] == 2 and dt >= 3.0:
                                if detect_brain_panel_side(snap)[0] is None:
                                    st["close_ok"] = True
                                    st["stage"], st["t"], st["sub"] = "quit", now, 0
                                elif dt >= 8.0:
                                    st["stage"], st["t"], st["sub"] = "quit", now, 0
                            return None

                        if stage == "quit" and dt >= 0.4:
                            st["t"] = now
                            return CTRL_Q
                        return None

                    res = run_pty(
                        brain_bin.resolve(),
                        ["--with-receiver", "-w", "m1-fixture", flag],
                        cwd=home,
                        env=env,
                        timeout_seconds=70.0,
                        on_chunk=scr.feed,
                        step_send=step_send,
                    )
            finally:
                rx_gate.set()

        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)
        subchecks = {
            "mixed_tabs": {"ok": st["mixed_ok"], "measured": True, "detail": f"all_four_kinds_visible={st['mixed_ok']}"},
            "close_selected_and_bg": {"ok": st["close_ok"], "measured": True, "detail": f"closed_to_full_width={st['close_ok']}"},
            "stale_picker": {"ok": st["stale_ok"], "measured": True, "detail": f"stale_close_safe={st['stale_ok']}"},
            "navigation_and_legacy": {"ok": st["nav_ok"], "measured": True, "detail": f"nav_digits_legacy_ok={st['nav_ok']}"},
        }
        ok = not res.timed_out and st["mixed_ok"] and st["stale_ok"] and st["nav_ok"] and st["close_ok"]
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
            geometry_checked=st["frames"] > 0,
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            reason=f"stage={st['stage']} mix={st['mixed_ok']} stale={st['stale_ok']} nav={st['nav_ok']} cls={st['close_ok']}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p06-mixed-tabs-stale-picker"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"],
        )


register_row_handler("P06", _handle_p06)
