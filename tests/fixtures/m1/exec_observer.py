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

FORBIDDEN_EXEC_KEYS: tuple[str, ...] = (
    "raw_argv",
    "argv",
    "raw_pty",
    "raw_output",
    "prompt",
    "prompt_text",
    "token",
    "secret",
    "api_key",
    "password",
)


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
    native_realpath: str | None = None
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
            "native_realpath": self.native_realpath or self.realpath,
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


def _resolve_native_realpath(tool: str, realpath: str) -> str:
    """Resolve unwrapped native binary path (e.g. Codex vendor binary if JS wrapper)."""
    if not realpath:
        return realpath
    p = pathlib.Path(realpath)
    if tool == "codex" and p.suffix == ".js":
        vendor_root = p.parent.parent / "node_modules"
        if vendor_root.is_dir():
            for candidate in vendor_root.glob("@openai/codex-*/vendor/*/codex/codex"):
                if candidate.is_file():
                    return str(candidate.resolve())
    return realpath


def probe_case_executable(
    tool_or_path: str,
    *,
    role: str,
    env: dict[str, str],
    pid: int | None = None,
    ppid: int | None = None,
    timeout: float = 2.0,
) -> ObservedExecEvent:
    """Probe the exact executable resolved by `env['PATH']` with file identity."""
    path_env = env.get("PATH")
    prov: ExecutableProvenance = probe_executable(
        tool_or_path, path_env=path_env, timeout=timeout
    )
    identity = stat_file_identity(prov.realpath)
    native_real = _resolve_native_realpath(prov.tool, prov.realpath)
    eff_pid = pid if pid is not None else (os.getpid() if role == "probe" else None)
    eff_ppid = ppid if ppid is not None else (os.getppid() if role == "probe" else None)
    return ObservedExecEvent(
        role=role,
        tool=prov.tool,
        executable=prov.resolved_path,
        realpath=prov.realpath,
        native_realpath=native_real,
        version=prov.version,
        identity=identity,
        pid=eff_pid,
        ppid=eff_ppid,
        exit_code=prov.exit_code,
        error=prov.error,
    )


def observe_session_exec(
    tool_or_path: str,
    *,
    role: str,
    env: dict[str, str],
    pid: int,
    ppid: int,
    exit_code: int = 0,
    timeout: float = 2.0,
) -> ObservedExecEvent:
    """Bind an actually executed session/retry/recovery child process to its binary identity."""
    if not isinstance(pid, int) or pid <= 0:
        raise ValueError(f"session exec requires positive observed pid, got {pid!r}")
    if not isinstance(ppid, int) or ppid <= 0:
        raise ValueError(f"session exec requires positive observed ppid, got {ppid!r}")
    ev = probe_case_executable(
        tool_or_path,
        role=role,
        env=env,
        pid=pid,
        ppid=ppid,
        timeout=timeout,
    )
    return ObservedExecEvent(
        role=ev.role,
        tool=ev.tool,
        executable=ev.executable,
        realpath=ev.realpath,
        native_realpath=ev.native_realpath,
        version=ev.version,
        identity=ev.identity,
        pid=pid,
        ppid=ppid,
        exit_code=exit_code,
        error=ev.error,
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


def sample_descendant_processes(root_pid: int) -> list[tuple[int, int, str]]:
    """Return `(pid, ppid, comm)` for all live descendants of `root_pid` (no argv)."""
    ps_bin = shutil.which("ps") or "/bin/ps"
    try:
        proc = subprocess.run(
            [ps_bin, "-eo", "pid=,ppid=,comm="],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return []
    by_ppid: dict[int, list[tuple[int, str]]] = {}
    for raw in proc.stdout.splitlines():
        parts = raw.strip().split(None, 2)
        if len(parts) != 3:
            continue
        try:
            pid = int(parts[0])
            ppid = int(parts[1])
        except ValueError:
            continue
        by_ppid.setdefault(ppid, []).append((pid, parts[2].strip()))
    found: list[tuple[int, int, str]] = []
    queue = [root_pid]
    seen = {root_pid}
    while queue:
        cur = queue.pop(0)
        for child_pid, comm in by_ppid.get(cur, ()):
            if child_pid in seen:
                continue
            seen.add(child_pid)
            found.append((child_pid, cur, comm))
            queue.append(child_pid)
    return found


def _valid_identity_dict(identity: object) -> bool:
    if not isinstance(identity, dict):
        return False
    for key in ("dev", "ino", "size", "mtime_ns"):
        val = identity.get(key)
        if not isinstance(val, int) or isinstance(val, bool) or val < 0:
            return False
    return True


def canonical_tool_name(tool: object, executable: object = None, realpath: object = None) -> str:
    """Normalize a tool name or absolute binary path to canonical frontend label."""
    for raw in (tool, executable, realpath):
        if not isinstance(raw, str) or not raw.strip():
            continue
        base = os.path.basename(raw.strip()).lower()
        for stem in ("claude", "codex", "opencode", "pi"):
            if base == stem or base.startswith(f"{stem}.") or base.startswith(f"{stem}-"):
                return stem
    return str(tool or "").strip().lower()


def validate_exec_provenance(
    events: list[dict[str, object]],
    *,
    expected_session_execs: int,
    expected_frontend: str | None = None,
    forbidden_sentinels: tuple[str, ...] = (),
    disallow_unsupported_positive: bool = True,
) -> list[str]:
    """Validate observed exec provenance independently of claimed pass flags."""
    errors: list[str] = []
    if not events and expected_session_execs > 0:
        errors.append("observed_execs is empty while session execs were expected")
    probe_pids = {
        e.get("pid")
        for e in events
        if isinstance(e, dict) and e.get("role") == "probe" and isinstance(e.get("pid"), int)
    }
    session_events = [
        e for e in events if e.get("role") in ("session", "retry", "recovery")
    ]
    if len(session_events) != expected_session_execs:
        errors.append(
            f"session exec count mismatch: observed {len(session_events)}, expected {expected_session_execs}"
        )
    for idx, event in enumerate(events):
        if not isinstance(event, dict):
            errors.append(f"event[{idx}] is not a JSON object")
            continue
        for bad_key in FORBIDDEN_EXEC_KEYS:
            if bad_key in event:
                errors.append(f"event[{idx}] contains forbidden raw field {bad_key!r}")
        role = event.get("role")
        canon_tool = canonical_tool_name(
            event.get("tool"), event.get("executable"), event.get("realpath")
        )
        if role in ("session", "retry", "recovery"):
            pid = event.get("pid")
            ppid = event.get("ppid")
            if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 0:
                errors.append(f"event[{idx}] {role} exec missing positive pid (got {pid!r})")
            if not isinstance(ppid, int) or isinstance(ppid, bool) or ppid <= 0:
                errors.append(f"event[{idx}] {role} exec missing positive ppid (got {ppid!r})")
            if isinstance(pid, int) and isinstance(ppid, int) and pid == ppid:
                errors.append(f"event[{idx}] {role} exec has invalid pid == ppid ({pid})")
            if isinstance(pid, int) and pid in probe_pids:
                errors.append(
                    f"event[{idx}] {role} exec pid ({pid}) matches probe pid (runner PID spoofing)"
                )
            if event.get("error") is not None:
                errors.append(
                    f"event[{idx}] positive {role} exec reported error={event.get('error')!r}"
                )
            exit_code = event.get("exit_code")
            if exit_code not in (None, 0):
                errors.append(
                    f"event[{idx}] positive {role} exec reported non-zero exit_code={exit_code!r}"
                )
            if expected_frontend and canon_tool != expected_frontend:
                errors.append(
                    f"event[{idx}] canonical tool {canon_tool!r} does not match case frontend {expected_frontend!r}"
                )
            if (
                disallow_unsupported_positive
                and canon_tool == "codex"
                and isinstance(event.get("version"), str)
                and ("0.178.0" not in str(event.get("version")) or "0.179.0" in str(event.get("version")))
            ):
                errors.append(
                    f"event[{idx}] positive codex {role} exec has unsupported version ({event.get('version')!r})"
                )
        if event.get("error") == "not_found":
            if role in ("session", "retry", "recovery"):
                errors.append(f"event[{idx}] {role} exec missing executable")
            continue
        executable = event.get("executable")
        realpath = event.get("realpath")
        version = event.get("version")
        if not isinstance(executable, str) or not executable or not isinstance(version, str) or not version:
            errors.append(f"event[{idx}] missing executable or version")
        if not isinstance(realpath, str) or not os.path.isabs(realpath):
            errors.append(f"event[{idx}] missing absolute realpath")
        if not _valid_identity_dict(event.get("identity")):
            errors.append(f"event[{idx}] missing valid file identity")
        serialized = str(event)
        for sentinel in forbidden_sentinels:
            if sentinel and sentinel in serialized:
                errors.append(f"event[{idx}] leaked forbidden sentinel")
    return errors
