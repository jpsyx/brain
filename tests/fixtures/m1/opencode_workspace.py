"""Workspace, SQLite, hook, and event-recorder helpers for OpenCode native controls."""
from __future__ import annotations

import json
import os
import pathlib
import shutil
import sqlite3
import subprocess
import time
import urllib.parse
from typing import Any

if __package__:
    from .isolated import IsolatedContext, resolve_tool_on_path, wrap_loopback_only
    from .model import LoopbackModelServer
else:
    from isolated import IsolatedContext, resolve_tool_on_path, wrap_loopback_only
    from model import LoopbackModelServer

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent.parent
WORKSPACE_ID = "11111111-1111-4111-8111-111111111111"
TRUST_BANNER_MARKERS = (
    "do you trust",
    "trust this folder",
    "trust this workspace",
    "trust this project",
    "review hooks",
)
HOOK_FILES = (
    "agent_session_start_hook.py",
    "agent_session_stop_hook.py",
    "receiver_observation_bridge.py",
)


def resolve_opencode_binary() -> pathlib.Path:
    """Resolve opencode strictly via M1_OPENCODE_BIN_DIR + PATH."""
    parts: list[str] = []
    override = os.environ.get("M1_OPENCODE_BIN_DIR", "").strip()
    if override:
        parts.append(override)
    ambient = os.environ.get("PATH", "")
    if ambient:
        parts.append(ambient)
    found = resolve_tool_on_path("opencode", os.pathsep.join(parts))
    if found is None:
        raise FileNotFoundError(
            "opencode binary not found on M1_OPENCODE_BIN_DIR or PATH"
        )
    return found


def opencode_version(
    binary: pathlib.Path,
    env: dict[str, str],
    *,
    cwd: pathlib.Path,
) -> str:
    exec_path, exec_args = wrap_loopback_only(binary, ["--version"])
    proc = subprocess.run(
        [str(exec_path), *exec_args],
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        env=env,
        timeout=5.0,
        check=True,
    )
    return proc.stdout.strip()


def init_state_db(db_path: pathlib.Path, session_id: str, instance_id: str) -> None:
    conn = sqlite3.connect(db_path)
    try:
        conn.execute(
            """
            CREATE TABLE IF NOT EXISTS brain_sessions (
              agent_kind        TEXT NOT NULL,
              agent_session_id  TEXT NOT NULL,
              brain_instance_id TEXT NOT NULL,
              locked_pid        INTEGER,
              source            TEXT,
              workspace_id      TEXT NOT NULL,
              actor_id          TEXT NOT NULL,
              channel           TEXT NOT NULL,
              created_at        INTEGER NOT NULL,
              last_active_at    INTEGER NOT NULL,
              completion_status TEXT NOT NULL DEFAULT 'active',
              PRIMARY KEY
                (agent_kind, agent_session_id, workspace_id, actor_id, channel)
            )
            """
        )
        conn.execute(
            """
            CREATE TABLE IF NOT EXISTS receiver_session_registrations (
              workspace_id          TEXT NOT NULL,
              conversation_id       TEXT NOT NULL,
              agent_kind            TEXT NOT NULL,
              actor_id              TEXT NOT NULL,
              channel               TEXT NOT NULL,
              brain_instance_id     TEXT NOT NULL,
              registered_session_id TEXT NOT NULL,
              actual_session_id     TEXT,
              PRIMARY KEY (workspace_id, brain_instance_id)
            )
            """
        )
        now = int(time.time())
        conn.execute("DELETE FROM brain_sessions")
        conn.execute("DELETE FROM receiver_session_registrations")
        conn.execute(
            """
            INSERT INTO brain_sessions
              (agent_kind, agent_session_id, brain_instance_id, locked_pid,
               source, workspace_id, actor_id, channel, created_at,
               last_active_at, completion_status)
            VALUES ('opencode', ?, ?, ?, 'test', ?, 'member', 'sms', ?, ?, 'active')
            """,
            (session_id, instance_id, os.getpid(), WORKSPACE_ID, now, now),
        )
        conn.execute(
            """
            INSERT INTO receiver_session_registrations
              (workspace_id, conversation_id, agent_kind, actor_id, channel,
               brain_instance_id, registered_session_id, actual_session_id)
            VALUES (?, 'conv-m1', 'opencode', 'member', 'sms', ?, ?, ?)
            """,
            (
                WORKSPACE_ID,
                instance_id,
                session_id,
                None if session_id == "pending-opencode" else session_id,
            ),
        )
        conn.commit()
    finally:
        conn.close()


def read_recorded_session_id(db_path: pathlib.Path) -> str | None:
    conn = sqlite3.connect(db_path)
    try:
        row = conn.execute(
            """
            SELECT agent_session_id FROM brain_sessions
            WHERE agent_kind = 'opencode' AND agent_session_id != 'pending-opencode'
            ORDER BY last_active_at DESC
            LIMIT 1
            """
        ).fetchone()
        return str(row[0]) if row else None
    finally:
        conn.close()


def install_workspace_hooks(ctx: IsolatedContext) -> tuple[pathlib.Path, pathlib.Path]:
    hooks_dir = ctx.root / ".brain" / "hooks"
    hooks_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    for name in HOOK_FILES:
        src = REPO_ROOT / "scripts" / name
        dst = hooks_dir / name
        shutil.copyfile(src, dst)
        os.chmod(dst, 0o755)

    # Prefer frozen historical asset from Task 6 once available; otherwise current bundled script.
    frozen = (
        REPO_ROOT
        / "src"
        / "startup_migration"
        / "assets"
        / "m1"
        / "opencode_brain_plugin.js"
    )
    plugin_src = (
        frozen if frozen.is_file() else REPO_ROOT / "scripts" / "opencode_brain_plugin.js"
    )
    plugin_dst = ctx.base / "brain_plugin.js"
    shutil.copyfile(plugin_src, plugin_dst)
    os.chmod(plugin_dst, 0o600)
    return hooks_dir, plugin_dst


def write_recorder_plugin(recorder_js: pathlib.Path, events_jsonl: pathlib.Path) -> None:
    events_lit = json.dumps(str(events_jsonl))
    source = f"""import fs from "node:fs";
const LOG_PATH = {events_lit};
let seq = 0;
const append = (entry) => {{
  seq += 1;
  try {{
    fs.appendFileSync(LOG_PATH, JSON.stringify({{ seq, ...entry }}) + "\\n", {{ mode: 0o600 }});
  }} catch {{}}
}};
export const FixtureEventRecorder = async () => {{
  append({{ type: "plugin.loaded" }});
  return {{
    event: async ({{ event }}) => {{
      const props = event?.properties ?? {{}};
      const info = props.info ?? {{}};
      const part = props.part ?? {{}};
      const token = process.env.BRAIN_RECEIVER_JOB_TOKEN || "";
      const marker = token ? `<!-- brain:receiver-job-token=${{token}} -->` : "";
      const text = typeof part.text === "string" ? part.text : "";
      const lines = text.replace(/\\r?\\n$/, "").split(/\\r?\\n/);
      append({{
        type: String(event?.type || "unknown"),
        role: typeof info.role === "string" ? info.role : null,
        part_type: typeof part.type === "string" ? part.type : null,
        has_marker: Boolean(marker && lines.at(-1) === marker),
        is_root: info && typeof info === "object" ? (!info.parentID && !info.parentId) : null,
      }});
    }},
  }};
}};
"""
    recorder_js.write_text(source, encoding="utf-8")
    os.chmod(recorder_js, 0o600)


def file_uri(path: pathlib.Path) -> str:
    return "file://" + urllib.parse.quote(os.path.realpath(path), safe="/")


def write_bunfig(home: pathlib.Path, registry_url: str) -> None:
    bunfig = home / ".bunfig.toml"
    bunfig.write_text(f'[install]\nregistry = "{registry_url}"\n', encoding="utf-8")
    os.chmod(bunfig, 0o600)


def opencode_config_json(
    model_server: LoopbackModelServer,
    plugins: list[pathlib.Path],
) -> str:
    return json.dumps(
        {
            "$schema": "https://opencode.ai/config.json",
            "autoupdate": False,
            "model": f"openai/{model_server.model_id}",
            "provider": {
                "openai": {
                    "options": {
                        "baseURL": f"{model_server.base_url}/v1",
                        "apiKey": model_server.api_key,
                    },
                    "models": {
                        model_server.model_id: {"name": "M1 Loopback Test Model"}
                    },
                }
            },
            "plugin": [file_uri(p) for p in plugins],
        }
    )


def has_trust_banner(output: bytes) -> bool:
    lower = output.decode("utf-8", errors="replace").lower()
    return any(marker in lower for marker in TRUST_BANNER_MARKERS)


def read_events(events_jsonl: pathlib.Path) -> list[dict[str, Any]]:
    if not events_jsonl.is_file():
        return []
    return [
        json.loads(line)
        for line in events_jsonl.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]


def read_json(path: pathlib.Path) -> dict[str, Any] | None:
    if not path.is_file():
        return None
    return json.loads(path.read_text(encoding="utf-8"))


def marker_before_session_updated(events: list[dict[str, Any]]) -> bool:
    user_idx = next(
        (
            i
            for i, e in enumerate(events)
            if e.get("type") == "message.updated" and e.get("role") == "user"
        ),
        None,
    )
    marker_idx = next(
        (
            i
            for i, e in enumerate(events)
            if e.get("type") == "message.part.updated" and e.get("has_marker")
        ),
        None,
    )
    if user_idx is None or marker_idx is None:
        return False
    updated_idx = next(
        (i for i, e in enumerate(events) if e.get("type") == "session.updated"),
        None,
    )
    return updated_idx is None or (user_idx < updated_idx and marker_idx < updated_idx)
