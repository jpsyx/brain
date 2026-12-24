"""Live OS process-tree inspection for sampling real frontend child PID/PPIDs (zero raw argv)."""
from __future__ import annotations

import os
import shutil
import subprocess

_INFRA_COMMS: frozenset[str] = frozenset(
    {
        "sandbox-exec",
        "brain",
        "sh",
        "bash",
        "zsh",
        "dash",
        "python",
        "python3",
        "curl",
        "ps",
        "git",
        "rclone",
        "sleep",
        "env",
    }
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


def sample_descendant_processes_with_tty(
    root_pid: int,
) -> tuple[str | None, list[tuple[int, int, str, str]]]:
    """Return `(root_tty, [(pid, ppid, comm, tty), ...])` for live descendants of `root_pid` (zero argv)."""
    ps_bin = shutil.which("ps") or "/bin/ps"
    try:
        proc = subprocess.run(
            [ps_bin, "-eo", "pid=,ppid=,tty=,comm="],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return (None, [])
    by_ppid: dict[int, list[tuple[int, str, str]]] = {}
    root_tty: str | None = None
    for raw in proc.stdout.splitlines():
        parts = raw.strip().split(None, 3)
        if len(parts) != 4:
            continue
        try:
            pid = int(parts[0])
            ppid = int(parts[1])
        except ValueError:
            continue
        tty = parts[2].strip()
        comm = parts[3].strip()
        if pid == root_pid:
            root_tty = tty
        by_ppid.setdefault(ppid, []).append((pid, comm, tty))
    found: list[tuple[int, int, str, str]] = []
    queue = [root_pid]
    seen = {root_pid}
    while queue:
        cur = queue.pop(0)
        for child_pid, comm, tty in by_ppid.get(cur, ()):
            if child_pid in seen:
                continue
            seen.add(child_pid)
            found.append((child_pid, cur, comm, tty))
            queue.append(child_pid)
    return (root_tty, found)


def sample_descendant_processes(root_pid: int) -> list[tuple[int, int, str]]:
    """Return `(pid, ppid, comm)` for all live descendants of `root_pid` (no argv)."""
    _root_tty, rows = sample_descendant_processes_with_tty(root_pid)
    return [(pid, ppid, comm) for pid, ppid, comm, _tty in rows]


def match_frontend_descendants(
    root_pid: int,
    descendants: list[tuple[int, int, str]] | list[tuple[int, int, str, str]],
    frontend: str,
    *,
    root_tty: str | None = None,
) -> list[tuple[int, int, str]]:
    """Filter live descendant records to actual PTY frontend session children under `brain`."""
    if not descendants:
        return []
    normalized: list[tuple[int, int, str, str | None]] = []
    for row in descendants:
        if len(row) == 4:
            pid, ppid, comm, tty = row
            normalized.append((pid, ppid, comm, tty))
        else:
            pid, ppid, comm = row
            normalized.append((pid, ppid, comm, None))
    by_pid: dict[int, tuple[int, str]] = {pid: (ppid, comm) for pid, ppid, comm, _ in normalized}
    # On macOS sandbox-exec calls execv(brain) in place, so root_pid IS often the TUI
    # brain process itself while `brain server run` appears in descendants with comm == "brain".
    # Always include root_pid so TUI children are never excluded when the shared server is live.
    brain_pids = {root_pid} | {
        pid
        for pid, _ppid, comm, _ in normalized
        if os.path.basename(comm.strip()).lower() == "brain"
    }

    def _under_brain(pid: int) -> bool:
        cur = pid
        seen: set[int] = set()
        while cur in by_pid and cur not in seen:
            seen.add(cur)
            parent = by_pid[cur][0]
            if parent in brain_pids:
                return True
            cur = parent
        return False

    exact: list[tuple[int, int, str]] = []
    node_fallback: list[tuple[int, int, str]] = []
    fe = frontend.strip().lower()
    for pid, ppid, comm, tty in normalized:
        if pid == root_pid or pid in brain_pids or not _under_brain(pid):
            continue
        # Non-PTY availability probes (`--version`, `auth status`) run with piped stdio
        # and either have no controlling TTY (`??`/`?`) or inherit Brain's own TTY,
        # whereas real frontend sessions always run inside a distinct PtyPane slave PTY.
        if tty is not None:
            if tty in ("??", "?", ""):
                continue
            if root_tty and root_tty not in ("??", "?") and tty == root_tty:
                continue
        comm_str = comm.strip()
        base = os.path.basename(comm_str).lower()
        if not base or base in _INFRA_COMMS:
            continue
        if fe == "claude" and (base == "claude" or base.startswith("claude.") or base.startswith("claude-")):
            exact.append((pid, ppid, comm_str))
        elif fe == "opencode" and (base == "opencode" or base.startswith("opencode.") or base.startswith("opencode-")):
            exact.append((pid, ppid, comm_str))
        elif fe == "codex":
            if base in ("codex", "codex-cli") or base.startswith("codex."):
                exact.append((pid, ppid, comm_str))
            elif base in ("node", "nodejs"):
                node_fallback.append((pid, ppid, comm_str))
        elif fe == "pi":
            if base == "pi" or base.startswith("pi-"):
                exact.append((pid, ppid, comm_str))
            elif base in ("node", "nodejs"):
                node_fallback.append((pid, ppid, comm_str))
    return exact if exact else node_fallback


def merge_observed_frontend_children(
    observed: dict[int, tuple[int, int, str]],
    sampled: list[tuple[int, int, str]],
    frontend: str,
) -> None:
    """Merge live child samples and prune parent `node` launcher PIDs once real child spawns."""
    for kpid, kppid, kcomm in sampled:
        observed.setdefault(kpid, (kpid, kppid, kcomm))
    if frontend.strip().lower() not in ("codex", "pi"):
        return
    non_node_ppids = {
        kppid
        for _kpid, kppid, kcomm in observed.values()
        if os.path.basename(kcomm.strip()).lower() not in ("node", "nodejs")
    }
    if not non_node_ppids:
        return
    to_drop = [
        kpid
        for kpid, _kppid, kcomm in observed.values()
        if os.path.basename(kcomm.strip()).lower() in ("node", "nodejs")
        and kpid in non_node_ppids
    ]
    for kpid in to_drop:
        observed.pop(kpid, None)


def sample_frontend_children(
    root_pid: int,
    frontend: str,
) -> tuple[int, list[tuple[int, int, str]]]:
    """Sample live `(brain_pid, [(child_pid, child_ppid, comm), ...])` under `root_pid`."""
    root_tty, desc = sample_descendant_processes_with_tty(root_pid)
    brain_pid = next(
        (pid for pid, _ppid, comm, _ in desc if os.path.basename(comm.strip()).lower() == "brain"),
        0,
    )
    return brain_pid, match_frontend_descendants(root_pid, desc, frontend, root_tty=root_tty)
