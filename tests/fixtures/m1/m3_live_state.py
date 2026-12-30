"""Read exact tab bindings and the processes that still hold their guards."""
from __future__ import annotations

import contextlib
import fcntl
import subprocess
from typing import Any

from m3_computer import started_at
from m3_scene import Scene
from m3_window import Window
from manual import _connect_ro


def exact_binding(rows: list[dict[str, Any]], expected: dict[str, Any]) -> bool:
    if len(rows) != 1:
        return False
    row = rows[0]
    return (
        all(row.get(key) == value for key, value in expected.items())
        and row.get("claim_frontend") == expected["frontend"]
        and row.get("claim_id") == expected["native_id"]
        and row.get("state") == "running" and bool(row.get("launch"))
        and type(row.get("agent_pid")) is int and row["agent_pid"] > 1
        and bool(row.get("agent_started"))
    )


def bindings(scene: Scene, workspace: str) -> list[dict[str, Any]]:
    with contextlib.closing(_connect_ro(scene.computer.record_file())) as db:
        cursor = db.execute(
            "SELECT l.launch_nonce AS launch, l.tui_id, l.workspace_id, t.pid AS tui_pid, "
            "l.role, l.frontend, l.native_id, l.state, l.agent_pid, l.agent_started, "
            "c.frontend AS claim_frontend, c.native_id AS claim_id "
            "FROM launches l JOIN tuis t USING (tui_id) "
            "LEFT JOIN claims c ON c.launch_nonce = l.launch_nonce WHERE t.workspace_name = ?",
            (workspace,),
        )
        columns = [column[0] for column in cursor.description]
        return [dict(zip(columns, row, strict=True)) for row in cursor.fetchall()]


def live_guard(scene: Scene, owner: dict[str, Any]) -> bool:
    """An equal start time alone does not establish process identity."""
    if not owner.get("agent_pid") or not owner.get("agent_started"):
        return False
    guard = scene.computer.record_file().with_suffix(".guards") / f"{owner['launch']}.lock"
    command = subprocess.run(
        ["/bin/ps", "-ww", "-o", "command=", "-p", str(owner["agent_pid"])],
        capture_output=True, text=True, timeout=10, check=False,
    )
    if "__agent-guard" not in command.stdout or str(guard) not in command.stdout:
        return False
    if started_at(owner["agent_pid"]) != owner["agent_started"]:
        return False
    try:
        with guard.open("rb") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return True
            fcntl.flock(lock, fcntl.LOCK_UN)
    except FileNotFoundError:
        pass
    return False


def running_tabs(
    scene: Scene, window: Window, workspace: str, expected: dict[str, str]
) -> dict[str, dict[str, Any]]:
    def ready() -> dict[str, dict[str, Any]]:
        rows = bindings(scene, workspace)
        tui_ids = {row["tui_id"] for row in rows}
        if len(rows) != len(expected) or len(tui_ids) != 1:
            return {}
        found = {}
        for role, native in expected.items():
            wanted = {
                "tui_pid": window.pid, "tui_id": next(iter(tui_ids)),
                "workspace_id": scene.computer.workspaces[workspace].id,
                "frontend": scene.frontend, "role": role, "native_id": native,
            }
            own = [row for row in rows if row["role"] == role]
            if not exact_binding(own, wanted) or not live_guard(scene, own[0]):
                return {}
            # Quit can erase both launch and guard before the cleanup scan.
            scene.computer.agents.add(own[0]["agent_pid"])
            found[role] = own[0]
        return found

    return window.wait("the exact tab bindings and live guards", ready)
