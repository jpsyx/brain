"""Disposable compiled Mach-O argv-forwarding test launcher for deterministic A02/A03 handshakes.

Compiles a tiny native executable per fixture context that:
- Passes all real Brain production preflight checks with zero product exemptions.
- Immediately `execv()`s the real installed frontend binary for all probes and Main launches.
- Coordinates over a private 0600 Unix domain socket ONLY when `BRAIN_RECEIVER_JOB_TOKEN` or
  `BRAIN_SESSION_TOKEN` is present, allowing deterministic pre-acceptance failure injection
  (without `ps` kill races) and in-memory A02 skill-callback discovery (without `ps` scraping
  or persisting tokens to disk).
"""
from __future__ import annotations

import os
import pathlib
import socket
import subprocess
import tempfile
import threading
from dataclasses import dataclass

_VERSION_HELP_FLAGS: frozenset[str] = frozenset({"--version", "-V", "--help", "-h"})

_C_SOURCE_TEMPLATE = r"""
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

static const char *REAL_BIN = __REAL_BIN__;
static const int OUTLIVES_BRAIN = __OUTLIVES_BRAIN__;
static const char *SOCK_PATH = __SOCK_PATH__;

static int coordinate(const char *line, char *reply, size_t reply_cap) {
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(SOCK_PATH) >= sizeof(addr.sun_path)) {
        close(fd);
        return -1;
    }
    strncpy(addr.sun_path, SOCK_PATH, sizeof(addr.sun_path) - 1);
    if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    size_t len = strlen(line);
    size_t sent = 0;
    while (sent < len) {
        ssize_t n = write(fd, line + sent, len - sent);
        if (n <= 0) {
            if (n < 0 && errno == EINTR) continue;
            close(fd);
            return -1;
        }
        sent += (size_t)n;
    }
    size_t recvd = 0;
    while (recvd + 1 < reply_cap) {
        ssize_t n = read(fd, reply + recvd, reply_cap - 1 - recvd);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        recvd += (size_t)n;
        if (memchr(reply, '\n', recvd) != NULL) break;
    }
    reply[recvd] = '\0';
    close(fd);
    return 0;
}

static int is_probe_invocation(int argc, char **argv) {
    /* All Brain preparation probes (--version, auth status, app-server, --help,
       session list, --list-models) run on pipes (non-TTY) and/or probe subcommands.
       Real receiver and skill children always run inside a Brain PtyPane (TTY). */
    if (!isatty(STDIN_FILENO)) {
        return 1;
    }
    if (argc >= 2) {
        const char *a1 = argv[1];
        if (strcmp(a1, "--version") == 0 || strcmp(a1, "-V") == 0 ||
            strcmp(a1, "--help") == 0 || strcmp(a1, "-h") == 0 ||
            strcmp(a1, "auth") == 0 || strcmp(a1, "app-server") == 0 ||
            strcmp(a1, "session") == 0 || strcmp(a1, "debug") == 0 ||
            strcmp(a1, "--list-models") == 0) {
            return 1;
        }
    }
    return 0;
}

/* Stands in for an agent that ignores its closed terminal. The real CLI runs as
   a child in the same process group. When it ends because its terminal is gone,
   this process stays until a signal ends it. A normal end passes through. */
static void run_and_outlive(char **argv) {
    signal(SIGHUP, SIG_IGN);
    pid_t child = fork();
    if (child == 0) {
        signal(SIGHUP, SIG_DFL);
        execv(REAL_BIN, argv);
        _exit(127);
    }
    int status = 0;
    while (waitpid(child, &status, 0) < 0 && errno == EINTR) {}
    struct pollfd terminal = {.fd = STDIN_FILENO, .events = POLLIN};
    if (poll(&terminal, 1, 0) == 1 && (terminal.revents & POLLHUP)) {
        for (;;) pause();
    }
    _exit(WIFEXITED(status) ? WEXITSTATUS(status) : 1);
}

int main(int argc, char **argv) {
    const char *warmup = getenv("_BRAIN_M1_LAUNCHER_WARMUP");
    if (warmup && strcmp(warmup, "1") == 0) {
        _exit(0);
    }
    int probe = is_probe_invocation(argc, argv);
    if (probe) {
        char pbuf[256];
        snprintf(
            pbuf,
            sizeof(pbuf),
            "PROBE\t%s\t%s\n",
            argc >= 2 ? argv[1] : "",
            argc >= 2 ? argv[argc - 1] : ""
        );
        char preply[64];
        (void)coordinate(pbuf, preply, sizeof(preply));
    } else {
        const char *recv_tok = getenv("BRAIN_RECEIVER_JOB_TOKEN");
        const char *sess_tok = getenv("BRAIN_SESSION_TOKEN");
        if (recv_tok && recv_tok[0] != '\0') {
            const char *inst = getenv("BRAIN_INSTANCE_ID");
            if (!inst) inst = "";
            char buf[1024];
            snprintf(buf, sizeof(buf), "RECEIVER\t%s\t%s\n", recv_tok, inst);
            char reply[64];
            if (coordinate(buf, reply, sizeof(reply)) == 0 && strncmp(reply, "FAIL", 4) == 0) {
                _exit(1);
            }
        } else if (sess_tok && sess_tok[0] != '\0') {
            const char *done_url = getenv("BRAIN_SESSION_DONE_URL");
            if (!done_url) done_url = "";
            char buf[2048];
            snprintf(buf, sizeof(buf), "SKILL\t%s\t%s\n", done_url, sess_tok);
            char reply[64];
            (void)coordinate(buf, reply, sizeof(reply));
        }
    }
    if (OUTLIVES_BRAIN && !probe) run_and_outlive(argv);
    execv(REAL_BIN, argv);
    _exit(127);
}
"""


def _c_string_literal(value: str) -> str:
    escaped = value.replace("\\", "\\\\").replace('"', '\\"')
    return f'"{escaped}"'


@dataclass(frozen=True)
class ReceiverAttempt:
    attempt_no: int
    job_token: str
    instance_id: str
    action: str  # "fail" or "exec"


class CompiledFixtureLauncher:
    """Private Unix-socket coordinator paired with a disposable compiled Mach-O frontend launcher."""

    def __init__(
        self,
        *,
        real_binary: pathlib.Path,
        binary_name: str,
        out_dir: pathlib.Path,
        fail_receiver_attempts: set[int] | None = None,
        outlives_brain: bool = False,
    ) -> None:
        self._real_binary = real_binary.resolve()
        self._binary_name = binary_name
        self._out_dir = out_dir
        self._outlives_brain = outlives_brain
        self._fail_attempts = set(fail_receiver_attempts or ())
        self._probe_hold_gate: threading.Event | None = None
        self._probe_hold_seen = threading.Event()
        self._probe_hold_remaining = 0
        self._probe_skip_version_help = False
        self._receiver_hold_gate: threading.Event | None = None
        self._receiver_hold_seen = threading.Event()
        self._receiver_hold_remaining = 0
        self._sock_dir: pathlib.Path | None = None
        self._sock_path: pathlib.Path | None = None
        self._server_sock: socket.socket | None = None
        self._thread: threading.Thread | None = None
        self._stop = threading.Event()
        self._lock = threading.Lock()
        self._attempts: list[ReceiverAttempt] = []
        self._attempt_by_key: dict[tuple[str, str], ReceiverAttempt] = {}
        self._skill_callback: tuple[str, str] | None = None
        self._warmed = False
        self.launcher_path: pathlib.Path = out_dir / binary_name

    def __enter__(self) -> CompiledFixtureLauncher:
        self._out_dir.mkdir(parents=True, exist_ok=True)
        # Keep Unix socket path short (< 104 bytes on macOS) inside a private 0700 temp dir.
        self._sock_dir = pathlib.Path(tempfile.mkdtemp(prefix="m1l-", dir="/tmp"))
        os.chmod(self._sock_dir, 0o700)
        self._sock_path = self._sock_dir / "c.sock"

        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(str(self._sock_path))
        os.chmod(self._sock_path, 0o600)
        srv.listen(16)
        srv.settimeout(0.1)
        self._server_sock = srv

        src_path = self._sock_dir / "launcher.c"
        source = _C_SOURCE_TEMPLATE.replace(
            "__REAL_BIN__", _c_string_literal(str(self._real_binary))
        ).replace(
            "__SOCK_PATH__", _c_string_literal(str(self._sock_path))
        ).replace("__OUTLIVES_BRAIN__", str(int(self._outlives_brain)))
        src_path.write_text(source, encoding="utf-8")
        subprocess.run(
            ["cc", "-O2", "-Wall", "-Wextra", str(src_path), "-o", str(self.launcher_path)],
            check=True,
            capture_output=True,
            text=True,
            timeout=30.0,
        )
        os.chmod(self.launcher_path, 0o700)
        src_path.unlink(missing_ok=True)
        # Warm the freshly compiled Mach-O inode once before Brain runs so macOS
        # syspolicyd evaluation happens outside Brain's 2.0s VersionHelp probe budget.
        subprocess.run(
            [str(self.launcher_path)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env={"PATH": "/usr/bin:/bin", "_BRAIN_M1_LAUNCHER_WARMUP": "1"},
            check=True,
            timeout=15.0,
        )
        self._warmed = True

        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, *_: object) -> None:
        self._stop.set()
        if self._server_sock is not None:
            try:
                self._server_sock.close()
            except OSError:
                pass
        if self._thread is not None:
            self._thread.join(timeout=2.0)
        if self._sock_path is not None:
            self._sock_path.unlink(missing_ok=True)
        if self._sock_dir is not None:
            try:
                self._sock_dir.rmdir()
            except OSError:
                pass

    def _serve(self) -> None:
        assert self._server_sock is not None
        while not self._stop.is_set():
            try:
                conn, _ = self._server_sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=self._handle_conn, args=(conn,), daemon=True).start()

    def _handle_conn(self, conn: socket.socket) -> None:
        try:
            conn.settimeout(2.0)
            data = b""
            while b"\n" not in data and len(data) < 4096:
                chunk = conn.recv(1024)
                if not chunk:
                    break
                data += chunk
            line = data.decode("utf-8", errors="replace").strip()
            parts = line.split("\t")
            reply = b"EXEC\n"
            if parts and parts[0] == "PROBE":
                gate: threading.Event | None = None
                probe_args = {p for p in parts[1:3] if p}
                is_version_help = bool(probe_args & _VERSION_HELP_FLAGS)
                with self._lock:
                    if (
                        self._probe_hold_remaining > 0
                        and self._probe_hold_gate is not None
                        and not (self._probe_skip_version_help and is_version_help)
                    ):
                        self._probe_hold_remaining -= 1
                        gate = self._probe_hold_gate
                        self._probe_hold_seen.set()
                if gate is not None:
                    gate.wait(timeout=10.0)
                reply = b"EXEC\n"
            elif parts and parts[0] == "RECEIVER" and len(parts) >= 3:
                job_token, inst_id = parts[1], parts[2]
                rgate: threading.Event | None = None
                with self._lock:
                    if self._receiver_hold_remaining > 0 and self._receiver_hold_gate is not None:
                        self._receiver_hold_remaining -= 1
                        rgate = self._receiver_hold_gate
                        self._receiver_hold_seen.set()
                    key = (job_token, inst_id)
                    existing = self._attempt_by_key.get(key)
                    if existing is not None:
                        action = existing.action
                    else:
                        attempt_no = len(self._attempts) + 1
                        action = "fail" if attempt_no in self._fail_attempts else "exec"
                        rec = ReceiverAttempt(
                            attempt_no=attempt_no,
                            job_token=job_token,
                            instance_id=inst_id,
                            action=action,
                        )
                        self._attempt_by_key[key] = rec
                        self._attempts.append(rec)
                if rgate is not None:
                    rgate.wait(timeout=15.0)
                reply = b"FAIL\n" if action == "fail" else b"EXEC\n"
            elif parts and parts[0] == "SKILL" and len(parts) >= 3:
                done_url, sess_token = parts[1], parts[2]
                if done_url and sess_token:
                    with self._lock:
                        self._skill_callback = (done_url, sess_token)
                reply = b"EXEC\n"
            conn.sendall(reply)
        except OSError:
            pass
        finally:
            try:
                conn.close()
            except OSError:
                pass

    def receiver_attempts(self) -> list[ReceiverAttempt]:
        with self._lock:
            return list(self._attempts)

    def hold_next_probe(
        self, gate: threading.Event, count: int = 1, *, skip_version_help: bool = False
    ) -> None:
        with self._lock:
            self._probe_hold_seen.clear()
            self._probe_hold_gate = gate
            self._probe_hold_remaining = count
            self._probe_skip_version_help = skip_version_help

    def probe_held_seen(self) -> bool:
        return self._probe_hold_seen.is_set()

    def hold_next_receiver(self, gate: threading.Event, count: int = 1) -> None:
        with self._lock:
            self._receiver_hold_seen.clear()
            self._receiver_hold_gate = gate
            self._receiver_hold_remaining = count

    def receiver_held_seen(self) -> bool:
        return self._receiver_hold_seen.is_set()

    def skill_callback(self) -> tuple[str, str] | None:
        with self._lock:
            return self._skill_callback
