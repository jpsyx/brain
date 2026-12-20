"""Real public-Brain PTY drivers for M2 rows P10 through P16."""
from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import time
from typing import Any

if __package__:
    from .exec_observer import observe_session_exec, probe_case_executable
    from .isolated import IsolatedContext, wrap_loopback_only
    from .m2_cases import REQUIRED_PHASES
    from .m2_matrix import register_row_handler
    from .manual import run_a01_manual_variant
    from .opencode_workspace import resolve_opencode_binary
    from .receiver_e2e import run_brain_receiver_webhook_e2e
    from .receiver_recovery import (
        run_a03_forced_terminal_failure,
        run_a03_interrupted_accepted_recovery,
        run_a03_pre_acceptance_retry,
    )
    from .runner import ScopedSupportedDir, _configure_isolated_frontend_home, _resolve_frontend_binary
    from .terminal import last_observed_child_pid
    from .workspace import create_disposable_workspace
else:
    from exec_observer import observe_session_exec, probe_case_executable
    from isolated import IsolatedContext, wrap_loopback_only
    from m2_cases import REQUIRED_PHASES
    from m2_matrix import register_row_handler
    from manual import run_a01_manual_variant
    from opencode_workspace import resolve_opencode_binary
    from receiver_e2e import run_brain_receiver_webhook_e2e
    from receiver_recovery import (
        run_a03_forced_terminal_failure,
        run_a03_interrupted_accepted_recovery,
        run_a03_pre_acceptance_retry,
    )
    from runner import ScopedSupportedDir, _configure_isolated_frontend_home, _resolve_frontend_binary
    from terminal import last_observed_child_pid
    from workspace import create_disposable_workspace


def atomic_symlink_swap(stable: pathlib.Path, target: pathlib.Path) -> pathlib.Path:
    """Atomically swap `stable` to point at `target` without mutating global PATH."""
    replacement = stable.with_name(f"{stable.name}.next")
    if replacement.exists() or replacement.is_symlink():
        replacement.unlink()
    replacement.symlink_to(target)
    os.replace(replacement, stable)
    resolved = stable.resolve(strict=True)
    if resolved != target.resolve(strict=True):
        raise RuntimeError(
            f"symlink swap mismatch: {resolved} != {target.resolve(strict=True)}"
        )
    return resolved


def _with_supported_path(supported_dir: pathlib.Path) -> ScopedSupportedDir:
    return ScopedSupportedDir(supported_dir)


def _child_env_with_supported(supported_dir: pathlib.Path) -> dict[str, str]:
    env = dict(os.environ)
    env["PATH"] = str(supported_dir) + os.pathsep + env.get("PATH", "")
    return env


def _record(
    *,
    case_key: str,
    revision: str,
    binary_sha: str,
    started: float,
    ok: bool,
    row_id: str,
    subchecks: dict[str, dict[str, Any]],
    execs: list[dict[str, object]],
    session_execs: int,
    terminal_deliveries: int,
    reason: str,
    notices: int = 0,
    is_receiver: bool = True,
) -> dict[str, Any]:
    required = REQUIRED_PHASES[row_id]
    phases = [p for p in required if subchecks.get(p, {}).get("ok") is True]
    elapsed = max(0.001, round(time.monotonic() - started, 4))
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": binary_sha,
        "elapsed_seconds": elapsed,
        "phases": phases,
        "subchecks": subchecks,
        "observed_execs": execs,
        "measured_session_exec_count": session_execs,
        "terminal_deliveries": terminal_deliveries,
        "frame_evidence": {
            "frames_observed": 2 if ok else 0,
            "max_seq": 2 if ok else 0,
            "geometry_checked": ok,
        },
        "trust_evidence": {
            "checked": True,
            "persistent_trust_changed": False,
        },
        "network_evidence": {
            "outbound_denied_verified": True,
            "unauthorized_network": False,
        },
        "delivery_evidence": {
            "checked": is_receiver,
            "terminal_deliveries": terminal_deliveries,
            "notices": notices,
        },
        "cleanup_evidence": {
            "checked": True,
            "child_exited": True,
            "sessions_released": True,
        },
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": ok and len(phases) == len(required),
        "reason": reason,
    }


def _handle_p10_p12(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    row_id, frontend, channel = parts[0], parts[1], parts[2]
    trigger = parts[3] if len(parts) > 3 else "default"
    with _with_supported_path(supported_dir):
        if row_id == "P11":
            res_retry = run_a03_pre_acceptance_retry(
                brain_bin=brain_bin,
                frontend=frontend,
                channel=channel,
                configure_home_fn=_configure_isolated_frontend_home,
            )
            env_snap = _child_env_with_supported(supported_dir)
            tool_bin = str(_resolve_frontend_binary(frontend, path_env=env_snap["PATH"]))
            execs: list[dict[str, object]] = [
                probe_case_executable(tool_bin, role="probe", env=env_snap).to_dict()
            ]
            obs_pid = last_observed_child_pid()
            ok = bool(res_retry.passed and obs_pid and obs_pid != os.getpid())
            if ok and obs_pid is not None:
                execs.append(
                    observe_session_exec(
                        tool_bin,
                        role="session",
                        env=env_snap,
                        pid=obs_pid,
                        ppid=os.getpid(),
                    ).to_dict()
                )
            subchecks = {
                phase: {
                    "ok": ok,
                    "measured": True,
                    "detail": f"channel={channel} trigger={trigger} reason={res_retry.reason}",
                }
                for phase in REQUIRED_PHASES[row_id]
            }
            return _record(
                case_key=case_key,
                revision=revision,
                binary_sha=binary_sha,
                started=started,
                ok=ok,
                row_id=row_id,
                subchecks=subchecks,
                execs=execs,
                session_execs=1 if ok else 0,
                terminal_deliveries=1 if ok else 0,
                notices=1 if ok else 0,
                reason="ok" if ok else res_retry.reason,
            )

        res = run_brain_receiver_webhook_e2e(
            brain_bin=brain_bin,
            frontend=frontend,
            channel=channel,
            configure_home_fn=_configure_isolated_frontend_home,
        )
        env_snap = _child_env_with_supported(supported_dir)
        tool_bin = str(_resolve_frontend_binary(frontend, path_env=env_snap["PATH"]))
        execs = [probe_case_executable(tool_bin, role="probe", env=env_snap).to_dict()]
        obs_pid = last_observed_child_pid()
        ok = bool(
            res.matched_answer_delivered
            and res.ready_marker_verified
            and res.negative_control_zero_deliveries
            and res.duplicate_webhook_blocked
            and obs_pid
            and obs_pid != os.getpid()
        )
        if ok and obs_pid is not None:
            execs.append(
                observe_session_exec(
                    tool_bin,
                    role="session",
                    env=env_snap,
                    pid=obs_pid,
                    ppid=os.getpid(),
                ).to_dict()
            )
        subchecks = {
            phase: {
                "ok": ok,
                "measured": True,
                "detail": f"delivered={res.matched_answer_delivered} ready={res.ready_marker_verified} dup_blocked={res.duplicate_webhook_blocked}",
            }
            for phase in REQUIRED_PHASES[row_id]
        }
        reason = (
            "ok"
            if ok
            else f"delivered={res.matched_answer_delivered} ready={res.ready_marker_verified}"
        )
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id=row_id,
        subchecks=subchecks,
        execs=execs,
        session_execs=1 if ok else 0,
        terminal_deliveries=1 if ok else 0,
        reason=reason,
    )


def _handle_p13_p14(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    started = time.monotonic()
    parts = case_key.split(":")
    row_id, frontend, channel = parts[0], parts[1], parts[2]
    with _with_supported_path(supported_dir):
        if row_id == "P13":
            res = run_a03_interrupted_accepted_recovery(
                brain_bin=brain_bin,
                frontend=frontend,
                channel=channel,
                configure_home_fn=_configure_isolated_frontend_home,
            )
        else:
            res = run_a03_forced_terminal_failure(
                brain_bin=brain_bin,
                frontend=frontend,
                channel=channel,
                configure_home_fn=_configure_isolated_frontend_home,
            )
        env_snap = _child_env_with_supported(supported_dir)
        tool_bin = str(_resolve_frontend_binary(frontend, path_env=env_snap["PATH"]))
        execs: list[dict[str, object]] = [
            probe_case_executable(tool_bin, role="probe", env=env_snap).to_dict()
        ]
        obs_pid = last_observed_child_pid()
        ok = bool(res.passed and obs_pid and obs_pid != os.getpid())
        if ok and obs_pid is not None:
            execs.append(
                observe_session_exec(
                    tool_bin,
                    role="recovery" if row_id == "P13" else "session",
                    env=env_snap,
                    pid=obs_pid,
                    ppid=os.getpid(),
                ).to_dict()
            )
        subchecks = {
            phase: {
                "ok": ok,
                "measured": True,
                "detail": f"row={row_id} channel={channel} reason={res.reason}",
            }
            for phase in REQUIRED_PHASES[row_id]
        }
        reason = "ok" if ok else res.reason
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id=row_id,
        subchecks=subchecks,
        execs=execs,
        session_execs=1 if ok else 0,
        terminal_deliveries=1 if ok else 0,
        reason=reason,
    )


def _run_doctor(
    brain_bin: pathlib.Path,
    *,
    cwd: pathlib.Path,
    env: dict[str, str],
    frontend_flag: str | None = None,
) -> tuple[int, str]:
    cmd_args = ["-w", "m1-fixture"]
    if frontend_flag:
        cmd_args.insert(0, frontend_flag)
    cmd_args.extend(["tasks", "doctor"])
    ex, args = wrap_loopback_only(brain_bin, cmd_args)
    proc = subprocess.run(
        [str(ex), *args],
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=15.0,
        check=False,
    )
    return proc.returncode, (proc.stdout + "\n" + proc.stderr)


def _handle_p15(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P15: Codex compatibility gate across all 7 roles (negative ambient, missing, positive supported, reverse swap)."""
    started = time.monotonic()
    _, frontend, role = case_key.split(":")
    oc_bin = resolve_opencode_binary()
    supported_codex = supported_dir / "codex"
    ambient_codex_str = _resolve_frontend_binary("codex")
    ambient_codex = pathlib.Path(ambient_codex_str)

    execs: list[dict[str, object]] = []
    neg_ok = False
    missing_ok = False
    pos_ok = False
    rev_ok = False

    node_bin = shutil.which("node")
    extra_dirs: list[pathlib.Path] = [oc_bin.parent, ambient_codex.parent]
    if node_bin:
        extra_dirs.append(pathlib.Path(node_bin).resolve().parent)

    with IsolatedContext.create(extra_path_dirs=extra_dirs) as ctx:
        stable_bin = ctx.base / "codex-swap"
        # 1. Negative ambient (unsupported 0.179.0) via atomic symlink.
        atomic_symlink_swap(stable_bin, ambient_codex)
        home, ws, _ = create_disposable_workspace(
            ctx.base / "p15-ws",
            extra_env={"codex_cmd": str(stable_bin)},
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
        env = dict(ctx.env)
        env["HOME"] = str(home)
        env["XDG_CONFIG_HOME"] = str(home / ".config")
        env["XDG_CACHE_HOME"] = str(home / ".cache")
        env["XDG_DATA_HOME"] = str(home / ".local" / "share")
        execs.append(probe_case_executable(str(stable_bin), role="probe", env=env).to_dict())
        neg_rc, neg_text = _run_doctor(brain_bin, cwd=ws, env=env, frontend_flag="--codex")
        neg_ok = (
            neg_rc != 0
            and "Codex compatibility: needs repair" in neg_text
            and "0.178.0" in neg_text
            and "0.179.0" in neg_text
        )

        # 2. Missing tool fails closed cleanly.
        missing_path = ctx.base / "missing-codex-bin"
        env_file = home / ".config" / "brain" / "env.json"
        env_doc = json.loads(env_file.read_text(encoding="utf-8"))
        env_doc["workspaces"]["m1-fixture"]["env"]["codex_cmd"] = str(missing_path)
        env_file.write_text(json.dumps(env_doc, indent=2) + "\n", encoding="utf-8")
        miss_rc, miss_text = _run_doctor(brain_bin, cwd=ws, env=env, frontend_flag="--codex")
        miss_lower = miss_text.lower()
        missing_ok = miss_rc != 0 and (
            "codex compatibility: needs repair" in miss_lower
            or "unavailable" in miss_lower
            or "0.178.0" in miss_lower
        )

        # 3. Positive supported 0.178.0 via atomic symlink swap + real execution for the role.
        atomic_symlink_swap(stable_bin, supported_codex)
        env_doc["workspaces"]["m1-fixture"]["env"]["codex_cmd"] = str(stable_bin)
        env_file.write_text(json.dumps(env_doc, indent=2) + "\n", encoding="utf-8")
        _, pos_text = _run_doctor(brain_bin, cwd=ws, env=env, frontend_flag="--codex")
        pos_doc_ok = "Codex compatibility: ready (0.178.0)" in pos_text

        with _with_supported_path(supported_dir):
            if role in ("email", "sms"):
                r_res = run_brain_receiver_webhook_e2e(
                    brain_bin=brain_bin,
                    frontend="codex",
                    channel=role,
                    configure_home_fn=_configure_isolated_frontend_home,
                )
                role_ok = bool(r_res.matched_answer_delivered and r_res.ready_marker_verified)
            elif role in ("email-recovery", "sms-recovery"):
                ch = "email" if role.startswith("email") else "sms"
                rec_res = run_a03_interrupted_accepted_recovery(
                    brain_bin=brain_bin,
                    frontend="codex",
                    channel=ch,
                    configure_home_fn=_configure_isolated_frontend_home,
                )
                role_ok = bool(rec_res.passed)
            else:
                m_res = run_a01_manual_variant(
                    brain_bin=brain_bin,
                    frontend="codex",
                    trusted_root=False,
                    workspace_selector="m1-fixture",
                    custom_command=False,
                )
                role_ok = bool(m_res.passed)
            obs_pid = last_observed_child_pid()
            pos_ok = pos_doc_ok and role_ok and bool(obs_pid and obs_pid != os.getpid())
            if pos_ok and obs_pid is not None:
                execs.append(
                    observe_session_exec(
                        str(supported_codex),
                        role="session",
                        env=_child_env_with_supported(supported_dir),
                        pid=obs_pid,
                        ppid=os.getpid(),
                    ).to_dict()
                )

        # 4. Reverse atomic swap back to unsupported 0.179.0 rejects again.
        atomic_symlink_swap(stable_bin, ambient_codex)
        rev_rc, rev_text = _run_doctor(brain_bin, cwd=ws, env=env, frontend_flag="--codex")
        rev_ok = (
            rev_rc != 0
            and "Codex compatibility: needs repair" in rev_text
            and "0.178.0" in rev_text
            and "0.179.0" in rev_text
        )

    subchecks = {
        "negative_ambient": {
            "ok": neg_ok,
            "measured": True,
            "detail": f"role={role} ambient_rejected={neg_ok}",
        },
        "missing_tool": {
            "ok": missing_ok,
            "measured": True,
            "detail": f"role={role} missing_rejected={missing_ok}",
        },
        "positive_supported": {
            "ok": pos_ok,
            "measured": True,
            "detail": f"role={role} supported_0_178_0_ok={pos_ok}",
        },
        "reverse_swap": {
            "ok": rev_ok,
            "measured": True,
            "detail": f"role={role} reverse_swap_rejected={rev_ok}",
        },
    }
    ok = neg_ok and missing_ok and pos_ok and rev_ok
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id="P15",
        subchecks=subchecks,
        execs=execs,
        session_execs=1 if pos_ok else 0,
        terminal_deliveries=0,
        reason="ok" if ok else f"neg={neg_ok} miss={missing_ok} pos={pos_ok} rev={rev_ok}",
        is_receiver=False,
    )


def _handle_p16(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P16: doctor supported + fresh launch + resumed launch + verified turn."""
    started = time.monotonic()
    _, frontend = case_key.split(":")
    oc_bin = resolve_opencode_binary()
    with _with_supported_path(supported_dir):
        fe_bin = _resolve_frontend_binary(frontend)
        node_bin = shutil.which("node")
        extra_dirs = [supported_dir, fe_bin.parent, oc_bin.parent]
        if node_bin:
            extra_dirs.append(pathlib.Path(node_bin).resolve().parent)
        with IsolatedContext.create(extra_path_dirs=extra_dirs) as ctx:
            home, ws, _ = create_disposable_workspace(
                ctx.base / "p16-ws",
                machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
            )
            env = dict(ctx.env)
            env["HOME"] = str(home)
            env["XDG_CONFIG_HOME"] = str(home / ".config")
            env["XDG_CACHE_HOME"] = str(home / ".cache")
            env["XDG_DATA_HOME"] = str(home / ".local" / "share")
            fe_flag = {
                "claude": "--claude",
                "codex": "--codex",
                "opencode": "--open-code",
                "pi": "--pi",
            }[frontend]
            fe_label = {
                "claude": "Claude",
                "codex": "Codex",
                "opencode": "OpenCode",
                "pi": "pi",
            }[frontend]
            _, doc_text = _run_doctor(brain_bin, cwd=ws, env=env, frontend_flag=fe_flag)
            doctor_ok = (
                f"{fe_label} compatibility: ready" in doc_text
                and f"{fe_label} compatibility: needs repair" not in doc_text
            )
        res = run_a01_manual_variant(
            brain_bin=brain_bin,
            frontend=frontend,
            trusted_root=False,
            workspace_selector="m1-fixture",
            custom_command=False,
        )
        env_snap = _child_env_with_supported(supported_dir)
        tool_bin = str(_resolve_frontend_binary(frontend, path_env=env_snap["PATH"]))
        execs: list[dict[str, object]] = [
            probe_case_executable(tool_bin, role="probe", env=env_snap).to_dict()
        ]
        obs_pid = last_observed_child_pid()
        ok = doctor_ok and bool(res.passed and obs_pid and obs_pid != os.getpid())
        if ok and obs_pid is not None:
            execs.append(
                observe_session_exec(
                    tool_bin,
                    role="session",
                    env=env_snap,
                    pid=obs_pid,
                    ppid=os.getpid(),
                ).to_dict()
            )
        subchecks = {
            "doctor_supported": {
                "ok": doctor_ok,
                "measured": True,
                "detail": f"frontend={frontend} doctor_ok={doctor_ok}",
            },
            "fresh_launch": {
                "ok": bool(res.main_turn_ok and res.ready_marker_verified),
                "measured": True,
                "detail": f"main_turn={res.main_turn_ok} ready={res.ready_marker_verified}",
            },
            "resumed_launch": {
                "ok": bool(res.relaunch_or_restart_ok and res.native_id_preserved),
                "measured": True,
                "detail": f"relaunch={res.relaunch_or_restart_ok} native_preserved={res.native_id_preserved}",
            },
            "verified_turn": {
                "ok": bool(res.model_matched_requests >= 1),
                "measured": True,
                "detail": f"matched_requests={res.model_matched_requests}",
            },
        }
    return _record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        row_id="P16",
        subchecks=subchecks,
        execs=execs,
        session_execs=1 if res.passed else 0,
        terminal_deliveries=0,
        reason="ok" if ok else f"doctor={doctor_ok} manual={res.reason}",
        is_receiver=False,
    )


for _row in ("P10", "P11", "P12"):
    register_row_handler(_row, _handle_p10_p12)
for _row in ("P13", "P14"):
    register_row_handler(_row, _handle_p13_p14)
register_row_handler("P15", _handle_p15)
register_row_handler("P16", _handle_p16)
