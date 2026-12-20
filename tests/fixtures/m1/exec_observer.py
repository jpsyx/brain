"""Per-case subprocess executable provenance and secret-redaction checks."""
from __future__ import annotations

import os
import pathlib
import shutil
import subprocess
from dataclasses import dataclass

if __package__:
    from .provenance import ExecutableProvenance, probe_executable
else:
    from provenance import ExecutableProvenance, probe_executable


@dataclass(frozen=True)
class FileIdentity:
    """Stat-based file identity so swapped/mutated binaries cannot pass silently."""

    dev: int
    ino: int
    size: int
    mtime_ns: int

    def to_dict(self) -> dict[str, int]:
        return {
            "dev": self.dev,
            "ino": self.ino,
            "size": self.size,
            "mtime_ns": self.mtime_ns,
        }


@dataclass(frozen=True)
class ObservedExecEvent:
    """One verified executable invocation record (zero raw argv/secrets)."""

    role: str
    tool: str
    executable: str
    realpath: str
    version: str | None
    identity: FileIdentity | None
    pid: int | None = None
    ppid: int | None = None
    exit_code: int | None = None
    error: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "role": self.role,
            "tool": self.tool,
            "executable": self.executable,
            "realpath": self.realpath,
            "version": self.version,
            "identity": self.identity.to_dict() if self.identity else None,
            "pid": self.pid,
            "ppid": self.ppid,
            "exit_code": self.exit_code,
            "error": self.error,
        }


def stat_file_identity(path: str) -> FileIdentity | None:
    if not path:
        return None
    try:
        st = os.stat(path)
    except OSError:
        return None
    return FileIdentity(
        dev=st.st_dev,
        ino=st.st_ino,
        size=st.st_size,
        mtime_ns=st.st_mtime_ns,
    )


def probe_case_executable(
    tool_or_path: str,
    *,
    role: str,
    env: dict[str, str],
    timeout: float = 2.0,
) -> ObservedExecEvent:
    """Probe the exact executable resolved by `env['PATH']` with file identity."""
    path_env = env.get("PATH")
    prov: ExecutableProvenance = probe_executable(
        tool_or_path, path_env=path_env, timeout=timeout
    )
    identity = stat_file_identity(prov.realpath)
    return ObservedExecEvent(
        role=role,
        tool=prov.tool,
        executable=prov.resolved_path,
        realpath=prov.realpath,
        version=prov.version,
        identity=identity,
        exit_code=prov.exit_code,
        error=prov.error,
    )


def observe_process_image(pid: int) -> tuple[int | None, str | None]:
    """Return `(ppid, comm)` for a live PID without sampling raw argv."""
    ps_bin = shutil.which("ps") or "/bin/ps"
    try:
        proc = subprocess.run(
            [ps_bin, "-o", "ppid=,comm=", "-p", str(pid)],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return (None, None)
    line = proc.stdout.strip()
    if not line:
        return (None, None)
    parts = line.split(None, 1)
    if len(parts) != 2:
        return (None, None)
    try:
        return (int(parts[0]), parts[1].strip())
    except ValueError:
        return (None, None)


def validate_exec_provenance(
    events: list[dict[str, object]],
    *,
    expected_session_execs: int,
    forbidden_sentinels: tuple[str, ...] = (),
) -> list[str]:
    """Validate observed exec provenance independently of claimed pass flags."""
    errors: list[str] = []
    session_events = [e for e in events if e.get("role") == "session"]
    if len(session_events) != expected_session_execs:
        errors.append(
            f"session exec count mismatch: observed {len(session_events)}, expected {expected_session_execs}"
        )
    for idx, event in enumerate(events):
        if event.get("error") == "not_found":
            if event.get("role") == "session":
                errors.append(f"event[{idx}] session exec missing executable")
            continue
        if not event.get("executable") or not event.get("version"):
            errors.append(f"event[{idx}] missing executable or version")
        if event.get("identity") is None:
            errors.append(f"event[{idx}] missing file identity")
        serialized = str(event)
        for sentinel in forbidden_sentinels:
            if sentinel and sentinel in serialized:
                errors.append(f"event[{idx}] leaked forbidden sentinel")
    return errors
