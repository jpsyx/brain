"""Shared synthetic JSONL row builders for M1/M2 evidence validator unit tests."""
from __future__ import annotations

import json
import pathlib

if __package__:
    from .m2_cases import REQUIRED_PHASES
else:
    from m2_cases import REQUIRED_PHASES

VALID_SHA256 = "a" * 64


def valid_version(tool: str) -> str:
    return {
        "claude": "2.1.345 (Claude Code)",
        "codex": "codex-cli 0.178.0",
        "opencode": "1.19.5",
        "pi": "1.10.0",
    }.get(tool, "2.1.345 (Claude Code)")


def valid_exec(
    role: str = "session",
    tool: str = "claude",
    *,
    pid: int | None = 4242,
    ppid: int | None = 4201,
    version: str | None = None,
) -> dict[str, object]:
    return {
        "role": role,
        "tool": tool,
        "executable": f"/usr/local/bin/{tool}",
        "realpath": f"/opt/tools/{tool}",
        "native_realpath": f"/opt/tools/native/{tool}",
        "version": version if version is not None else valid_version(tool),
        "identity": {"dev": 1, "ino": 2, "size": 3, "mtime_ns": 4},
        "pid": pid,
        "ppid": ppid,
        "exit_code": 0,
        "error": None,
    }


def valid_m2_row(case_key: str, rev: str = "deadbeef") -> dict[str, object]:
    row_id = case_key.split(":", 1)[0]
    parts = case_key.split(":")
    tool = parts[1] if len(parts) > 1 and parts[1] in ("claude", "codex", "opencode", "pi") else "codex"
    phases = list(REQUIRED_PHASES[row_id])
    subchecks = {
        phase: {"ok": True, "measured": True, "detail": f"verified:{row_id}:{phase}"}
        for phase in phases
    }
    is_receiver = row_id in ("P10", "P11", "P12", "P13", "P14")
    deliveries = 2 if row_id == "P10" else (1 if is_receiver else 0)
    if row_id == "P11":
        notices = 2
    elif row_id in ("P13", "P14"):
        notices = 1
    else:
        notices = 0
    execs: list[dict[str, object]] = []
    if row_id == "P15":
        execs.append(valid_exec("probe", "codex", pid=4200, ppid=1001, version="codex-cli 0.179.0"))
        execs.append(valid_exec("probe", "claude", pid=4200, ppid=1001, version="2.1.352 (Claude Code)"))
    elif row_id == "P16" and tool == "claude":
        execs.append(valid_exec("probe", "claude", pid=4200, ppid=1001, version="2.1.352 (Claude Code)"))
    execs.append(valid_exec("probe", tool, pid=4200, ppid=1001))
    execs.append(valid_exec("session", tool, pid=4242, ppid=4201))
    return {
        "case_key": case_key,
        "revision": rev,
        "binary_sha256": VALID_SHA256,
        "elapsed_seconds": 0.42,
        "real_components": ["brain-binary", f"installed-{tool}-binary", "m2-screen-vt100"],
        "simulated_components": ["local-loopback-model"],
        "phases": phases,
        "subchecks": subchecks,
        "observed_execs": execs,
        "measured_session_exec_count": 1,
        "terminal_deliveries": deliveries,
        "frame_evidence": {
            "frames_observed": 4,
            "max_seq": 4,
            "geometry_checked": True,
            **({"view": parts[2], "side": parts[3]} if row_id == "P01" and len(parts) == 4 else {}),
        },
        "readiness_evidence": {
            "checked": True,
            "ready_marker_verified": True,
            "verified_launch_count": 1,
        },
        "trust_evidence": {"checked": True, "persistent_trust_changed": False},
        "network_evidence": {"outbound_denied_verified": True, "unauthorized_network": False},
        "delivery_evidence": {
            "checked": is_receiver,
            "terminal_deliveries": deliveries,
            "notices": notices,
        },
        "cleanup_evidence": {"checked": True, "child_exited": True, "sessions_released": True},
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": True,
        "reason": "ok",
    }


def valid_m1_row(case_key: str, rev: str = "deadbeef") -> dict[str, object]:
    parts = case_key.split(":")
    row_id = parts[0]
    tool = parts[1] if len(parts) > 1 and parts[1] in ("claude", "codex", "opencode", "pi") else "claude"
    is_forced = row_id == "A03" and case_key.endswith(":forced-failure")
    execs = [valid_exec("probe", tool, pid=5000, ppid=1001)]
    if not is_forced:
        execs.append(valid_exec("session", tool, pid=5102, ppid=5101))
    return {
        "case_id": case_key,
        "case_key": case_key,
        "row": row_id,
        "revision": rev,
        "binary_sha256": VALID_SHA256,
        "frontend": tool,
        "frontend_version": valid_version(tool),
        "real_components": ["brain-binary", f"installed-{tool}-binary"],
        "simulated_components": ["local-loopback-model"],
        "elapsed_ms": 420,
        "counts": {
            "brain_sessions_recorded": 0 if is_forced else 1,
            "frontend_turns": 0 if is_forced else 1,
            "model_matched_requests": 0 if is_forced else 1,
        },
        "checks": {
            "sentinel_triggered": False,
            "trust_prompt_seen": False,
            "frontend_launched": not is_forced,
            "ready_marker_verified": not is_forced,
            "source_trust_unchanged": True,
        },
        "observed_execs": execs,
        "network_evidence": {"outbound_denied_verified": True, "unauthorized_network": False},
        "passed": True,
        "reason": "ok",
    }


def write_rows(path: pathlib.Path, rows: list[dict[str, object]]) -> pathlib.Path:
    path.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
    return path
