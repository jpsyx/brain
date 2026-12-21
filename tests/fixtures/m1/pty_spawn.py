"""Fork-free controlling-PTY spawner backed by `pty.openpty()` + `os.posix_spawn`.

Calling `pty.fork()` (`os.forkpty()`) inside a multi-threaded Python process
(such as `matrix.py`'s `ThreadPoolExecutor`) is unsafe on macOS: non-async-signal-safe
allocations in the child before `execve()` can deadlock against locks held by
sibling threads, and `pty.fork()` returns an inheritable `master_fd` (`FD_CLOEXEC`
clear) that leaks across concurrent worker spawns.

This module uses `pty.openpty()` (explicitly `FD_CLOEXEC`) plus `os.posix_spawn`
with `setsid=True` and a tiny cached native trampoline that calls `TIOCSCTTY`,
`umask(0077)`, `chdir()`, and `execv()` without ever calling `fork()` in Python.
"""
from __future__ import annotations

import fcntl
import hashlib
import os
import pathlib
import pty
import stat
import struct
import subprocess
import tempfile
import termios
import threading
from typing import Sequence

_WARMUP_ENV = "_BRAIN_M1_PTY_EXEC_WARMUP"

_PTY_EXEC_C_SOURCE = r"""
#include <dirent.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <unistd.h>

static void close_extra_fds(void) {
    DIR *dir = opendir("/dev/fd");
    if (dir == NULL) {
        return;
    }
    int dfd = dirfd(dir);
    int to_close[1024];
    size_t count = 0;
    struct dirent *ent;
    while ((ent = readdir(dir)) != NULL && count < sizeof(to_close) / sizeof(to_close[0])) {
        char *end = NULL;
        long fd = strtol(ent->d_name, &end, 10);
        if (end != ent->d_name && *end == '\0' && fd > 2 && fd != dfd) {
            to_close[count++] = (int)fd;
        }
    }
    closedir(dir);
    for (size_t i = 0; i < count; i++) {
        (void)close(to_close[i]);
    }
}

int main(int argc, char **argv) {
    const char *warmup = getenv("_BRAIN_M1_PTY_EXEC_WARMUP");
    if (warmup && strcmp(warmup, "1") == 0) {
        _exit(0);
    }
    if (argc < 3) {
        _exit(126);
    }
    close_extra_fds();
    (void)ioctl(STDIN_FILENO, TIOCSCTTY, 0);
    umask(0077);
    if (chdir(argv[1]) != 0) {
        _exit(127);
    }
    execv(argv[2], &argv[2]);
    _exit(127);
}
"""

_HELPER_LOCK = threading.Lock()
_HELPER_PATH: pathlib.Path | None = None


def _private_cache_dir() -> pathlib.Path:
    uid = os.getuid()
    candidate = pathlib.Path("/tmp") / f"brain-m1-pty-exec-{uid}"
    try:
        candidate.mkdir(mode=0o700, exist_ok=True)
        st = os.lstat(candidate)
        if stat.S_ISDIR(st.st_mode) and not stat.S_ISLNK(st.st_mode) and st.st_uid == uid:
            os.chmod(candidate, 0o700)
            return candidate
    except OSError:
        pass
    fallback = pathlib.Path(tempfile.mkdtemp(prefix="m1-pty-", dir="/tmp"))
    os.chmod(fallback, 0o700)
    return fallback


def _ensure_helper_binary() -> pathlib.Path:
    global _HELPER_PATH
    with _HELPER_LOCK:
        if _HELPER_PATH is not None and _HELPER_PATH.is_file():
            return _HELPER_PATH
        digest = hashlib.sha256(_PTY_EXEC_C_SOURCE.encode("utf-8")).hexdigest()[:16]
        cache_dir = _private_cache_dir()
        target = cache_dir / f"pty-exec-{digest}"
        if not target.is_file():
            nonce = f"{os.getpid()}-{threading.get_ident()}"
            src_path = cache_dir / f"pty-exec-{digest}-{nonce}.c"
            tmp_bin = cache_dir / f"pty-exec-{digest}-{nonce}.bin"
            try:
                src_path.write_text(_PTY_EXEC_C_SOURCE, encoding="utf-8")
                subprocess.run(
                    ["cc", "-O2", "-Wall", "-Wextra", str(src_path), "-o", str(tmp_bin)],
                    check=True,
                    capture_output=True,
                    text=True,
                    timeout=30.0,
                )
                os.chmod(tmp_bin, 0o700)
                # Warm the fresh Mach-O inode once so macOS syspolicyd evaluates it
                # before any timed PTY launch runs.
                subprocess.run(
                    [str(tmp_bin)],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    env={"PATH": "/usr/bin:/bin", _WARMUP_ENV: "1"},
                    check=True,
                    timeout=15.0,
                )
                os.replace(tmp_bin, target)
            finally:
                src_path.unlink(missing_ok=True)
                tmp_bin.unlink(missing_ok=True)
        _HELPER_PATH = target
        return target


def spawn_pty(
    exec_path: pathlib.Path | str,
    exec_args: Sequence[str],
    *,
    cwd: pathlib.Path,
    env: dict[str, str],
    rows: int,
    cols: int,
) -> tuple[int, int]:
    """Spawn `(exec_path, exec_args)` as a new session leader on a controlling PTY."""
    helper = _ensure_helper_binary()
    spawn_env = dict(env)
    spawn_env.pop(_WARMUP_ENV, None)

    master_fd, slave_fd = pty.openpty()
    try:
        os.set_inheritable(master_fd, False)
        os.set_inheritable(slave_fd, False)
        fcntl.ioctl(master_fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        file_actions: list[tuple[int, ...]] = [
            (os.POSIX_SPAWN_DUP2, slave_fd, 0),
            (os.POSIX_SPAWN_DUP2, slave_fd, 1),
            (os.POSIX_SPAWN_DUP2, slave_fd, 2),
        ]
        if master_fd > 2:
            file_actions.append((os.POSIX_SPAWN_CLOSE, master_fd))
        if slave_fd > 2:
            file_actions.append((os.POSIX_SPAWN_CLOSE, slave_fd))
        argv = [str(helper), str(cwd), str(exec_path), *exec_args]
        pid = os.posix_spawn(
            str(helper),
            argv,
            spawn_env,
            file_actions=file_actions,
            setsid=True,
        )
    except BaseException:
        try:
            os.close(master_fd)
        except OSError:
            pass
        raise
    finally:
        try:
            os.close(slave_fd)
        except OSError:
            pass
    return pid, master_fd
