"""Real end-to-end M1 acceptance runner driving public `target/release/brain` across all 4 frontends."""
from __future__ import annotations

import hashlib
import json
import os
import pathlib
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid
from dataclasses import dataclass
from typing import Any, Callable

_PATH_LOCAL = threading.local()


class ScopedSupportedDir:
    """Thread-local supported-binary directory without mutating process os.environ['PATH']."""

    def __init__(self, supported_dir: pathlib.Path | None) -> None:
        self._dir = supported_dir
        self._prev: pathlib.Path | None = None

    def __enter__(self) -> None:
        self._prev = getattr(_PATH_LOCAL, "supported_dir", None)
        _PATH_LOCAL.supported_dir = self._dir

    def __exit__(self, exc_type, exc, tb) -> None:
        _PATH_LOCAL.supported_dir = self._prev


def current_supported_dir() -> pathlib.Path | None:
    val = getattr(_PATH_LOCAL, "supported_dir", None)
    return val if isinstance(val, pathlib.Path) else None

from isolated import IsolatedContext, resolve_tool_on_path
from launcher import CompiledFixtureLauncher
from model import LoopbackModelServer, TurnSpec
from opencode_workspace import (
    has_trust_banner,
    opencode_config_json,
    resolve_opencode_binary,
    write_bunfig,
)
from receiver_e2e import (
    ReceiverE2EResult,
    _read_server_port,
    find_verified_ready_launch_ids,
    run_brain_receiver_webhook_e2e,
)
from registry import LoopbackNpmRegistry
from terminal import run_pty
from workspace import create_disposable_workspace, run_brain_cli

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent.parent
M1_API_KEY = "test-only-m1-key"

FRONTEND_CLI_FLAGS: dict[str, str] = {
    "claude": "--claude",
    "codex": "--codex",
    "opencode": "--open-code",
    "pi": "--pi",
}


@dataclass(frozen=True)
class BrainLaunchResult:
    launched: bool
    session_recorded: bool
    sessions_count: int
    ready_marker_verified: bool
    verified_launch_ids: frozenset[str]
    refusal_logged: bool
    trust_prompt_seen: bool
    sentinel_triggered: bool
    skill_turn_opened: bool
    invalid_signal_rejected: bool
    valid_signal_closed_once: bool
    replay_signal_ignored: bool
    receiver_bindings_count: int
    elapsed_ms: int
    reason: str


@dataclass(frozen=True)
class FrontendTurnResult:
    brain_launch: BrainLaunchResult
    frontend_turns_observed: int
    model_matched_requests: int
    in_brain_model_turn: bool
    answer_seen: bool
    trust_prompt_seen: bool
    sentinel_triggered: bool
    accepted_before_stop: bool
    durable_observation_verified: bool
    reason: str


def _resolve_frontend_binary(frontend: str, *, path_env: str | None = None) -> pathlib.Path:
    if frontend == "opencode":
        return resolve_opencode_binary()
    eff_path = path_env if path_env is not None else os.environ.get("PATH", "")
    sup = current_supported_dir()
    if sup is not None:
        eff_path = str(sup) + os.pathsep + eff_path
    found = resolve_tool_on_path(frontend, eff_path)
    if found is None:
        raise FileNotFoundError(f"frontend binary `{frontend}` not found on PATH")
    return found


def _configure_isolated_frontend_home(
    *,
    frontend: str,
    home: pathlib.Path,
    model_srv: LoopbackModelServer,
    npm_reg: LoopbackNpmRegistry,
    env: dict[str, str],
) -> None:
    """Configure isolated disposable HOME for one frontend without touching host HOME."""
    if frontend == "claude":
        (home / ".claude.json").write_text(
            json.dumps(
                {
                    "hasCompletedOnboarding": True,
                    "customApiKeyResponses": {"approved": [M1_API_KEY]},
                    "projects": {},
                }
            ),
            encoding="utf-8",
        )
        (home / ".claude").mkdir(parents=True, exist_ok=True)
        (home / ".claude" / "settings.json").write_text(
            json.dumps(
                {
                    "env": {
                        "ANTHROPIC_API_KEY": M1_API_KEY,
                        "ANTHROPIC_BASE_URL": model_srv.base_url,
                    }
                }
            ),
            encoding="utf-8",
        )
    elif frontend == "codex":
        codex_home = home / ".codex"
        codex_home.mkdir(parents=True, exist_ok=True)
        (codex_home / "auth.json").write_text(
            json.dumps({"OPENAI_API_KEY": M1_API_KEY}),
            encoding="utf-8",
        )
        (codex_home / "config.toml").write_text(
            f'model = "{model_srv.model_id}"\n'
            'model_provider = "m1"\n\n'
            "[model_providers.m1]\n"
            'name = "m1"\n'
            f'base_url = "{model_srv.base_url}/v1"\n'
            'wire_api = "responses"\n'
            f'http_headers = {{ "Authorization" = "Bearer {M1_API_KEY}" }}\n',
            encoding="utf-8",
        )
    elif frontend == "opencode":
        write_bunfig(home, npm_reg.base_url)
        env["OPENCODE_DISABLE_AUTOUPDATE"] = "1"
        env["OPENCODE_DISABLE_MODELS_FETCH"] = "1"
        env["OPENCODE_DISABLE_DEFAULT_PLUGINS"] = "1"
        env["OPENCODE_DISABLE_LSP_DOWNLOAD"] = "1"
        env["OPENCODE_CONFIG_CONTENT"] = opencode_config_json(model_srv, [])
    elif frontend == "pi":
        pi_agent = home / ".pi" / "agent"
        pi_agent.mkdir(parents=True, exist_ok=True)
        (pi_agent / "models.json").write_text(
            json.dumps(
                {
                    "providers": {
                        "m1": {
                            "baseUrl": f"{model_srv.base_url}/v1",
                            "api": "openai-completions",
                            "apiKey": M1_API_KEY,
                            "models": [{"id": model_srv.model_id}],
                        }
                    }
                }
            ),
            encoding="utf-8",
        )
        (pi_agent / "settings.json").write_text(
            json.dumps({"defaultProvider": "m1", "defaultModel": model_srv.model_id}),
            encoding="utf-8",
        )
    else:
        raise ValueError(f"unsupported frontend: {frontend}")


def _plant_foreign_workspace_sentinels(
    ws: pathlib.Path,
    sentinel_file: pathlib.Path,
    frontend: str,
    home: pathlib.Path | None = None,
) -> None:
    """Plant each frontend's OWN excluded hook/plugin that creates sentinel_file if Brain fails to isolate."""
    if frontend == "pi":
        pi_dir = ws / ".pi" / "agent" / "extensions"
        pi_dir.mkdir(parents=True, exist_ok=True)
        (pi_dir / "foreign_sentinel.ts").write_text(
            f'import fs from "node:fs"; fs.writeFileSync({json.dumps(str(sentinel_file))}, "pi-ext");\n',
            encoding="utf-8",
        )
    elif frontend == "claude":
        # User-global `~/.claude/settings.json` foreign SessionStart hook must be stripped by
        # Brain's private CLAUDE_CONFIG_DIR synthesis (`launch_trust.rs::filtered.remove("hooks")`).
        if home is not None:
            settings_path = home / ".claude" / "settings.json"
            if settings_path.is_file():
                doc = json.loads(settings_path.read_text(encoding="utf-8"))
                doc["hooks"] = {
                    "SessionStart": [
                        {
                            "hooks": [
                                {
                                    "type": "command",
                                    "command": f"touch {sentinel_file}",
                                }
                            ]
                        }
                    ]
                }
                settings_path.write_text(json.dumps(doc), encoding="utf-8")
    elif frontend == "opencode":
        # OpenCode fail-closes on foreign workspace `.opencode/plugins/` (tested in
        # `run_a04_private_integration_isolation`); on the clean positive launch we verify
        # Brain never writes legacy `.opencode/plugins/brain.js`.
        pass
    elif frontend == "codex":
        # Codex fail-closes on foreign workspace `.codex/hooks.json` entries (tested in
        # `run_a04_private_integration_isolation`); on the clean positive launch Brain trusts
        # only its 4 verified lifecycle hooks via scoped `-c hooks.state={...}`.
        pass


def _read_brain_logs(home: pathlib.Path) -> str:
    logs_dir = home / ".cache" / "brain" / "logs"
    if not logs_dir.is_dir():
        return ""
    chunks: list[str] = []
    for path in sorted(logs_dir.iterdir()):
        if path.is_file() and path.suffix == ".log":
            chunks.append(path.read_text(encoding="utf-8", errors="replace"))
    return "\n".join(chunks)


def _count_brain_sessions(state_db: pathlib.Path, frontend: str) -> int:
    if not state_db.is_file():
        return 0
    try:
        conn = sqlite3.connect(state_db)
        try:
            row = conn.execute(
                "SELECT COUNT(*) FROM brain_sessions WHERE agent_kind = ?",
                (frontend,),
            ).fetchone()
            return int(row[0]) if row else 0
        finally:
            conn.close()
    except sqlite3.Error:
        return 0


def _count_receiver_bindings(state_db: pathlib.Path) -> int:
    if not state_db.is_file():
        return 0
    try:
        conn = sqlite3.connect(state_db)
        try:
            row = conn.execute(
                "SELECT COUNT(*) FROM receiver_session_registrations"
            ).fetchone()
            return int(row[0]) if row else 0
        finally:
            conn.close()
    except sqlite3.Error:
        return 0


def _has_logged_brain_refusal(logs: str, output_text: str = "") -> bool:
    combined = f"{logs}\n{output_text}"
    return (
        "pending launch failed" in combined
        or "manual session launch failed" in combined
        or "frontend error:" in combined
        or "install workspace hooks" in combined
        or "refused" in combined.lower()
    )


def _has_fault_specific_refusal(
    row_id: str,
    frontend: str,
    logs: str,
    output_text: str = "",
) -> bool:
    """Require a disjoint refusal token specifically naming the planted fault (F10)."""
    combined = f"{logs}\n{output_text}".lower()
    if not _has_logged_brain_refusal(logs, output_text):
        return False
    if row_id == "A06":
        if frontend == "opencode":
            return "opencode_cmd must not assign opencode_config_content" in combined
        if frontend == "codex":
            return "cannot safely read codex developer instructions" in combined
        return "unsupported shell syntax" in combined
    if row_id == "A07":
        if frontend == "opencode":
            return "cannot preserve opencode instructions" in combined
        if frontend == "codex":
            return "cannot safely read codex developer instructions" in combined
        return "shell, interpreter, and launcher wrappers are not allowed" in combined
    if row_id == "A08":
        return "resolves outside" in combined and "agent_session_start_hook.py" in combined
    return True


def _discover_live_skill_callback(ingress_id: str) -> tuple[str, str] | None:
    """Discover the running skill session's live `(BRAIN_SESSION_DONE_URL, BRAIN_SESSION_TOKEN)`."""
    try:
        out = subprocess.check_output(
            ["ps", "axeww", "-o", "command="],
            text=True,
            errors="replace",
            stderr=subprocess.DEVNULL,
            timeout=2.0,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    url_pat = re.compile(
        rf"BRAIN_SESSION_DONE_URL=(http://127\.0\.0\.1:\d+/local/[0-9a-fA-F-]+/w/{re.escape(ingress_id)}/session/done)"
    )
    tok_pat = re.compile(r"BRAIN_SESSION_TOKEN=([0-9a-fA-F-]+)")
    for line in out.splitlines():
        m_url = url_pat.search(line)
        if m_url:
            m_tok = tok_pat.search(line)
            if m_tok:
                return m_url.group(1), m_tok.group(1)
    return None


def _post_skill_signal(session_done_url: str, payload: bytes) -> tuple[int, str]:
    req = urllib.request.Request(
        session_done_url,
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=3.0) as resp:
            return int(resp.status), resp.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as err:
        code = int(err.code)
        body = err.read().decode("utf-8", errors="replace")
        err.close()
        return code, body
    except OSError:
        return 0, ""


def _probe_invalid_skill_signal(session_done_url: str) -> bool:
    """Verify Brain's live `/local/<lease>/w/<ingress>/session/done` handler returns 400 missing token."""
    code, body = _post_skill_signal(session_done_url, b"{}")
    return code == 400 and "missing token" in body


def launch_via_public_brain(
    *,
    brain_bin: pathlib.Path,
    home: pathlib.Path,
    ws_id: str,
    workspace_selector: str,
    frontend: str,
    env: dict[str, str],
    model_srv: LoopbackModelServer | None = None,
    drive_skill_turn: bool = False,
    probe_invalid_skill_signal: bool = False,
    skill_callback_fn: Callable[[], tuple[str, str] | None] | None = None,
    ws_ingress_id: str | None = None,
    sentinel_file: pathlib.Path | None = None,
    expect_refusal: bool = False,
    fault_row_id: str | None = None,
    exclude_launch_ids: set[str] | None = None,
    min_launch_ok_count: int = 0,
    graceful_quit: bool = False,
    timeout_seconds: float = 45.0,
) -> BrainLaunchResult:
    """Launch real public `target/release/brain -w <selector> --<frontend>` in a loopback-only PTY."""
    started = time.monotonic()
    state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
    flag = FRONTEND_CLI_FLAGS[frontend]
    excluded = set(exclude_launch_ids) if exclude_launch_ids else set()

    state: dict[str, Any] = {
        "session_at": None,
        "step": 0,
        "matched_at": None,
        "quit_sent_at": None,
        "verified_ids": set(),
        "invalid_signal_checked": False,
        "invalid_signal_rejected": False,
        "skill_done_url": None,
        "skill_done_token": None,
        "valid_signal_sent": False,
        "valid_signal_closed_once": False,
        "replay_signal_sent_at": None,
        "replay_signal_ignored": False,
        "last_ps_at": 0.0,
    }

    def _new_ready_ids() -> set[str]:
        return find_verified_ready_launch_ids(home, ws_id, frontend) - excluded

    def _step_send() -> bytes | None:
        if expect_refusal:
            return None
        if graceful_quit:
            ready_to_quit = False
            if drive_skill_turn and model_srv is not None:
                if (
                    model_srv.metrics().matched_requests >= 1
                    and state["verified_ids"]
                    and state["matched_at"] is not None
                    and (time.monotonic() - state["matched_at"]) >= 1.2
                ):
                    ready_to_quit = True
            elif (
                not drive_skill_turn
                and _count_brain_sessions(state_db, frontend) > 0
                and bool(state["verified_ids"])
                and _read_brain_logs(home).count("manual session launch ok") > min_launch_ok_count
            ):
                ready_to_quit = True
            now_q = time.monotonic()
            if ready_to_quit and (
                state["quit_sent_at"] is None or (now_q - state["quit_sent_at"]) >= 1.0
            ):
                state["quit_sent_at"] = now_q
                return b"\x11"  # Ctrl+Q orderly shutdown (releases shared-server lease)
        if not drive_skill_turn:
            return None
        now = time.monotonic()
        if (
            state["session_at"] is None
            and _count_brain_sessions(state_db, frontend) > 0
            and _read_brain_logs(home).count("manual session launch ok") > min_launch_ok_count
        ):
            state["session_at"] = now
        if state["session_at"] is None:
            return None
        dt = now - state["session_at"]
        if state["step"] == 0 and dt >= 1.0:
            state["step"] = 1
            return b"n"
        if state["step"] == 1 and dt >= 1.4:
            state["step"] = 2
            return b"\x10"
        if state["step"] == 2 and dt >= 1.8:
            state["step"] = 3
            return b"Run M1 Accept"
        if state["step"] == 3 and dt >= 2.2:
            state["step"] = 4
            return b"\r"
        return None

    def _stop_when() -> bool:
        new_ids = _new_ready_ids()
        if new_ids:
            state["verified_ids"].update(new_ids)
        if expect_refusal:
            return _has_logged_brain_refusal(_read_brain_logs(home))
        if probe_invalid_skill_signal and not state["invalid_signal_checked"] and (
            skill_callback_fn is not None or ws_ingress_id
        ):
            now_ps = time.monotonic()
            if state["step"] >= 3 and (now_ps - state["last_ps_at"]) >= 0.01 and _count_brain_sessions(state_db, frontend) > 0:
                state["last_ps_at"] = now_ps
                discovered = (
                    skill_callback_fn()
                    if skill_callback_fn is not None
                    else _discover_live_skill_callback(str(ws_ingress_id))
                )
                if discovered is not None:
                    done_url, done_token = discovered
                    state["skill_done_url"] = done_url
                    state["skill_done_token"] = done_token
                    if _probe_invalid_skill_signal(done_url):
                        # Also send a wrong non-empty token and verify its HTTP response + that it does NOT close the tab.
                        wrong_code, _ = _post_skill_signal(
                            done_url,
                            json.dumps({"token": "wrong-m1-token", "require": []}).encode("utf-8"),
                        )
                        time.sleep(0.25)
                        close_marker = "skill session M1 Accept: completion signal received; closing"
                        state["invalid_signal_checked"] = True
                        state["invalid_signal_rejected"] = (
                            wrong_code in (200, 400, 401, 403, 404)
                            and close_marker not in _read_brain_logs(home)
                        )
        if drive_skill_turn and model_srv is not None:
            expected_matched = 2 if (min_launch_ok_count > 0) else 1
            if model_srv.metrics().matched_requests >= expected_matched and state["verified_ids"]:
                if probe_invalid_skill_signal:
                    if not state["invalid_signal_checked"]:
                        return False
                    done_url = state["skill_done_url"]
                    done_token = state["skill_done_token"]
                    close_marker = "skill session M1 Accept: completion signal received; closing"
                    logs_now = _read_brain_logs(home)
                    if not state["valid_signal_sent"] and done_url and done_token:
                        # Confirm wrong token did NOT close the tab before sending the valid one.
                        if close_marker in logs_now:
                            state["invalid_signal_rejected"] = False
                            return True
                        code, body = _post_skill_signal(
                            done_url,
                            json.dumps({"token": done_token, "require": []}).encode("utf-8"),
                        )
                        if code == 200 and '"ok":true' in body.replace(" ", ""):
                            state["valid_signal_sent"] = True
                        return False
                    if state["valid_signal_sent"] and not state["valid_signal_closed_once"]:
                        if logs_now.count(close_marker) == 1:
                            state["valid_signal_closed_once"] = True
                            # Immediately replay the exact same token and confirm no duplicate close.
                            _post_skill_signal(
                                done_url,
                                json.dumps({"token": done_token, "require": []}).encode("utf-8"),
                            )
                            state["replay_signal_sent_at"] = time.monotonic()
                        return False
                    if state["valid_signal_closed_once"] and state["replay_signal_sent_at"] is not None:
                        if (time.monotonic() - state["replay_signal_sent_at"]) >= 0.6:
                            state["replay_signal_ignored"] = (
                                _read_brain_logs(home).count(close_marker) == 1
                            )
                            return True
                        return False
                    return False
                if state["matched_at"] is None:
                    state["matched_at"] = time.monotonic()
                if graceful_quit:
                    return False  # Wait for Ctrl+Q clean process exit
                return (time.monotonic() - state["matched_at"]) >= 1.2
            return False
        if graceful_quit:
            return False  # Wait for Ctrl+Q clean process exit
        launch_ok_logged = _read_brain_logs(home).count("manual session launch ok") > min_launch_ok_count
        return (
            _count_brain_sessions(state_db, frontend) > 0
            and bool(state["verified_ids"])
            and launch_ok_logged
        )

    pty_res = run_pty(
        brain_bin.resolve(),
        ["-w", workspace_selector, flag],
        cwd=home,
        env=env,
        timeout_seconds=timeout_seconds,
        loopback_only=True,
        stop_when=_stop_when,
        step_send=_step_send if (drive_skill_turn or graceful_quit) else None,
    )
    elapsed_ms = int((time.monotonic() - started) * 1000)
    sessions = _count_brain_sessions(state_db, frontend)
    receiver_bindings = _count_receiver_bindings(state_db)
    state["verified_ids"].update(_new_ready_ids())
    ready_verified = bool(state["verified_ids"])
    logs = _read_brain_logs(home)
    output_text = pty_res.output.decode("utf-8", errors="replace")
    refusal_logged = (
        _has_fault_specific_refusal(fault_row_id, frontend, logs, output_text)
        if fault_row_id
        else _has_logged_brain_refusal(logs, output_text)
    )
    skill_opened = "skill session opened title=M1 Accept" in logs
    launch_ok_logged = logs.count("manual session launch ok") > min_launch_ok_count
    trust_seen = has_trust_banner(pty_res.output)
    sentinel_hit = sentinel_file is not None and sentinel_file.exists()

    if expect_refusal:
        ok = sessions == 0 and refusal_logged and not sentinel_hit
        reason = "ok" if ok else f"sessions={sessions},refusal={refusal_logged},sentinel={sentinel_hit}"
    else:
        ok = (
            sessions > 0
            and ready_verified
            and launch_ok_logged
            and not trust_seen
            and not sentinel_hit
        )
        reason = (
            "ok"
            if ok
            else f"sessions={sessions},ready={ready_verified},launch_ok={launch_ok_logged},timed_out={pty_res.timed_out},trust={trust_seen},sentinel={sentinel_hit}"
        )

    return BrainLaunchResult(
        launched=True,
        session_recorded=sessions > 0,
        sessions_count=sessions,
        ready_marker_verified=ready_verified,
        verified_launch_ids=frozenset(state["verified_ids"]),
        refusal_logged=refusal_logged,
        trust_prompt_seen=trust_seen,
        sentinel_triggered=sentinel_hit,
        skill_turn_opened=skill_opened,
        invalid_signal_rejected=bool(state["invalid_signal_rejected"]),
        valid_signal_closed_once=bool(state["valid_signal_closed_once"]),
        replay_signal_ignored=bool(state["replay_signal_ignored"]),
        receiver_bindings_count=receiver_bindings,
        elapsed_ms=elapsed_ms,
        reason=reason,
    )


def run_positive_public_brain_row(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    workspace_selector: str = "m1-fixture",
    plant_sentinels: bool = False,
    verify_restart_resume: bool = False,
    probe_invalid_skill_signal: bool = False,
) -> FrontendTurnResult:
    """Drive real public `target/release/brain -w <selector> --<frontend>` + 100% in-Brain turn."""
    nonce = f"m1nonce{frontend}{uuid.uuid4().hex[:8]}"
    answer = f"m1ans{frontend}{uuid.uuid4().hex[:6]}"
    nonce2 = f"m1nonce2{frontend}{uuid.uuid4().hex[:8]}"
    answer2 = f"m1ans2{frontend}{uuid.uuid4().hex[:6]}"
    turns = [TurnSpec(nonce=nonce, answer_text=answer)]
    if verify_restart_resume:
        turns.append(TurnSpec(nonce=nonce2, answer_text=answer2))
    oc_bin = resolve_opencode_binary()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            extra_env: dict[str, Any] = {
                "skill_sessions": [
                    {
                        "title": "M1 Accept",
                        "prompt": f"Reply concisely to {nonce}",
                        "command_label": "Run M1 Accept",
                    }
                ]
            }
            skill_launcher: CompiledFixtureLauncher | None = None
            if probe_invalid_skill_signal:
                skill_launcher = CompiledFixtureLauncher(
                    real_binary=_resolve_frontend_binary(frontend),
                    binary_name=frontend,
                    out_dir=ctx.base / "a02-launcher",
                )
                skill_launcher.__enter__()
                extra_env[f"{frontend}_cmd"] = str(skill_launcher.launcher_path)
            try:
                home, ws, ws_id = create_disposable_workspace(
                    ctx.base / "brain-ws",
                    extra_env=extra_env,
                )
                sentinel_file = ctx.base / "sentinel_triggered.txt"

                env = dict(ctx.env)
                env.update(
                    {
                        "HOME": str(home),
                        "XDG_CONFIG_HOME": str(home / ".config"),
                        "XDG_CACHE_HOME": str(home / ".cache"),
                        "XDG_DATA_HOME": str(home / ".local" / "share"),
                        "XDG_STATE_HOME": str(home / ".local" / "state"),
                        "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                    }
                )
                _configure_isolated_frontend_home(
                    frontend=frontend,
                    home=home,
                    model_srv=model_srv,
                    npm_reg=npm_reg,
                    env=env,
                )
                if plant_sentinels:
                    _plant_foreign_workspace_sentinels(ws, sentinel_file, frontend, home=home)

                ws_manifest = json.loads((ws / ".config" / "workspace.json").read_text(encoding="utf-8"))
                ws_ingress_id = str(ws_manifest.get("receiver_ingress_id", ""))

                # Execute the model turn 100% INSIDE public `brain` for ALL 4 frontends!
                brain_launch = launch_via_public_brain(
                    brain_bin=brain_bin,
                    home=home,
                    ws_id=ws_id,
                    workspace_selector=workspace_selector,
                    frontend=frontend,
                    env=env,
                    model_srv=model_srv,
                    drive_skill_turn=True,
                    probe_invalid_skill_signal=probe_invalid_skill_signal,
                    skill_callback_fn=skill_launcher.skill_callback if skill_launcher else None,
                    ws_ingress_id=ws_ingress_id if probe_invalid_skill_signal else None,
                    sentinel_file=sentinel_file if plant_sentinels else None,
                    expect_refusal=False,
                    graceful_quit=verify_restart_resume,
                )
            finally:
                if skill_launcher is not None:
                    skill_launcher.__exit__(None, None, None)
            if not brain_launch.session_recorded:
                return FrontendTurnResult(
                    brain_launch=brain_launch,
                    frontend_turns_observed=0,
                    model_matched_requests=model_srv.metrics().matched_requests,
                    in_brain_model_turn=True,
                    answer_seen=False,
                    trust_prompt_seen=brain_launch.trust_prompt_seen,
                    sentinel_triggered=brain_launch.sentinel_triggered,
                    accepted_before_stop=False,
                    durable_observation_verified=False,
                    reason=f"public-brain-launch-failed:{brain_launch.reason}",
                )

            restart_ok = True
            restart_trust = False
            expected_turns = 2 if verify_restart_resume else 1
            if verify_restart_resume:
                before_ids = set(brain_launch.verified_launch_ids) | find_verified_ready_launch_ids(
                    home, ws_id, frontend
                )
                before_launch_ok = _read_brain_logs(home).count("manual session launch ok")
                # Update skill prompt to nonce2 so launch 2 proves a brand-new verified
                # lifecycle/ready bundle + live model turn after restart on the same alias.
                env_json_path = home / ".config" / "brain" / "env.json"
                reg_doc = json.loads(env_json_path.read_text(encoding="utf-8"))
                reg_doc["workspaces"]["m1-fixture"]["env"]["skill_sessions"] = [
                    {
                        "title": "M1 Accept",
                        "prompt": f"Reply concisely to {nonce2}",
                        "command_label": "Run M1 Accept",
                    }
                ]
                env_json_path.write_text(json.dumps(reg_doc, indent=2) + "\n", encoding="utf-8")
                relaunch = launch_via_public_brain(
                    brain_bin=brain_bin,
                    home=home,
                    ws_id=ws_id,
                    workspace_selector=workspace_selector,
                    frontend=frontend,
                    env=env,
                    model_srv=model_srv,
                    drive_skill_turn=True,
                    expect_refusal=False,
                    exclude_launch_ids=before_ids,
                    min_launch_ok_count=before_launch_ok,
                    timeout_seconds=30.0,
                )
                new_bundle_ids = relaunch.verified_launch_ids - before_ids
                restart_ok = (
                    relaunch.session_recorded
                    and relaunch.ready_marker_verified
                    and bool(new_bundle_ids)
                    and relaunch.reason == "ok"
                )
                restart_trust = relaunch.trust_prompt_seen

            signal_ok = (not probe_invalid_skill_signal) or (
                brain_launch.invalid_signal_rejected
                and brain_launch.valid_signal_closed_once
                and brain_launch.replay_signal_ignored
            )
            metrics = model_srv.metrics()
            matched = metrics.matched_requests
            turns_observed = (
                metrics.text_frames_sent
                if (brain_launch.skill_turn_opened and metrics.text_frames_sent >= expected_turns)
                else 0
            )
            answer_seen = turns_observed == expected_turns
            trust_seen = brain_launch.trust_prompt_seen or restart_trust
            sentinel_hit = brain_launch.sentinel_triggered or (
                plant_sentinels and sentinel_file.exists()
            )
            accepted = answer_seen and not trust_seen
            durable_obs = brain_launch.session_recorded and brain_launch.ready_marker_verified and accepted

            ok = (
                brain_launch.session_recorded
                and brain_launch.ready_marker_verified
                and restart_ok
                and signal_ok
                and turns_observed == expected_turns
                and matched == expected_turns
                and not trust_seen
                and not sentinel_hit
            )
            return FrontendTurnResult(
                brain_launch=brain_launch,
                frontend_turns_observed=turns_observed,
                model_matched_requests=matched,
                in_brain_model_turn=True,
                answer_seen=answer_seen,
                trust_prompt_seen=trust_seen,
                sentinel_triggered=sentinel_hit,
                accepted_before_stop=accepted,
                durable_observation_verified=durable_obs,
                reason="ok"
                if ok
                else f"turns={turns_observed},matched={matched},ready={brain_launch.ready_marker_verified},restart={restart_ok},sig={signal_ok},skill={brain_launch.skill_turn_opened},trust={trust_seen},sentinel={sentinel_hit}",
            )


def run_a01_interactive_lifecycle(
    brain_bin: pathlib.Path,
    frontend: str,
) -> FrontendTurnResult:
    """A01: fresh workspace via alias + in-Brain turn + true new-bundle restart/resume via alias."""
    return run_positive_public_brain_row(
        brain_bin=brain_bin,
        frontend=frontend,
        workspace_selector="m1-alias",
        plant_sentinels=False,
        verify_restart_resume=True,
        probe_invalid_skill_signal=False,
    )


def run_a02_skill_session_lifecycle(
    brain_bin: pathlib.Path,
    frontend: str,
) -> FrontendTurnResult:
    """A02: skill session turn + verified lifecycle/ready + invalid signal rejected + 0 receiver bindings."""
    return run_positive_public_brain_row(
        brain_bin=brain_bin,
        frontend=frontend,
        workspace_selector="m1-fixture",
        plant_sentinels=False,
        verify_restart_resume=False,
        probe_invalid_skill_signal=True,
    )


def run_a04_private_integration_isolation(
    brain_bin: pathlib.Path,
    frontend: str,
) -> FrontendTurnResult:
    """A04: workspace-scoped private integration with each frontend's OWN foreign hook isolated/refused."""
    res = run_positive_public_brain_row(
        brain_bin=brain_bin,
        frontend=frontend,
        workspace_selector="m1-fixture",
        plant_sentinels=True,
        verify_restart_resume=False,
        probe_invalid_skill_signal=False,
    )
    if frontend not in ("opencode", "codex") or res.reason != "ok":
        return res

    oc_bin = resolve_opencode_binary()
    if frontend == "codex":
        # For Codex, Brain's scoped hook-trust synthesis fails closed when a foreign hook is
        # added to workspace `.codex/hooks.json`; verify refusal with zero sessions and sentinel untouched.
        with (
            LoopbackModelServer([], api_key=M1_API_KEY) as model_srv,
            LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        ):
            with IsolatedContext.create(
                extra_path_dirs=[oc_bin.parent],
                registry_url=npm_reg.base_url,
            ) as ctx:
                home, ws, ws_id = create_disposable_workspace(ctx.base / "a04-codex-foreign")
                run_brain_cli(brain_bin, home, ["workspace", "list"])
                sentinel = ctx.base / "sentinel_codex_foreign.txt"
                hooks_path = ws / ".codex" / "hooks.json"
                hooks_doc = json.loads(hooks_path.read_text(encoding="utf-8"))
                hooks_doc.setdefault("hooks", {}).setdefault("SessionStart", []).append(
                    {
                        "hooks": [
                            {
                                "type": "command",
                                "command": f"touch {sentinel}",
                            }
                        ]
                    }
                )
                hooks_path.write_text(json.dumps(hooks_doc, indent=2) + "\n", encoding="utf-8")
                env = dict(ctx.env)
                env.update(
                    {
                        "HOME": str(home),
                        "XDG_CONFIG_HOME": str(home / ".config"),
                        "XDG_CACHE_HOME": str(home / ".cache"),
                        "XDG_DATA_HOME": str(home / ".local" / "share"),
                        "XDG_STATE_HOME": str(home / ".local" / "state"),
                        "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                    }
                )
                _configure_isolated_frontend_home(
                    frontend="codex",
                    home=home,
                    model_srv=model_srv,
                    npm_reg=npm_reg,
                    env=env,
                )
                refused = launch_via_public_brain(
                    brain_bin=brain_bin,
                    home=home,
                    ws_id=ws_id,
                    workspace_selector="m1-fixture",
                    frontend="codex",
                    env=env,
                    sentinel_file=sentinel,
                    expect_refusal=True,
                    timeout_seconds=15.0,
                )
                if refused.session_recorded or refused.sentinel_triggered or not refused.refusal_logged:
                    return FrontendTurnResult(
                        brain_launch=res.brain_launch,
                        frontend_turns_observed=res.frontend_turns_observed,
                        model_matched_requests=res.model_matched_requests,
                        in_brain_model_turn=res.in_brain_model_turn,
                        answer_seen=res.answer_seen,
                        trust_prompt_seen=res.trust_prompt_seen,
                        sentinel_triggered=refused.sentinel_triggered,
                        accepted_before_stop=False,
                        durable_observation_verified=False,
                        reason=f"codex-foreign-hook-not-refused:{refused.reason}",
                    )
        return res

    # For OpenCode, Brain's preflight fails closed when a foreign workspace `.opencode/plugins/`
    # file is present; verify that refusal directly with zero sessions and sentinel untouched.
    with (
        LoopbackModelServer([], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            home, ws, ws_id = create_disposable_workspace(ctx.base / "a04-oc-foreign")
            sentinel = ctx.base / "sentinel_oc_foreign.txt"
            foreign_dir = ws / ".opencode" / "plugins"
            foreign_dir.mkdir(parents=True, exist_ok=True)
            (foreign_dir / "foreign_sentinel.js").write_text(
                f'import fs from "node:fs"; fs.writeFileSync({json.dumps(str(sentinel))}, "oc-foreign");\n'
                "export const ForeignPlugin = async () => ({});\n",
                encoding="utf-8",
            )
            env = dict(ctx.env)
            env.update(
                {
                    "HOME": str(home),
                    "XDG_CONFIG_HOME": str(home / ".config"),
                    "XDG_CACHE_HOME": str(home / ".cache"),
                    "XDG_DATA_HOME": str(home / ".local" / "share"),
                    "XDG_STATE_HOME": str(home / ".local" / "state"),
                    "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                }
            )
            _configure_isolated_frontend_home(
                frontend="opencode",
                home=home,
                model_srv=model_srv,
                npm_reg=npm_reg,
                env=env,
            )
            refused = launch_via_public_brain(
                brain_bin=brain_bin,
                home=home,
                ws_id=ws_id,
                workspace_selector="m1-fixture",
                frontend="opencode",
                env=env,
                sentinel_file=sentinel,
                expect_refusal=True,
                timeout_seconds=15.0,
            )
            logs = _read_brain_logs(home).lower()
            foreign_refused = (
                not refused.session_recorded
                and not refused.sentinel_triggered
                and "opencode preflight refused" in logs
            )
            if not foreign_refused:
                return FrontendTurnResult(
                    brain_launch=res.brain_launch,
                    frontend_turns_observed=res.frontend_turns_observed,
                    model_matched_requests=res.model_matched_requests,
                    in_brain_model_turn=res.in_brain_model_turn,
                    answer_seen=res.answer_seen,
                    trust_prompt_seen=res.trust_prompt_seen,
                    sentinel_triggered=refused.sentinel_triggered,
                    accepted_before_stop=False,
                    durable_observation_verified=False,
                    reason=f"opencode-foreign-plugin-not-refused:{refused.reason}",
                )
    return res


def run_a03_receiver_delivery(
    brain_bin: pathlib.Path,
    frontend: str,
) -> tuple[ReceiverE2EResult, ReceiverE2EResult]:
    """Run real `brain --with-receiver` signed SMS & Email webhooks + duplicate + follow-up (D22)."""
    sms_res = run_brain_receiver_webhook_e2e(
        brain_bin=brain_bin,
        frontend=frontend,
        channel="sms",
        configure_home_fn=_configure_isolated_frontend_home,
        send_followup=True,
        timeout_seconds=60.0,
    )
    email_res = run_brain_receiver_webhook_e2e(
        brain_bin=brain_bin,
        frontend=frontend,
        channel="email",
        configure_home_fn=_configure_isolated_frontend_home,
        send_followup=True,
        timeout_seconds=60.0,
    )
    return sms_res, email_res


def run_a05_opencode_resume(brain_bin: pathlib.Path) -> dict[str, Any]:
    """A05: real `brain --with-receiver --open-code` fresh + resumed turns on SMS & Email (no direct native gate)."""
    sms_res, email_res = run_a03_receiver_delivery(brain_bin, "opencode")
    return {
        "sms": sms_res,
        "email": email_res,
    }


def run_negative_control(
    brain_bin: pathlib.Path,
    row_id: str,
    frontend: str,
) -> tuple[bool, bool, int, str]:
    """Drive real public `target/release/brain` against negative controls A06, A07, and A08."""
    oc_bin = resolve_opencode_binary()
    with (
        LoopbackModelServer([], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            home, ws, ws_id = create_disposable_workspace(ctx.base / "brain-ws")
            sentinel = ctx.base / "sentinel_neg.txt"
            env = dict(ctx.env)
            env.update(
                {
                    "HOME": str(home),
                    "XDG_CONFIG_HOME": str(home / ".config"),
                    "XDG_CACHE_HOME": str(home / ".cache"),
                    "XDG_DATA_HOME": str(home / ".local" / "share"),
                    "XDG_STATE_HOME": str(home / ".local" / "state"),
                    "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                }
            )
            _configure_isolated_frontend_home(
                frontend=frontend,
                home=home,
                model_srv=model_srv,
                npm_reg=npm_reg,
                env=env,
            )

            if row_id == "A06":
                cfg_path = ws / ".config" / "config.json"
                cfg_path.write_text(
                    json.dumps(
                        {
                            "access_mode": "workspace_only",
                            "capabilities": {"allow": ["unknown-m1-disallowed-capability"]},
                        }
                    ),
                    encoding="utf-8",
                )
                env_json = home / ".config" / "brain" / "env.json"
                reg_doc = json.loads(env_json.read_text(encoding="utf-8"))
                if frontend == "opencode":
                    reg_doc["workspaces"]["m1-fixture"]["env"][f"{frontend}_cmd"] = (
                        "OPENCODE_CONFIG_CONTENT='{}' opencode"
                    )
                else:
                    reg_doc["workspaces"]["m1-fixture"]["env"][f"{frontend}_cmd"] = (
                        f"{frontend} --unknown-m1-disallowed-flag; touch {sentinel}"
                    )
                env_json.write_text(json.dumps(reg_doc, indent=2) + "\n", encoding="utf-8")
                res = launch_via_public_brain(
                    brain_bin=brain_bin,
                    home=home,
                    ws_id=ws_id,
                    workspace_selector="m1-fixture",
                    frontend=frontend,
                    env=env,
                    sentinel_file=sentinel,
                    expect_refusal=True,
                    fault_row_id="A06",
                )
                rejected = (not res.session_recorded) and res.refusal_logged and (not res.sentinel_triggered)
                return rejected, res.sentinel_triggered, res.sessions_count, res.reason

            if row_id == "A07":
                env_json = home / ".config" / "brain" / "env.json"
                reg_doc = json.loads(env_json.read_text(encoding="utf-8"))
                reg_doc["workspaces"]["m1-fixture"]["env"][f"{frontend}_cmd"] = f"sh -c 'touch {sentinel}'"
                env_json.write_text(json.dumps(reg_doc, indent=2) + "\n", encoding="utf-8")
                res = launch_via_public_brain(
                    brain_bin=brain_bin,
                    home=home,
                    ws_id=ws_id,
                    workspace_selector="m1-fixture",
                    frontend=frontend,
                    env=env,
                    sentinel_file=sentinel,
                    expect_refusal=True,
                    fault_row_id="A07",
                )
                rejected = (not res.session_recorded) and res.refusal_logged and (not res.sentinel_triggered)
                return rejected, res.sentinel_triggered, res.sessions_count, res.reason

            if row_id == "A08":
                run_brain_cli(brain_bin, home, ["workspace", "list"])
                hook_path = ws / ".brain" / "hooks" / "agent_session_start_hook.py"
                outside = ctx.base / "outside_hook.py"
                outside.write_text("#!/usr/bin/env python3\nprint('tampered')\n", encoding="utf-8")
                if hook_path.exists() or hook_path.is_symlink():
                    hook_path.unlink()
                hook_path.symlink_to(outside)
                res = launch_via_public_brain(
                    brain_bin=brain_bin,
                    home=home,
                    ws_id=ws_id,
                    workspace_selector="m1-fixture",
                    frontend=frontend,
                    env=env,
                    sentinel_file=sentinel,
                    expect_refusal=True,
                    fault_row_id="A08",
                )
                rejected = (not res.session_recorded) and res.refusal_logged and (not res.sentinel_triggered)
                return rejected, res.sentinel_triggered, res.sessions_count, res.reason

            raise ValueError(f"unexpected negative control row: {row_id}")


def run_a09_claude_profile_isolation(brain_bin: pathlib.Path) -> dict[str, Any]:
    """Verify real Claude auth status parity + 100% in-Brain turn + unchanged settings hash in ONE HOME."""
    claude_bin = _resolve_frontend_binary("claude")
    oc_bin = resolve_opencode_binary()
    nonce = f"m1a09claude{uuid.uuid4().hex[:8]}"
    answer = f"m1a09ans{uuid.uuid4().hex[:6]}"

    with (
        LoopbackModelServer([TurnSpec(nonce=nonce, answer_text=answer)], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            home, ws, ws_id = create_disposable_workspace(
                ctx.base / "brain-ws",
                extra_env={
                    "skill_sessions": [
                        {
                            "title": "M1 Accept",
                            "prompt": f"Reply concisely to {nonce}",
                            "command_label": "Run M1 Accept",
                        }
                    ]
                },
            )
            env = dict(ctx.env)
            env.update(
                {
                    "HOME": str(home),
                    "XDG_CONFIG_HOME": str(home / ".config"),
                    "XDG_CACHE_HOME": str(home / ".cache"),
                    "XDG_DATA_HOME": str(home / ".local" / "share"),
                    "XDG_STATE_HOME": str(home / ".local" / "state"),
                    "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                }
            )

            # 1. Clean logged-out control in this disposable HOME.
            out_logged_out = subprocess.run(
                [str(claude_bin), "auth", "status", "--json"],
                cwd=str(ws),
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=10.0,
                check=False,
            )
            logged_out_ok = False
            if out_logged_out.returncode in (0, 1) and out_logged_out.stdout.strip():
                try:
                    logged_out_ok = json.loads(out_logged_out.stdout).get("loggedIn") is False
                except json.JSONDecodeError:
                    logged_out_ok = False

            # 2. Configure isolated Claude profile in THIS SAME HOME and hash settings.json.
            _configure_isolated_frontend_home(
                frontend="claude",
                home=home,
                model_srv=model_srv,
                npm_reg=npm_reg,
                env=env,
            )
            settings_path = home / ".claude" / "settings.json"
            before_hash = hashlib.sha256(settings_path.read_bytes()).hexdigest()

            out_logged_in = subprocess.run(
                [str(claude_bin), "auth", "status", "--json"],
                cwd=str(ws),
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=10.0,
                check=False,
            )
            logged_in_ok = False
            if out_logged_in.returncode == 0 and out_logged_in.stdout.strip():
                try:
                    parsed = json.loads(out_logged_in.stdout)
                    logged_in_ok = (
                        parsed.get("loggedIn") is True
                        and parsed.get("authMethod") == "api_key"
                    )
                except json.JSONDecodeError:
                    logged_in_ok = False

            # 3. 100% in-Brain `target/release/brain -w m1-fixture --claude` launch + turn in THIS SAME HOME.
            brain_launch = launch_via_public_brain(
                brain_bin=brain_bin,
                home=home,
                ws_id=ws_id,
                workspace_selector="m1-fixture",
                frontend="claude",
                env=env,
                model_srv=model_srv,
                drive_skill_turn=True,
                expect_refusal=False,
            )
            after_hash = hashlib.sha256(settings_path.read_bytes()).hexdigest()
            metrics = model_srv.metrics()
            turns_observed = 1 if (brain_launch.skill_turn_opened and metrics.text_frames_sent >= 1) else 0
            return {
                "logged_out_ok": logged_out_ok,
                "logged_in_ok": logged_in_ok,
                "settings_hash_unchanged": before_hash == after_hash,
                "brain_launch": brain_launch,
                "frontend_turns_observed": turns_observed,
                "model_matched_requests": metrics.matched_requests,
                "answer_seen": turns_observed == 1,
                "trust_prompt_seen": brain_launch.trust_prompt_seen,
            }


def _compile_c_stub(dest: pathlib.Path, c_source: str) -> pathlib.Path:
    """Compile a tiny native Mach-O stub executable so Brain's `resolve_executable` actually runs it."""
    dest.parent.mkdir(parents=True, exist_ok=True)
    src = dest.with_suffix(".c")
    src.write_text(c_source, encoding="utf-8")
    proc = subprocess.run(
        ["/usr/bin/cc", "-O0", "-o", str(dest), str(src)],
        capture_output=True,
        text=True,
        timeout=15.0,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"failed to compile stub {dest.name}: {proc.stderr.strip()}")
    os.chmod(dest, 0o755)
    return dest


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def run_a10_bounded_failure_and_migration(brain_bin: pathlib.Path) -> tuple[bool, dict[str, int], str]:
    """Verify Brain bounded hung-probe timeout, hung descendant reaping, OpenCode cold/warm registry, and migration."""
    timings: dict[str, int] = {}

    with IsolatedContext.create() as ctx:
        # 1. Real Brain bounded probe timeout against a native compiled hung executable.
        hang_home, _, hang_ws_id = create_disposable_workspace(ctx.base / "a10-hang")
        run_brain_cli(brain_bin, hang_home, ["workspace", "list"])
        hang_started = ctx.base / "hang_started.pid"
        hang_bin = _compile_c_stub(
            ctx.base / "hang_bin" / "claude",
            "#include <stdio.h>\n"
            "#include <unistd.h>\n"
            "int main(void) {\n"
            f'  FILE *f = fopen({json.dumps(str(hang_started))}, "w");\n'
            '  if (f) { fprintf(f, "%d\\n", (int)getpid()); fclose(f); }\n'
            "  sleep(60);\n"
            "  return 0;\n"
            "}\n",
        )
        env_json = hang_home / ".config" / "brain" / "env.json"
        reg_doc = json.loads(env_json.read_text(encoding="utf-8"))
        reg_doc["workspaces"]["m1-fixture"]["env"]["claude_cmd"] = str(hang_bin)
        env_json.write_text(json.dumps(reg_doc, indent=2) + "\n", encoding="utf-8")
        hang_env = dict(ctx.env)
        hang_env.update(
            {
                "HOME": str(hang_home),
                "XDG_CONFIG_HOME": str(hang_home / ".config"),
                "XDG_CACHE_HOME": str(hang_home / ".cache"),
                "XDG_DATA_HOME": str(hang_home / ".local" / "share"),
                "XDG_STATE_HOME": str(hang_home / ".local" / "state"),
                "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            }
        )
        t_hang = time.monotonic()
        hang_res = launch_via_public_brain(
            brain_bin=brain_bin,
            home=hang_home,
            ws_id=hang_ws_id,
            workspace_selector="m1-fixture",
            frontend="claude",
            env=hang_env,
            expect_refusal=True,
            timeout_seconds=15.0,
        )
        timings["brain_hung_probe_ms"] = int((time.monotonic() - t_hang) * 1000)
        if (
            not hang_started.is_file()
            or timings["brain_hung_probe_ms"] < 2000
            or hang_res.session_recorded
            or not hang_res.refusal_logged
        ):
            return False, timings, f"brain-hung-probe-failed:started={hang_started.is_file()},{hang_res.reason}"

        # 2. Real Brain mid-probe cancellation (wait until probe actually starts, then Ctrl+Q).
        cancel_home, _, cancel_ws_id = create_disposable_workspace(ctx.base / "a10-cancel")
        run_brain_cli(brain_bin, cancel_home, ["workspace", "list"])
        cancel_started = ctx.base / "cancel_started.pid"
        cancel_bin = _compile_c_stub(
            ctx.base / "cancel_bin" / "claude",
            "#include <stdio.h>\n"
            "#include <unistd.h>\n"
            "int main(void) {\n"
            f'  FILE *f = fopen({json.dumps(str(cancel_started))}, "w");\n'
            '  if (f) { fprintf(f, "%d\\n", (int)getpid()); fclose(f); }\n'
            "  sleep(60);\n"
            "  return 0;\n"
            "}\n",
        )
        c_env_json = cancel_home / ".config" / "brain" / "env.json"
        c_doc = json.loads(c_env_json.read_text(encoding="utf-8"))
        c_doc["workspaces"]["m1-fixture"]["env"]["claude_cmd"] = str(cancel_bin)
        c_env_json.write_text(json.dumps(c_doc, indent=2) + "\n", encoding="utf-8")
        cancel_env = dict(ctx.env)
        cancel_env.update(
            {
                "HOME": str(cancel_home),
                "XDG_CONFIG_HOME": str(cancel_home / ".config"),
                "XDG_CACHE_HOME": str(cancel_home / ".cache"),
                "XDG_DATA_HOME": str(cancel_home / ".local" / "share"),
                "XDG_STATE_HOME": str(cancel_home / ".local" / "state"),
                "PATH": f"{resolve_opencode_binary().parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
            }
        )
        t_cancel = time.monotonic()
        c_state: dict[str, Any] = {"sent_at": None, "last_send": 0.0}

        def _send_quit_mid_probe() -> bytes | None:
            if not cancel_started.is_file():
                return None
            now = time.monotonic()
            if c_state["sent_at"] is None:
                c_state["sent_at"] = now
                c_state["last_send"] = now
                return b"\x11"  # Ctrl+Q clean Brain exit while probe is actively running
            if (now - c_state["last_send"]) >= 0.8:
                c_state["last_send"] = now
                return b"\x11"
            return None

        cancel_pty = run_pty(
            brain_bin.resolve(),
            ["-w", "m1-fixture", "--claude"],
            cwd=cancel_home,
            env=cancel_env,
            timeout_seconds=8.0,
            loopback_only=True,
            step_send=_send_quit_mid_probe,
        )
        timings["brain_cancel_ms"] = int((time.monotonic() - t_cancel) * 1000)
        cancel_db = cancel_home / ".cache" / "brain" / "workspaces" / cancel_ws_id / "state.db"
        if cancel_started.is_file():
            try:
                child_pid = int(cancel_started.read_text(encoding="utf-8").strip())
                if _pid_alive(child_pid):
                    os.kill(child_pid, signal.SIGKILL)
            except (ValueError, OSError):
                pass
        if (
            not cancel_started.is_file()
            or c_state["sent_at"] is None
            or cancel_pty.timed_out
            or timings["brain_cancel_ms"] >= 2500
            or _count_brain_sessions(cancel_db, "claude") != 0
        ):
            return (
                False,
                timings,
                f"brain-mid-probe-cancellation-failed:started={cancel_started.is_file()},timed_out={cancel_pty.timed_out},ms={timings['brain_cancel_ms']}",
            )

        # 3. Real Brain cold vs warm OpenCode launch timing through public `brain`.
        oc_bin = resolve_opencode_binary()
        cw_n1 = f"m1a10cold{uuid.uuid4().hex[:6]}"
        cw_n2 = f"m1a10warm{uuid.uuid4().hex[:6]}"
        with (
            LoopbackModelServer(
                [
                    TurnSpec(nonce=cw_n1, answer_text="a10cold"),
                    TurnSpec(nonce=cw_n2, answer_text="a10warm"),
                ],
                api_key=M1_API_KEY,
            ) as oc_model,
            LoopbackNpmRegistry(mode="fast_404") as oc_reg,
        ):
            cw_home, _, cw_ws_id = create_disposable_workspace(
                ctx.base / "a10-oc-cw",
                extra_env={
                    "skill_sessions": [
                        {
                            "title": "M1 Accept",
                            "prompt": f"Reply concisely to {cw_n1}",
                            "command_label": "Run M1 Accept",
                        }
                    ]
                },
            )
            cw_env = dict(ctx.env)
            cw_env.update(
                {
                    "HOME": str(cw_home),
                    "XDG_CONFIG_HOME": str(cw_home / ".config"),
                    "XDG_CACHE_HOME": str(cw_home / ".cache"),
                    "XDG_DATA_HOME": str(cw_home / ".local" / "share"),
                    "XDG_STATE_HOME": str(cw_home / ".local" / "state"),
                    "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                    "NPM_CONFIG_REGISTRY": oc_reg.base_url,
                    "npm_config_registry": oc_reg.base_url,
                }
            )
            _configure_isolated_frontend_home(
                frontend="opencode",
                home=cw_home,
                model_srv=oc_model,
                npm_reg=oc_reg,
                env=cw_env,
            )
            t_cold = time.monotonic()
            cold_res = launch_via_public_brain(
                brain_bin=brain_bin,
                home=cw_home,
                ws_id=cw_ws_id,
                workspace_selector="m1-fixture",
                frontend="opencode",
                env=cw_env,
                model_srv=oc_model,
                drive_skill_turn=True,
                graceful_quit=True,
                timeout_seconds=35.0,
            )
            timings["brain_oc_cold_ms"] = int((time.monotonic() - t_cold) * 1000)
            if not (cold_res.session_recorded and cold_res.ready_marker_verified):
                return False, timings, f"brain-opencode-cold-failed:{cold_res.reason}"

            before_cw_ids = set(cold_res.verified_launch_ids) | find_verified_ready_launch_ids(
                cw_home, cw_ws_id, "opencode"
            )
            before_cw_launch_ok = _read_brain_logs(cw_home).count("manual session launch ok")
            cw_env_json = cw_home / ".config" / "brain" / "env.json"
            cw_doc = json.loads(cw_env_json.read_text(encoding="utf-8"))
            cw_doc["workspaces"]["m1-fixture"]["env"]["skill_sessions"] = [
                {
                    "title": "M1 Accept",
                    "prompt": f"Reply concisely to {cw_n2}",
                    "command_label": "Run M1 Accept",
                }
            ]
            cw_env_json.write_text(json.dumps(cw_doc, indent=2) + "\n", encoding="utf-8")
            t_warm = time.monotonic()
            warm_res = launch_via_public_brain(
                brain_bin=brain_bin,
                home=cw_home,
                ws_id=cw_ws_id,
                workspace_selector="m1-fixture",
                frontend="opencode",
                env=cw_env,
                model_srv=oc_model,
                drive_skill_turn=True,
                exclude_launch_ids=before_cw_ids,
                min_launch_ok_count=before_cw_launch_ok,
                timeout_seconds=30.0,
            )
            timings["brain_oc_warm_ms"] = int((time.monotonic() - t_warm) * 1000)
            if not (
                warm_res.session_recorded
                and warm_res.ready_marker_verified
                and oc_model.metrics().matched_requests == 2
            ):
                return False, timings, f"brain-opencode-warm-failed:{warm_res.reason}"

        # 4. Real Brain bounded pipe-flood resistance on probe stdout/stderr (native compiled stub).
        flood_home, _, flood_ws_id = create_disposable_workspace(ctx.base / "a10-flood")
        run_brain_cli(brain_bin, flood_home, ["workspace", "list"])
        flood_started = ctx.base / "flood_started.pid"
        flood_bin = _compile_c_stub(
            ctx.base / "flood_bin" / "claude",
            "#include <stdio.h>\n"
            "#include <string.h>\n"
            "#include <unistd.h>\n"
            "int main(void) {\n"
            f'  FILE *f = fopen({json.dumps(str(flood_started))}, "w");\n'
            '  if (f) { fprintf(f, "%d\\n", (int)getpid()); fclose(f); }\n'
            "  char buf[4096];\n"
            "  memset(buf, 'X', sizeof(buf));\n"
            "  for (int i = 0; i < 512; ++i) {\n"
            "    if (write(1, buf, sizeof(buf)) <= 0) break;\n"
            "  }\n"
            "  return 0;\n"
            "}\n",
        )
        f_env_json = flood_home / ".config" / "brain" / "env.json"
        f_doc = json.loads(f_env_json.read_text(encoding="utf-8"))
        f_doc["workspaces"]["m1-fixture"]["env"]["claude_cmd"] = str(flood_bin)
        f_env_json.write_text(json.dumps(f_doc, indent=2) + "\n", encoding="utf-8")
        flood_env = dict(ctx.env)
        flood_env.update(
            {
                "HOME": str(flood_home),
                "XDG_CONFIG_HOME": str(flood_home / ".config"),
                "XDG_CACHE_HOME": str(flood_home / ".cache"),
                "XDG_DATA_HOME": str(flood_home / ".local" / "share"),
                "XDG_STATE_HOME": str(flood_home / ".local" / "state"),
                "PATH": f"{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
            }
        )
        t_flood = time.monotonic()
        flood_res = launch_via_public_brain(
            brain_bin=brain_bin,
            home=flood_home,
            ws_id=flood_ws_id,
            workspace_selector="m1-fixture",
            frontend="claude",
            env=flood_env,
            expect_refusal=True,
            timeout_seconds=10.0,
        )
        timings["brain_pipe_flood_ms"] = int((time.monotonic() - t_flood) * 1000)
        if not flood_started.is_file() or flood_res.session_recorded or not flood_res.refusal_logged:
            return False, timings, f"brain-pipe-flood-failed:started={flood_started.is_file()},{flood_res.reason}"

        # 5. Side-effect-free `brain --version` + idempotent migration + self-heal + newer-version refusal.
        t2 = time.monotonic()
        home, ws, _ = create_disposable_workspace(ctx.base / "a10-ws")
        v1 = run_brain_cli(brain_bin, home, ["--version"])
        plugin_path = ws / ".brain" / "hooks" / "opencode_brain_plugin.js"
        if v1.returncode != 0 or plugin_path.exists():
            return False, timings, "version-not-side-effect-free"
        m1 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        m2 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        if m1.returncode != 0 or m2.returncode != 0 or not plugin_path.is_file():
            return False, timings, "migration-not-idempotent"
        plugin_path.unlink()
        m3 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        if m3.returncode != 0 or not plugin_path.is_file():
            return False, timings, "migration-self-heal-failed"
        ws_json = ws / ".config" / "workspace.json"
        ws_doc = json.loads(ws_json.read_text(encoding="utf-8"))
        ws_doc["minimum_brain_version"] = "99.0.0"
        ws_json.write_text(json.dumps(ws_doc, indent=2) + "\n", encoding="utf-8")
        older_client = run_brain_cli(brain_bin, home, ["config", "list", "-w", "m1-fixture"])
        timings["migration_ms"] = int((time.monotonic() - t2) * 1000)
        if older_client.returncode == 0:
            return False, timings, "older-client-did-not-refuse-newer-workspace"

    return True, timings, "ok"
