"""Per-spawn executable and version provenance helpers for M1/M2 fixtures."""
from __future__ import annotations

import os
import pathlib
import shutil
import subprocess
from dataclasses import dataclass


@dataclass(frozen=True)
class ExecutableProvenance:
    """Observed executable identity and version for one specific subprocess PATH."""

    tool: str
    resolved_path: str
    realpath: str
    version: str | None
    exit_code: int | None
    error: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "tool": self.tool,
            "resolved_path": self.resolved_path,
            "realpath": self.realpath,
            "version": self.version,
            "exit_code": self.exit_code,
            "error": self.error,
        }


def probe_executable(
    tool_or_path: str,
    *,
    path_env: str | None = None,
    timeout: float = 15.0,
) -> ExecutableProvenance:
    """Resolve one executable under the given PATH and read its single-line `--version`."""
    resolved = (
        tool_or_path
        if os.path.sep in tool_or_path and os.path.exists(tool_or_path)
        else shutil.which(tool_or_path, path=path_env)
    )
    if not resolved:
        return ExecutableProvenance(
            tool=tool_or_path,
            resolved_path="",
            realpath="",
            version=None,
            exit_code=None,
            error="not_found",
        )
    real = str(pathlib.Path(resolved).resolve())
    run_env = dict(os.environ)
    if path_env is not None:
        run_env["PATH"] = path_env
    try:
        proc = subprocess.run(
            [resolved, "--version"],
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
            env=run_env,
        )
    except subprocess.TimeoutExpired:
        return ExecutableProvenance(
            tool=tool_or_path,
            resolved_path=resolved,
            realpath=real,
            version=None,
            exit_code=None,
            error="timeout",
        )
    except OSError as exc:
        return ExecutableProvenance(
            tool=tool_or_path,
            resolved_path=resolved,
            realpath=real,
            version=None,
            exit_code=None,
            error=f"os_error:{exc.errno}",
        )
    combined = (proc.stdout or proc.stderr).strip()
    lines = [line.strip() for line in combined.splitlines() if line.strip()]
    version = lines[0] if len(lines) == 1 else (combined if lines else None)
    return ExecutableProvenance(
        tool=tool_or_path,
        resolved_path=resolved,
        realpath=real,
        version=version,
        exit_code=proc.returncode,
        error=None if proc.returncode == 0 else f"exit:{proc.returncode}",
    )
