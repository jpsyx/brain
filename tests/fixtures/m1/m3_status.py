"""Independent identities for comparing a live case with the public status commands."""
from __future__ import annotations

import contextlib
import dataclasses
import pathlib
import re
import uuid
from collections import Counter
from typing import Any

from m3_computer import Computer
from m3_window import Stuck, Window
from manual import _connect_ro


@dataclasses.dataclass(frozen=True)
class Identity:
    workspace_id: str
    pid: int
    tui_id: str


def identities(computer: Computer, windows: dict[str, Window]) -> dict[str, Identity]:
    """Get the TUI IDs from the record using the PTYs' PIDs and fixture workspace UUIDs."""
    with contextlib.closing(_connect_ro(computer.record_file())) as db:
        rows = db.execute("SELECT workspace_name, workspace_id, pid, tui_id FROM tuis").fetchall()
    found = {name: Identity(workspace, pid, tui) for name, workspace, pid, tui in rows}
    if len(rows) != len(windows) or set(found) != set(windows) or any(
        found[name].pid != window.pid or found[name].workspace_id != computer.workspaces[name].id
        for name, window in windows.items()
    ):
        raise Stuck("the live TUI records disagree with the opened windows")
    return found


def transcript_for_answer(home: pathlib.Path, frontend: str, answer: str) -> str:
    """Identify a unique native session from the simulated reply, independently of status."""
    match = re.compile(r"(?<![\w-])" + re.escape(answer) + r"(?![\w-])")
    found = []
    for path in home.rglob("*.jsonl"):
        # Claude uses the bare UUID, Codex rollout-<time>-<UUID>, pi <time>_<UUID>.
        stem = path.stem
        prefix, native = stem[:-36], stem[-36:]
        if frontend == "claude" and prefix:
            continue
        if frontend == "codex" and not (prefix.startswith("rollout-") and prefix.endswith("-")):
            continue
        if frontend == "pi" and not prefix.endswith("_"):
            continue
        try:
            if str(uuid.UUID(native)) != native or path.is_symlink() or not path.is_file():
                continue
        except ValueError:
            continue
        if match.search(path.read_text(encoding="utf-8", errors="replace")):
            found.append(native)
    if len(found) > 1:
        raise Stuck("multiple native transcripts contain the Skill answer")
    return found[0] if found else ""


def json_windows(status: dict[str, Any], owners: dict[str, Identity]) -> bool:
    tuis = status["tuis"]
    return (
        status["server"]["state"] == "running" and status["needs_attention"] == []
        and len(tuis) == len(owners) and {row["workspace"] for row in tuis} == set(owners)
        and all(
            row["registered"] is True
            and Identity(row["workspace_id"], row["pid"], row["tui_id"]) == owners[row["workspace"]]
            for row in tuis
        )
    )


def text_windows(text: str, owners: dict[str, Identity], receivers: dict[str, str]) -> dict[str, list[str]]:
    """Bind every indented session row to exactly one workspace, TUI and receiver."""
    blocks = text.strip().split("\n\n")
    if len(blocks) != len(owners) + 1:
        return {}
    found = {}
    for block in blocks[1:]:
        lines = [" ".join(line.split()) for line in block.splitlines()]
        if len(lines) < 3:
            return {}
        name, identity, receiver, *sessions = lines
        if name in found or name not in owners:
            return {}
        owner = owners[name]
        if not identity.startswith(f"TUI {owner.tui_id[:8]} process {owner.pid}, Brain "):
            return {}
        if receiver != f"Receiver {receivers[name]}":
            return {}
        found[name] = sessions
    return found


def text_roles(rows: list[str], frontend: str, expected: dict[str, str]) -> bool:
    wanted = {(role.capitalize(), frontend, native, "running") for role, native in expected.items()}
    return len(rows) == len(wanted) and {tuple(row.split()[:4]) for row in rows} == wanted


def json_roles(tui: dict[str, Any], frontend: str, expected: dict[str, str]) -> bool:
    wanted = {(role, frontend, native, "running") for role, native in expected.items()}
    rows = tui["sessions"]
    return tui["receiver"] == "off" and len(rows) == len(wanted) and {
        (row["role"], row["frontend"], row["session_id"], row["state"]) for row in rows
    } == wanted


def receiver_rows(text: str, owner: Identity, activity: str) -> bool:
    rows = [line.split() for line in text.splitlines() if line.split()[:1] in (["Owner"], ["Activity"])]
    return rows == [["Owner", "TUI", owner.tui_id[:8]], ["Activity", *activity.split()]]


def startup_paths(computer: Computer, logs: str) -> Counter[str]:
    """Allow only 0.124.0's existing startup paths, once each, before the status probes."""
    messages = set()
    for workspace in computer.workspaces.values():
        messages.add(f"workspace: selected {workspace.name} ({workspace.id}) at {workspace.root} interaction=Interactive")
        for kind in ("tasks", "habits"):
            messages.add(f"{kind} csv {workspace.root}/tasks/{kind}.csv")
    server = re.compile(
        r"server generation [0-9a-f-]+ started on port \d+ background=false run_log="
        + re.escape(str(computer.home / ".cache/brain/logs")) + r"/[^/\s]+\.log"
    )
    allowed: Counter[str] = Counter()
    for line in logs.splitlines():
        _, _, message = line.partition(" ")
        if message in messages:
            messages.remove(message)
        elif server is not None and server.fullmatch(message):
            server = None
        else:
            continue
        allowed[line] += 1
    return allowed
