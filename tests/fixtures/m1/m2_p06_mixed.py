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
        ALT_1, ALT_3, ALT_9, ALT_H, ALT_L, ALT_LBRACKET, ALT_RBRACKET, CTRL_M_KITTY, CTRL_N, CTRL_P,
        CTRL_Q, CTRL_X, DOWN_ARROW, ESC, FRONTEND_CLI_FLAGS, LEGACY_CR, _hash_trust_files,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, require_m2_screen, seed_tasks_csv, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .model import LoopbackModelServer, TurnSpec
    from .providers import LoopbackProviderServer
    from .receiver_e2e import (
        M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_TWILIO_FROM, _install_curl_shim,
        _post_signed_sms, _read_server_port, find_verified_ready_launch_ids,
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
        ALT_1, ALT_3, ALT_9, ALT_H, ALT_L, ALT_LBRACKET, ALT_RBRACKET, CTRL_M_KITTY, CTRL_N, CTRL_P,
        CTRL_Q, CTRL_X, DOWN_ARROW, ESC, FRONTEND_CLI_FLAGS, LEGACY_CR, _hash_trust_files,
        _query_manual_sessions, build_m2_child_env, build_m2_record, collect_m2_execs,
        detect_brain_panel_side, require_m2_screen, seed_tasks_csv, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from model import LoopbackModelServer, TurnSpec
    from providers import LoopbackProviderServer
    from receiver_e2e import (
        M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_TWILIO_FROM, _install_curl_shim,
        _post_signed_sms, _read_server_port, find_verified_ready_launch_ids,
    )
    from registry import LoopbackNpmRegistry
    from runner import M1_API_KEY, _read_brain_logs, _resolve_frontend_binary
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _palette_ready(text: str, query: str | None = None) -> bool:
    if "Command palette" not in text:
        return False
    return True if query is None else f"> {query}" in text


def _close_picker_ready(text: str, *, expect_row: str | None = None) -> bool:
    if "Select a session to close" not in text:
        return False
    return True if expect_row is None else expect_row in text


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
    """P06: mix Main, Additional, Skill, Receiver; close bg/selected & stale picker; verify nav, digits, Ctrl+N refusal, Ctrl+M, legacy Enter."""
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
                "ready_ids": set(),
                "geom_open_seen": False,
                "geom_hidden_seen": False,
                "mixed_ok": False,
                "stale_ok": False,
                "nav_checks": {},
                "nav_ok": False,
                "bg_close_ok": False,
                "close_ok": False,
                "rx_sent": False,
                "hdr_main": "",
            }
            try:
                with ScreenHelper(helper_path, rows=32, cols=180) as scr:
                    def step_send() -> bytes | None:
                        snap = scr.snapshot()
                        st["frames"] += 1
                        st["max_seq"] = max(st["max_seq"], snap.seq)
                        st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                        now = time.monotonic()
                        dt = now - st["t"]
                        text = snap.text()
                        hdr = snap.lines[0] if snap.lines else ""
                        cur_side, _ = detect_brain_panel_side(snap)
                        if cur_side is not None:
                            st["geom_open_seen"] = True
                        stage = st["stage"]

                        if stage == "wait_main":
                            if _read_brain_logs(home).count("manual session launch ok") >= 1:
                                st["stage"], st["t"], st["sub"] = "open_add", now, 0
                            return None

                        if stage == "open_add":
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; st["t"] = now; return ALT_H + CTRL_P
                            if st["sub"] == 1 and _palette_ready(text): st["sub"] = 2; st["t"] = now; return b"Start new brain session"
                            if st["sub"] == 2 and _palette_ready(text, "Start new brain session"): st["sub"] = 3; st["t"] = now; return b"\r"
                            if st["sub"] == 3 and _read_brain_logs(home).count("manual session launch ok") >= 2:
                                st["stage"], st["t"], st["sub"] = "open_skill_and_rx", now, 0
                            return None

                        if stage == "open_skill_and_rx":
                            if st["sub"] == 0 and dt >= 0.4: st["sub"] = 1; st["t"] = now; return ALT_H + CTRL_P
                            if st["sub"] == 1 and _palette_ready(text): st["sub"] = 2; st["t"] = now; return b"Run M2 Mix Skill"
                            if st["sub"] == 2 and _palette_ready(text, "Run M2 Mix Skill"): st["sub"] = 3; st["t"] = now; return b"\r"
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
                                return ALT_3
                            return None

                        if stage == "stale_picker":
                            if st["sub"] == 0 and dt >= 0.3: st["sub"] = 1; st["t"] = now; return ALT_H + CTRL_P
                            if st["sub"] == 1 and _palette_ready(text): st["sub"] = 2; st["t"] = now; return b"Close a brain session"
                            if st["sub"] == 2 and _palette_ready(text, "Close a brain session"): st["sub"] = 3; st["t"] = now; return b"\r"
                            if st["sub"] == 3 and _close_picker_ready(text, expect_row="M2 Mix Skill"):
                                cb = launcher.skill_callback()
                                if cb:
                                    _post_skill_done(cb[0], cb[1])
                                st["sub"] = 4; st["t"] = now
                                return None
                            if st["sub"] == 4 and ("m2 mix skill complete" in text.lower() or dt >= 4.0):
                                st["sub"] = 5; st["t"] = now
                                return b"\r"
                            if st["sub"] == 5 and ("already closed" in text.lower() or dt >= 3.0):
                                # Strict stale-close assertion: exact flash AND zero collateral close of surviving tabs!
                                st["stale_ok"] = (
                                    "already closed" in text.lower()
                                    and "M2 Mix Skill" not in text
                                    and "Brain" in text
                                    and "Receiver · SMS" in text
                                    and len(_query_manual_sessions(state_db, frontend)) == 2
                                )
                                st["stage"], st["t"], st["sub"] = "nav_and_legacy", now, 0
                                return ALT_1
                            return None

                        if stage == "nav_and_legacy":
                            nc = st["nav_checks"]
                            if st["sub"] == 0 and (("Receiver · SMS" not in hdr and cur_side is not None) or dt >= 2.5):
                                st["hdr_main"] = hdr
                                nc["alt1_main"] = "Receiver · SMS" not in hdr and cur_side is not None
                                st["sub"] = 1; st["t"] = now; return ALT_RBRACKET
                            if st["sub"] == 1 and (hdr != st["hdr_main"] or dt >= 2.5):
                                nc["alt_rbracket_moved"] = hdr != st["hdr_main"]
                                st["sub"] = 2; st["t"] = now; return ALT_LBRACKET
                            if st["sub"] == 2 and (hdr == st["hdr_main"] or dt >= 2.5):
                                nc["alt_lbracket_returned"] = hdr == st["hdr_main"]
                                st["sub"] = 3; st["t"] = now; return ALT_9 + ALT_1
                            if st["sub"] == 3 and dt >= 0.6:
                                nc["alt9_alt1_safe"] = hdr == st["hdr_main"]
                                # Wrap from Main (slot 1) backwards to Receiver (last tab) and assert Ctrl+N refusal!
                                st["sub"] = 4; st["t"] = now; return ALT_LBRACKET
                            if st["sub"] == 4 and ("Receiver · SMS" in hdr or dt >= 2.5):
                                nc["on_receiver"] = "Receiver · SMS" in hdr
                                st["sub"] = 5; st["t"] = now; return CTRL_N
                            if st["sub"] == 5 and ("cannot start a new conversation" in text.lower() or dt >= 2.5):
                                nc["ctrl_n_refused"] = "cannot start a new conversation" in text.lower()
                                st["sub"] = 6; st["t"] = now; return CTRL_M_KITTY
                            if st["sub"] == 6 and (("Receiver · SMS" not in hdr and cur_side is not None) or dt >= 2.5):
                                nc["ctrl_m_focus_main"] = "Receiver · SMS" not in hdr and cur_side is not None
                                st["sub"] = 7; st["t"] = now; return ALT_H + LEGACY_CR
                            if st["sub"] == 7 and (("actions" in text.lower() and "task" in text.lower()) or dt >= 2.5):
                                nc["legacy_cr_task_actions"] = "actions" in text.lower() and "task" in text.lower()
                                st["nav_ok"] = all(nc.values()) and len(nc) == 8
                                st["stage"], st["t"], st["sub"] = "close_tabs", now, 0
                                return ESC
                            return None

                        if stage == "close_tabs":
                            # Close NON-SELECTED background Additional tab via Close picker while Main stays focused!
                            if st["sub"] == 0 and dt >= 0.3:
                                st["sub"] = 1; st["t"] = now; return ALT_1
                            if st["sub"] == 1 and dt >= 0.3:
                                st["sub"] = 2; st["t"] = now; return ALT_H + CTRL_P
                            if st["sub"] == 2 and _palette_ready(text): st["sub"] = 3; st["t"] = now; return b"Close a brain session"
                            if st["sub"] == 3 and _palette_ready(text, "Close a brain session"): st["sub"] = 4; st["t"] = now; return b"\r"
                            if st["sub"] == 4 and _close_picker_ready(text):
                                st["sub"] = 5; st["t"] = now; return DOWN_ARROW
                            if st["sub"] == 5 and dt >= 0.3:
                                st["sub"] = 6; st["t"] = now; return b"\r"
                            if st["sub"] == 6 and ((len(_query_manual_sessions(state_db, frontend)) == 1 and cur_side is not None) or dt >= 4.0):
                                st["bg_close_ok"] = len(_query_manual_sessions(state_db, frontend)) == 1 and cur_side is not None
                                rx_gate.set()
                                st["sub"] = 7; st["t"] = now
                                return None
                            if st["sub"] == 7 and "Receiver · SMS" not in text and dt >= 1.0:
                                st["sub"] = 8; st["t"] = now; return ALT_L + CTRL_X
                            if st["sub"] == 8 and cur_side is None and dt >= 0.8:
                                st["geom_hidden_seen"] = True
                                st["close_ok"] = st["bg_close_ok"]
                                st["stage"], st["t"], st["sub"] = "quit", now, 0
                                return CTRL_Q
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
                        timeout_seconds=75.0,
                        rows=32,
                        cols=180,
                        on_chunk=scr.feed,
                        step_send=step_send,
                    )
            finally:
                rx_gate.set()

            st["ready_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
            execs, sess_cnt = collect_m2_execs(frontend, observed_case_runs(), probe_env=env)

        trust_unchanged = before_trust == _hash_trust_files(home, frontend)
        sessions_released = verify_sessions_released(state_db, frontend)
        ready_cnt = len(st["ready_ids"])
        subchecks = {
            "mixed_tabs": {"ok": st["mixed_ok"], "measured": True, "detail": f"all_four_kinds_visible={st['mixed_ok']} ready={ready_cnt}"},
            "close_selected_and_bg": {"ok": st["close_ok"], "measured": True, "detail": f"bg_picker_closed={st['bg_close_ok']} full_width={st['close_ok']}"},
            "stale_picker": {"ok": st["stale_ok"], "measured": True, "detail": f"already_closed_no_collateral={st['stale_ok']}"},
            "navigation_and_legacy": {"ok": st["nav_ok"], "measured": True, "detail": f"checks={st['nav_checks']}"},
        }
        ok = (
            not res.timed_out
            and st["mixed_ok"]
            and st["stale_ok"]
            and st["nav_ok"]
            and st["close_ok"]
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
            geometry_checked=st["geom_open_seen"] and st["geom_hidden_seen"],
            trust_unchanged=trust_unchanged,
            child_exited=not res.timed_out,
            sessions_released=sessions_released,
            ready_launch_count=ready_cnt,
            unauthorized_network=(
                model_srv.metrics().unauthorized_requests > 0
                or provider.metrics().unauthorized_requests > 0
            ),
            reason=f"stage={st['stage']} mix={st['mixed_ok']} stale={st['stale_ok']} nav={st['nav_checks']} cls={st['close_ok']}",
            real_components=["brain-binary", f"installed-{frontend}-binary", "m2-screen-vt100", "p06-mixed-tabs-stale-picker"],
            simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry", "disposable-compiled-launcher"],
        )


register_row_handler("P06", _handle_p06)
