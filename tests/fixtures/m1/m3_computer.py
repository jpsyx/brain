"""A disposable computer with several Brain workspaces, and what Brain wrote on it.

Everything lives in one temporary HOME. What a case checks is what a person can
run or see. The databases are only read, to compare the two.
"""
from __future__ import annotations

import contextlib
import dataclasses
import json
import os
import pathlib
import signal
import socket
import subprocess
import tempfile
import threading
import uuid
from typing import Any, Sequence

from frames import ScreenHelper
from isolated import IsolatedContext, wrap_loopback_only
from m2_common import FRONTEND_CLI_FLAGS, build_m2_child_env, require_m2_screen
from m2_rx_helpers import provider_settings, provider_variables
from m2_state import seed_tasks_csv, seed_workspace_notes, verify_sessions_released
from m3_window import COLS, ROWS, Window, wait_for
from manual import _connect_ro, _hash_trust_files, _query_manual_sessions
from model import LoopbackModelServer
from providers import LoopbackProviderServer
from receiver_e2e import (
    M1_MEMBER_EMAIL, M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, _install_curl_shim, _read_server_port,
    find_verified_ready_launch_ids,
)
from registry import LoopbackNpmRegistry
from runner import _read_brain_logs
from workspace import create_disposable_workspace

GUARD = "__agent-guard"
OWNERS = (
    "SELECT launches.launch_nonce AS launch, tuis.workspace_name AS workspace, launches.role, "
    "launches.native_id, launches.state, launches.agent_pid, launches.agent_started "
    "FROM launches JOIN tuis USING (tui_id) ORDER BY launches.created_at"
)


@dataclasses.dataclass(frozen=True)
class Workspace:
    name: str
    root: pathlib.Path
    id: str
    state_db: pathlib.Path


@dataclasses.dataclass(frozen=True)
class Ran:
    code: int
    out: str
    err: str


def started_at(pid: int) -> str:
    """When this process started, as Brain records it, or nothing when it is gone.

    Only for looking. An equal start time does not prove the same process.
    """
    found = subprocess.run(
        ["/bin/ps", "-o", "lstart=", "-p", str(pid)],
        capture_output=True, text=True, timeout=10, check=False, env={"LC_ALL": "C", "TZ": "UTC"},
    )
    return found.stdout.strip()


@dataclasses.dataclass(frozen=True)
class Left:
    """What still runs when a case is over."""

    seen: list[int]
    ours: list[int]


def left_behind(listing: str, folder: str, recorded: set[int]) -> Left:
    """Read `ps -axww -o pid=,pgid=,command=` after a case.

    A recorded process ID may be somebody else's by now, so its group is only
    reported. A command that names the folder of this case is certainly ours, and
    so is the whole group of a guard whose command does. Nothing else is killed.
    """
    rows = []
    for line in listing.splitlines():
        pid, group, command = line.split(None, 2)
        rows.append((int(pid), int(group), command))
    named = {pid for pid, _, command in rows if folder in command}
    guards = {pid for pid, group, command in rows if pid == group and pid in named and GUARD in command}
    ours = named | {pid for pid, group, _ in rows if group in guards}
    seen = ours | {pid for pid, group, _ in rows if group in recorded}
    return Left(sorted(seen), sorted(ours))


def boot_id() -> str:
    found = subprocess.run(
        ["/usr/sbin/sysctl", "-n", "kern.bootsessionuuid"],
        capture_output=True, text=True, timeout=10, check=True,
    )
    return found.stdout.strip().lower()


class Gate:
    """Where a test-only gate of Brain waits: one byte lets one process go on."""

    def __init__(self, passes: int = 0) -> None:
        self.arrived = 0
        self._passes = passes
        self._opened = threading.Event()
        # A Unix socket path has to be short.
        self._folder = tempfile.TemporaryDirectory(prefix="m3g-", dir="/tmp")
        self.path = pathlib.Path(self._folder.name) / "s"
        self._listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._listener.bind(str(self.path))
        self._listener.listen(8)
        threading.Thread(target=self._serve, daemon=True).start()

    def _serve(self) -> None:
        while True:
            try:
                caller, _ = self._listener.accept()
            except OSError:
                return
            threading.Thread(target=self._answer, args=(caller,), daemon=True).start()

    def _answer(self, caller: socket.socket) -> None:
        with caller:
            try:
                if not caller.recv(16):
                    return
                self.arrived += 1
                if self.arrived > self._passes:
                    self._opened.wait(60.0)
                caller.sendall(b"1")
            except OSError:
                pass  # The caller was killed while it waited.

    def open(self) -> None:
        self._opened.set()

    def close(self) -> None:
        self.open()
        self._listener.close()
        self._folder.cleanup()


class Computer:
    def __init__(
        self,
        context: IsolatedContext,
        *,
        frontend: str,
        brain: pathlib.Path,
        supported_dir: pathlib.Path,
        model: LoopbackModelServer,
        provider: LoopbackProviderServer,
        registry: LoopbackNpmRegistry,
        names: Sequence[str],
        receivers: bool = False,
        settings: dict[str, Any] | None = None,
    ) -> None:
        self.frontend = frontend
        self.brain_binary = brain.resolve()
        self.windows: list[Window] = []
        self.ready: set[str] = set()
        self.agents: set[int] = set()
        self._base = context.base
        self._screen = require_m2_screen()
        self.workspaces: dict[str, Workspace] = {}
        self._create_workspaces(context.base / "computer", names, receivers, provider, settings or {})
        self.home = context.base / "computer" / "home"
        # `brain habits` opens a browser. Here it only says what it would open.
        tools = context.base / "tools"
        tools.mkdir(mode=0o700)
        self.opened = tools / "opened"
        (tools / "open").write_text(f'#!/bin/sh\necho "$1" > "{self.opened}"\n', encoding="utf-8")
        (tools / "open").chmod(0o755)
        self.env = build_m2_child_env(
            context.env,
            home=self.home,
            frontend=frontend,
            supported_dir=supported_dir,
            model_srv=model,
            npm_reg=registry,
            extra_prepend=[tools, _install_curl_shim(context.base / "curl")],
            extra_vars=provider_variables(provider),
        )
        self.trust = _hash_trust_files(self.home, frontend)

    def _create_workspaces(
        self,
        folder: pathlib.Path,
        names: Sequence[str],
        receivers: bool,
        provider: LoopbackProviderServer,
        settings: dict[str, Any],
    ) -> None:
        records: dict[str, Any] = {}
        for index, name in enumerate(names):
            own = provider_settings(provider)
            if index:
                # The address a message was sent to selects its workspace.
                own |= {
                    "twilio_from_number": f"+1555010007{index}",
                    "resend_from_email": f"{name}@example.test",
                }
            home, root, workspace_id = create_disposable_workspace(
                folder,
                workspace_name=name,
                alias=f"{name}-alias",
                receiver_enabled=receivers,
                member_phones=[M1_MEMBER_PHONE],
                member_emails=[M1_MEMBER_EMAIL],
                machine_env={
                    "markdown_to_pdf_path": "/usr/bin/true",
                    "brain_receiver_public_url": M1_PUBLIC_BASE_URL,
                },
                extra_env=own | settings,
            )
            seed_tasks_csv(root, count=2)
            seed_workspace_notes(root, count=2)
            registry_file = home / ".config" / "brain" / "env.json"
            written = json.loads(registry_file.read_text(encoding="utf-8"))
            records |= written["workspaces"]
            written |= {"workspaces": records, "default_workspace": names[0]}
            registry_file.write_text(json.dumps(written, indent=2) + "\n", encoding="utf-8")
            state_db = home / ".cache" / "brain" / "workspaces" / workspace_id / "state.db"
            self.workspaces[name] = Workspace(name, root, workspace_id, state_db)

    # What a person can run.

    def brain(self, *arguments: str, program: pathlib.Path | None = None) -> Ran:
        command = wrap_loopback_only(program or self.brain_binary, list(arguments))
        done = subprocess.run(
            [str(command[0]), *command[1]],
            cwd=self.home, env=self.env, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, timeout=60, check=False,
        )
        return Ran(done.returncode, done.stdout, done.stderr)

    def settle(self, program: pathlib.Path | None = None) -> None:
        """Let one command do what the first Brain on a computer does alone."""
        ran = self.brain("workspace", "list", program=program)
        if ran.code != 0:
            raise AssertionError(f"brain workspace list ended with {ran.code}: {ran.err}")

    def status(self) -> dict[str, Any]:
        ran = self.brain("server", "status", "--json")
        if ran.code != 0:
            raise AssertionError(f"brain server status ended with {ran.code}: {ran.err}")
        return json.loads(ran.out)

    def tui(self, workspace: str) -> dict[str, Any]:
        """What the status says about the one TUI of `workspace`, or nothing."""
        found = [tui for tui in self.status()["tuis"] if tui["workspace"] == workspace]
        return found[0] if len(found) == 1 else {}

    def lease_ended(self, workspace: str) -> bool:
        """The server gives up on a killed TUI after five seconds, and only then lets it reopen."""
        listed = json.loads(self.brain("receiver", "--json").out)["workspaces"]
        return not any(row["workspace"] == workspace and row["tui_live"] for row in listed)

    def open(
        self,
        workspace: str,
        *arguments: str,
        program: pathlib.Path | None = None,
        variables: dict[str, str] | None = None,
    ) -> Window:
        """Open the TUI of a workspace, by its name or alias."""
        command = wrap_loopback_only(
            program or self.brain_binary,
            ["-w", workspace, FRONTEND_CLI_FLAGS[self.frontend], *arguments],
        )
        window = Window(
            command[0],
            command[1],
            frontend=self.frontend,
            cwd=self.home,
            env=self.env | (variables or {}),
            screen=ScreenHelper(self._screen, rows=ROWS, cols=COLS),
            on_look=self.look,
        )
        self.windows.append(window)
        return window

    # What Brain wrote.

    def look(self) -> None:
        """Keep what is gone again by the end of a case."""
        for workspace in self.workspaces.values():
            self.ready |= find_verified_ready_launch_ids(self.home, workspace.id, self.frontend)

    def ownership_folders(self) -> tuple[pathlib.Path, pathlib.Path]:
        """Where the record is, and where the note that knows it is."""
        return self.home / ".cache" / "brain" / "ownership", self.home / ".config" / "brain" / "ownership"

    def record_file(self) -> pathlib.Path:
        return self.ownership_folders()[0] / f"{boot_id()}.db"

    def restart(self) -> None:
        """Leave what a restarted computer finds: a record and a note of another boot."""
        cache, notes = self.ownership_folders()
        earlier = uuid.uuid4()
        (cache / f"{boot_id()}.db").rename(cache / f"{earlier}.db")
        (cache / f"{boot_id()}.guards").rename(cache / f"{earlier}.guards")
        (notes / f"{boot_id()}.json").rename(notes / f"{earlier}.json")

    def owners(self, workspace: str | None = None) -> list[dict[str, Any]]:
        """Every launch in the ownership record of this boot."""
        if not self.record_file().is_file():
            return []
        connection = _connect_ro(self.record_file())
        try:
            rows = connection.execute(OWNERS)
            names = [column[0] for column in rows.description]
            found = [dict(zip(names, row)) for row in rows.fetchall()]
        finally:
            connection.close()
        self.agents |= {owner["agent_pid"] for owner in found if owner["agent_pid"]}
        return [owner for owner in found if workspace in (None, owner["workspace"])]

    def saved(self, workspace: str) -> list[dict[str, str]]:
        """The saved manual sessions of a workspace, in the order of its tabs."""
        rows = _query_manual_sessions(self.workspaces[workspace].state_db, self.frontend)
        return [{"id": row[0], "title": row[1], "native_id": row[2], "role": row[4]} for row in rows]

    def logs(self) -> str:
        """What every Brain process logged, the shared server's own log included."""
        shared = self.home / ".cache" / "brain" / "server" / "server.log"
        own = shared.read_text(encoding="utf-8", errors="replace") if shared.is_file() else ""
        return f"{_read_brain_logs(self.home)}\n{own}"

    def port(self) -> int | None:
        return _read_server_port(self.home)

    # The end of a case.

    def left(self) -> Left:
        self.owners()
        running = subprocess.run(
            ["/bin/ps", "-axww", "-o", "pid=,pgid=,command="], capture_output=True, text=True, timeout=10, check=True
        )
        # The random name of the folder, which a resolved path has as well.
        return left_behind(running.stdout, self._base.name, self.agents)

    def server(self) -> int | None:
        """The shared server of this computer. Its command names its generation, which is random."""
        file = self.home / ".cache" / "brain" / "server" / "process.json"
        try:
            record = json.loads(file.read_text(encoding="utf-8"))
            pid, generation = int(record["pid"]), str(uuid.UUID(record["generation"]))
        except (OSError, ValueError, KeyError):
            return None
        found = subprocess.run(
            ["/bin/ps", "-ww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True, timeout=10, check=False
        )
        return pid if generation in found.stdout else None

    def finish(self) -> dict[str, Any]:
        """Close what is open and report what stayed, before anything is cleaned up."""
        open_windows = [window for window in self.windows if not window.ended()]
        for window in self.windows:
            window.close()
        self.look()
        try:
            wait_for("the shared server to end", lambda: self.port() is None, 20.0)
            server_ended = True
        except AssertionError:
            server_ended = False
        evidence = {
            "owners_left": len(self.owners()),
            "agents_left": len(self.left().seen),
            "server_ended": server_ended,
            "tuis_killed": sum(window.killed for window in self.windows),
        }
        server = self.server()
        for pid in self.left().ours + ([server] if server else []):
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)
        return {
            "ownership": evidence,
            "windows_closed": not open_windows,
            "released": all(
                verify_sessions_released(workspace.state_db) for workspace in self.workspaces.values()
            ),
            "trust_unchanged": self.trust == _hash_trust_files(self.home, self.frontend),
        }
