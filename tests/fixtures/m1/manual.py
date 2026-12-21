"""Real public-Brain A01 manual lifecycle driver (Main, Additional, Ctrl+N, Ctrl+Q relaunch, Restart brain)."""
from __future__ import annotations

import hashlib
import json
import os
import pathlib
import shutil
import sqlite3
import time
import uuid
from dataclasses import dataclass
from typing import Any

from isolated import IsolatedContext, build_child_path
from model import LoopbackModelServer, TurnSpec
from opencode_workspace import has_trust_banner, resolve_opencode_binary
from receiver_e2e import find_verified_ready_launch_ids
from registry import LoopbackNpmRegistry
from runner import (
    FRONTEND_CLI_FLAGS,
    M1_API_KEY,
    _configure_isolated_frontend_home,
    _read_brain_logs,
    _resolve_frontend_binary,
)
from terminal import run_pty
from workspace import create_disposable_workspace


@dataclass(frozen=True)
class ManualLifecycleResult:
    passed: bool
    frontend: str
    variant: str
    main_turn_ok: bool
    additional_turn_ok: bool | None
    rotation_ok: bool | None
    relaunch_or_restart_ok: bool
    native_id_preserved: bool
    mapping_verified: bool
    ready_marker_verified: bool
    source_trust_unchanged: bool
    trust_prompt_seen: bool
    model_matched_requests: int
    frontend_turns_observed: int
    sessions_recorded: int
    elapsed_ms: int
    reason: str


def _connect_ro(state_db: pathlib.Path) -> sqlite3.Connection:
    """Open `state.db` read-only, falling back to `immutable=1` after clean WAL close removes `-shm`."""
    try:
        conn = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
        conn.execute("SELECT 1 FROM sqlite_master LIMIT 1").fetchall()
        return conn
    except sqlite3.Error:
        return sqlite3.connect(f"file:{state_db}?mode=ro&immutable=1", uri=True)


def _query_manual_sessions(state_db: pathlib.Path, frontend: str) -> list[tuple[str, str, str, int, str]]:
    """Return `(manual_session_id, title, agent_session_id, position, role)` rows for `frontend`."""
    if not state_db.is_file():
        return []
    try:
        conn = _connect_ro(state_db)
        try:
            tables = {
                r[0]
                for r in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type='table'"
                ).fetchall()
            }
            if "manual_sessions" not in tables:
                return []
            rows = conn.execute(
                "SELECT manual_session_id, title, agent_session_id, position, role "
                "FROM manual_sessions WHERE agent_kind = ? ORDER BY position ASC",
                (frontend,),
            ).fetchall()
            return [(str(r[0]), str(r[1]), str(r[2]), int(r[3]), str(r[4])) for r in rows]
        finally:
            conn.close()
    except sqlite3.Error:
        return []


def _query_brain_sessions(
    state_db: pathlib.Path, frontend: str
) -> list[tuple[str, str, str, str]]:
    """Return `(agent_session_id, workspace_id, actor_id, channel)` rows for `frontend`."""
    if not state_db.is_file():
        return []
    try:
        conn = _connect_ro(state_db)
        try:
            rows = conn.execute(
                "SELECT agent_session_id, workspace_id, actor_id, channel "
                "FROM brain_sessions WHERE agent_kind = ?",
                (frontend,),
            ).fetchall()
            return [(str(r[0]), str(r[1]), str(r[2]), str(r[3])) for r in rows]
        finally:
            conn.close()
    except sqlite3.Error:
        return []


def _hash_trust_files(home: pathlib.Path, frontend: str) -> dict[str, str]:
    """Hash user-level source trust/config state to prove Brain never mutates host/user trust."""
    hashes: dict[str, str] = {}
    if frontend == "claude":
        settings = home / ".claude" / "settings.json"
        if settings.is_file():
            hashes["settings.json"] = hashlib.sha256(settings.read_bytes()).hexdigest()
        claude_json = home / ".claude.json"
        if claude_json.is_file():
            doc = json.loads(claude_json.read_text(encoding="utf-8"))
            projects_bytes = json.dumps(doc.get("projects", {}), sort_keys=True).encode("utf-8")
            hashes["claude.json:projects"] = hashlib.sha256(projects_bytes).hexdigest()
        return hashes
    if frontend == "codex":
        cfg = home / ".codex" / "config.toml"
        if cfg.is_file():
            trust_lines = [
                line.strip()
                for line in cfg.read_text(encoding="utf-8").splitlines()
                if line.strip().startswith("[projects")
                or line.strip().startswith("trust_level")
            ]
            hashes["config.toml:trust"] = hashlib.sha256(
                "\n".join(trust_lines).encode("utf-8")
            ).hexdigest()
        auth = home / ".codex" / "auth.json"
        if auth.is_file():
            hashes["auth.json"] = hashlib.sha256(auth.read_bytes()).hexdigest()
        return hashes
    if frontend == "pi":
        settings = home / ".pi" / "agent" / "settings.json"
        if settings.is_file():
            doc = json.loads(settings.read_text(encoding="utf-8"))
            doc.pop("lastChangelogVersion", None)
            hashes["settings.json"] = hashlib.sha256(
                json.dumps(doc, sort_keys=True).encode("utf-8")
            ).hexdigest()
        models = home / ".pi" / "agent" / "models.json"
        if models.is_file():
            hashes["models.json"] = hashlib.sha256(models.read_bytes()).hexdigest()
        trust = home / ".pi" / "agent" / "trust.json"
        if trust.is_file():
            hashes["trust.json"] = hashlib.sha256(trust.read_bytes()).hexdigest()
        return hashes
    if frontend == "opencode":
        oc_cfg = home / ".config" / "opencode" / "opencode.json"
        if oc_cfg.is_file():
            doc = json.loads(oc_cfg.read_text(encoding="utf-8"))
            perm_bytes = json.dumps(doc.get("permission", {}), sort_keys=True).encode("utf-8")
            hashes["opencode.json:permission"] = hashlib.sha256(perm_bytes).hexdigest()
        return hashes
    return hashes


def _workspace_actor_id(ws: pathlib.Path) -> str:
    users_path = ws / ".config" / "users.json"
    if users_path.is_file():
        doc = json.loads(users_path.read_text(encoding="utf-8"))
        users = doc.get("users")
        if isinstance(users, list) and users and isinstance(users[0], dict):
            return str(users[0].get("id", "m1user"))
    return "m1user"


def _seed_pretrusted_root(home: pathlib.Path, ws: pathlib.Path, frontend: str) -> None:
    """Seed an already-trusted root / prior user trust entry for every frontend in `trusted` variants."""
    canonical_ws = str(ws.resolve())
    if frontend == "claude":
        claude_json = home / ".claude.json"
        doc = json.loads(claude_json.read_text(encoding="utf-8"))
        doc.setdefault("projects", {})[canonical_ws] = {"hasTrustDialogAccepted": True}
        claude_json.write_text(json.dumps(doc), encoding="utf-8")
    elif frontend == "codex":
        cfg = home / ".codex" / "config.toml"
        existing = cfg.read_text(encoding="utf-8")
        cfg.write_text(
            existing + f'\n[projects."{canonical_ws}"]\ntrust_level = "trusted"\n',
            encoding="utf-8",
        )
    elif frontend == "opencode":
        oc_cfg = home / ".config" / "opencode" / "opencode.json"
        oc_cfg.parent.mkdir(parents=True, exist_ok=True)
        doc = json.loads(oc_cfg.read_text(encoding="utf-8")) if oc_cfg.is_file() else {}
        perm = doc.setdefault("permission", {})
        ext = perm.setdefault("external_directory", {})
        ext[canonical_ws] = "allow"
        oc_cfg.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
    elif frontend == "pi":
        # Installed pi 1.10.0 stores project trust in ~/.pi/agent/trust.json (ProjectTrustStore).
        trust_path = home / ".pi" / "agent" / "trust.json"
        trust_path.parent.mkdir(parents=True, exist_ok=True)
        doc = json.loads(trust_path.read_text(encoding="utf-8")) if trust_path.is_file() else {}
        doc[canonical_ws] = True
        trust_path.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
    else:
        raise ValueError(f"unsupported frontend for trusted-root seed: {frontend}")


def _compatible_custom_command(frontend: str, model_id: str) -> str:
    """Return a documented compatible custom literal command for `frontend`."""
    fe_bin = _resolve_frontend_binary(frontend)
    if frontend == "claude":
        return f"{fe_bin} --model {model_id}"
    if frontend == "codex":
        return f"{fe_bin} --model {model_id}"
    if frontend == "opencode":
        return f"{fe_bin} --log-level WARN"
    if frontend == "pi":
        return f"{fe_bin} --model {model_id}"
    raise ValueError(f"unsupported frontend: {frontend}")


def run_a01_manual_variant(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    trusted_root: bool,
    workspace_selector: str,
    custom_command: bool,
) -> ManualLifecycleResult:
    """Drive Main turn, Additional turn, Ctrl+N rotation, and Ctrl+Q relaunch with native ID continuity."""
    started = time.monotonic()
    variant = (
        f"{'trusted' if trusted_root else 'fresh'}-"
        f"{'alias' if workspace_selector == 'm1-alias' else 'canonical'}-"
        f"{'custom' if custom_command else 'default'}"
    )
    n_main = f"m1a01main{frontend}{uuid.uuid4().hex[:6]}"
    n_add = f"m1a01add{frontend}{uuid.uuid4().hex[:6]}"
    n_rot = f"m1a01rot{frontend}{uuid.uuid4().hex[:6]}"
    n_res = f"m1a01res{frontend}{uuid.uuid4().hex[:6]}"
    turns = [
        TurnSpec(nonce=n_main, answer_text=f"ans-main-{frontend}"),
        TurnSpec(nonce=n_add, answer_text=f"ans-add-{frontend}"),
        TurnSpec(nonce=n_rot, answer_text=f"ans-rot-{frontend}"),
        TurnSpec(nonce=n_res, answer_text=f"ans-res-{frontend}"),
    ]
    oc_bin = resolve_opencode_binary()
    flag = FRONTEND_CLI_FLAGS[frontend]

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            extra_env: dict[str, Any] = {}
            if custom_command:
                extra_env[f"{frontend}_cmd"] = _compatible_custom_command(
                    frontend, model_srv.model_id
                )
            home, ws, ws_id = create_disposable_workspace(
                ctx.base / "a01-ws",
                extra_env=extra_env,
            )
            env = dict(ctx.env)
            env.update(
                {
                    "HOME": str(home),
                    "XDG_CONFIG_HOME": str(home / ".config"),
                    "XDG_CACHE_HOME": str(home / ".cache"),
                    "XDG_DATA_HOME": str(home / ".local" / "share"),
                    "XDG_STATE_HOME": str(home / ".local" / "state"),
                    "PATH": build_child_path(prepend_dirs=[oc_bin.parent]),
                }
            )
            _configure_isolated_frontend_home(
                frontend=frontend,
                home=home,
                model_srv=model_srv,
                npm_reg=npm_reg,
                env=env,
            )
            unseeded_hashes = _hash_trust_files(home, frontend)
            seed_error: str | None = None
            if trusted_root:
                try:
                    _seed_pretrusted_root(home, ws, frontend)
                except OSError as err:
                    seed_error = f"trusted_root_seed_failed:{err}"
            before_hashes = _hash_trust_files(home, frontend)
            trusted_seed_verified = (not trusted_root) or (
                seed_error is None and before_hashes != unseeded_hashes
            )
            if not trusted_seed_verified:
                return ManualLifecycleResult(
                    passed=False,
                    frontend=frontend,
                    variant=variant,
                    main_turn_ok=False,
                    additional_turn_ok=False,
                    rotation_ok=False,
                    relaunch_or_restart_ok=False,
                    native_id_preserved=False,
                    mapping_verified=False,
                    ready_marker_verified=False,
                    source_trust_unchanged=False,
                    trust_prompt_seen=False,
                    model_matched_requests=0,
                    frontend_turns_observed=0,
                    sessions_recorded=0,
                    elapsed_ms=int((time.monotonic() - started) * 1000),
                    reason=seed_error or "trusted_root_seed_absent",
                )
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"

            # --- Launch 1: Main turn -> Additional turn -> Ctrl+N rotation -> Ctrl+Q quit ---
            l1: dict[str, Any] = {
                "stage": "wait_main_ready",
                "t_stage": time.monotonic(),
                "verified_ids": set(),
                "main_session_id": None,
                "add_session_id": None,
                "quit_sent_at": None,
                "substep": 0,
            }

            def _l1_step() -> bytes | None:
                now = time.monotonic()
                dt = now - l1["t_stage"]
                st = l1["stage"]

                if st == "wait_main_ready":
                    l1["verified_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                    ready_ok = True if frontend in ("codex", "opencode") else bool(l1["verified_ids"])
                    if (
                        ready_ok
                        and _read_brain_logs(home).count("manual session launch ok") >= 1
                        and len(_query_brain_sessions(state_db, frontend)) >= 1
                    ):
                        l1["stage"] = "send_main_turn"
                        l1["t_stage"] = now
                        l1["substep"] = 0
                    return None

                if st == "send_main_turn":
                    first_type = 2.8 if frontend == "opencode" else 2.0
                    if l1["substep"] == 0 and dt >= 1.2:
                        l1["substep"] = 1
                        return b"\x1bl"  # Alt+L focus right brain panel (daily triage prompt disabled)
                    if l1["substep"] == 1 and dt >= first_type:
                        l1["substep"] = 2
                        return f"Reply concisely to {n_main}".encode("utf-8")
                    if l1["substep"] == 2 and dt >= first_type + 0.7:
                        l1["substep"] = 3
                        return b"\r"
                    if l1["substep"] == 3 and dt >= first_type + 4.0 and model_srv.metrics().matched_requests == 0:
                        l1["substep"] = 4
                        return b"\r"
                    if l1["substep"] == 4 and dt >= first_type + 7.0 and model_srv.metrics().matched_requests == 0:
                        l1["substep"] = 5
                        return b"\x1bl"
                    if l1["substep"] == 5 and dt >= first_type + 7.6 and model_srv.metrics().matched_requests == 0:
                        l1["substep"] = 6
                        return f"Reply concisely to {n_main}".encode("utf-8")
                    if l1["substep"] == 6 and dt >= first_type + 8.3 and model_srv.metrics().matched_requests == 0:
                        l1["substep"] = 7
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 1:
                        mrows = _query_manual_sessions(state_db, frontend)
                        if mrows:
                            l1["main_session_id"] = mrows[0][2]
                        else:
                            brows = _query_brain_sessions(state_db, frontend)
                            if brows:
                                l1["main_session_id"] = brows[0][0]
                        l1["stage"] = "open_additional"
                        l1["t_stage"] = now
                        l1["substep"] = 0
                    return None

                if st == "open_additional":
                    if l1["substep"] == 0 and dt >= 0.8:
                        l1["substep"] = 1
                        return b"\x1bh"  # Alt+H return focus to left view
                    if l1["substep"] == 1 and dt >= 1.2:
                        l1["substep"] = 2
                        return b"\x10"  # Ctrl+P palette
                    if l1["substep"] == 2 and dt >= 1.6:
                        l1["substep"] = 3
                        return b"Start new brain session"
                    if l1["substep"] == 3 and dt >= 2.0:
                        l1["substep"] = 4
                        return b"\r"
                    if l1["substep"] == 4:
                        l1["verified_ids"].update(
                            find_verified_ready_launch_ids(home, ws_id, frontend)
                        )
                        ready_ok = True if frontend in ("codex", "opencode") else (len(l1["verified_ids"]) >= 2)
                        if (
                            ready_ok
                            and _read_brain_logs(home).count("manual session launch ok") >= 2
                        ):
                            l1["stage"] = "send_additional_turn"
                            l1["t_stage"] = now
                            l1["substep"] = 0
                    return None

                if st == "send_additional_turn":
                    add_type = 3.0 if frontend == "opencode" else 2.4
                    if l1["substep"] == 0 and dt >= 1.8:
                        l1["substep"] = 1
                        return b"\x1bl"  # Alt+L focus right brain panel (Additional tab)
                    if l1["substep"] == 1 and dt >= add_type:
                        l1["substep"] = 2
                        return f"Reply concisely to {n_add}".encode("utf-8")
                    if l1["substep"] == 2 and dt >= add_type + 0.7:
                        l1["substep"] = 3
                        return b"\r"
                    if l1["substep"] == 3 and dt >= add_type + 4.0 and model_srv.metrics().matched_requests < 2:
                        l1["substep"] = 4
                        return b"\r"
                    if l1["substep"] == 4 and dt >= add_type + 7.0 and model_srv.metrics().matched_requests < 2:
                        l1["substep"] = 5
                        return b"\x1bl"
                    if l1["substep"] == 5 and dt >= add_type + 7.6 and model_srv.metrics().matched_requests < 2:
                        l1["substep"] = 6
                        return f"Reply concisely to {n_add}".encode("utf-8")
                    if l1["substep"] == 6 and dt >= add_type + 8.3 and model_srv.metrics().matched_requests < 2:
                        l1["substep"] = 7
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 2:
                        mrows = _query_manual_sessions(state_db, frontend)
                        if len(mrows) >= 2:
                            l1["add_session_id"] = mrows[1][2]
                        l1["stage"] = "rotate_ctrl_n"
                        l1["t_stage"] = now
                        l1["substep"] = 0
                    return None

                if st == "rotate_ctrl_n":
                    if l1["substep"] == 0 and dt >= 1.5:
                        l1["substep"] = 1
                        return b"\x0e"  # Ctrl+N rotate conversation in selected Additional tab
                    if frontend == "codex" and l1["substep"] == 1 and dt >= 2.1:
                        l1["substep"] = 2
                        return b"\r"  # Codex StartNewSession sends /new\t; confirm slash command
                    if l1["substep"] in (1, 2) and dt >= 4.2:
                        l1["substep"] = 3
                        return f"Reply concisely to {n_rot}".encode("utf-8")
                    if l1["substep"] == 3 and dt >= 4.9:
                        l1["substep"] = 4
                        return b"\r"
                    if l1["substep"] == 4 and dt >= 8.0 and model_srv.metrics().matched_requests < 3:
                        l1["substep"] = 5
                        return b"\r"
                    if l1["substep"] == 5 and dt >= 11.0 and model_srv.metrics().matched_requests < 3:
                        l1["substep"] = 6
                        return f"Reply concisely to {n_rot}".encode("utf-8")
                    if l1["substep"] == 6 and dt >= 11.8 and model_srv.metrics().matched_requests < 3:
                        l1["substep"] = 7
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 3:
                        l1["stage"] = "quit"
                        l1["t_stage"] = now
                        l1["substep"] = 0
                    return None

                if st == "quit":
                    if l1["substep"] == 0 and dt >= 0.8:
                        l1["substep"] = 1
                        return b"\x1bh"
                    if l1["substep"] >= 1 and dt >= 1.2:
                        if l1["quit_sent_at"] is None or (now - l1["quit_sent_at"]) >= 1.0:
                            l1["quit_sent_at"] = now
                            return b"\x11"  # Ctrl+Q orderly shutdown
                    return None

                return None

            def _l1_stop() -> bool:
                l1["verified_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                return False  # Wait for Ctrl+Q clean exit

            pty1 = run_pty(
                brain_bin.resolve(),
                ["-w", workspace_selector, flag],
                cwd=home,
                env=env,
                timeout_seconds=75.0,
                loopback_only=True,
                stop_when=_l1_stop,
                step_send=_l1_step,
            )

            before_ids = set(l1["verified_ids"]) | find_verified_ready_launch_ids(
                home, ws_id, frontend
            )
            before_ok_count = _read_brain_logs(home).count("manual session launch ok")
            mrows_after_l1 = _query_manual_sessions(state_db, frontend)
            main_id_l1 = mrows_after_l1[0][2] if mrows_after_l1 else l1["main_session_id"]

            # --- Launch 2: Orderly relaunch on same selector -> exact native ID continuity ---
            l2: dict[str, Any] = {
                "stage": "wait_resumed_ready",
                "t_stage": time.monotonic(),
                "new_ids": set(),
                "substep": 0,
                "matched_at": None,
            }

            def _l2_step() -> bytes | None:
                now = time.monotonic()
                dt = now - l2["t_stage"]
                st = l2["stage"]
                if st == "wait_resumed_ready":
                    l2["new_ids"].update(
                        find_verified_ready_launch_ids(home, ws_id, frontend) - before_ids
                    )
                    ready_ok = True if frontend in ("codex", "opencode") else (len(l2["new_ids"]) >= 2)
                    if (
                        ready_ok
                        and _read_brain_logs(home).count("manual session launch ok")
                        >= before_ok_count + 2
                    ):
                        l2["stage"] = "send_resumed_turn"
                        l2["t_stage"] = now
                        l2["substep"] = 0
                    return None
                if st == "send_resumed_turn":
                    res_type = 3.0 if frontend == "opencode" else 2.2
                    if l2["substep"] == 0 and dt >= 1.5:
                        l2["substep"] = 1
                        return b"\x1bl"  # Alt+L focus Main panel (daily triage prompt disabled)
                    if l2["substep"] == 1 and dt >= res_type:
                        l2["substep"] = 2
                        return f"Reply concisely to {n_res}".encode("utf-8")
                    if l2["substep"] == 2 and dt >= res_type + 0.7:
                        l2["substep"] = 3
                        return b"\r"
                    if l2["substep"] == 3 and dt >= res_type + 4.0 and model_srv.metrics().matched_requests < 4:
                        l2["substep"] = 4
                        return b"\r"
                    if l2["substep"] == 4 and dt >= res_type + 7.0 and model_srv.metrics().matched_requests < 4:
                        l2["substep"] = 5
                        return b"\x1bl"
                    if l2["substep"] == 5 and dt >= res_type + 7.6 and model_srv.metrics().matched_requests < 4:
                        l2["substep"] = 6
                        return f"Reply concisely to {n_res}".encode("utf-8")
                    if l2["substep"] == 6 and dt >= res_type + 8.3 and model_srv.metrics().matched_requests < 4:
                        l2["substep"] = 7
                        return b"\r"
                    return None
                return None

            def _l2_stop() -> bool:
                l2["new_ids"].update(
                    find_verified_ready_launch_ids(home, ws_id, frontend) - before_ids
                )
                if model_srv.metrics().matched_requests >= 4 and bool(l2["new_ids"]):
                    if l2["matched_at"] is None:
                        l2["matched_at"] = time.monotonic()
                    return (time.monotonic() - l2["matched_at"]) >= 1.0
                return False

            pty2 = run_pty(
                brain_bin.resolve(),
                ["-w", workspace_selector, flag],
                cwd=home,
                env=env,
                timeout_seconds=75.0,
                loopback_only=True,
                stop_when=_l2_stop,
                step_send=_l2_step,
            )

            elapsed_ms = int((time.monotonic() - started) * 1000)
            after_hashes = _hash_trust_files(home, frontend)
            source_trust_unchanged = before_hashes == after_hashes
            logs = _read_brain_logs(home)
            mrows_after_l2 = _query_manual_sessions(state_db, frontend)
            brows_after_l2 = _query_brain_sessions(state_db, frontend)
            main_id_l2 = mrows_after_l2[0][2] if mrows_after_l2 else None
            add_id_l1 = mrows_after_l1[1][2] if len(mrows_after_l1) >= 2 else None
            add_id_l2 = mrows_after_l2[1][2] if len(mrows_after_l2) >= 2 else None

            metrics = model_srv.metrics()
            main_ok = metrics.matched_requests >= 1
            add_ok = metrics.matched_requests >= 2 and len(mrows_after_l1) >= 2
            rot_ok = metrics.matched_requests >= 3
            relaunch_ok = (
                metrics.matched_requests >= 4
                and bool(l2["new_ids"])
                and ("resumed=true" in logs)
            )
            native_id_preserved = (
                bool(main_id_l1)
                and main_id_l1 == main_id_l2
                and bool(add_id_l1)
                and add_id_l1 == add_id_l2
            )
            expected_actor = _workspace_actor_id(ws)
            mapping_verified = (
                len(brows_after_l2) >= 2
                and all(
                    r[1] == ws_id and r[2] == expected_actor and r[3] == "interactive"
                    for r in brows_after_l2
                )
            )
            ready_verified = len(before_ids) >= 2 and bool(l2["new_ids"])
            trust_seen = has_trust_banner(pty1.output) or has_trust_banner(pty2.output)

            passed = (
                main_ok
                and add_ok
                and rot_ok
                and relaunch_ok
                and native_id_preserved
                and mapping_verified
                and ready_verified
                and trusted_seed_verified
                and source_trust_unchanged
                and not trust_seen
                and metrics.text_frames_sent == 4
            )
            reason = (
                "ok"
                if passed
                else (
                    f"stage={l1['stage']}/{l2['stage']},matched={metrics.matched_requests},"
                    f"m1={len(mrows_after_l1)},m2={len(mrows_after_l2)},"
                    f"id_same={native_id_preserved},resumed={'resumed=true' in logs},"
                    f"new_ids={len(l2['new_ids'])},map={mapping_verified},"
                    f"trust_hash={source_trust_unchanged},trust_ui={trust_seen}"
                )
            )
            return ManualLifecycleResult(
                passed=passed,
                frontend=frontend,
                variant=variant,
                main_turn_ok=main_ok,
                additional_turn_ok=add_ok,
                rotation_ok=rot_ok,
                relaunch_or_restart_ok=relaunch_ok,
                native_id_preserved=native_id_preserved,
                mapping_verified=mapping_verified,
                ready_marker_verified=ready_verified,
                source_trust_unchanged=source_trust_unchanged,
                trust_prompt_seen=trust_seen,
                model_matched_requests=metrics.matched_requests,
                frontend_turns_observed=metrics.text_frames_sent,
                sessions_recorded=len(brows_after_l2),
                elapsed_ms=elapsed_ms,
                reason=reason,
            )


def run_a01_restart_palette(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
) -> ManualLifecycleResult:
    """Exercise the real `Ctrl+P -> Restart brain` palette action using an isolated fixture copy of brain."""
    started = time.monotonic()
    n_before = f"m1a01pre{frontend}{uuid.uuid4().hex[:6]}"
    n_after = f"m1a01rst{frontend}{uuid.uuid4().hex[:6]}"
    turns = [
        TurnSpec(nonce=n_before, answer_text=f"ans-pre-{frontend}"),
        TurnSpec(nonce=n_after, answer_text=f"ans-rst-{frontend}"),
    ]
    oc_bin = resolve_opencode_binary()
    flag = FRONTEND_CLI_FLAGS[frontend]

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            # Isolated copy of target/release/brain inside temp dir (never touches host install).
            iso_bin_dir = ctx.base / "isolated-brain-bin"
            iso_bin_dir.mkdir(parents=True, exist_ok=True)
            iso_brain = iso_bin_dir / "brain"
            shutil.copy2(brain_bin.resolve(), iso_brain)
            os.chmod(iso_brain, 0o755)

            home, ws, ws_id = create_disposable_workspace(ctx.base / "a01-restart-ws")
            env = dict(ctx.env)
            env.update(
                {
                    "HOME": str(home),
                    "XDG_CONFIG_HOME": str(home / ".config"),
                    "XDG_CACHE_HOME": str(home / ".cache"),
                    "XDG_DATA_HOME": str(home / ".local" / "share"),
                    "XDG_STATE_HOME": str(home / ".local" / "state"),
                    "PATH": build_child_path(prepend_dirs=[iso_bin_dir, oc_bin.parent]),
                }
            )
            _configure_isolated_frontend_home(
                frontend=frontend,
                home=home,
                model_srv=model_srv,
                npm_reg=npm_reg,
                env=env,
            )
            before_hashes = _hash_trust_files(home, frontend)
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"

            st: dict[str, Any] = {
                "stage": "wait_initial_ready",
                "t_stage": time.monotonic(),
                "before_ids": set(),
                "before_ok": 0,
                "before_main_id": None,
                "after_ids": set(),
                "substep": 0,
                "matched_at": None,
            }

            def _step() -> bytes | None:
                now = time.monotonic()
                dt = now - st["t_stage"]
                cur = st["stage"]

                if cur == "wait_initial_ready":
                    ids = find_verified_ready_launch_ids(home, ws_id, frontend)
                    ok_cnt = _read_brain_logs(home).count("manual session launch ok")
                    brows = _query_brain_sessions(state_db, frontend)
                    ready_ok = True if frontend in ("codex", "opencode") else bool(ids)
                    if ready_ok and ok_cnt >= 1 and brows:
                        st["stage"] = "send_pre_restart_turn"
                        st["t_stage"] = now
                        st["substep"] = 0
                    return None

                if cur == "send_pre_restart_turn":
                    if st["substep"] == 0 and dt >= 1.2:
                        st["substep"] = 1
                        return b"\x1bl"
                    if st["substep"] == 1 and dt >= 2.0:
                        st["substep"] = 2
                        return f"Reply concisely to {n_before}".encode("utf-8")
                    if st["substep"] == 2 and dt >= 2.6:
                        st["substep"] = 3
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 1:
                        st["before_ids"] = set(find_verified_ready_launch_ids(home, ws_id, frontend))
                        st["before_ok"] = _read_brain_logs(home).count("manual session launch ok")
                        mrows = _query_manual_sessions(state_db, frontend)
                        brows = _query_brain_sessions(state_db, frontend)
                        st["before_main_id"] = mrows[0][2] if mrows else (brows[0][0] if brows else None)
                        st["stage"] = "trigger_restart"
                        st["t_stage"] = now
                        st["substep"] = 0
                    return None

                if cur == "trigger_restart":
                    if st["substep"] == 0 and dt >= 1.0:
                        st["substep"] = 1
                        return b"\x1bh"  # Alt+H return focus to left view
                    if st["substep"] == 1 and dt >= 1.4:
                        st["substep"] = 2
                        return b"\x10"  # Ctrl+P command palette
                    if st["substep"] == 2 and dt >= 1.8:
                        st["substep"] = 3
                        return b"Restart brain"
                    if st["substep"] == 3 and dt >= 2.2:
                        st["substep"] = 4
                        return b"\r"
                    if st["substep"] == 4:
                        new_ids = (
                            find_verified_ready_launch_ids(home, ws_id, frontend)
                            - st["before_ids"]
                        )
                        ok_cnt = _read_brain_logs(home).count("manual session launch ok")
                        ready_ok = True if frontend in ("codex", "opencode") else bool(new_ids)
                        if ready_ok and ok_cnt > st["before_ok"]:
                            st["after_ids"].update(new_ids)
                            st["stage"] = "send_post_restart_turn"
                            st["t_stage"] = now
                            st["substep"] = 0
                    return None

                if cur == "send_post_restart_turn":
                    if st["substep"] == 0 and dt >= 1.5:
                        st["substep"] = 1
                        return b"\x1bl"  # Alt+L focus right brain panel
                    if st["substep"] == 1 and dt >= 2.2:
                        st["substep"] = 2
                        return f"Reply concisely to {n_after}".encode("utf-8")
                    if st["substep"] == 2 and dt >= 2.8:
                        st["substep"] = 3
                        return b"\r"
                    return None

                return None

            def _stop() -> bool:
                if st["stage"] == "send_post_restart_turn":
                    st["after_ids"].update(
                        find_verified_ready_launch_ids(home, ws_id, frontend) - st["before_ids"]
                    )
                    if model_srv.metrics().matched_requests >= 2 and bool(st["after_ids"]):
                        if st["matched_at"] is None:
                            st["matched_at"] = time.monotonic()
                        return (time.monotonic() - st["matched_at"]) >= 1.0
                return False

            pty_res = run_pty(
                iso_brain,
                ["-w", "m1-fixture", flag],
                cwd=home,
                env=env,
                timeout_seconds=60.0,
                loopback_only=True,
                stop_when=_stop,
                step_send=_step,
            )

            elapsed_ms = int((time.monotonic() - started) * 1000)
            after_hashes = _hash_trust_files(home, frontend)
            source_trust_unchanged = before_hashes == after_hashes
            logs = _read_brain_logs(home)
            mrows = _query_manual_sessions(state_db, frontend)
            brows = _query_brain_sessions(state_db, frontend)
            after_main_id = mrows[0][2] if mrows else (brows[0][0] if brows else None)
            metrics = model_srv.metrics()

            restart_ok = (
                bool(st["before_ids"])
                and bool(st["after_ids"])
                and logs.count("manual session launch ok") > st["before_ok"]
                and metrics.matched_requests == 2
            )
            native_id_preserved = bool(st["before_main_id"]) and st["before_main_id"] == after_main_id
            expected_actor = _workspace_actor_id(ws)
            mapping_verified = bool(brows) and all(
                r[1] == ws_id and r[2] == expected_actor and r[3] == "interactive" for r in brows
            )
            trust_seen = has_trust_banner(pty_res.output)
            passed = (
                restart_ok
                and native_id_preserved
                and mapping_verified
                and source_trust_unchanged
                and not trust_seen
            )
            reason = (
                "ok"
                if passed
                else (
                    f"stage={st['stage']},matched={metrics.matched_requests},"
                    f"before_ids={len(st['before_ids'])},after_ids={len(st['after_ids'])},"
                    f"id_same={native_id_preserved},map={mapping_verified},"
                    f"trust_hash={source_trust_unchanged},trust_ui={trust_seen}"
                )
            )
            return ManualLifecycleResult(
                passed=passed,
                frontend=frontend,
                variant="restart-palette",
                main_turn_ok=metrics.matched_requests >= 1,
                additional_turn_ok=None,
                rotation_ok=None,
                relaunch_or_restart_ok=restart_ok,
                native_id_preserved=native_id_preserved,
                mapping_verified=mapping_verified,
                ready_marker_verified=bool(st["before_ids"]) and bool(st["after_ids"]),
                source_trust_unchanged=source_trust_unchanged,
                trust_prompt_seen=trust_seen,
                model_matched_requests=metrics.matched_requests,
                frontend_turns_observed=metrics.text_frames_sent,
                sessions_recorded=len(brows),
                elapsed_ms=elapsed_ms,
                reason=reason,
            )
