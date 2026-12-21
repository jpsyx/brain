"""Bounded POSIX process-group reaping and teardown helpers for `terminal.py`."""
from __future__ import annotations

import os
import signal
import time
from typing import Callable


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
