"""D42 / M1-F18 public Brain PTY + doctor compatibility verifier (hardened per D46).

Exercises isolated workspaces under loopback-only sandboxing for BOTH `brain tasks doctor`
and `brain --codex`, with:
- Structured stage-only C forwarder (NEVER persists raw argv, prompts, or tokens).
- Isolated `LoopbackModelServer` verifying real nonce-correlated model turns and `0600` ready markers.
- Both instrumented forwarder and unwrapped real `codex` binary controls.
- Event-driven PTY steps failing closed on timeout, crash, missing evidence, or unexpected exit.
- Built-in `--self-test` negative controls proving the validator rejects failed exec, timeout,
  multiline/stale version text, and absent model turns.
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
import uuid

_THIS_DIR = pathlib.Path(__file__).resolve().parent
if str(_THIS_DIR) not in sys.path:
    sys.path.insert(0, str(_THIS_DIR))

from agent_build import CODEX  # noqa: E402
from isolated import wrap_loopback_only  # noqa: E402
from model import LoopbackModelServer, TurnSpec  # noqa: E402
from provenance import probe_executable  # noqa: E402
from receiver_e2e import find_verified_ready_launch_ids  # noqa: E402
from runner import M1_API_KEY, _configure_isolated_frontend_home  # noqa: E402
from registry import LoopbackNpmRegistry  # noqa: E402
from terminal import run_pty  # noqa: E402
from workspace import create_disposable_workspace  # noqa: E402

# How Brain says that a Codex is too old.
_REFUSAL = f"version {CODEX.too_old} is too old"

# Safe structured-stage-only C forwarder: NEVER writes raw argv, prompts, or tokens.
_STAGE_FORWARDER_C = r"""
#include <fcntl.h>
#include <string.h>
#include <unistd.h>

static const char *REAL_BIN = __REAL_BIN__;
static const char *LOG_PATH = __LOG_PATH__;

static void log_stage(const char *stage) {
    int fd = open(LOG_PATH, O_WRONLY | O_CREAT | O_APPEND, 0600);
    if (fd >= 0) {
        (void)write(fd, stage, strlen(stage));
        (void)write(fd, "\n", 1);
        close(fd);
    }
}

int main(int argc, char **argv) {
    int has_version = 0, has_app_server = 0, has_mcp_list = 0, has_prompt_input = 0, has_trust = 0;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--version") == 0) has_version = 1;
        if (strcmp(argv[i], "app-server") == 0) has_app_server = 1;
        if (strcmp(argv[i], "mcp") == 0 && i + 1 < argc && strcmp(argv[i + 1], "list") == 0) has_mcp_list = 1;
        if (strcmp(argv[i], "prompt-input") == 0) has_prompt_input = 1;
        if (strstr(argv[i], "projects=") != NULL || strstr(argv[i], "hooks.state=") != NULL) has_trust = 1;
    }
    if (has_version && argc == 2) {
        log_stage("VERSION");
    } else if (has_app_server) {
        log_stage(has_trust ? "INVENTORY_TRUST" : "INVENTORY");
    } else if (has_mcp_list) {
        log_stage("MCP_LIST");
    } else if (has_prompt_input) {
        log_stage("PROMPT_INPUT");
    } else {
        log_stage(has_trust ? "SESSION_TRUST" : "SESSION_PLAIN");
    }
    execv(REAL_BIN, argv);
    log_stage("EXEC_FAILED");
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


def _build_stage_forwarder(
    directory: pathlib.Path,
    name: str,
    target_exe: str,
    log_path: pathlib.Path,
) -> pathlib.Path:
    """Compile a native forwarder that records ONLY safe stage tokens and execv()s target_exe."""
    src = directory / f"{name}.c"
    out = directory / name
    code = (
        _STAGE_FORWARDER_C.replace("__REAL_BIN__", _c_literal(target_exe))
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
        raise RuntimeError(f"failed to compile stage forwarder: {proc.stderr}")
    src.unlink(missing_ok=True)
    return out


def _parse_stages(log_path: pathlib.Path) -> dict[str, int]:
    counts = {
        "version_calls": 0,
        "inventory_calls": 0,
        "instruction_probes": 0,
        "trust_flag_calls": 0,
        "session_execs": 0,
        "exec_failed": 0,
    }
    if not log_path.exists():
        return counts
    for raw in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
        token = raw.strip()
        if token == "VERSION":
            counts["version_calls"] += 1
        elif token == "INVENTORY":
            counts["inventory_calls"] += 1
        elif token == "INVENTORY_TRUST":
            counts["inventory_calls"] += 1
            counts["trust_flag_calls"] += 1
        elif token in ("MCP_LIST", "PROMPT_INPUT"):
            counts["instruction_probes"] += 1
        elif token == "SESSION_TRUST":
            counts["session_execs"] += 1
            counts["trust_flag_calls"] += 1
        elif token == "SESSION_PLAIN":
            counts["session_execs"] += 1
        elif token == "EXEC_FAILED":
            counts["exec_failed"] += 1
    return counts


def _count_codex_bindings(state_db: pathlib.Path) -> int:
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


def _brain_logs_contain(home: pathlib.Path, needle: str) -> bool:
    logs_dir = home / ".cache" / "brain" / "logs"
    if not logs_dir.exists():
        return False
    for path in logs_dir.glob("*.log"):
        try:
            if needle in path.read_text(encoding="utf-8", errors="replace"):
                return True
        except OSError:
            continue
    return False


def _git_head() -> str:
    try:
        return subprocess.check_output(["git", "rev-parse", "HEAD"], text=True, timeout=5).strip()
    except Exception:
        return "unknown"


def _brain_version(brain_bin: pathlib.Path) -> str:
    try:
        return subprocess.check_output(
            [str(brain_bin.resolve()), "--version"], text=True, timeout=5
        ).strip()
    except Exception:
        return "unknown"


def _run_doctor_isolated(
    brain_bin: pathlib.Path, home: pathlib.Path, workspace_name: str, path_env: str, tmp_root: pathlib.Path
) -> subprocess.CompletedProcess[str]:
    """Run `brain tasks doctor` under loopback-only sandboxing (no external network)."""
    exec_path, exec_args = wrap_loopback_only(
        brain_bin.resolve(), ["tasks", "doctor", "-w", workspace_name]
    )
    env = {
        "PATH": path_env,
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "XDG_DATA_HOME": str(home / ".local" / "share"),
        "XDG_STATE_HOME": str(home / ".local" / "state"),
        "TMPDIR": str(tmp_root),
    }
    return subprocess.run(
        [str(exec_path), *exec_args],
        cwd=str(home),
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=20.0,
        check=False,
    )


def validate_result_row(row: dict[str, object]) -> tuple[bool, str | None]:
    """Strict fail-closed validator used by both live cases and `--self-test`."""
    if row.get("pty_timed_out"):
        return False, "pty timed out"
    if "pty_exit" in row:
        pty_exit = row.get("pty_exit")
        if pty_exit is None or pty_exit != 0:
            return False, f"unexpected pty_exit={pty_exit}"
    for key in ("counts", "bad_counts", "good_counts"):
        counts = row.get(key)
        if isinstance(counts, dict) and counts.get("exec_failed", 0) > 0:
            return False, f"forwarder recorded EXEC_FAILED in {key}"
    for key in ("provenance", "bad_provenance", "good_provenance"):
        prov = row.get(key)
        if isinstance(prov, dict):
            ver = prov.get("version")
            if isinstance(ver, str) and "\n" in ver:
                return False, f"multiline version output in {key}"
    if row.get("require_model_turn"):
        matched = int(row.get("model_matched_turns", 0) or 0)
        if matched != 1:
            return False, f"expected exactly 1 nonce-correlated model turn, observed {matched}"
        if not row.get("ready_marker_verified"):
            return False, "missing verified 0600 ready marker"
    return True, None


def _run_too_old_case(
    *, brain_bin: pathlib.Path, brain_ver: str, old_codex: str, path_env: str
) -> dict[str, object]:
    started = time.monotonic()
    prov = probe_executable(old_codex, path_env=path_env, timeout=2.0)
    with tempfile.TemporaryDirectory(prefix="brain-d42-too-old-") as tmp:
        root = pathlib.Path(tmp)
        log_path = root / "stages.log"
        bin_dir = root / "bin"
        bin_dir.mkdir(mode=0o700)
        wrapper = _build_stage_forwarder(bin_dir, "codex", prov.resolved_path, log_path)
        home, ws, ws_id = create_disposable_workspace(
            root, workspace_name="d42-unsup", alias="d42-unsup-a", extra_env={"codex_cmd": str(wrapper)}
        )
        doc = _run_doctor_isolated(brain_bin, home, "d42-unsup", path_env, root)
        doc_out = (doc.stdout or "") + "\n" + (doc.stderr or "")
        doctor_rejected = CODEX.refuses_too_old(doc_out)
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

        def _step() -> bytes | None:
            nonlocal sent_quit
            if not sent_quit and _brain_logs_contain(home, _REFUSAL):
                sent_quit = True
                return b"\x11"
            return None

        pty_res = run_pty(
            brain_bin,
            ["--codex", "-w", "d42-unsup"],
            cwd=ws,
            env=pty_env,
            timeout_seconds=15.0,
            loopback_only=True,
            step_send=_step,
        )
        counts = _parse_stages(log_path)
        new_bindings = _count_codex_bindings(
            home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        )
        row: dict[str, object] = {
            "case_id": "d42-codex-too-old",
            "revision": _git_head(),
            "brain_version": brain_ver,
            "provenance": prov.to_dict(),
            "doctor_rejected_version": doctor_rejected,
            "counts": counts,
            "new_bindings": new_bindings,
            "pty_exit": pty_res.exit_code,
            "pty_timed_out": pty_res.timed_out,
            "require_model_turn": False,
            "elapsed_seconds": round(time.monotonic() - started, 3),
        }
        ok, err = validate_result_row(row)
        forbidden = (
            counts["inventory_calls"],
            counts["instruction_probes"],
            counts["trust_flag_calls"],
            counts["session_execs"],
            new_bindings,
        )
        passed = (
            ok
            and CODEX.is_too_old(prov.version)
            and doctor_rejected
            and counts["version_calls"] >= 1
            and forbidden == (0, 0, 0, 0, 0)
        )
        row["passed"] = passed
        row["failure"] = None if passed else (err or f"forbidden={forbidden} counts={counts}")
        return row


def _run_unwrapped_supported_turn(
    *, brain_bin: pathlib.Path, brain_ver: str, supported_codex: str, supported_path: str
) -> dict[str, object]:
    """Exercise the UNWRAPPED real Codex binary with loopback model and real nonce turn."""
    started = time.monotonic()
    prov = probe_executable(supported_codex, path_env=supported_path, timeout=2.0)
    nonce = f"D42-UNWRAPPED-{uuid.uuid4().hex[:10]}"
    with tempfile.TemporaryDirectory(prefix="brain-d42-unwrapped-") as tmp:
        root = pathlib.Path(tmp)
        home, ws, ws_id = create_disposable_workspace(
            root,
            workspace_name="d42-unwrap",
            alias="d42-unwrap-a",
            extra_env={"codex_cmd": supported_codex},
        )
        doc = _run_doctor_isolated(brain_bin, home, "d42-unwrap", supported_path, root)
        doc_out = (doc.stdout or "") + "\n" + (doc.stderr or "")
        doctor_ready = f"Codex compatibility: ready ({CODEX.version_of(prov.version)})" in doc_out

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
        with LoopbackModelServer(
            [TurnSpec(nonce=nonce, answer_text=f"ACK {nonce}")]
        ) as model_srv, LoopbackNpmRegistry() as npm_reg:
            _configure_isolated_frontend_home(
                frontend="codex", home=home, model_srv=model_srv, npm_reg=npm_reg, env=pty_env
            )
            state = {"stage": "wait_launch", "t": time.monotonic(), "sub": 0, "ready_verified": False}

            def _step() -> bytes | None:
                now = time.monotonic()
                dt = now - state["t"]
                if find_verified_ready_launch_ids(home, ws_id, "codex"):
                    state["ready_verified"] = True
                if state["stage"] == "wait_launch":
                    if _brain_logs_contain(home, "manual session launch ok"):
                        state["stage"] = "send_turn"
                        state["t"] = now
                        state["sub"] = 0
                elif state["stage"] == "send_turn":
                    if state["sub"] == 0 and dt >= 1.2:
                        state["sub"] = 1
                        return b"\x1bl"  # Alt+L focus brain panel
                    if state["sub"] == 1 and dt >= 2.0:
                        state["sub"] = 2
                        return f"Reply concisely to {nonce}".encode("utf-8")
                    if state["sub"] == 2 and dt >= 2.6:
                        state["sub"] = 3
                        return b"\r"
                    if state["sub"] == 3 and dt >= 6.0 and model_srv.metrics().matched_requests == 0:
                        state["sub"] = 4
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 1 and state["ready_verified"]:
                        state["stage"] = "quit"
                        return b"\x11"  # Ctrl+Q
                return None

            pty_res = run_pty(
                brain_bin,
                ["--codex", "-w", "d42-unwrap"],
                cwd=ws,
                env=pty_env,
                timeout_seconds=35.0,
                loopback_only=True,
                step_send=_step,
            )
            matched = model_srv.metrics().matched_requests
            ready_verified = bool(state["ready_verified"])
            new_bindings = _count_codex_bindings(
                home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
            )
        row: dict[str, object] = {
            "case_id": "d42-codex-unwrapped-supported",
            "revision": _git_head(),
            "brain_version": brain_ver,
            "provenance": prov.to_dict(),
            "doctor_codex_ready": doctor_ready,
            "ready_marker_verified": ready_verified,
            "model_matched_turns": matched,
            "new_bindings": new_bindings,
            "pty_exit": pty_res.exit_code,
            "pty_timed_out": pty_res.timed_out,
            "require_model_turn": True,
            "elapsed_seconds": round(time.monotonic() - started, 3),
        }
        ok, err = validate_result_row(row)
        passed = ok and CODEX.is_supported(prov.version) and doctor_ready and new_bindings >= 1
        row["passed"] = passed
        row["failure"] = None if passed else (err or f"doctor_ready={doctor_ready} bindings={new_bindings}")
        return row


def _run_same_tui_swap_retry_with_turn(
    *,
    brain_bin: pathlib.Path,
    brain_ver: str,
    supported_codex: str,
    old_codex: str,
    supported_path: str,
) -> dict[str, object]:
    """Start Brain with symlink -> too-old Codex, confirm refusal event, swap -> supported,
    reopen via Message brain in the SAME TUI, verify ready marker + 1 nonce-correlated turn."""
    started = time.monotonic()
    prov_bad = probe_executable(old_codex, path_env=supported_path, timeout=2.0)
    prov_good = probe_executable(supported_codex, path_env=supported_path, timeout=2.0)
    nonce = f"D42-RETRY-{uuid.uuid4().hex[:10]}"
    with tempfile.TemporaryDirectory(prefix="brain-d42-swap-") as tmp:
        root = pathlib.Path(tmp)
        log_bad = root / "bad-stages.log"
        log_good = root / "good-stages.log"
        bin_dir = root / "bin"
        bin_dir.mkdir(mode=0o700)
        fwd_bad = _build_stage_forwarder(bin_dir, "codex-bad", prov_bad.resolved_path, log_bad)
        fwd_good = _build_stage_forwarder(bin_dir, "codex-good", prov_good.resolved_path, log_good)
        active_link = bin_dir / "codex-active"
        active_link.symlink_to(fwd_bad)

        home, ws, ws_id = create_disposable_workspace(
            root, workspace_name="d42-swap", alias="d42-swap-a", extra_env={"codex_cmd": str(active_link)}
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
        with LoopbackModelServer(
            [TurnSpec(nonce=nonce, answer_text=f"ACK {nonce}")]
        ) as model_srv, LoopbackNpmRegistry() as npm_reg:
            _configure_isolated_frontend_home(
                frontend="codex", home=home, model_srv=model_srv, npm_reg=npm_reg, env=pty_env
            )
            state = {"stage": "wait_refusal", "t": time.monotonic(), "sub": 0, "ready_verified": False}

            def _step() -> bytes | None:
                now = time.monotonic()
                dt = now - state["t"]
                if find_verified_ready_launch_ids(home, ws_id, "codex"):
                    state["ready_verified"] = True
                if state["stage"] == "wait_refusal":
                    if _brain_logs_contain(home, _REFUSAL):
                        tmp_link = bin_dir / "codex-active.tmp"
                        tmp_link.symlink_to(fwd_good)
                        tmp_link.replace(active_link)
                        state["stage"] = "reopen_palette"
                        state["t"] = now
                        state["sub"] = 0
                elif state["stage"] == "reopen_palette":
                    if state["sub"] == 0 and dt >= 0.3:
                        state["sub"] = 1
                        return b"\x10"  # Ctrl+P
                    if state["sub"] == 1 and dt >= 0.7:
                        state["sub"] = 2
                        return b"Message brain"
                    if state["sub"] == 2 and dt >= 1.1:
                        state["sub"] = 3
                        return b"\r"
                    if state["sub"] == 3 and _brain_logs_contain(home, "manual session launch ok"):
                        state["stage"] = "send_turn"
                        state["t"] = now
                        state["sub"] = 0
                elif state["stage"] == "send_turn":
                    if state["sub"] == 0 and dt >= 1.2:
                        state["sub"] = 1
                        return b"\x1bl"  # Alt+L focus brain panel
                    if state["sub"] == 1 and dt >= 2.0:
                        state["sub"] = 2
                        return f"Reply concisely to {nonce}".encode("utf-8")
                    if state["sub"] == 2 and dt >= 2.6:
                        state["sub"] = 3
                        return b"\r"
                    if state["sub"] == 3 and dt >= 6.0 and model_srv.metrics().matched_requests == 0:
                        state["sub"] = 4
                        return b"\r"
                    if model_srv.metrics().matched_requests >= 1 and state["ready_verified"]:
                        state["stage"] = "quit"
                        return b"\x11"  # Ctrl+Q
                return None

            pty_res = run_pty(
                brain_bin,
                ["--codex", "-w", "d42-swap"],
                cwd=ws,
                env=pty_env,
                timeout_seconds=40.0,
                loopback_only=True,
                step_send=_step,
            )
            matched = model_srv.metrics().matched_requests
            ready_verified = bool(state["ready_verified"])
        bad_counts = _parse_stages(log_bad)
        good_counts = _parse_stages(log_good)
        row: dict[str, object] = {
            "case_id": "d42-codex-same-tui-swap-retry",
            "revision": _git_head(),
            "brain_version": brain_ver,
            "bad_provenance": prov_bad.to_dict(),
            "good_provenance": prov_good.to_dict(),
            "bad_counts": bad_counts,
            "good_counts": good_counts,
            "ready_marker_verified": ready_verified,
            "model_matched_turns": matched,
            "pty_exit": pty_res.exit_code,
            "pty_timed_out": pty_res.timed_out,
            "require_model_turn": True,
            "elapsed_seconds": round(time.monotonic() - started, 3),
        }
        ok, err = validate_result_row(row)
        passed = (
            ok
            and bad_counts["version_calls"] >= 1
            and bad_counts["inventory_calls"] == 0
            and bad_counts["session_execs"] == 0
            and good_counts["version_calls"] >= 1
            and good_counts["inventory_calls"] >= 1
            and good_counts["session_execs"] >= 1
        )
        row["passed"] = passed
        row["failure"] = None if passed else (err or f"bad={bad_counts} good={good_counts}")
        return row


def _run_missing_calibration(
    *, brain_bin: pathlib.Path, brain_ver: str, path_env: str
) -> dict[str, object]:
    started = time.monotonic()
    missing_cmd = "/nonexistent/brain-d42-missing-codex-binary"
    with tempfile.TemporaryDirectory(prefix="brain-d42-missing-") as tmp:
        root = pathlib.Path(tmp)
        home, _ws, _ws_id = create_disposable_workspace(
            root, workspace_name="d42-miss", alias="d42-miss-a", extra_env={"codex_cmd": missing_cmd}
        )
        proc = _run_doctor_isolated(brain_bin, home, "d42-miss", path_env, root)
        out = (proc.stdout or "") + "\n" + (proc.stderr or "")
        passed = "Codex is unavailable" in out and CODEX.minimum in out
        return {
            "case_id": "d42-codex-missing-calibration",
            "revision": _git_head(),
            "brain_version": brain_ver,
            "provenance": probe_executable(missing_cmd, path_env=path_env).to_dict(),
            "doctor_exit": proc.returncode,
            "elapsed_seconds": round(time.monotonic() - started, 3),
            "passed": passed,
            "failure": None if passed else f"missing executable did not report Codex unavailable with {CODEX.minimum} remedy",
        }


def _run_reverse_swap(
    *,
    brain_bin: pathlib.Path,
    brain_ver: str,
    supported_codex: str,
    old_codex: str,
    supported_path: str,
) -> dict[str, object]:
    started = time.monotonic()
    prov_bad = probe_executable(old_codex, path_env=supported_path, timeout=2.0)
    prov_good = probe_executable(supported_codex, path_env=supported_path, timeout=2.0)
    with tempfile.TemporaryDirectory(prefix="brain-d42-revswap-") as tmp:
        root = pathlib.Path(tmp)
        log_bad = root / "bad-stages.log"
        log_good = root / "good-stages.log"
        bin_dir = root / "bin"
        bin_dir.mkdir(mode=0o700)
        fwd_bad = _build_stage_forwarder(bin_dir, "codex-bad", prov_bad.resolved_path, log_bad)
        fwd_good = _build_stage_forwarder(bin_dir, "codex-good", prov_good.resolved_path, log_good)
        active_link = bin_dir / "codex-active"
        active_link.symlink_to(fwd_good)

        home, ws, ws_id = create_disposable_workspace(
            root, workspace_name="d42-rev", alias="d42-rev-a", extra_env={"codex_cmd": str(active_link)}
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
        with LoopbackModelServer([]) as model_srv, LoopbackNpmRegistry() as npm_reg:
            _configure_isolated_frontend_home(
                frontend="codex", home=home, model_srv=model_srv, npm_reg=npm_reg, env=pty_env
            )
            state = {"stage": "wait_launch", "t": time.monotonic(), "sub": 0}

            def _step() -> bytes | None:
                now = time.monotonic()
                dt = now - state["t"]
                if state["stage"] == "wait_launch":
                    if _brain_logs_contain(home, "manual session launch ok"):
                        tmp_link = bin_dir / "codex-active.tmp"
                        tmp_link.symlink_to(fwd_bad)
                        tmp_link.replace(active_link)
                        state["stage"] = "open_additional"
                        state["t"] = now
                        state["sub"] = 0
                elif state["stage"] == "open_additional":
                    if state["sub"] == 0 and dt >= 0.4:
                        state["sub"] = 1
                        return b"\x1bh"  # Alt+H focus tasks view
                    if state["sub"] == 1 and dt >= 0.8:
                        state["sub"] = 2
                        return b"\x10"  # Ctrl+P
                    if state["sub"] == 2 and dt >= 1.2:
                        state["sub"] = 3
                        return b"Start new brain session"
                    if state["sub"] == 3 and dt >= 1.6:
                        state["sub"] = 4
                        return b"\r"
                    if state["sub"] == 4 and _brain_logs_contain(home, _REFUSAL):
                        state["stage"] = "quit"
                        return b"\x11"  # Ctrl+Q
                return None

            pty_res = run_pty(
                brain_bin,
                ["--codex", "-w", "d42-rev"],
                cwd=ws,
                env=pty_env,
                timeout_seconds=30.0,
                loopback_only=True,
                step_send=_step,
            )
        good_counts = _parse_stages(log_good)
        bad_counts = _parse_stages(log_bad)
        row: dict[str, object] = {
            "case_id": "d42-codex-reverse-swap",
            "revision": _git_head(),
            "brain_version": brain_ver,
            "good_provenance": prov_good.to_dict(),
            "bad_provenance": prov_bad.to_dict(),
            "good_counts": good_counts,
            "bad_counts": bad_counts,
            "pty_exit": pty_res.exit_code,
            "pty_timed_out": pty_res.timed_out,
            "require_model_turn": False,
            "elapsed_seconds": round(time.monotonic() - started, 3),
        }
        ok, err = validate_result_row(row)
        passed = (
            ok
            and good_counts["session_execs"] >= 1
            and bad_counts["version_calls"] >= 1
            and bad_counts["inventory_calls"] == 0
            and bad_counts["session_execs"] == 0
        )
        row["passed"] = passed
        row["failure"] = None if passed else (err or f"good={good_counts} bad={bad_counts}")
        return row


def run_self_tests() -> int:
    """Negative controls proving validate_result_row fails closed on bad evidence."""
    controls = [
        ("failed_exec", {"pty_exit": 0, "pty_timed_out": False, "counts": {"exec_failed": 1}}),
        ("timeout", {"pty_exit": None, "pty_timed_out": True}),
        ("nonzero_exit", {"pty_exit": 1, "pty_timed_out": False}),
        ("null_pty_exit", {"pty_exit": None, "pty_timed_out": False}),
        ("multiline_version", {"pty_exit": 0, "pty_timed_out": False, "provenance": {"version": "warn\ncodex-cli 0.178.0"}}),
        ("swap_failed_exec", {"pty_exit": 0, "pty_timed_out": False, "good_counts": {"exec_failed": 1}}),
        ("absent_turn", {"pty_exit": 0, "pty_timed_out": False, "require_model_turn": True, "model_matched_turns": 0, "ready_marker_verified": True}),
        ("missing_ready", {"pty_exit": 0, "pty_timed_out": False, "require_model_turn": True, "model_matched_turns": 1, "ready_marker_verified": False}),
    ]
    for name, payload in controls:
        ok, _ = validate_result_row(payload)
        if ok:
            print(f"SELF-TEST FAILED: {name} was unexpectedly accepted")
            return 1
    print(f"d42 self-tests passed ({len(controls)} negative controls rejected)")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="D42/M1-F18 hardened launch compatibility verifier")
    parser.add_argument("--self-test", action="store_true", help="Run validator negative controls only")
    parser.add_argument("--brain", type=pathlib.Path)
    parser.add_argument("--supported-dir", type=pathlib.Path)
    parser.add_argument("--results", type=pathlib.Path)
    args = parser.parse_args(argv)

    if args.self_test:
        return run_self_tests()
    if not (args.brain and args.supported_dir and args.results):
        parser.error("--brain, --supported-dir, and --results are required unless --self-test is set")

    if run_self_tests() != 0:
        return 1

    brain_bin = args.brain.resolve()
    brain_ver = _brain_version(brain_bin)
    supported_dir = args.supported_dir.resolve()
    base_path = os.environ.get("PATH", "/usr/bin:/bin")
    supported_codex = str(supported_dir / "codex")
    supported_path = f"{supported_dir}:{base_path}"

    with tempfile.TemporaryDirectory(prefix="brain-d42-old-codex-") as tmp:
        old_codex = str(CODEX.write_too_old(pathlib.Path(tmp)))
        rows = [
            _run_too_old_case(brain_bin=brain_bin, brain_ver=brain_ver, old_codex=old_codex, path_env=base_path),
            _run_unwrapped_supported_turn(
                brain_bin=brain_bin,
                brain_ver=brain_ver,
                supported_codex=supported_codex,
                supported_path=supported_path,
            ),
            _run_missing_calibration(brain_bin=brain_bin, brain_ver=brain_ver, path_env=base_path),
            _run_same_tui_swap_retry_with_turn(
                brain_bin=brain_bin,
                brain_ver=brain_ver,
                supported_codex=supported_codex,
                old_codex=old_codex,
                supported_path=supported_path,
            ),
            _run_reverse_swap(
                brain_bin=brain_bin,
                brain_ver=brain_ver,
                supported_codex=supported_codex,
                old_codex=old_codex,
                supported_path=supported_path,
            ),
        ]

    args.results.parent.mkdir(parents=True, exist_ok=True)
    with open(args.results, "w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row, sort_keys=True) + "\n")
            print(f"{row['case_id']}: passed={row['passed']} failure={row['failure']}")
    os.chmod(args.results, 0o600)

    return 0 if all(r["passed"] for r in rows) else 1


if __name__ == "__main__":
    raise SystemExit(main())
