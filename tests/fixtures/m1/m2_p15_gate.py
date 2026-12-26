"""Genuine public-Brain PTY driver for M2 row P15 (too-old Codex and Claude rejections + 7 Codex roles)."""
from __future__ import annotations

import json
import pathlib
import time
from typing import Any

if __package__:
    from .agent_build import CODEX
    from .exec_observer import probe_case_executable
    from .isolated import IsolatedContext
    from .m2_common import (
        CTRL_Q, _query_brain_sessions, atomic_symlink_swap, build_m2_child_env, build_m2_record,
        collect_m2_execs, require_m2_screen, run_doctor_isolated, verify_sessions_released,
    )
    from .m2_matrix import register_row_handler
    from .m2_p15_roles import check_too_old_claude_rejected, run_p15_role_positive
    from .terminal import observed_case_runs, reset_case_observations, run_pty
    from .workspace import create_disposable_workspace
else:
    from agent_build import CODEX
    from exec_observer import probe_case_executable
    from isolated import IsolatedContext
    from m2_common import (
        CTRL_Q, _query_brain_sessions, atomic_symlink_swap, build_m2_child_env, build_m2_record,
        collect_m2_execs, require_m2_screen, run_doctor_isolated, verify_sessions_released,
    )
    from m2_matrix import register_row_handler
    from m2_p15_roles import check_too_old_claude_rejected, run_p15_role_positive
    from terminal import observed_case_runs, reset_case_observations, run_pty
    from workspace import create_disposable_workspace


def _handle_p15(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    """P15: too-old Codex and Claude rejections, missing tool, positive Codex role turn, and reverse swap."""
    started = time.monotonic()
    _, _frontend, role = case_key.split(":")
    helper_path = require_m2_screen()
    supported_codex = supported_dir / "codex"
    reset_case_observations()

    with IsolatedContext.create() as ctx:
        old_codex = CODEX.write_too_old(ctx.base / "too-old-codex")
        stable_bin = ctx.base / "codex-swap"
        atomic_symlink_swap(stable_bin, old_codex)
        home, ws, ws_id = create_disposable_workspace(
            ctx.base / "p15-gate-ws",
            extra_env={"codex_cmd": str(stable_bin)},
            machine_env={"markdown_to_pdf_path": "/usr/bin/true"},
        )
        gate_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        neg_env = build_m2_child_env(
            ctx.env,
            home=home,
            frontend="codex",
            supported_dir=supported_dir,
            include_supported=False,
        )
        extra_probes: list[dict[str, object]] = [
            probe_case_executable(str(stable_bin), role="probe", env=neg_env).to_dict()
        ]

        # 1. Negative too-old Codex (doctor + real PTY) AND the too-old Claude control!
        neg_rc, neg_text = run_doctor_isolated(brain_bin, cwd=ws, env=neg_env, frontend_flag="--codex")
        t0 = time.monotonic()
        neg_pty = run_pty(
            brain_bin.resolve(),
            ["-w", "m1-fixture", "--codex"],
            cwd=home,
            env=neg_env,
            timeout_seconds=10.0,
            inherit_supported_dir=False,
            step_send=lambda: CTRL_Q if (time.monotonic() - t0) >= 3.0 else None,
        )
        codex_neg_ok = (
            neg_rc != 0
            and CODEX.is_too_old(extra_probes[0].get("version"))
            and CODEX.refuses_too_old(neg_text)
            and len(_query_brain_sessions(gate_db, "codex")) == 0
            and len(neg_pty.frontend_children) == 0
            and not neg_pty.timed_out
        )
        claude_neg_ok, claude_probe, claude_exited, claude_released = check_too_old_claude_rejected(
            brain_bin, ctx, supported_dir
        )
        if claude_probe:
            extra_probes.append(claude_probe)
        neg_ok = codex_neg_ok and claude_neg_ok

        # 2. Missing tool fails closed on BOTH doctor and real PTY launch.
        missing_path = ctx.base / "missing-codex-bin"
        env_file = home / ".config" / "brain" / "env.json"
        env_doc = json.loads(env_file.read_text(encoding="utf-8"))
        env_doc["workspaces"]["m1-fixture"]["env"]["codex_cmd"] = str(missing_path)
        env_file.write_text(json.dumps(env_doc, indent=2) + "\n", encoding="utf-8")
        miss_rc, miss_text = run_doctor_isolated(brain_bin, cwd=ws, env=neg_env, frontend_flag="--codex")
        t1 = time.monotonic()
        miss_pty = run_pty(
            brain_bin.resolve(),
            ["-w", "m1-fixture", "--codex"],
            cwd=home,
            env=neg_env,
            timeout_seconds=10.0,
            inherit_supported_dir=False,
            step_send=lambda: CTRL_Q if (time.monotonic() - t1) >= 2.5 else None,
        )
        missing_ok = (
            miss_rc != 0
            and (CODEX.minimum in miss_text or "unavailable" in miss_text.lower() or "needs repair" in miss_text.lower())
            and len(_query_brain_sessions(gate_db, "codex")) == 0
            and len(miss_pty.frontend_children) == 0
            and not miss_pty.timed_out
        )

        # 3. Positive supported doctor + real role-specific turn!
        atomic_symlink_swap(stable_bin, supported_codex)
        env_doc["workspaces"]["m1-fixture"]["env"]["codex_cmd"] = str(stable_bin)
        env_file.write_text(json.dumps(env_doc, indent=2) + "\n", encoding="utf-8")
        pos_doc_env = build_m2_child_env(ctx.env, home=home, frontend="codex", supported_dir=supported_dir, include_supported=True)
        _, pos_text = run_doctor_isolated(brain_bin, cwd=ws, env=pos_doc_env, frontend_flag="--codex")
        installed = probe_case_executable(str(supported_codex), role="probe", env=pos_doc_env).version
        pos_doc_ok = (
            CODEX.is_supported(installed)
            and f"Codex compatibility: ready ({CODEX.version_of(installed)})" in pos_text
        )

        reset_case_observations()
        (
            role_ok,
            frames,
            max_seq,
            pos_env,
            trust_ok,
            ready_cnt,
            geom_checked,
            role_exited,
            role_released,
            role_unauth,
        ) = run_p15_role_positive(
            brain_bin=brain_bin,
            role=role,
            stable_bin=stable_bin,
            supported_codex=supported_codex,
            old_codex=old_codex,
            supported_dir=supported_dir,
            ctx=ctx,
            helper_path=helper_path,
        )
        pos_runs = observed_case_runs()
        # Sample provenance WHILE stable_bin still points to the supported build (zero tool_override bypass!).
        is_recovery = role.endswith("-recovery")
        role_by_child_index = ("session", "recovery") if is_recovery else None
        execs, sess_cnt = collect_m2_execs(
            "codex",
            pos_runs,
            probe_env=pos_env,
            role_by_child_index=role_by_child_index,
            extra_probes=extra_probes,
        )
        pos_ok = pos_doc_ok and role_ok

        # 4. Reverse atomic swap back to the too-old build rejects BOTH doctor and real PTY launch again!
        atomic_symlink_swap(stable_bin, old_codex)
        rev_rc, rev_text = run_doctor_isolated(brain_bin, cwd=ws, env=neg_env, frontend_flag="--codex")
        t2 = time.monotonic()
        rev_pty = run_pty(
            brain_bin.resolve(),
            ["-w", "m1-fixture", "--codex"],
            cwd=home,
            env=neg_env,
            timeout_seconds=10.0,
            inherit_supported_dir=False,
            step_send=lambda: CTRL_Q if (time.monotonic() - t2) >= 3.0 else None,
        )
        rev_ok = (
            rev_rc != 0
            and CODEX.refuses_too_old(rev_text)
            and len(_query_brain_sessions(gate_db, "codex")) == 0
            and len(rev_pty.frontend_children) == 0
            and not rev_pty.timed_out
        )
        gate_released = verify_sessions_released(gate_db, "codex")

    child_exited = (
        (not neg_pty.timed_out)
        and (not miss_pty.timed_out)
        and (not rev_pty.timed_out)
        and claude_exited
        and role_exited
    )
    sessions_released = gate_released and claude_released and role_released
    subchecks = {
        "negative_ambient": {"ok": neg_ok, "measured": True, "detail": f"role={role} old_codex_rej={codex_neg_ok} old_claude_rej={claude_neg_ok}"},
        "missing_tool": {"ok": missing_ok, "measured": True, "detail": f"role={role} missing_rej={missing_ok}"},
        "positive_supported": {"ok": pos_ok, "measured": True, "detail": f"role={role} doc={pos_doc_ok} role_turn={role_ok} ready={ready_cnt}"},
        "reverse_swap": {"ok": rev_ok, "measured": True, "detail": f"role={role} reverse_rej={rev_ok}"},
    }
    ok = neg_ok and missing_ok and pos_ok and rev_ok and ready_cnt >= 1
    return build_m2_record(
        case_key=case_key,
        revision=revision,
        binary_sha=binary_sha,
        started=started,
        ok=ok,
        subchecks=subchecks,
        execs=execs,
        session_execs=sess_cnt,
        frames_observed=frames,
        max_seq=max_seq,
        geometry_checked=geom_checked,
        trust_unchanged=trust_ok,
        child_exited=child_exited,
        sessions_released=sessions_released,
        ready_launch_count=ready_cnt,
        unauthorized_network=role_unauth,
        reason=f"neg={neg_ok}(cx={codex_neg_ok},cl={claude_neg_ok}) miss={missing_ok} pos={pos_ok} rev={rev_ok} ready={ready_cnt}",
        real_components=["brain-binary", "installed-codex-binary", "m2-screen-vt100", f"p15-gate-{role}"],
        simulated_components=["local-loopback-model", "local-loopback-provider", "loopback-npm-registry", "too-old-codex-stand-in", "too-old-claude-stand-in"],
    )


register_row_handler("P15", _handle_p15)
