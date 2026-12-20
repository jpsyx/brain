"""Native OpenCode 1.19.5 controls for M1 prompt-free trust and resume bugs."""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import time
import uuid
from dataclasses import dataclass
from typing import Any

if __package__:
    from .isolated import IsolatedContext, wrap_loopback_only
    from .model import LoopbackModelServer, TurnSpec
    from .opencode_workspace import (
        HOOK_FILES,
        REPO_ROOT,
        WORKSPACE_ID,
        file_uri,
        has_trust_banner,
        init_state_db,
        install_workspace_hooks,
        marker_before_session_updated,
        opencode_config_json,
        opencode_version,
        read_events,
        read_json,
        read_recorded_session_id,
        resolve_opencode_binary,
        write_bunfig,
        write_recorder_plugin,
    )
    from .registry import LoopbackNpmRegistry
    from .terminal import run_pty
else:
    from isolated import IsolatedContext, wrap_loopback_only
    from model import LoopbackModelServer, TurnSpec
    from opencode_workspace import (
        HOOK_FILES,
        REPO_ROOT,
        WORKSPACE_ID,
        file_uri,
        has_trust_banner,
        init_state_db,
        install_workspace_hooks,
        marker_before_session_updated,
        opencode_config_json,
        opencode_version,
        read_events,
        read_json,
        read_recorded_session_id,
        resolve_opencode_binary,
        write_bunfig,
        write_recorder_plugin,
    )
    from registry import LoopbackNpmRegistry
    from terminal import run_pty


@dataclass
class _SessionRun:
    ctx: IsolatedContext
    binary: pathlib.Path
    model: LoopbackModelServer
    plugin_path: pathlib.Path
    recorder_path: pathlib.Path
    events_jsonl: pathlib.Path
    state_db: pathlib.Path
    responses_dir: pathlib.Path
    obs_dir: pathlib.Path
    instance_id: str


def _prepare_session_run(
    ctx: IsolatedContext,
    binary: pathlib.Path,
    model: LoopbackModelServer,
    registry_url: str,
) -> _SessionRun:
    write_bunfig(ctx.home, registry_url)
    _, plugin_path = install_workspace_hooks(ctx)
    recorder_path = ctx.base / "fixture_event_recorder.js"
    events_jsonl = ctx.base / "events.jsonl"
    write_recorder_plugin(recorder_path, events_jsonl)
    state_db = ctx.base / "state.db"
    responses_dir = ctx.base / "responses"
    obs_dir = ctx.base / "observations"
    responses_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    obs_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    return _SessionRun(
        ctx=ctx,
        binary=binary,
        model=model,
        plugin_path=plugin_path,
        recorder_path=recorder_path,
        events_jsonl=events_jsonl,
        state_db=state_db,
        responses_dir=responses_dir,
        obs_dir=obs_dir,
        instance_id=str(uuid.uuid4()),
    )


def _sanitize_turn_summary(entry: dict[str, Any]) -> dict[str, Any]:
    sanitized = dict(entry)
    sanitized.pop("raw_output", None)
    recorded = sanitized.pop("recorded_session_id", None)
    sanitized["session_id_recorded"] = bool(recorded)
    return sanitized


def _run_opencode_turn(
    run: _SessionRun,
    *,
    session_id: str | None,
    mini: bool,
    nonce: str,
    answer: str,
    timeout_seconds: float,
) -> dict[str, Any]:
    run.model.add_turn(TurnSpec(nonce=nonce, answer_text=answer))
    job_token = str(uuid.uuid4())
    response_id = f"resp-{uuid.uuid4().hex[:8]}"
    obs_path = run.obs_dir / f"{response_id}.json"
    response_path = run.responses_dir / f"{response_id}.json"
    run.events_jsonl.unlink(missing_ok=True)

    init_state_db(run.state_db, session_id or "pending-opencode", run.instance_id)

    import fcntl
    import shutil
    launch_nonce = str(uuid.uuid4())
    launch_root = run.ctx.base / "launches" / launch_nonce
    lifecycle_dir = launch_root / "lifecycle"
    lifecycle_dir.mkdir(parents=True, exist_ok=True)
    os.chmod(launch_root, 0o700)
    os.chmod(lifecycle_dir, 0o700)
    for hook_name in HOOK_FILES:
        dst = lifecycle_dir / hook_name
        shutil.copyfile(REPO_ROOT / "scripts" / hook_name, dst)
        os.chmod(dst, 0o700)
    owner_lock_path = launch_root / "owner.lock"
    owner_lock_fd = os.open(
        str(owner_lock_path), os.O_CREAT | os.O_RDWR | os.O_CLOEXEC, 0o600
    )
    fcntl.flock(owner_lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    lock_st = os.fstat(owner_lock_fd)
    grant_path = lifecycle_dir / "grant.json"
    grant_payload = {
        "schema_version": 1,
        "launch_nonce": launch_nonce,
        "generation": 1,
        "role": "receiver",
        "workspace_id": WORKSPACE_ID,
        "actor_id": "member",
        "channel": "sms",
        "frontend": "opencode",
        "owner_lock_id": f"{lock_st.st_dev}:{lock_st.st_ino}",
        "instance_id": run.instance_id,
        "pid": os.getpid(),
        "expected_native_id": session_id or "pending-opencode",
        "response_id": response_id,
    }
    grant_path.write_text(json.dumps(grant_payload), encoding="utf-8")
    os.chmod(grant_path, 0o600)

    before_matched = run.model.metrics().matched_requests
    env = dict(run.ctx.env)
    env.update(
        {
            "OPENCODE_CONFIG_CONTENT": opencode_config_json(
                run.model, [run.plugin_path, run.recorder_path]
            ),
            "OPENCODE_DISABLE_AUTOUPDATE": "1",
            "OPENCODE_DISABLE_MODELS_FETCH": "1",
            "OPENCODE_DISABLE_DEFAULT_PLUGINS": "1",
            "OPENCODE_DISABLE_LSP_DOWNLOAD": "1",
            "BRAIN_WORKSPACE_ID": WORKSPACE_ID,
            "BRAIN_WORKSPACE": "m1-test",
            "BRAIN_ROOT": str(run.ctx.root),
            "BRAIN_ACTOR_ID": "member",
            "BRAIN_CHANNEL": "sms",
            "BRAIN_AGENT_KIND": "opencode",
            "BRAIN_INSTANCE_ID": run.instance_id,
            "BRAIN_PID": str(os.getpid()),
            "BRAIN_STATE_DB": str(run.state_db),
            "BRAIN_RESPONSE_DIR": str(run.responses_dir),
            "BRAIN_RESPONSE_ID": response_id,
            "BRAIN_RECEIVER_JOB_TOKEN": job_token,
            "BRAIN_RECEIVER_OBSERVATION_PATH": str(obs_path),
            "BRAIN_LIFECYCLE_DIR": str(lifecycle_dir),
            "BRAIN_LAUNCH_NONCE": launch_nonce,
        }
    )
    if session_id is not None:
        env["BRAIN_OPENCODE_RESUME_ID"] = session_id

    prompt = (
        f"Reply with the exact answer for {nonce}.\n"
        f"<!-- brain:receiver-job-token={job_token} -->"
    )
    args: list[str] = []
    if mini:
        args.append("--mini")
    if session_id is not None:
        args.extend(["--session", session_id])
    args.extend(["--prompt", prompt])

    settled_at: list[float | None] = [None]

    def _stop_when() -> bool:
        if response_path.is_file():
            if settled_at[0] is None:
                settled_at[0] = time.monotonic()
            return (time.monotonic() - settled_at[0]) >= 0.4
        return False

    try:
        pty_res = run_pty(
            run.binary,
            args,
            cwd=run.ctx.root,
            env=env,
            timeout_seconds=timeout_seconds,
            loopback_only=True,
            stop_when=_stop_when,
        )
    finally:
        os.close(owner_lock_fd)

    after_matched = run.model.metrics().matched_requests
    events = read_events(run.events_jsonl)
    obs = read_json(obs_path)
    resp = read_json(response_path)
    recorded_session_id = read_recorded_session_id(run.state_db)

    accepted_before_stop = bool(
        obs is not None
        and obs.get("phase") == "completed"
        and obs.get("accepted_at_unix_ms") is not None
        and obs.get("completed_at_unix_ms") is not None
        and int(obs["accepted_at_unix_ms"]) <= int(obs["completed_at_unix_ms"])
        and int(obs["revision"]) >= 2
    )
    event_order = [
        f"{e['type']}:{e['role']}"
        if e.get("role")
        else (f"{e['type']}:marker" if e.get("has_marker") else str(e["type"]))
        for e in events
    ]
    return {
        "new_requests": after_matched - before_matched,
        "response_published": resp is not None and resp.get("message") == answer,
        "accepted_before_stop": accepted_before_stop,
        "observation_revision": obs.get("revision") if obs else None,
        "observation_phase": obs.get("phase") if obs else None,
        "has_accepted_timestamp": bool(obs and obs.get("accepted_at_unix_ms") is not None),
        "marker_before_session_updated": marker_before_session_updated(events),
        "trust_banner": has_trust_banner(pty_res.output),
        "recorded_session_id": recorded_session_id,
        "event_order": event_order[:20],
        "elapsed_seconds": round(pty_res.elapsed_seconds, 3),
        "raw_output": pty_res.output,
    }


def run_cold_warm_control(binary: pathlib.Path) -> dict[str, Any]:
    """Compare pure discovery vs hanging and fast-404 loopback npm registries."""
    with LoopbackNpmRegistry(mode="fast_404") as fast_reg:
        with IsolatedContext.create(
            extra_path_dirs=[binary.parent],
            registry_url=fast_reg.base_url,
        ) as ctx:
            write_bunfig(ctx.home, fast_reg.base_url)
            t0 = time.monotonic()
            pure_exec, pure_args = wrap_loopback_only(
                binary, ["session", "list", "--format", "json", "--pure"]
            )
            pure_proc = subprocess.run(
                [str(pure_exec), *pure_args],
                cwd=ctx.root,
                stdin=subprocess.DEVNULL,
                env=ctx.env,
                capture_output=True,
                text=True,
                timeout=10.0,
                check=False,
            )
            pure_elapsed = round(time.monotonic() - t0, 3)
            pure_json_ok = False
            if pure_proc.returncode == 0:
                stripped = pure_proc.stdout.strip()
                if not stripped:
                    pure_json_ok = True
                else:
                    try:
                        pure_json_ok = isinstance(json.loads(stripped), list)
                    except json.JSONDecodeError:
                        pure_json_ok = False
            pure_reg_requests = fast_reg.metrics().total_requests

    with LoopbackNpmRegistry(mode="hang", hang_seconds=15.0) as hang_reg:
        with IsolatedContext.create(
            extra_path_dirs=[binary.parent],
            registry_url=hang_reg.base_url,
        ) as ctx:
            write_bunfig(ctx.home, hang_reg.base_url)
            _, plugin_path = install_workspace_hooks(ctx)
            env = dict(ctx.env)
            env.update(
                {
                    "OPENCODE_CONFIG_CONTENT": json.dumps(
                        {"autoupdate": False, "plugin": [file_uri(plugin_path)]}
                    ),
                    "OPENCODE_DISABLE_AUTOUPDATE": "1",
                    "OPENCODE_DISABLE_MODELS_FETCH": "1",
                    "OPENCODE_DISABLE_DEFAULT_PLUGINS": "1",
                }
            )
            hang_res = run_pty(
                binary,
                ["session", "list", "--format", "json"],
                cwd=ctx.root,
                env=env,
                timeout_seconds=4.0,
                loopback_only=True,
            )
            hang_metrics = hang_reg.metrics()

    with LoopbackNpmRegistry(mode="fast_404") as fast_reg:
        with IsolatedContext.create(
            extra_path_dirs=[binary.parent],
            registry_url=fast_reg.base_url,
        ) as ctx:
            write_bunfig(ctx.home, fast_reg.base_url)
            _, plugin_path = install_workspace_hooks(ctx)
            recorder_path = ctx.base / "recorder.js"
            events_jsonl = ctx.base / "events.jsonl"
            write_recorder_plugin(recorder_path, events_jsonl)
            env = dict(ctx.env)
            env.update(
                {
                    "OPENCODE_CONFIG_CONTENT": json.dumps(
                        {
                            "autoupdate": False,
                            "plugin": [file_uri(plugin_path), file_uri(recorder_path)],
                        }
                    ),
                    "OPENCODE_DISABLE_AUTOUPDATE": "1",
                    "OPENCODE_DISABLE_MODELS_FETCH": "1",
                    "OPENCODE_DISABLE_DEFAULT_PLUGINS": "1",
                }
            )
            cold_res = run_pty(
                binary,
                ["session", "list", "--format", "json"],
                cwd=ctx.root,
                env=env,
                timeout_seconds=12.0,
                loopback_only=True,
            )
            cold_loaded = any(
                e.get("type") == "plugin.loaded" for e in read_events(events_jsonl)
            )
            cold_metrics = fast_reg.metrics()

            events_jsonl.unlink(missing_ok=True)
            warm_res = run_pty(
                binary,
                ["session", "list", "--format", "json"],
                cwd=ctx.root,
                env=env,
                timeout_seconds=12.0,
                loopback_only=True,
            )
            warm_loaded = any(
                e.get("type") == "plugin.loaded" for e in read_events(events_jsonl)
            )

    return {
        "pure_discovery": {
            "exit_code": pure_proc.returncode,
            "json_list": pure_json_ok,
            "registry_requests": pure_reg_requests,
            "elapsed_seconds": pure_elapsed,
        },
        "cold_hanging_registry": {
            "timed_out": hang_res.timed_out,
            "trust_banner": has_trust_banner(hang_res.output),
            "plugin_package_requests": hang_metrics.plugin_package_requests,
            "total_registry_requests": hang_metrics.total_requests,
            "elapsed_seconds": round(hang_res.elapsed_seconds, 3),
        },
        "cold_fast_404": {
            "exit_code": cold_res.exit_code,
            "timed_out": cold_res.timed_out,
            "trust_banner": has_trust_banner(cold_res.output),
            "plugin_loaded": cold_loaded,
            "plugin_package_requests": cold_metrics.plugin_package_requests,
            "elapsed_seconds": round(cold_res.elapsed_seconds, 3),
        },
        "warm_retry": {
            "exit_code": warm_res.exit_code,
            "timed_out": warm_res.timed_out,
            "plugin_loaded": warm_loaded,
            "elapsed_seconds": round(warm_res.elapsed_seconds, 3),
        },
    }


def _verify_outbound_denied_preflight(ctx: IsolatedContext) -> bool:
    """Confirm the loopback-only sandbox denies non-loopback egress with EPERM/EACCES."""
    probe = (
        "import errno, socket, sys\n"
        "try:\n"
        "    with socket.create_connection(('.'.join(('192', '0', '2', '1')), 443), timeout=1.0):\n"
        "        sys.exit(2)\n"
        "except OSError as exc:\n"
        "    sys.exit(0 if exc.errno in (errno.EPERM, errno.EACCES) else 3)\n"
    )
    exec_path, exec_args = wrap_loopback_only(sys.executable, ["-B", "-c", probe])
    proc = subprocess.run(
        [str(exec_path), *exec_args],
        cwd=ctx.root,
        stdin=subprocess.DEVNULL,
        env=ctx.env,
        capture_output=True,
        timeout=5.0,
        check=False,
    )
    return proc.returncode == 0


def run_opencode_native_controls() -> dict[str, Any]:
    """Run fresh, full-resume, mini-resume, and cold/warm controls on OpenCode."""
    binary = resolve_opencode_binary()
    with IsolatedContext.create(extra_path_dirs=[binary.parent]) as preflight_ctx:
        outbound_denied = _verify_outbound_denied_preflight(preflight_ctx)
        if not outbound_denied:
            raise RuntimeError("loopback-only outbound deny preflight failed before launching OpenCode")

    with LoopbackNpmRegistry(mode="fast_404") as registry:
        with LoopbackModelServer([]) as model:
            # 1. Positive fresh-turn control.
            with IsolatedContext.create(
                extra_path_dirs=[binary.parent],
                registry_url=registry.base_url,
            ) as ctx:
                version = opencode_version(binary, ctx.env, cwd=ctx.root)
                fresh_run = _prepare_session_run(ctx, binary, model, registry.base_url)
                fresh = _run_opencode_turn(
                    fresh_run,
                    session_id=None,
                    mini=False,
                    nonce=f"nonce-fresh-{uuid.uuid4().hex[:8]}",
                    answer="fresh-turn-ok",
                    timeout_seconds=20.0,
                )
                if not (fresh["new_requests"] == 1 and fresh["accepted_before_stop"]):
                    raise RuntimeError(
                        f"OpenCode fresh positive control failed: {_sanitize_turn_summary(fresh)!r}"
                    )

            # 2. Separate seeded session for full-mode prompted resume.
            with IsolatedContext.create(
                extra_path_dirs=[binary.parent],
                registry_url=registry.base_url,
            ) as ctx:
                full_run = _prepare_session_run(ctx, binary, model, registry.base_url)
                seed_full_answer = f"seed-full-answer-{uuid.uuid4().hex[:6]}"
                seed_full = _run_opencode_turn(
                    full_run,
                    session_id=None,
                    mini=False,
                    nonce=f"nonce-seed-full-{uuid.uuid4().hex[:8]}",
                    answer=seed_full_answer,
                    timeout_seconds=20.0,
                )
                full_session_id = seed_full["recorded_session_id"]
                if not (
                    full_session_id
                    and seed_full["new_requests"] == 1
                    and seed_full["accepted_before_stop"]
                ):
                    raise RuntimeError("failed to seed full-resume OpenCode session")
                full = _run_opencode_turn(
                    full_run,
                    session_id=full_session_id,
                    mini=False,
                    nonce=f"nonce-resume-full-{uuid.uuid4().hex[:8]}",
                    answer="resume-full-should-not-arrive-on-1.19.5",
                    timeout_seconds=8.0,
                )
                full["history_loaded"] = (
                    seed_full_answer.encode("utf-8") in full["raw_output"]
                )

            # 3. Separate seeded session for mini-mode prompted resume.
            with IsolatedContext.create(
                extra_path_dirs=[binary.parent],
                registry_url=registry.base_url,
            ) as ctx:
                mini_run = _prepare_session_run(ctx, binary, model, registry.base_url)
                seed_mini = _run_opencode_turn(
                    mini_run,
                    session_id=None,
                    mini=False,
                    nonce=f"nonce-seed-mini-{uuid.uuid4().hex[:8]}",
                    answer=f"seed-mini-answer-{uuid.uuid4().hex[:6]}",
                    timeout_seconds=20.0,
                )
                mini_session_id = seed_mini["recorded_session_id"]
                if not (
                    mini_session_id
                    and seed_mini["new_requests"] == 1
                    and seed_mini["accepted_before_stop"]
                ):
                    raise RuntimeError("failed to seed mini-resume OpenCode session")
                mini = _run_opencode_turn(
                    mini_run,
                    session_id=mini_session_id,
                    mini=True,
                    nonce=f"nonce-resume-mini-{uuid.uuid4().hex[:8]}",
                    answer="resume-mini-answer",
                    timeout_seconds=20.0,
                )

    cold_warm = run_cold_warm_control(binary)

    fresh = _sanitize_turn_summary(fresh)
    full = _sanitize_turn_summary(full)
    mini = _sanitize_turn_summary(mini)

    return {
        "opencode_version": version,
        "outbound_denied": outbound_denied,
        "fresh": fresh,
        "full_resume": full,
        "mini_resume": mini,
        "cold_warm": cold_warm,
    }
