"""D42 / M1-F18 public Brain PTY + doctor compatibility reproducer and verifier.

Exercises the same isolated workspace under `brain tasks doctor` and `brain --codex`
with an unsupported functional Codex binary (ambient 0.179.0) vs supported 0.178.0,
plus missing-executable calibration and same-TUI symlink swap retry.
Records per-spawn executable provenance and accurate stage counts via a compiled
native recording forwarder delegating directly via `execv()` to the real Codex.
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import sqlite3
import subprocess
import sys
import tempfile
import time

_THIS_DIR = pathlib.Path(__file__).resolve().parent
if str(_THIS_DIR) not in sys.path:
    sys.path.insert(0, str(_THIS_DIR))

from provenance import probe_executable  # noqa: E402
from terminal import run_pty  # noqa: E402
from workspace import create_disposable_workspace  # noqa: E402

_RECORDING_FORWARDER_C = r"""
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static const char *REAL_BIN = __REAL_BIN__;
static const char *LOG_PATH = __LOG_PATH__;

int main(int argc, char **argv) {
    int fd = open(LOG_PATH, O_WRONLY | O_CREAT | O_APPEND, 0600);
    if (fd >= 0) {
        for (int i = 1; i < argc; i++) {
            if (i > 1) {
                (void)write(fd, " ", 1);
            }
            (void)write(fd, argv[i], strlen(argv[i]));
        }
        (void)write(fd, "\n", 1);
        close(fd);
    }
    execv(REAL_BIN, argv);
    _exit(127);
}
"""


def _c_literal(value: str) -> str:
    escaped = (
        value.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\r", "\\r")
    )
    return f'"{escaped}"'


def _build_native_forwarder(
    directory: pathlib.Path,
    name: str,
    target_exe: str,
    log_path: pathlib.Path,
) -> pathlib.Path:
    """Compile a native Mach-O/ELF forwarder that logs argv and execv()s target_exe."""
    src = directory / f"{name}.c"
    out = directory / name
    code = (
        _RECORDING_FORWARDER_C.replace("__REAL_BIN__", _c_literal(target_exe))
        .replace("__LOG_PATH__", _c_literal(str(log_path)))
    )
    src.write_text(code, encoding="utf-8")
    proc = subprocess.run(
        ["cc", "-O2", "-o", str(out), str(src)],
        capture_output=True,
        text=True,
        timeout=20,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"failed to compile native forwarder: {proc.stderr}")
    src.unlink(missing_ok=True)
    return out


def _parse_invocations(log_path: pathlib.Path) -> dict[str, int]:
    """Classify recorded Codex subprocess invocations into exact stages."""
    counts = {
        "version_calls": 0,
        "inventory_calls": 0,
        "instruction_probes": 0,
        "trust_flag_calls": 0,
        "session_execs": 0,
    }
    if not log_path.exists():
        return counts
    for raw in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw.strip()
        if not line:
            continue
        if line == "--version":
            counts["version_calls"] += 1
        elif "app-server" in line:
            counts["inventory_calls"] += 1
            if "projects=" in line or "hooks.state=" in line:
                counts["trust_flag_calls"] += 1
        elif line.startswith("mcp list ") or line.startswith("debug prompt-input "):
            counts["instruction_probes"] += 1
        else:
            counts["session_execs"] += 1
            if "projects=" in line or "hooks.state=" in line:
                counts["trust_flag_calls"] += 1
    return counts


def _count_codex_bindings(state_db: pathlib.Path) -> int:
    """Count rows in `brain_sessions` for `agent_kind = 'codex'` (never swallowing schema errors)."""
    if not state_db.exists():
        return 0
    with sqlite3.connect(str(state_db)) as conn:
        tables = {
            row[0]
            for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE type='table'"
            ).fetchall()
        }
        if "brain_sessions" not in tables:
            return 0
        row = conn.execute(
            "SELECT COUNT(*) FROM brain_sessions WHERE agent_kind = 'codex'"
        ).fetchone()
        return int(row[0]) if row else 0


def _git_head() -> str:
    try:
        return subprocess.check_output(
            ["git", "rev-parse", "HEAD"],
            text=True,
            timeout=5,
        ).strip()
    except Exception:
        return "unknown"


def _run_case(
    *,
    brain_bin: pathlib.Path,
    case_id: str,
    codex_exe: str,
    expect_supported: bool,
    path_env: str,
) -> dict[str, object]:
    started = time.monotonic()
    prov = probe_executable(codex_exe, path_env=path_env, timeout=2.0)
    with tempfile.TemporaryDirectory(prefix=f"brain-d42-{case_id}-") as tmp:
        root = pathlib.Path(tmp)
        log_path = root / "codex-calls.log"
        wrapper_dir = root / "bin"
        wrapper_dir.mkdir(mode=0o700)
        wrapper = _build_native_forwarder(
            wrapper_dir, "codex", prov.resolved_path or codex_exe, log_path
        )
        home, ws, ws_id = create_disposable_workspace(
            root,
            workspace_name="d42-ws",
            alias="d42-alias",
            extra_env={"codex_cmd": str(wrapper)},
        )
        doctor_env = {
            "PATH": path_env,
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "TMPDIR": str(root),
        }
        doctor_proc = subprocess.run(
            [str(brain_bin.resolve()), "tasks", "doctor", "-w", "d42-ws"],
            cwd=str(home),
            env=doctor_env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=20.0,
            check=False,
        )
        doctor_output = (doctor_proc.stdout or "") + "\n" + (doctor_proc.stderr or "")
        doctor_rejected_version = (
            "version 0.179.0 is not supported; expected codex-cli 0.178.0" in doctor_output
        )
        doctor_codex_ready = "Codex compatibility: ready (0.178.0)" in doctor_output

        # Reset wrapper log after doctor so launch counts measure ONLY the TUI launch.
        if log_path.exists():
            log_path.unlink()

        pty_env = {
            "PATH": path_env,
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "TMPDIR": str(root),
            "TERM": "xterm-256color",
        }
        sent_quit = False
        launch_start = time.monotonic()

        def _step_send() -> bytes | None:
            nonlocal sent_quit
            if not sent_quit and (time.monotonic() - launch_start) >= 5.0:
                sent_quit = True
                return b"\x11"  # Ctrl+Q
            return None

        pty_res = run_pty(
            brain_bin,
            ["--codex", "-w", "d42-ws"],
            cwd=ws,
            env=pty_env,
            timeout_seconds=14.0,
            loopback_only=True,
            step_send=_step_send,
        )
        counts = _parse_invocations(log_path)
        new_bindings = _count_codex_bindings(
            home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        )
        forbidden_tuple = (
            counts["inventory_calls"],
            counts["instruction_probes"],
            counts["trust_flag_calls"],
            counts["session_execs"],
            new_bindings,
        )
        if expect_supported:
            passed = (
                prov.version == "codex-cli 0.178.0"
                and doctor_codex_ready
                and pty_res.exit_code not in (71, 127)
                and counts["version_calls"] >= 1
                and counts["inventory_calls"] >= 1
                and counts["session_execs"] >= 1
            )
            failure = (
                None
                if passed
                else f"supported launch did not proceed: doctor_ready={doctor_codex_ready} pty_exit={pty_res.exit_code} counts={counts}"
            )
        else:
            passed = (
                prov.version == "codex-cli 0.179.0"
                and doctor_rejected_version
                and pty_res.exit_code not in (71, 127)
                and counts["version_calls"] >= 1
                and forbidden_tuple == (0, 0, 0, 0, 0)
            )
            failure = (
                None
                if passed
                else (
                    f"unsupported codex failed gate: "
                    f"version={prov.version} doctor_rejected_version={doctor_rejected_version} "
                    f"pty_exit={pty_res.exit_code} counts={counts} forbidden={forbidden_tuple}"
                )
            )

        return {
            "case_id": case_id,
            "revision": _git_head(),
            "brain_bin": str(brain_bin.resolve()),
            "expect_supported": expect_supported,
            "provenance": prov.to_dict(),
            "doctor_exit": doctor_proc.returncode,
            "doctor_rejected_version": doctor_rejected_version,
            "doctor_codex_ready": doctor_codex_ready,
            "counts": counts,
            "new_bindings": new_bindings,
            "pty_exit": pty_res.exit_code,
            "pty_timed_out": pty_res.timed_out,
            "elapsed_seconds": round(time.monotonic() - started, 3),
            "passed": passed,
            "failure": failure,
        }


def _run_missing_executable_calibration(
    *,
    brain_bin: pathlib.Path,
    path_env: str,
) -> dict[str, object]:
    started = time.monotonic()
    missing_cmd = "/nonexistent/brain-d42-missing-codex-binary"
    with tempfile.TemporaryDirectory(prefix="brain-d42-missing-") as tmp:
        root = pathlib.Path(tmp)
        home, _ws, _ws_id = create_disposable_workspace(
            root,
            workspace_name="d42-missing-ws",
            alias="d42-missing-alias",
            extra_env={"codex_cmd": missing_cmd},
        )
        doctor_env = {
            "PATH": path_env,
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "TMPDIR": str(root),
        }
        proc = subprocess.run(
            [str(brain_bin.resolve()), "tasks", "doctor", "-w", "d42-missing-ws"],
            cwd=str(home),
            env=doctor_env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=20.0,
            check=False,
        )
        out = (proc.stdout or "") + "\n" + (proc.stderr or "")
        passed = "Codex is unavailable" in out and "0.178.0" in out
        return {
            "case_id": "d42-codex-missing-calibration",
            "revision": _git_head(),
            "brain_bin": str(brain_bin.resolve()),
            "expect_supported": False,
            "provenance": probe_executable(missing_cmd, path_env=path_env).to_dict(),
            "doctor_exit": proc.returncode,
            "elapsed_seconds": round(time.monotonic() - started, 3),
            "passed": passed,
            "failure": None if passed else "missing executable did not report Codex unavailable with 0.178.0 remedy",
        }


def _run_same_tui_swap_retry(
    *,
    brain_bin: pathlib.Path,
    supported_codex: str,
    base_path: str,
    supported_path: str,
) -> dict[str, object]:
    """Start Brain with symlink -> 0.179.0, confirm refusal, swap symlink -> 0.178.0,
    send Ctrl+M in the SAME TUI, and verify real 0.178.0 launch succeeds."""
    started = time.monotonic()
    prov_bad = probe_executable("codex", path_env=base_path, timeout=2.0)
    prov_good = probe_executable(supported_codex, path_env=supported_path, timeout=2.0)
    with tempfile.TemporaryDirectory(prefix="brain-d42-swap-") as tmp:
        root = pathlib.Path(tmp)
        log_bad = root / "bad.log"
        log_good = root / "good.log"
        bin_dir = root / "bin"
        bin_dir.mkdir(mode=0o700)
        fwd_bad = _build_native_forwarder(bin_dir, "codex-bad", prov_bad.resolved_path, log_bad)
        fwd_good = _build_native_forwarder(bin_dir, "codex-good", prov_good.resolved_path, log_good)
        active_link = bin_dir / "codex-active"
        active_link.symlink_to(fwd_bad)

        home, ws, _ws_id = create_disposable_workspace(
            root,
            workspace_name="d42-swap-ws",
            alias="d42-swap-alias",
            extra_env={"codex_cmd": str(active_link)},
        )
        pty_env = {
            "PATH": supported_path,
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "TMPDIR": str(root),
            "TERM": "xterm-256color",
        }
        phase = {"stage": 0, "t0": time.monotonic()}

        def _step_send() -> bytes | None:
            elapsed = time.monotonic() - phase["t0"]
            if phase["stage"] == 0 and elapsed >= 3.0:
                # Atomically swap symlink to supported 0.178.0 and trigger Message brain (Ctrl+M via kitty or palette)
                tmp_link = bin_dir / "codex-active.tmp"
                tmp_link.symlink_to(fwd_good)
                tmp_link.replace(active_link)
                phase["stage"] = 1
                # Open command palette (Ctrl+P), type "Message brain", press Enter
                return b"\x10Message brain\r"
            if phase["stage"] == 1 and elapsed >= 9.0:
                phase["stage"] = 2
                return b"\x11"  # Ctrl+Q
            return None

        pty_res = run_pty(
            brain_bin,
            ["--codex", "-w", "d42-swap-ws"],
            cwd=ws,
            env=pty_env,
            timeout_seconds=16.0,
            loopback_only=True,
            step_send=_step_send,
        )
        bad_counts = _parse_invocations(log_bad)
        good_counts = _parse_invocations(log_good)
        passed = (
            pty_res.exit_code not in (71, 127)
            and bad_counts["version_calls"] >= 1
            and bad_counts["inventory_calls"] == 0
            and bad_counts["session_execs"] == 0
            and good_counts["version_calls"] >= 1
            and good_counts["inventory_calls"] >= 1
            and good_counts["session_execs"] >= 1
        )
        return {
            "case_id": "d42-codex-same-tui-swap-retry",
            "revision": _git_head(),
            "brain_bin": str(brain_bin.resolve()),
            "bad_provenance": prov_bad.to_dict(),
            "good_provenance": prov_good.to_dict(),
            "bad_counts": bad_counts,
            "good_counts": good_counts,
            "pty_exit": pty_res.exit_code,
            "elapsed_seconds": round(time.monotonic() - started, 3),
            "passed": passed,
            "failure": (
                None
                if passed
                else f"same-TUI swap retry failed: bad={bad_counts} good={good_counts} pty_exit={pty_res.exit_code}"
            ),
        }


def _run_reverse_swap(
    *,
    brain_bin: pathlib.Path,
    supported_codex: str,
    base_path: str,
    supported_path: str,
) -> dict[str, object]:
    """Start Brain with symlink -> 0.178.0 (warm success), then swap -> 0.179.0
    and open a new session in the SAME TUI, proving 0.179.0 is rejected."""
    started = time.monotonic()
    prov_bad = probe_executable("codex", path_env=base_path, timeout=2.0)
    prov_good = probe_executable(supported_codex, path_env=supported_path, timeout=2.0)
    with tempfile.TemporaryDirectory(prefix="brain-d42-revswap-") as tmp:
        root = pathlib.Path(tmp)
        log_bad = root / "bad.log"
        log_good = root / "good.log"
        bin_dir = root / "bin"
        bin_dir.mkdir(mode=0o700)
        fwd_bad = _build_native_forwarder(bin_dir, "codex-bad", prov_bad.resolved_path, log_bad)
        fwd_good = _build_native_forwarder(bin_dir, "codex-good", prov_good.resolved_path, log_good)
        active_link = bin_dir / "codex-active"
        active_link.symlink_to(fwd_good)

        home, ws, _ws_id = create_disposable_workspace(
            root,
            workspace_name="d42-rev-ws",
            alias="d42-rev-alias",
            extra_env={"codex_cmd": str(active_link)},
        )
        pty_env = {
            "PATH": supported_path,
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "TMPDIR": str(root),
            "TERM": "xterm-256color",
        }
        phase = {"stage": 0, "t0": time.monotonic()}

        def _step_send() -> bytes | None:
            elapsed = time.monotonic() - phase["t0"]
            if phase["stage"] == 0 and elapsed >= 4.0:
                tmp_link = bin_dir / "codex-active.tmp"
                tmp_link.symlink_to(fwd_bad)
                tmp_link.replace(active_link)
                phase["stage"] = 1
                # Open palette -> Start new brain session (triggers fresh probe against swapped 0.179.0)
                return b"\x10Start new brain session\r"
            if phase["stage"] == 1 and elapsed >= 9.0:
                phase["stage"] = 2
                return b"\x11"  # Ctrl+Q
            return None

        pty_res = run_pty(
            brain_bin,
            ["--codex", "-w", "d42-rev-ws"],
            cwd=ws,
            env=pty_env,
            timeout_seconds=16.0,
            loopback_only=True,
            step_send=_step_send,
        )
        good_counts = _parse_invocations(log_good)
        bad_counts = _parse_invocations(log_bad)
        passed = (
            pty_res.exit_code not in (71, 127)
            and good_counts["session_execs"] >= 1
            and bad_counts["version_calls"] >= 1
            and bad_counts["inventory_calls"] == 0
            and bad_counts["session_execs"] == 0
        )
        return {
            "case_id": "d42-codex-reverse-swap",
            "revision": _git_head(),
            "brain_bin": str(brain_bin.resolve()),
            "good_counts": good_counts,
            "bad_counts": bad_counts,
            "pty_exit": pty_res.exit_code,
            "elapsed_seconds": round(time.monotonic() - started, 3),
            "passed": passed,
            "failure": (
                None
                if passed
                else f"reverse swap failed: good={good_counts} bad={bad_counts} pty_exit={pty_res.exit_code}"
            ),
        }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="D42/M1-F18 launch compatibility probe")
    parser.add_argument("--brain", required=True, type=pathlib.Path)
    parser.add_argument("--supported-dir", required=True, type=pathlib.Path)
    parser.add_argument("--results", required=True, type=pathlib.Path)
    args = parser.parse_args(argv)

    brain_bin = args.brain.resolve()
    supported_dir = args.supported_dir.resolve()
    base_path = os.environ.get("PATH", "/usr/bin:/bin")
    supported_codex = str(supported_dir / "codex")
    supported_path = f"{supported_dir}:{base_path}"

    rows = [
        _run_case(
            brain_bin=brain_bin,
            case_id="d42-codex-unsupported-0.179.0",
            codex_exe="codex",
            expect_supported=False,
            path_env=base_path,
        ),
        _run_case(
            brain_bin=brain_bin,
            case_id="d42-codex-supported-0.178.0",
            codex_exe=supported_codex,
            expect_supported=True,
            path_env=supported_path,
        ),
        _run_missing_executable_calibration(
            brain_bin=brain_bin,
            path_env=base_path,
        ),
        _run_same_tui_swap_retry(
            brain_bin=brain_bin,
            supported_codex=supported_codex,
            base_path=base_path,
            supported_path=supported_path,
        ),
        _run_reverse_swap(
            brain_bin=brain_bin,
            supported_codex=supported_codex,
            base_path=base_path,
            supported_path=supported_path,
        ),
    ]

    args.results.parent.mkdir(parents=True, exist_ok=True)
    with open(args.results, "w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row, sort_keys=True) + "\n")
            print(f"{row['case_id']}: passed={row['passed']} failure={row['failure']}")

    return 0 if all(r["passed"] for r in rows) else 1


if __name__ == "__main__":
    raise SystemExit(main())
