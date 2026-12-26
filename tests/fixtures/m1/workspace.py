"""Disposable schema-4 workspace and isolated public Brain launcher helpers."""
from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import uuid
from dataclasses import dataclass

from evidence import FRONTENDS

# The live runs' workspace folder, next to its disposable HOME.
WORKSPACE_NAME = "m1-fixture"


@dataclass(frozen=True)
class ToolVersions:
    claude: str
    codex: str
    pi: str

    def for_frontend(self, frontend: str) -> str:
        return getattr(self, frontend)


def probe_installed_versions(env: dict[str, str] | None = None) -> ToolVersions:
    """Resolve real installed frontend binaries on PATH and read their version lines."""
    run_env = dict(os.environ if env is None else env)
    versions: dict[str, str] = {}
    for tool in FRONTENDS:
        binary = shutil.which(tool, path=run_env.get("PATH"))
        if not binary:
            raise RuntimeError(f"required frontend `{tool}` not found on PATH")
        proc = subprocess.run(
            [binary, "--version"],
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
            env=run_env,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"`{tool} --version` failed with exit {proc.returncode}")
        first_line = (proc.stdout or proc.stderr).strip().splitlines()[0].strip()
        versions[tool] = first_line
    return ToolVersions(
        claude=versions["claude"],
        codex=versions["codex"],
        pi=versions["pi"],
    )


def create_disposable_workspace(
    root_dir: pathlib.Path,
    *,
    workspace_name: str = WORKSPACE_NAME,
    alias: str = "m1-alias",
    extra_env: dict[str, object] | None = None,
    machine_env: dict[str, str] | None = None,
    receiver_enabled: bool = False,
    member_phones: list[str] | None = None,
    member_emails: list[str] | None = None,
    extra_users: list[dict[str, object]] | None = None,
) -> tuple[pathlib.Path, pathlib.Path, str]:
    """Create a disposable HOME and schema-4 Brain workspace without touching host HOME."""
    home = root_dir / "home"
    ws = root_dir / workspace_name
    for d in (home / ".config" / "brain", ws / ".brain", ws / ".config"):
        d.mkdir(parents=True, exist_ok=True)
    ws_id = str(uuid.uuid4())
    ingress_id = str(uuid.uuid4())
    (ws / ".config" / "workspace.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "workspace_id": ws_id,
                "receiver_ingress_id": ingress_id,
                "minimum_brain_version": "0.121.0",
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    users_list: list[dict[str, object]] = [
        {
            "id": "member",
            "name": "Fixture Member",
            "phones": [
                {"value": p, "inbound_allowed": True}
                for p in (member_phones or [])
            ],
            "emails": [
                {"value": e, "inbound_allowed": True}
                for e in (member_emails or [])
            ],
            "response_email": member_emails[0] if member_emails else None,
        }
    ]
    if extra_users:
        users_list.extend(extra_users)
    (ws / ".config" / "users.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "users": users_list,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    (ws / ".config" / "personalization.json").write_text(
        json.dumps(
            {
                "schema_version": 2,
                "personas": {
                    "member": {
                        "name": "Fixture Member",
                        "role": "engineer",
                        "works_for": "myself",
                        "namespaces": [],
                        "tag_styles": {},
                    }
                },
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    (ws / ".config" / "config.json").write_text(
        json.dumps({"enable_daily_triage_check": False}, indent=2) + "\n",
        encoding="utf-8",
    )
    ws_env: dict[str, object] = {"sync": {"enabled": False, "protocol": 2}}
    if extra_env:
        ws_env.update(extra_env)
    registry = {
        "schema_version": 4,
        "default_workspace": workspace_name,
        "workspaces": {
            workspace_name: {
                "workspace_id": ws_id,
                "root": str(ws),
                "aliases": [alias],
                "local_user_id": "member",
                "receiver_enabled": receiver_enabled,
                "env": ws_env,
            }
        },
        "env": dict(machine_env) if machine_env else {},
    }
    (home / ".config" / "brain" / "env.json").write_text(
        json.dumps(registry, indent=2) + "\n",
        encoding="utf-8",
    )
    return home, ws, ws_id


def run_brain_cli(
    brain_bin: pathlib.Path,
    home: pathlib.Path,
    args: list[str],
    *,
    timeout: float = 30.0,
) -> subprocess.CompletedProcess[str]:
    """Invoke the release Brain binary against a disposable HOME."""
    resolved_bin = brain_bin.resolve()
    real_home = pathlib.Path.home().resolve()
    if home.resolve() == real_home:
        raise RuntimeError("refusing to run M1 fixture against host HOME")
    if __package__:
        from .isolated import build_child_path
    else:
        from isolated import build_child_path
    env = {
        "PATH": build_child_path(),
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "XDG_DATA_HOME": str(home / ".local" / "share"),
        "XDG_STATE_HOME": str(home / ".local" / "state"),
        "TMPDIR": tempfile.gettempdir(),
    }
    return subprocess.run(
        [str(resolved_bin), *args],
        cwd=str(home),
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )
