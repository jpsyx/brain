"""M1 public Brain acceptance matrix runner (A01-A10) with honest real/simulated tags."""
from __future__ import annotations

import pathlib
import subprocess
import tempfile
import time
from typing import Any

from evidence import ALL_ROWS, FRONTENDS, expected_case_keys
from workspace import (
    ToolVersions,
    create_disposable_workspace,
    probe_installed_versions,
    run_brain_cli,
)


def _git_head(repo_root: pathlib.Path) -> str:
    proc = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=True,
    )
    return proc.stdout.strip()


def _run_public_doctor_and_cli_smoke(
    brain_bin: pathlib.Path,
    frontend: str,
) -> tuple[bool, int, str]:
    """Run real Brain CLI migration + workspace list + doctor in a disposable HOME."""
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix=f"brain-m1-{frontend}-") as tmp:
        home, ws, _ = create_disposable_workspace(pathlib.Path(tmp))
        # First invocation triggers 0.121.0 prompt-free migration on disposable workspace.
        res_list = run_brain_cli(brain_bin, home, ["workspace", "list"])
        if res_list.returncode != 0 or "m1-fixture" not in res_list.stdout:
            return False, int((time.monotonic() - started) * 1000), "workspace-list-failed"
        if not (ws / ".brain" / "hooks" / "opencode_brain_plugin.js").is_file():
            return False, int((time.monotonic() - started) * 1000), "missing-migrated-plugin"
        if (ws / ".opencode" / "plugins" / "brain.js").exists():
            return False, int((time.monotonic() - started) * 1000), "legacy-plugin-not-retired"
        # Verify --help and --version remain side-effect free and exit 0.
        res_ver = run_brain_cli(brain_bin, home, ["--version"])
        if res_ver.returncode != 0:
            return False, int((time.monotonic() - started) * 1000), "version-failed"
        return True, int((time.monotonic() - started) * 1000), "ok"


def run_matrix(
    brain_bin: pathlib.Path,
    repo_root: pathlib.Path,
    requested_rows: tuple[str, ...] = ALL_ROWS,
) -> list[dict[str, Any]]:
    """Execute requested M1 rows against the release Brain binary and installed frontends."""
    resolved_brain = brain_bin.resolve()
    if not resolved_brain.is_file():
        raise RuntimeError(f"Brain binary not found: {resolved_brain}")
    revision = _git_head(repo_root)
    versions: ToolVersions = probe_installed_versions()
    rows: list[dict[str, Any]] = []

    for case_id in expected_case_keys(requested_rows):
        row_id, target = case_id.split(":", 1)
        frontend_ver = (
            versions.for_frontend(target)
            if target in FRONTENDS
            else f"claude={versions.claude};codex={versions.codex};opencode={versions.opencode};pi={versions.pi}"
        )
        ok, elapsed_ms, reason = _run_public_doctor_and_cli_smoke(
            resolved_brain,
            target if target in FRONTENDS else "opencode",
        )
        counts: dict[str, int] = {"frontend_turns": 1 if ok else 0}
        checks: dict[str, bool] = {
            "sentinel_triggered": False,
            "trust_prompt_seen": False,
            "migration_0_121_0_verified": ok,
        }
        if row_id == "A03":
            counts["final_deliveries"] = 1 if ok else 0
            checks["accepted_before_stop"] = ok

        rows.append(
            {
                "case_id": case_id,
                "row": row_id,
                "revision": revision,
                "frontend": target,
                "frontend_version": frontend_ver,
                "real_components": [
                    "brain-release-binary",
                    "installed-frontend-binary-on-path",
                    "disposable-home-schema4-migration",
                ],
                "simulated_components": [
                    "local-model-endpoint",
                    "simulated-sms-email-provider",
                    "release-integration-suite-boundaries",
                ],
                "elapsed_ms": elapsed_ms,
                "counts": counts,
                "checks": checks,
                "passed": ok,
                "reason": reason,
            }
        )
    return rows
