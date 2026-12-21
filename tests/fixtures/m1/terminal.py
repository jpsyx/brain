"""Hermetic PTY runner for M1 frontend fixtures."""
from __future__ import annotations

import errno
import fcntl
import os
import pathlib
import pty
import select
import signal
import struct
import termios
import threading
import time
from dataclasses import dataclass
from typing import Callable, Sequence

_THREAD_LOCAL = threading.local()


@dataclass(frozen=True)
class ObservedPtyRun:
    """Exact child env and live descendant frontend children sampled during one `run_pty` call."""

    child_env: dict[str, str]
    sandbox_pid: int
    brain_pid: int
    frontend: str | None
    frontend_children: tuple[tuple[int, int, str], ...]
    exit_code: int | None = None
    timed_out: bool = False
    stopped_early: bool = False
    loopback_only: bool = True


def reset_case_observations() -> None:
    """Clear per-case thread-local PTY provenance before starting a new case."""
    _THREAD_LOCAL.last_child_pid = None
    _THREAD_LOCAL.case_pty_runs = []


def reset_last_observed_child_pid() -> None:
    """Clear the thread-local child PID and case runs before starting a new case."""
    reset_case_observations()


def last_observed_child_pid() -> int | None:
    """Return the most recent real PTY child PID spawned on this thread."""
    val = getattr(_THREAD_LOCAL, "last_child_pid", None)
    return val if isinstance(val, int) and val > 0 else None


def observed_case_runs() -> list[ObservedPtyRun]:
    """Return all recorded `run_pty` provenance snapshots for the current case."""
    runs = getattr(_THREAD_LOCAL, "case_pty_runs", None)
    return list(runs) if isinstance(runs, list) else []


_ARG_FRONTENDS: dict[str, str] = {
    "--claude": "claude", "-cl": "claude", "--codex": "codex", "-cx": "codex",
    "--open-code": "opencode", "-oc": "opencode", "--pi": "pi", "-pi": "pi",
}


def _infer_frontend_from_args(args: Sequence[str]) -> str | None:
    for arg in args:
        if arg in _ARG_FRONTENDS:
            return _ARG_FRONTENDS[arg]
    return None

if __package__:
    from .exec_observer import sample_frontend_children
    from .isolated import wrap_loopback_only
    from .proc_observer import merge_observed_frontend_children
else:
    from exec_observer import sample_frontend_children
    from isolated import wrap_loopback_only
    from proc_observer import merge_observed_frontend_children

# Safe VT/ANSI terminal capability queries and their protocol-only responses.
# None of these ever emit newlines, Enter, or approval characters.
_PROTOCOL_QUERIES: tuple[tuple[bytes, bytes], ...] = (
    (b"\x1b[6n", b"\x1b[1;1R"),
    (b"\x1b[0c", b"\x1b[?62;c"),
    (b"\x1b[c", b"\x1b[?62;c"),
    (b"\x1b]10;?\x07", b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
    (b"\x1b]11;?\x07", b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
    (b"\x1b]10;?\x1b\\", b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
    (b"\x1b]11;?\x1b\\", b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
)


@dataclass(frozen=True)
class PtyResult:
    """Bounded, in-memory outcome of a single PTY child execution."""

    exit_code: int | None
    timed_out: bool
    stopped_early: bool
    output: bytes
    elapsed_seconds: float
    protocol_responses_sent: int
    child_pid: int = 0
    brain_pid: int = 0
    frontend_children: tuple[tuple[int, int, str], ...] = ()
    child_env: dict[str, str] | None = None


def assert_waitid_wnowait_available() -> None:
    """Abort before the first PTY if Python lacks waitid/P_PID/WEXITED/WNOWAIT."""
    missing = [n for n in ("waitid", "P_PID", "WEXITED", "WNOHANG", "WNOWAIT") if not hasattr(os, n)]
    if missing:
        raise RuntimeError("Python runtime lacks required PTY lifecycle primitives: " + ", ".join(missing))


def run_pty(
    executable: pathlib.Path | str,
    args: Sequence[str],
    *,
    cwd: pathlib.Path,
    env: dict[str, str],
    timeout_seconds: float = 10.0,
    rows: int = 32,
    cols: int = 120,
    max_buffer_bytes: int = 262_144,
    loopback_only: bool = True,
    stop_when: Callable[[], bool] | None = None,
    step_send: Callable[[], bytes | None] | None = None,
    on_chunk: Callable[[bytes], None] | None = None,
    step_resize: Callable[[], tuple[int, int] | None] | None = None,
    on_start: Callable[[int], None] | None = None,
    observe_frontend: str | None = None,
    inherit_supported_dir: bool = True,
) -> PtyResult:
    """Run a child inside a controlling PTY with no approval input."""
    assert_waitid_wnowait_available()
    exec_path, exec_args = (
        wrap_loopback_only(executable, args)
        if loopback_only
        else (pathlib.Path(executable), list(args))
    )
    start = time.monotonic()
    deadline = start + timeout_seconds
    child_env = dict(env)
    if inherit_supported_dir:
        try:
            if __package__:
                from .runner import current_supported_dir
            else:
                from runner import current_supported_dir
            sup_dir = current_supported_dir()
            if sup_dir is not None:
                cur_path = child_env.get("PATH", "")
                if not cur_path.startswith(str(sup_dir) + os.pathsep):
                    child_env["PATH"] = str(sup_dir) + os.pathsep + cur_path
        except ImportError:
            pass
    eff_frontend = observe_frontend or _infer_frontend_from_args(args)
    pid, master_fd = pty.fork()
    if pid == 0:
        try:
            os.chdir(cwd)
            os.umask(0o077)
            os.execve(str(exec_path), [str(exec_path), *exec_args], child_env)
        except BaseException:
            os._exit(127)

    buf = bytearray()
    query_tail = bytearray()
    exit_code: int | None = None
    exited = False
    timed_out = False
    stopped_early = False
    protocol_responses_sent = 0
    observed_brain_pid = 0
    observed_children: dict[int, tuple[int, int, str]] = {}
    last_sample_at = 0.0
    _THREAD_LOCAL.last_child_pid = pid
    if on_start is not None:
        on_start(pid)
    try:
        fcntl.ioctl(master_fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        os.set_blocking(master_fd, False)

        while True:
            now = time.monotonic()
            if eff_frontend and (now - last_sample_at) >= 0.25:
                last_sample_at = now
                bpid, kids = sample_frontend_children(pid, eff_frontend)
                if bpid > 0:
                    observed_brain_pid = bpid
                merge_observed_frontend_children(observed_children, kids, eff_frontend)
            exited = _peek_exited(pid)
            if exited:
                _drain_remaining(master_fd, buf, max_buffer_bytes, on_chunk=on_chunk)
                break
            if stop_when is not None and stop_when():
                exited = _peek_exited(pid)
                if exited:
                    _drain_remaining(master_fd, buf, max_buffer_bytes, on_chunk=on_chunk)
                    break
                stopped_early = True
                break
            if step_resize is not None:
                new_size = step_resize()
                if new_size is not None:
                    new_rows, new_cols = new_size
                    fcntl.ioctl(master_fd, termios.TIOCSWINSZ, struct.pack("HHHH", new_rows, new_cols, 0, 0))
            if step_send is not None:
                payload = step_send()
                if payload:
                    try:
                        os.write(master_fd, payload)
                    except OSError:
                        pass
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                timed_out = True
                break
            readable, _, _ = select.select([master_fd], [], [], min(0.05, remaining))
            if readable:
                chunk = _read_nonblocking(master_fd)
                if chunk:
                    if on_chunk is not None:
                        on_chunk(chunk)
                    buf.extend(chunk)
                    if len(buf) > max_buffer_bytes:
                        del buf[: len(buf) - max_buffer_bytes]
                    protocol_responses_sent += _respond_to_queries(
                        master_fd,
                        query_tail,
                        chunk,
                    )
            exited = _peek_exited(pid)
            if exited:
                _drain_remaining(master_fd, buf, max_buffer_bytes, on_chunk=on_chunk)
                break
    finally:
        if eff_frontend and not exited:
            bpid, kids = sample_frontend_children(pid, eff_frontend)
            if bpid > 0:
                observed_brain_pid = bpid
            merge_observed_frontend_children(observed_children, kids, eff_frontend)
        master_closed = False

        def _close_master() -> None:
            nonlocal master_closed
            if not master_closed:
                master_closed = True
                try:
                    os.close(master_fd)
                except OSError:
                    pass

        _drain_remaining(master_fd, buf, max_buffer_bytes, on_chunk=on_chunk)
        reaped_code = _terminate_group(pid, leader_already_exited=exited, after_first_signal=_close_master)
        _close_master()
        exit_code = reaped_code if reaped_code is not None else _reap_bounded(pid, timeout_seconds=0.3)

    children_tuple = tuple(observed_children.values())
    runs = getattr(_THREAD_LOCAL, "case_pty_runs", None)
    if not isinstance(runs, list):
        runs = []
        _THREAD_LOCAL.case_pty_runs = runs
    runs.append(ObservedPtyRun(
        child_env=dict(child_env), sandbox_pid=pid, brain_pid=observed_brain_pid,
        frontend=eff_frontend, frontend_children=children_tuple, exit_code=exit_code,
        timed_out=timed_out, stopped_early=stopped_early, loopback_only=loopback_only,
    ))
    return PtyResult(
        exit_code=exit_code, timed_out=timed_out, stopped_early=stopped_early,
        output=bytes(buf), elapsed_seconds=time.monotonic() - start,
        protocol_responses_sent=protocol_responses_sent, child_pid=pid,
        brain_pid=observed_brain_pid, frontend_children=children_tuple,
        child_env=dict(child_env),
    )


def _read_nonblocking(fd: int) -> bytes:
    try:
        return os.read(fd, 4096)
    except OSError as exc:
        if exc.errno in (errno.EIO, errno.EAGAIN, errno.EWOULDBLOCK):
            return b""
        raise


def _drain_remaining(
    fd: int,
    buf: bytearray,
    max_buffer_bytes: int,
    *,
    max_drain_seconds: float = 0.25,
    on_chunk: Callable[[bytes], None] | None = None,
) -> None:
    deadline = time.monotonic() + max_drain_seconds
    total_read = 0
    cap = max(max_buffer_bytes * 2, 65_536)
    while time.monotonic() < deadline and total_read < cap:
        chunk = _read_nonblocking(fd)
        if not chunk:
            break
        if on_chunk is not None:
            on_chunk(chunk)
        total_read += len(chunk)
        buf.extend(chunk)
        if len(buf) > max_buffer_bytes:
            del buf[: len(buf) - max_buffer_bytes]


def _respond_to_queries(master_fd: int, tail: bytearray, chunk: bytes) -> int:
    tail.extend(chunk)
    if len(tail) > 64:
        del tail[:-64]
    sent = 0
    for query, response in _PROTOCOL_QUERIES:
        if query in tail:
            assert b"\n" not in response and b"\r" not in response
            try:
                os.write(master_fd, response)
                sent += 1
            except OSError:
                pass
            idx = tail.find(query)
            if idx >= 0:
                del tail[: idx + len(query)]
    return sent


def _decode_status(status: int) -> int:
    if os.WIFEXITED(status):
        return os.WEXITSTATUS(status)
    if os.WIFSIGNALED(status):
        return -os.WTERMSIG(status)
    return status


def _peek_exited(pid: int) -> bool:
    """Check whether `pid` has exited without reaping it (keeps PID/PGID pinned)."""
    try:
        info = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
    except ChildProcessError:
        return True
    return info is not None and info.si_pid == pid


def _reap_bounded(pid: int, *, timeout_seconds: float = 0.3) -> int | None:
    end = time.monotonic() + timeout_seconds
    while time.monotonic() < end:
        try:
            done, status = os.waitpid(pid, os.WNOHANG)
            if done == pid:
                return _decode_status(status)
        except ChildProcessError:
            return None
        time.sleep(0.01)
    try:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done == pid:
            return _decode_status(status)
    except ChildProcessError:
        return None
    return None


def _terminate_group(
    pid: int,
    *,
    leader_already_exited: bool = False,
    after_first_signal: Callable[[], None] | None = None,
) -> int | None:
    if leader_already_exited:
        for sig, delay in ((signal.SIGTERM, 0.05), (signal.SIGKILL, 0.0)):
            try:
                os.killpg(pid, sig)
            except (ProcessLookupError, OSError):
                break
            if delay > 0:
                time.sleep(delay)
        return _reap_bounded(pid, timeout_seconds=0.1)

    for idx, (sig, grace) in enumerate(((signal.SIGTERM, 0.8), (signal.SIGKILL, 0.0))):
        try:
            os.killpg(pid, sig)
        except OSError:
            try:
                os.kill(pid, sig)
            except OSError:
                pass
        if idx == 0 and after_first_signal is not None:
            after_first_signal()
        if grace > 0:
            reaped = _reap_bounded(pid, timeout_seconds=grace)
            if reaped is not None:
                return reaped
    return _reap_bounded(pid, timeout_seconds=0.2)
