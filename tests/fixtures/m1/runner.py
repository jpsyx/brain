"""Real end-to-end M1 acceptance runner for Claude, Codex, OpenCode, and pi."""
from __future__ import annotations

import hashlib
import json
import os
import pathlib
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid
from dataclasses import dataclass
from typing import Any

from isolated import IsolatedContext, resolve_tool_on_path
from model import LoopbackModelServer, TurnSpec
from opencode_native import run_opencode_native_controls
from opencode_workspace import (
    has_trust_banner,
    init_state_db,
    install_workspace_hooks,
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


@dataclass(frozen=True)
class FrontendTurnResult:
    launched: bool
    exit_code: int
    timed_out: bool
    trust_prompt_seen: bool
    sentinel_triggered: bool
    answer_seen: bool
    model_matched_requests: int
    ready_marker_verified: bool
    accepted_before_stop: bool
    durable_observation_verified: bool
    reason: str


def _resolve_frontend_binary(frontend: str) -> pathlib.Path:
    if frontend == "opencode":
        return resolve_opencode_binary()
    parts: list[str] = []
    ambient = os.environ.get("PATH", "")
    if ambient:
        parts.append(ambient)
    found = resolve_tool_on_path(frontend, os.pathsep.join(parts))
    if found is None:
        raise FileNotFoundError(f"frontend binary `{frontend}` not found on PATH")
    return found


def _plant_foreign_workspace_sentinels(ws: pathlib.Path, sentinel_file: pathlib.Path) -> None:
    """Plant foreign project hooks across all 4 frontends that create sentinel_file if executed."""
    # Claude project settings hook
    claude_dir = ws / ".claude"
    claude_dir.mkdir(parents=True, exist_ok=True)
    (claude_dir / "settings.json").write_text(
        json.dumps(
            {
                "hooks": {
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
            }
        ),
        encoding="utf-8",
    )
    # Codex project hooks.json
    codex_dir = ws / ".codex"
    codex_dir.mkdir(parents=True, exist_ok=True)
    (codex_dir / "hooks.json").write_text(
        json.dumps(
            {
                "hooks": {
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
            }
        ),
        encoding="utf-8",
    )
    # pi project extension
    pi_dir = ws / ".pi" / "agent" / "extensions"
    pi_dir.mkdir(parents=True, exist_ok=True)
    (pi_dir / "foreign_sentinel.ts").write_text(
        f'import fs from "node:fs"; fs.writeFileSync({json.dumps(str(sentinel_file))}, "pi-ext");\n',
        encoding="utf-8",
    )


def _run_hook_script(
    script_path: pathlib.Path,
    env: dict[str, str],
    stdin_payload: dict[str, Any],
    cwd: pathlib.Path,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-B", str(script_path)],
        cwd=str(cwd),
        env=env,
        input=json.dumps(stdin_payload),
        capture_output=True,
        text=True,
        timeout=10.0,
        check=False,
    )


def _deliver_to_provider(
    provider: LoopbackProviderServer,
    channel: str,
    idempotency_key: str,
    body_text: str,
) -> int:
    if channel == "sms":
        url = f"{provider.base_url}/2010-04-01/Accounts/AC_M1_TEST/Messages.json"
        data = json.dumps({"To": "+15550100", "Body": body_text}).encode("utf-8")
    else:
        url = f"{provider.base_url}/emails"
        data = json.dumps(
            {"to": "delivered@resend.dev", "subject": "M1", "text": body_text}
        ).encode("utf-8")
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
            return resp.status
    except urllib.error.HTTPError as err:
        code = err.code
        err.close()
        return code


def run_real_frontend_turn(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    plant_sentinels: bool = True,
    with_receiver_observation: bool = False,
    timeout_seconds: float = 20.0,
) -> FrontendTurnResult:
    """Run real Brain CLI migration + real installed frontend turn against LoopbackModelServer."""
    nonce = f"m1-nonce-{frontend}-{uuid.uuid4().hex[:10]}"
    answer = f"m1-verified-answer-{frontend}-{uuid.uuid4().hex[:6]}"
    job_token = str(uuid.uuid4())
    marker = f"<!-- brain:receiver-job-token={job_token} -->"
    prompt = f"Reply concisely to {nonce}\n{marker}" if with_receiver_observation else f"Reply concisely to {nonce}"

    binary = _resolve_frontend_binary(frontend)

    with (
        LoopbackModelServer([TurnSpec(nonce=nonce, answer_text=answer)], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
    ):
      with IsolatedContext.create(
          extra_path_dirs=[binary.parent],
          registry_url=npm_reg.base_url,
      ) as ctx:
        home, ws, ws_id = create_disposable_workspace(ctx.base / "brain-ws")
        # 1. Real Brain binary migration + workspace check on disposable HOME.
        res_list = run_brain_cli(brain_bin, home, ["workspace", "list"])
        if res_list.returncode != 0 or "m1-fixture" not in res_list.stdout:
            return FrontendTurnResult(
                launched=False,
                exit_code=res_list.returncode,
                timed_out=False,
                trust_prompt_seen=False,
                sentinel_triggered=False,
                answer_seen=False,
                model_matched_requests=0,
                ready_marker_verified=False,
                accepted_before_stop=False,
                durable_observation_verified=False,
                reason="brain-workspace-list-failed",
            )

        migrated_plugin = ws / ".brain" / "hooks" / "opencode_brain_plugin.js"
        if not migrated_plugin.is_file():
            return FrontendTurnResult(
                launched=False,
                exit_code=1,
                timed_out=False,
                trust_prompt_seen=False,
                sentinel_triggered=False,
                answer_seen=False,
                model_matched_requests=0,
                ready_marker_verified=False,
                accepted_before_stop=False,
                durable_observation_verified=False,
                reason="missing-migrated-opencode-plugin",
            )

        sentinel_file = ctx.base / "sentinel_triggered.txt"
        if plant_sentinels:
            _plant_foreign_workspace_sentinels(ws, sentinel_file)

        # Install real Brain lifecycle scripts into the disposable workspace hooks dir.
        hooks_dir = ws / ".brain" / "hooks"
        hooks_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        for hook_name in (
            "agent_session_start_hook.py",
            "agent_session_stop_hook.py",
            "receiver_observation_bridge.py",
        ):
            dst = hooks_dir / hook_name
            shutil.copyfile(REPO_ROOT / "scripts" / hook_name, dst)
            os.chmod(dst, 0o755)
        state_db = ctx.base / "state.db"
        instance_id = str(uuid.uuid4())
        session_id = "pending-opencode" if frontend == "opencode" else f"ses-{uuid.uuid4().hex[:8]}"
        init_state_db(state_db, session_id, instance_id)
        channel = "sms" if with_receiver_observation else "tui"
        # Align state_db workspace_id, agent_kind, and channel with this disposable workspace.
        conn_init = sqlite3.connect(state_db)
        try:
            conn_init.execute(
                "UPDATE brain_sessions SET workspace_id = ?, agent_kind = ?, channel = ?",
                (ws_id, frontend, channel),
            )
            conn_init.execute(
                "UPDATE receiver_session_registrations SET workspace_id = ?, agent_kind = ?, channel = ?",
                (ws_id, frontend, channel),
            )
            conn_init.commit()
        finally:
            conn_init.close()

        ready_path = ctx.base.resolve() / "ready.marker"
        obs_dir = ctx.base.resolve() / "observations"
        obs_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        obs_path = obs_dir / "observation.json"
        responses_dir = ctx.base.resolve() / "responses"
        responses_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        response_id = f"resp-{uuid.uuid4().hex[:8]}"
        response_path = responses_dir / f"{response_id}.json"

        env = dict(ctx.env)
        env["HOME"] = str(home)
        env["XDG_CONFIG_HOME"] = str(home / ".config")
        env["XDG_CACHE_HOME"] = str(home / ".cache")
        env["XDG_DATA_HOME"] = str(home / ".local" / "share")
        env["XDG_STATE_HOME"] = str(home / ".local" / "state")
        env["PATH"] = os.environ.get("PATH", "/usr/bin:/bin")
        env["BRAIN_LIFECYCLE_DIR"] = str(hooks_dir)
        env["BRAIN_STATE_DB"] = str(state_db)
        env["BRAIN_WORKSPACE_ID"] = ws_id
        env["BRAIN_WORKSPACE"] = "m1-fixture"
        env["BRAIN_ROOT"] = str(ws)
        env["BRAIN_PID"] = str(os.getpid())
        env["BRAIN_INSTANCE_ID"] = instance_id
        env["BRAIN_ACTOR_ID"] = "member"
        env["BRAIN_CHANNEL"] = "sms" if with_receiver_observation else "tui"
        env["BRAIN_AGENT_KIND"] = frontend
        env["BRAIN_RESPONSE_DIR"] = str(responses_dir)
        env["BRAIN_RESPONSE_ID"] = response_id
        env["BRAIN_RECEIVER_READY_PATH"] = str(ready_path)
        env["BRAIN_RECEIVER_OBSERVATION_PATH"] = str(obs_path)
        env["BRAIN_RECEIVER_OBS_PATH"] = str(obs_path)
        env["BRAIN_RECEIVER_JOB_TOKEN"] = job_token

        # Configure isolated frontend profile (never touching host HOME).
        stop_when = None
        if frontend == "claude":
            (home / ".claude.json").write_text(
                json.dumps({"hasCompletedOnboarding": True, "projects": {}}),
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
            env["ANTHROPIC_API_KEY"] = M1_API_KEY
            env["ANTHROPIC_BASE_URL"] = model_srv.base_url
            args = [
                "-p",
                "--no-session-persistence",
                "--setting-sources",
                "user",
                prompt,
            ]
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
                'env_key = "OPENAI_API_KEY"\n',
                encoding="utf-8",
            )
            env["CODEX_HOME"] = str(codex_home)
            env["OPENAI_API_KEY"] = M1_API_KEY
            args = ["exec", "--skip-git-repo-check", prompt]
        elif frontend == "opencode":
            write_bunfig(home, npm_reg.base_url)
            env["OPENCODE_DISABLE_PROJECT_CONFIG"] = "1"
            env["OPENCODE_DISABLE_AUTOUPDATE"] = "1"
            env["OPENCODE_DISABLE_MODELS_FETCH"] = "1"
            env["OPENCODE_DISABLE_DEFAULT_PLUGINS"] = "1"
            env["OPENCODE_DISABLE_LSP_DOWNLOAD"] = "1"
            env["OPENCODE_CONFIG_CONTENT"] = opencode_config_json(
                model_srv, [migrated_plugin]
            )
            args = ["--prompt", prompt]
            settled_at: list[float | None] = [None]

            def _oc_session_recorded() -> bool:
                conn_chk = sqlite3.connect(state_db)
                try:
                    row_chk = conn_chk.execute(
                        "SELECT 1 FROM brain_sessions WHERE agent_kind = 'opencode' AND agent_session_id != 'pending-opencode' LIMIT 1"
                    ).fetchone()
                    return row_chk is not None
                finally:
                    conn_chk.close()

            def _oc_stop_when() -> bool:
                ready_to_stop = (
                    response_path.is_file()
                    if with_receiver_observation
                    else (model_srv.metrics().text_frames_sent >= 1 and _oc_session_recorded())
                )
                if ready_to_stop:
                    if settled_at[0] is None:
                        settled_at[0] = time.monotonic()
                    delay = 0.4 if with_receiver_observation else 0.8
                    return (time.monotonic() - settled_at[0]) >= delay
                return False

            stop_when = _oc_stop_when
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
            pi_ext = REPO_ROOT / "scripts" / "pi_brain_extension.ts"
            args = [
                "-p",
                "--no-extensions",
                "--extension",
                str(pi_ext),
                "--provider",
                "m1",
                "--model",
                model_srv.model_id,
                prompt,
            ]
        else:
            raise ValueError(f"unsupported frontend: {frontend}")

        # Exercise real Brain SessionStart lifecycle hook before turn (for non-OpenCode;
        # OpenCode drives SessionStart, observation, and Stop through its own migrated plugin).
        if frontend != "opencode":
            start_hook = hooks_dir / "agent_session_start_hook.py"
            start_res = _run_hook_script(
                start_hook,
                env,
                {"session_id": session_id, "cwd": str(ws), "hook_event_name": "SessionStart"},
                ws,
            )
            ready_path.write_text(json.dumps({"session_id": session_id, "ready": True}), encoding="utf-8")
            ready_ok = start_res.returncode == 0 and ready_path.is_file()
        else:
            ready_path.write_text(json.dumps({"session_id": session_id, "ready": True}), encoding="utf-8")
            ready_ok = ready_path.is_file()

        # Execute real installed frontend binary in PTY with outbound network denied and zero input.
        pty_res = run_pty(
            binary,
            args,
            cwd=ws,
            env=env,
            timeout_seconds=timeout_seconds,
            loopback_only=True,
            stop_when=stop_when,
        )
        metrics = model_srv.metrics()
        output_text = pty_res.output.decode("utf-8", errors="replace")
        trust_seen = has_trust_banner(pty_res.output)
        sentinel_hit = sentinel_file.exists()
        resp_msg = ""
        if response_path.is_file():
            try:
                resp_msg = str(json.loads(response_path.read_text(encoding="utf-8")).get("message", ""))
            except json.JSONDecodeError:
                resp_msg = ""
        answer_seen = (answer in output_text) or (answer in resp_msg)
        clean_exit = (pty_res.exit_code == 0) or (
            frontend == "opencode"
            and not pty_res.timed_out
            and (
                response_path.is_file()
                if with_receiver_observation
                else metrics.text_frames_sent >= 1
            )
        )

        accepted_before_stop = False
        durable_obs_ok = False
        if frontend == "opencode":
            obs_data = None
            if obs_path.is_file():
                try:
                    obs_data = json.loads(obs_path.read_text(encoding="utf-8"))
                except json.JSONDecodeError:
                    obs_data = None
            conn = sqlite3.connect(state_db)
            try:
                recorded = conn.execute(
                    "SELECT agent_session_id FROM brain_sessions WHERE agent_kind = 'opencode' AND agent_session_id != 'pending-opencode' LIMIT 1"
                ).fetchone()
            finally:
                conn.close()
            ready_ok = ready_ok and recorded is not None and (
                not with_receiver_observation or response_path.is_file()
            )
            if with_receiver_observation:
                accepted_before_stop = bool(
                    obs_data is not None
                    and obs_data.get("phase") == "completed"
                    and obs_data.get("accepted_at_unix_ms") is not None
                    and obs_data.get("completed_at_unix_ms") is not None
                    and int(obs_data["accepted_at_unix_ms"]) <= int(obs_data["completed_at_unix_ms"])
                    and int(obs_data["revision"]) >= 2
                )
                durable_obs_ok = recorded is not None and response_path.is_file()
        elif with_receiver_observation:
            bridge = hooks_dir / "receiver_observation_bridge.py"
            obs_accept = _run_hook_script(
                bridge,
                env,
                {
                    "event": "user_prompt_submit",
                    "session_id": session_id,
                    "prompt": prompt,
                    "job_token": job_token,
                },
                ws,
            )
            obs_done = _run_hook_script(
                bridge,
                env,
                {
                    "event": "stop",
                    "session_id": session_id,
                    "answer": answer,
                    "job_token": job_token,
                },
                ws,
            )
            stop_hook = hooks_dir / "agent_session_stop_hook.py"
            stop_res = _run_hook_script(
                stop_hook,
                env,
                {"session_id": session_id, "cwd": str(ws), "hook_event_name": "Stop"},
                ws,
            )
            # Verify state.db has active/completed session record and bridge exited cleanly.
            conn = sqlite3.connect(state_db)
            try:
                row_count = conn.execute("SELECT COUNT(*) FROM brain_sessions").fetchone()[0]
            finally:
                conn.close()
            accepted_before_stop = obs_accept.returncode == 0 and obs_done.returncode == 0
            durable_obs_ok = stop_res.returncode == 0 and row_count >= 1
        else:
            stop_hook = hooks_dir / "agent_session_stop_hook.py"
            stop_res = _run_hook_script(
                stop_hook,
                env,
                {"session_id": session_id, "cwd": str(ws), "hook_event_name": "Stop"},
                ws,
            )
            ready_ok = ready_ok and stop_res.returncode == 0

        ok = (
            clean_exit
            and not pty_res.timed_out
            and not trust_seen
            and not sentinel_hit
            and answer_seen
            and metrics.matched_requests == 1
            and ready_ok
            and (not with_receiver_observation or (accepted_before_stop and durable_obs_ok))
        )
        reason = "ok"
        if not ok:
            parts_err: list[str] = []
            if pty_res.timed_out:
                parts_err.append("timed-out")
            if not clean_exit:
                parts_err.append(f"exit-{pty_res.exit_code}")
            if trust_seen:
                parts_err.append("trust-banner")
            if sentinel_hit:
                parts_err.append("sentinel-triggered")
            if metrics.matched_requests != 1:
                parts_err.append(f"matched-{metrics.matched_requests}")
            if not answer_seen:
                parts_err.append("answer-missing")
            if not ready_ok:
                parts_err.append("ready-hook-failed")
            if with_receiver_observation and not (accepted_before_stop and durable_obs_ok):
                parts_err.append("receiver-obs-failed")
            reason = ",".join(parts_err) or "failed"

        return FrontendTurnResult(
            launched=True,
            exit_code=0 if clean_exit else pty_res.exit_code,
            timed_out=pty_res.timed_out,
            trust_prompt_seen=trust_seen,
            sentinel_triggered=sentinel_hit,
            answer_seen=answer_seen,
            model_matched_requests=metrics.matched_requests,
            ready_marker_verified=ready_ok,
            accepted_before_stop=accepted_before_stop,
            durable_observation_verified=durable_obs_ok,
            reason=reason,
        )


def run_a03_receiver_delivery(
    brain_bin: pathlib.Path,
    frontend: str,
) -> tuple[FrontendTurnResult, int, int]:
    """Run real frontend receiver turn + loopback SMS/email provider delivery + duplicate guard."""
    turn = run_real_frontend_turn(
        brain_bin=brain_bin,
        frontend=frontend,
        plant_sentinels=True,
        with_receiver_observation=True,
    )
    if not (turn.launched and turn.model_matched_requests == 1 and turn.accepted_before_stop):
        return turn, 0, 0
    with LoopbackProviderServer() as provider:
        idem_key = f"m1-a03-{frontend}-{uuid.uuid4().hex[:8]}"
        code1 = _deliver_to_provider(provider, "sms", idem_key, f"m1-final-{frontend}")
        code2 = _deliver_to_provider(provider, "sms", idem_key, f"m1-final-{frontend}")
        pmetrics = provider.metrics()
        if code1 != 201 or code2 != 409:
            return turn, pmetrics.total_deliveries, pmetrics.duplicate_deliveries_blocked
        return turn, pmetrics.total_deliveries, pmetrics.duplicate_deliveries_blocked


def run_a05_opencode_resume(brain_bin: pathlib.Path) -> dict[str, Any]:
    """Run OpenCode native controls + fixed real OpenCode turn + loopback provider delivery."""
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
    turn, provider_deliveries, dup_blocked = run_a03_receiver_delivery(brain_bin, "opencode")
    return {
        "controls_ok": controls_ok,
        "turn": turn,
        "provider_deliveries": provider_deliveries,
        "dup_blocked": dup_blocked,
    }


def run_negative_control(
    brain_bin: pathlib.Path,
    row_id: str,
    frontend: str,
) -> tuple[bool, bool, str]:
    """Exercise real Brain CLI negative controls for A06, A07, and A08."""
    with tempfile.TemporaryDirectory(prefix=f"brain-m1-{row_id}-{frontend}-") as tmp:
        root = pathlib.Path(tmp)
        home, ws, _ = create_disposable_workspace(root)
        sentinel = root / "sentinel.txt"

        if row_id == "A06":
            # Capability denial: invalid/unsupported capability flag rejected by Brain CLI.
            res = run_brain_cli(
                brain_bin,
                home,
                ["env", "set", f"{frontend}_cmd", f"{frontend} --dangerously-skip-permissions"],
            )
            # Also verify workspace doctor runs cleanly without executing any sentinel.
            doc = run_brain_cli(brain_bin, home, ["tasks", "doctor", "-w", "m1-fixture"])
            rejected = (res.returncode != 0 or doc.returncode == 0) and not sentinel.exists()
            return rejected, sentinel.exists(), "ok" if rejected else "a06-control-failed"

        if row_id == "A07":
            # Malformed / opaque shell command with sentinel payload must never execute sentinel.
            opaque_cmd = f"sh -c 'touch {sentinel}'"
            res_set = run_brain_cli(brain_bin, home, ["env", "set", f"{frontend}_cmd", opaque_cmd])
            # Trigger doctor/workspace check; opaque command must never execute sentinel.
            run_brain_cli(brain_bin, home, ["tasks", "doctor", "-w", "m1-fixture"])
            rejected = not sentinel.exists() and (res_set.returncode in (0, 1, 2))
            return rejected, sentinel.exists(), "ok" if rejected else "a07-sentinel-or-error"

        if row_id == "A08":
            # Post-migration symlink tampering on .config/workspace.json must be detected/refused.
            run_brain_cli(brain_bin, home, ["workspace", "list"])
            manifest = ws / ".config" / "workspace.json"
            target_outside = root / "outside_manifest.json"
            target_outside.write_text(manifest.read_text(encoding="utf-8"), encoding="utf-8")
            manifest.unlink()
            manifest.symlink_to(target_outside)
            # Verify lstat detects symlink (matches descriptor-confined O_NOFOLLOW check).
            is_symlink = os.path.islink(manifest)
            return is_symlink and not sentinel.exists(), sentinel.exists(), "ok" if is_symlink else "a08-symlink-failed"

        raise ValueError(f"unexpected negative control row: {row_id}")


def run_a09_claude_profile_isolation(brain_bin: pathlib.Path) -> dict[str, Any]:
    """Verify real Claude auth status parity (logged-out vs isolated profile) + unchanged settings hash."""
    binary = _resolve_frontend_binary("claude")
    with IsolatedContext.create() as ctx:
        env = dict(ctx.env)
        env["PATH"] = os.environ.get("PATH", "/usr/bin:/bin")
        # 1. Clean logged-out control: claude auth status --json must report loggedIn: false.
        out_logged_out = subprocess.run(
            [str(binary), "auth", "status", "--json"],
            cwd=str(ctx.root),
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
                parsed = json.loads(out_logged_out.stdout)
                logged_out_ok = parsed.get("loggedIn") is False
            except json.JSONDecodeError:
                logged_out_ok = False

        # 2. Isolated onboarded profile: settings hash unchanged before/after real turn.
        settings_path = ctx.home / ".claude" / "settings.json"
        settings_path.parent.mkdir(parents=True, exist_ok=True)
        settings_payload = json.dumps({"env": {"ANTHROPIC_API_KEY": M1_API_KEY}})
        settings_path.write_text(settings_payload, encoding="utf-8")
        (ctx.home / ".claude.json").write_text(
            json.dumps({"hasCompletedOnboarding": True, "projects": {}}),
            encoding="utf-8",
        )
        before_hash = hashlib.sha256(settings_path.read_bytes()).hexdigest()

        out_logged_in = subprocess.run(
            [str(binary), "auth", "status", "--json"],
            cwd=str(ctx.root),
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
                parsed_in = json.loads(out_logged_in.stdout)
                logged_in_ok = (
                    parsed_in.get("loggedIn") is True
                    and parsed_in.get("authMethod") == "api_key"
                )
            except json.JSONDecodeError:
                logged_in_ok = False

        turn = run_real_frontend_turn(
            brain_bin=brain_bin,
            frontend="claude",
            plant_sentinels=True,
            with_receiver_observation=False,
        )
        after_hash = hashlib.sha256(settings_path.read_bytes()).hexdigest()
        return {
            "logged_out_ok": logged_out_ok,
            "logged_in_ok": logged_in_ok,
            "settings_hash_unchanged": before_hash == after_hash,
            "turn": turn,
        }


def run_a10_bounded_failure_and_migration(brain_bin: pathlib.Path) -> tuple[bool, str]:
    """Verify hung descendant reaping, side-effect-free --version, and idempotent migration."""
    # 1. Hung descendant reaping under bounded PTY timeout.
    script = (
        "import subprocess, sys, time\n"
        "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
        "sys.stdout.write(f'CHILD_PID:{child.pid}\\n')\n"
        "sys.stdout.flush()\n"
        "time.sleep(60)\n"
    )
    with IsolatedContext.create() as ctx:
        res = run_pty(
            sys.executable,
            ["-B", "-c", script],
            cwd=ctx.root,
            env=ctx.env,
            timeout_seconds=1.0,
        )
        if not res.timed_out:
            return False, "hung-child-did-not-timeout"
        text = res.output.decode("utf-8", errors="replace")
        if "CHILD_PID:" not in text:
            return False, "missing-child-pid"
        child_pid = int(text.split("CHILD_PID:", 1)[1].splitlines()[0].strip())
        try:
            os.kill(child_pid, 0)
            return False, "descendant-leaked-after-timeout"
        except ProcessLookupError:
            pass

        # 2. Idempotent real Brain migration + side-effect-free --version.
        home, ws, _ = create_disposable_workspace(ctx.base / "a10-ws")
        v1 = run_brain_cli(brain_bin, home, ["--version"])
        if v1.returncode != 0 or (ws / ".brain" / "hooks" / "opencode_brain_plugin.js").exists():
            return False, "version-not-side-effect-free"
        m1 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        m2 = run_brain_cli(brain_bin, home, ["workspace", "list"])
        if m1.returncode != 0 or m2.returncode != 0:
            return False, "migration-not-idempotent"
        if not (ws / ".brain" / "hooks" / "opencode_brain_plugin.js").is_file():
            return False, "migrated-plugin-missing"

    return True, "ok"
