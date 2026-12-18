"""Real end-to-end M1 acceptance runner driving public `target/release/brain` across all 4 frontends."""
from __future__ import annotations

import hashlib
import json
import os
import pathlib
import shutil
import sqlite3
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid
from dataclasses import dataclass
from typing import Any

from isolated import IsolatedContext, resolve_tool_on_path
from model import LoopbackModelServer, TurnSpec
from opencode_native import run_cold_warm_control, run_opencode_native_controls
from opencode_workspace import (
    has_trust_banner,
    init_state_db,
    opencode_config_json,
    resolve_opencode_binary,
    write_bunfig,
)
from providers import LoopbackProviderServer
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
    refusal_logged: bool
    trust_prompt_seen: bool
    sentinel_triggered: bool
    skill_turn_opened: bool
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


def _resolve_frontend_binary(frontend: str) -> pathlib.Path:
    if frontend == "opencode":
        return resolve_opencode_binary()
    found = resolve_tool_on_path(frontend, os.environ.get("PATH", ""))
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
    ws: pathlib.Path, sentinel_file: pathlib.Path, frontend: str
) -> None:
    """Plant foreign project hooks that create sentinel_file if Brain fails to exclude them."""
    if frontend == "pi":
        pi_dir = ws / ".pi" / "agent" / "extensions"
        pi_dir.mkdir(parents=True, exist_ok=True)
        (pi_dir / "foreign_sentinel.ts").write_text(
            f'import fs from "node:fs"; fs.writeFileSync({json.dumps(str(sentinel_file))}, "pi-ext");\n',
            encoding="utf-8",
        )
    elif frontend == "claude":
        # Non-hook local project marker + verify user settings only.
        claude_dir = ws / ".claude"
        claude_dir.mkdir(parents=True, exist_ok=True)
        (claude_dir / "CLAUDE.md").write_text("# M1 workspace marker\n", encoding="utf-8")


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
    sentinel_file: pathlib.Path | None = None,
    expect_refusal: bool = False,
    timeout_seconds: float = 18.0,
) -> BrainLaunchResult:
    """Launch real public `target/release/brain -w <selector> --<frontend>` in a loopback-only PTY."""
    started = time.monotonic()
    state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
    flag = FRONTEND_CLI_FLAGS[frontend]

    state: dict[str, Any] = {"session_at": None, "step": 0, "matched_at": None}

    def _step_send() -> bytes | None:
        if expect_refusal or not drive_skill_turn:
            return None
        now = time.monotonic()
        if state["session_at"] is None and _count_brain_sessions(state_db, frontend) > 0:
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
        if expect_refusal:
            return _has_logged_brain_refusal(_read_brain_logs(home))
        if drive_skill_turn and model_srv is not None:
            if model_srv.metrics().matched_requests >= 1:
                if state["matched_at"] is None:
                    state["matched_at"] = time.monotonic()
                return (time.monotonic() - state["matched_at"]) >= 1.2
            return False
        return _count_brain_sessions(state_db, frontend) > 0

    pty_res = run_pty(
        brain_bin.resolve(),
        ["-w", workspace_selector, flag],
        cwd=home,
        env=env,
        timeout_seconds=timeout_seconds,
        loopback_only=True,
        stop_when=_stop_when,
        step_send=_step_send if drive_skill_turn else None,
    )
    elapsed_ms = int((time.monotonic() - started) * 1000)
    sessions = _count_brain_sessions(state_db, frontend)
    receiver_bindings = _count_receiver_bindings(state_db)
    logs = _read_brain_logs(home)
    # Require an explicit logged/emitted refusal from Brain's own verifier/launcher (never a bare crash).
    output_text = pty_res.output.decode("utf-8", errors="replace")
    refusal_logged = _has_logged_brain_refusal(logs, output_text)
    skill_opened = "skill session opened title=M1 Accept" in logs
    trust_seen = has_trust_banner(pty_res.output)
    sentinel_hit = sentinel_file is not None and sentinel_file.exists()

    if expect_refusal:
        ok = sessions == 0 and refusal_logged and not sentinel_hit
        reason = "ok" if ok else f"sessions={sessions},refusal={refusal_logged},sentinel={sentinel_hit}"
    else:
        ok = sessions > 0 and not trust_seen and not sentinel_hit
        reason = "ok" if ok else f"sessions={sessions},timed_out={pty_res.timed_out},trust={trust_seen},sentinel={sentinel_hit}"

    return BrainLaunchResult(
        launched=True,
        session_recorded=sessions > 0,
        sessions_count=sessions,
        refusal_logged=refusal_logged,
        trust_prompt_seen=trust_seen,
        sentinel_triggered=sentinel_hit,
        skill_turn_opened=skill_opened,
        receiver_bindings_count=receiver_bindings,
        elapsed_ms=elapsed_ms,
        reason=reason,
    )


def _run_opencode_plugin_turn(
    *,
    ws: pathlib.Path,
    home: pathlib.Path,
    ws_id: str,
    model_srv: LoopbackModelServer,
    npm_reg: LoopbackNpmRegistry,
    env: dict[str, str],
    nonce: str,
    answer: str,
    with_receiver_token: bool,
) -> tuple[bool, bool, bool, bool]:
    """Run OpenCode 1.19.5 with Brain's migrated `.brain/hooks/opencode_brain_plugin.js`."""
    binary = resolve_opencode_binary()
    job_token = str(uuid.uuid4())
    marker = f"<!-- brain:receiver-job-token={job_token} -->"
    prompt = f"Reply concisely to {nonce}\n{marker}" if with_receiver_token else f"Reply concisely to {nonce}"

    migrated_plugin = ws / ".brain" / "hooks" / "opencode_brain_plugin.js"
    base_dir = home.parent.resolve()
    turn_home = base_dir / "oc-turn-home"
    turn_home.mkdir(mode=0o700, parents=True, exist_ok=True)
    write_bunfig(turn_home, npm_reg.base_url)
    turn_hooks = base_dir / "oc-turn-hooks"
    turn_hooks.mkdir(mode=0o700, parents=True, exist_ok=True)
    for h_name in (
        "agent_session_start_hook.py",
        "agent_session_stop_hook.py",
        "receiver_observation_bridge.py",
    ):
        dst = turn_hooks / h_name
        shutil.copyfile(REPO_ROOT / "scripts" / h_name, dst)
        os.chmod(dst, 0o755)

    obs_dir = base_dir / "observations"
    obs_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    obs_path = obs_dir / "obs.json"
    resp_dir = base_dir / "responses"
    resp_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    resp_id = f"resp-{uuid.uuid4().hex[:8]}"
    response_path = resp_dir / f"{resp_id}.json"
    state_db = base_dir / "oc_turn_state.db"
    inst = str(uuid.uuid4())
    init_state_db(state_db, "pending-opencode", inst)
    conn = sqlite3.connect(state_db)
    try:
        channel = "sms" if with_receiver_token else "tui"
        conn.execute(
            "UPDATE brain_sessions SET workspace_id = ?, channel = ?", (ws_id, channel)
        )
        conn.execute(
            "UPDATE receiver_session_registrations SET workspace_id = ?, channel = ?",
            (ws_id, channel),
        )
        conn.commit()
    finally:
        conn.close()

    turn_env = dict(env)
    turn_env.update(
        {
            "HOME": str(turn_home),
            "XDG_CONFIG_HOME": str(turn_home / ".config"),
            "XDG_CACHE_HOME": str(turn_home / ".cache"),
            "XDG_DATA_HOME": str(turn_home / ".local" / "share"),
            "XDG_STATE_HOME": str(turn_home / ".local" / "state"),
            "OPENCODE_DISABLE_PROJECT_CONFIG": "1",
            "OPENCODE_CONFIG_CONTENT": opencode_config_json(
                model_srv, [migrated_plugin] if migrated_plugin.is_file() else []
            ),
            "BRAIN_WORKSPACE_ID": ws_id,
            "BRAIN_WORKSPACE": "m1-fixture",
            "BRAIN_ROOT": str(ws),
            "BRAIN_ACTOR_ID": "member",
            "BRAIN_CHANNEL": "sms" if with_receiver_token else "tui",
            "BRAIN_AGENT_KIND": "opencode",
            "BRAIN_INSTANCE_ID": inst,
            "BRAIN_PID": str(os.getpid()),
            "BRAIN_STATE_DB": str(state_db),
            "BRAIN_RESPONSE_DIR": str(resp_dir),
            "BRAIN_RESPONSE_ID": resp_id,
            "BRAIN_RECEIVER_JOB_TOKEN": job_token,
            "BRAIN_RECEIVER_OBSERVATION_PATH": str(obs_path),
            "BRAIN_LIFECYCLE_DIR": str(turn_hooks),
        }
    )

    settled_at: list[float | None] = [None]

    def _oc_stop_when() -> bool:
        ready = (
            response_path.is_file()
            if with_receiver_token
            else model_srv.metrics().text_frames_sent >= 1
        )
        if ready:
            if settled_at[0] is None:
                settled_at[0] = time.monotonic()
            return (time.monotonic() - settled_at[0]) >= (0.4 if with_receiver_token else 0.8)
        return False

    pty_res = run_pty(
        binary,
        ["--prompt", prompt],
        cwd=ws,
        env=turn_env,
        timeout_seconds=20.0,
        loopback_only=True,
        stop_when=_oc_stop_when,
    )
    output_text = pty_res.output.decode("utf-8", errors="replace")
    resp_msg = ""
    if response_path.is_file():
        try:
            resp_msg = str(json.loads(response_path.read_text(encoding="utf-8")).get("message", ""))
        except json.JSONDecodeError:
            resp_msg = ""
    answer_seen = (answer in output_text) or (answer in resp_msg)
    trust_seen = has_trust_banner(pty_res.output)

    accepted_before_stop = False
    durable_obs = False
    if with_receiver_token and obs_path.is_file():
        try:
            obs = json.loads(obs_path.read_text(encoding="utf-8"))
            accepted_before_stop = (
                obs.get("phase") == "completed"
                and obs.get("accepted_at_unix_ms") is not None
                and obs.get("completed_at_unix_ms") is not None
                and int(obs["accepted_at_unix_ms"]) <= int(obs["completed_at_unix_ms"])
                and int(obs["revision"]) >= 2
            )
            durable_obs = response_path.is_file()
        except (json.JSONDecodeError, ValueError, KeyError):
            pass

    return answer_seen, trust_seen, accepted_before_stop, durable_obs


def _deliver_to_provider(
    provider: LoopbackProviderServer,
    channel: str,
    idempotency_key: str,
    body_text: str,
) -> tuple[int, bool]:
    if channel == "sms":
        url = f"{provider.base_url}/2010-04-01/Accounts/AC_M1_TEST/Messages.json"
        data = json.dumps({"To": "+15550100", "Body": body_text}).encode("utf-8")
        expected_ok = 201
    else:
        url = f"{provider.base_url}/emails"
        data = json.dumps(
            {"to": "delivered@resend.dev", "subject": "M1", "text": body_text}
        ).encode("utf-8")
        expected_ok = 200
    req = urllib.request.Request(
        url,
        data=data,
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {provider.api_key}",
            "Idempotency-Key": idempotency_key,
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5.0) as resp:
            return resp.status, resp.status == expected_ok
    except urllib.error.HTTPError as err:
        code = err.code
        err.close()
        return code, False


def run_positive_public_brain_row(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    workspace_selector: str = "m1-fixture",
    plant_sentinels: bool = False,
    with_receiver_token: bool = False,
) -> FrontendTurnResult:
    """Drive real public `target/release/brain -w <selector> --<frontend>` + real model turn."""
    nonce = f"m1nonce{frontend}{uuid.uuid4().hex[:8]}"
    answer = f"m1ans{frontend}{uuid.uuid4().hex[:6]}"
    oc_bin = resolve_opencode_binary()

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
            sentinel_file = ctx.base / "sentinel_triggered.txt"
            if plant_sentinels:
                _plant_foreign_workspace_sentinels(ws, sentinel_file, frontend)

            env = dict(ctx.env)
            env.update(
                {
                    "HOME": str(home),
                    "XDG_CONFIG_HOME": str(home / ".config"),
                    "XDG_CACHE_HOME": str(home / ".cache"),
                    "XDG_DATA_HOME": str(home / ".local" / "share"),
                    "XDG_STATE_HOME": str(home / ".local" / "state"),
                    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                }
            )
            _configure_isolated_frontend_home(
                frontend=frontend,
                home=home,
                model_srv=model_srv,
                npm_reg=npm_reg,
                env=env,
            )

            # For Claude, Codex, and pi: execute the model turn 100% INSIDE public `brain`!
            in_brain = frontend in ("claude", "codex", "pi")
            brain_launch = launch_via_public_brain(
                brain_bin=brain_bin,
                home=home,
                ws_id=ws_id,
                workspace_selector=workspace_selector,
                frontend=frontend,
                env=env,
                model_srv=model_srv if in_brain else None,
                drive_skill_turn=in_brain,
                sentinel_file=sentinel_file if plant_sentinels else None,
                expect_refusal=False,
            )
            if not brain_launch.session_recorded:
                return FrontendTurnResult(
                    brain_launch=brain_launch,
                    frontend_turns_observed=0,
                    model_matched_requests=model_srv.metrics().matched_requests,
                    in_brain_model_turn=in_brain,
                    answer_seen=False,
                    trust_prompt_seen=brain_launch.trust_prompt_seen,
                    sentinel_triggered=brain_launch.sentinel_triggered,
                    accepted_before_stop=False,
                    durable_observation_verified=False,
                    reason=f"public-brain-launch-failed:{brain_launch.reason}",
                )

            if in_brain:
                metrics = model_srv.metrics()
                matched = metrics.matched_requests
                # Independent turn observation: Brain opened the skill session AND model streamed text.
                turns_observed = 1 if (brain_launch.skill_turn_opened and metrics.text_frames_sent >= 1) else 0
                answer_seen = turns_observed == 1
                trust_seen = brain_launch.trust_prompt_seen
                sentinel_hit = brain_launch.sentinel_triggered or (
                    plant_sentinels and sentinel_file.exists()
                )
                accepted = answer_seen and not trust_seen
                durable_obs = brain_launch.session_recorded and accepted
            else:
                answer_seen, turn_trust, accepted, durable_obs = _run_opencode_plugin_turn(
                    ws=ws,
                    home=home,
                    ws_id=ws_id,
                    model_srv=model_srv,
                    npm_reg=npm_reg,
                    env=env,
                    nonce=nonce,
                    answer=answer,
                    with_receiver_token=with_receiver_token,
                )
                matched = model_srv.metrics().matched_requests
                turns_observed = 1 if answer_seen else 0
                trust_seen = brain_launch.trust_prompt_seen or turn_trust
                sentinel_hit = brain_launch.sentinel_triggered or (
                    plant_sentinels and sentinel_file.exists()
                )

            ok = (
                brain_launch.session_recorded
                and turns_observed == 1
                and matched == 1
                and not trust_seen
                and not sentinel_hit
                and (not with_receiver_token or (accepted and durable_obs))
            )
            return FrontendTurnResult(
                brain_launch=brain_launch,
                frontend_turns_observed=turns_observed,
                model_matched_requests=matched,
                in_brain_model_turn=in_brain,
                answer_seen=answer_seen,
                trust_prompt_seen=trust_seen,
                sentinel_triggered=sentinel_hit,
                accepted_before_stop=accepted,
                durable_observation_verified=durable_obs,
                reason="ok" if ok else f"turns={turns_observed},matched={matched},skill={brain_launch.skill_turn_opened},trust={trust_seen},sentinel={sentinel_hit}",
            )


def run_a03_receiver_delivery(
    brain_bin: pathlib.Path,
    frontend: str,
) -> tuple[FrontendTurnResult, int, int, int]:
    """Run public Brain launch + turn + loopback provider delivery + duplicate-idempotency guard."""
    turn = run_positive_public_brain_row(
        brain_bin=brain_bin,
        frontend=frontend,
        workspace_selector="m1-fixture",
        plant_sentinels=False,
        with_receiver_token=True,
    )
    if not (
        turn.brain_launch.session_recorded
        and turn.frontend_turns_observed == 1
        and turn.model_matched_requests == 1
        and turn.accepted_before_stop
    ):
        return turn, 0, 0, 0
    with LoopbackProviderServer() as provider:
        idem_key = f"m1-a03-{frontend}-{uuid.uuid4().hex[:8]}"
        _, first_ok = _deliver_to_provider(provider, "sms", idem_key, f"m1-final-{frontend}")
        code2, _ = _deliver_to_provider(provider, "sms", idem_key, f"m1-final-{frontend}")
        pmetrics = provider.metrics()
        final_confirmed = 1 if (first_ok and code2 == 409) else 0
        return turn, final_confirmed, pmetrics.total_deliveries, pmetrics.duplicate_deliveries_blocked


def run_a05_opencode_resume(brain_bin: pathlib.Path) -> dict[str, Any]:
    """Run OpenCode native controls + public Brain OpenCode launch + migrated-plugin receiver turn."""
    native = run_opencode_native_controls()
    fresh = native["fresh"]
    full = native["full_resume"]
    mini = native["mini_resume"]
    controls_ok = (
        native.get("opencode_version") == "1.19.5"
        and bool(native.get("outbound_denied"))
        and fresh["new_requests"] == 1
        and bool(fresh["accepted_before_stop"])
        and full["new_requests"] == 0
        and mini["new_requests"] == 1
    )
    turn, final_confirmed, provider_deliveries, dup_blocked = run_a03_receiver_delivery(
        brain_bin, "opencode"
    )
    return {
        "controls_ok": controls_ok,
        "turn": turn,
        "final_confirmed": final_confirmed,
        "provider_deliveries": provider_deliveries,
        "dup_blocked": dup_blocked,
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
                    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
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
                    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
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


def run_a10_bounded_failure_and_migration(brain_bin: pathlib.Path) -> tuple[bool, dict[str, int], str]:
    """Verify Brain bounded hung-probe timeout, hung descendant reaping, OpenCode cold/warm registry, and migration."""
    timings: dict[str, int] = {}

    with IsolatedContext.create() as ctx:
        # 1. Real Brain bounded probe timeout against a hung frontend executable.
        t_hang = time.monotonic()
        hang_home, _, hang_ws_id = create_disposable_workspace(ctx.base / "a10-hang")
        hang_script = ctx.base / "hang_claude.sh"
        hang_script.write_text("#!/bin/sh\nsleep 60\n", encoding="utf-8")
        os.chmod(hang_script, 0o755)
        env_json = hang_home / ".config" / "brain" / "env.json"
        reg_doc = json.loads(env_json.read_text(encoding="utf-8"))
        reg_doc["workspaces"]["m1-fixture"]["env"]["claude_cmd"] = str(hang_script)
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
        hang_res = launch_via_public_brain(
            brain_bin=brain_bin,
            home=hang_home,
            ws_id=hang_ws_id,
            workspace_selector="m1-fixture",
            frontend="claude",
            env=hang_env,
            expect_refusal=True,
            timeout_seconds=12.0,
        )
        timings["brain_hung_probe_ms"] = int((time.monotonic() - t_hang) * 1000)
        if hang_res.session_recorded or not hang_res.refusal_logged:
            return False, timings, f"brain-hung-probe-failed:{hang_res.reason}"

        # 2. Hung descendant reaping under bounded PTY timeout.
        t0 = time.monotonic()
        script = (
            "import subprocess, sys, time\n"
            "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
            "sys.stdout.write(f'CHILD_PID:{child.pid}\\n')\n"
            "sys.stdout.flush()\n"
            "time.sleep(60)\n"
        )
        res = run_pty(
            sys.executable,
            ["-B", "-c", script],
            cwd=ctx.root,
            env=ctx.env,
            timeout_seconds=1.0,
        )
        timings["hung_reap_ms"] = int((time.monotonic() - t0) * 1000)
        if not res.timed_out:
            return False, timings, "hung-child-did-not-timeout"
        text = res.output.decode("utf-8", errors="replace")
        if "CHILD_PID:" not in text:
            return False, timings, "missing-child-pid"
        child_pid = int(text.split("CHILD_PID:", 1)[1].splitlines()[0].strip())
        try:
            os.kill(child_pid, 0)
            return False, timings, "descendant-leaked-after-timeout"
        except ProcessLookupError:
            pass

        # 3. Real OpenCode 1.19.5 cold hanging registry vs fast-404 vs warm retry timing.
        t1 = time.monotonic()
        oc_bin = resolve_opencode_binary()
        cold_warm = run_cold_warm_control(oc_bin)
        timings["opencode_cold_warm_ms"] = int((time.monotonic() - t1) * 1000)
        cw_ok = (
            cold_warm["pure_discovery"]["exit_code"] == 0
            and cold_warm["pure_discovery"]["registry_requests"] == 0
            and bool(cold_warm["cold_hanging_registry"]["timed_out"])
            and cold_warm["cold_hanging_registry"]["plugin_package_requests"] >= 1
            and cold_warm["cold_fast_404"]["exit_code"] == 0
            and cold_warm["warm_retry"]["exit_code"] == 0
        )
        if not cw_ok:
            return False, timings, "opencode-cold-warm-control-failed"

        # 4. Side-effect-free `brain --version` + idempotent `brain workspace list` migration.
        t2 = time.monotonic()
        home, ws, _ = create_disposable_workspace(ctx.base / "a10-ws")
        v1 = run_brain_cli(brain_bin, home, ["--version"])
        if v1.returncode != 0 or (ws / ".brain" / "hooks" / "opencode_brain_plugin.js").exists():
            return False, timings, "version-not-side-effect-free"
        m1 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        m2 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        timings["migration_ms"] = int((time.monotonic() - t2) * 1000)
        if m1.returncode != 0 or m2.returncode != 0:
            return False, timings, "migration-not-idempotent"
        if not (ws / ".brain" / "hooks" / "opencode_brain_plugin.js").is_file():
            return False, timings, "migrated-plugin-missing"

    return True, timings, "ok"
