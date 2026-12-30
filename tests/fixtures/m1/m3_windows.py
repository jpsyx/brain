"""O10 and O11: several TUIs, one server."""
from __future__ import annotations

import concurrent.futures
import json
import threading
import urllib.request

from isolated import validate_loopback_url
from m3_computer import started_at
from m3_live_state import live_guard, running_tabs
from m3_scene import Scene, play_case
from m3_status import identities, json_roles, json_windows


def opening_together(scene: Scene) -> None:
    computer = scene.computer
    names = tuple(computer.workspaces)
    barrier = threading.Barrier(len(names))

    def open_together(name: str):
        barrier.wait(timeout=15.0)
        return computer.open(name)

    with concurrent.futures.ThreadPoolExecutor(max_workers=len(names)) as opening:
        windows = dict(zip(names, opening.map(open_together, names), strict=True))

    def registered() -> bool:
        tuis = computer.status()["tuis"]
        return sorted(tui["workspace"] for tui in tuis if tui["registered"]) == sorted(names)

    scene.wait("three registered TUIs", registered, 60.0)
    owners = identities(computer, windows)
    server = server_identity(scene)
    started = [line for line in computer.logs().splitlines() if is_server_start(line)]
    scene.check(
        "one_server", len(started) == 1 and server[1] in started[0],
        "three concurrent PTYs, one logged generation, verified live server process",
    )
    saved = {}
    for name, window in windows.items():
        scene.ask(window)
        saved[name] = scene.saved_main(window, name)
        running_tabs(scene, window, name, {"main": saved[name]})
    status = computer.status()
    scene.check(
        "three_listed",
        json_windows(status, owners) and server_identity(scene) == server
        and all(json_roles(tui, scene.frontend, {"main": saved[tui["workspace"]]}) for tui in status["tuis"]),
        "three exact workspace/TUI/process associations and native Main IDs; same server generation",
    )
    for window in windows.values():
        window.quit()


def is_server_start(line: str) -> bool:
    return "server generation " in line and " started on port " in line


def server_identity(scene: Scene) -> tuple[int, str, str, int]:
    computer = scene.computer
    record = json.loads((computer.home / ".cache/brain/server/process.json").read_text(encoding="utf-8"))
    pid = computer.server()
    assert pid == record["pid"] and pid is not None, "server identity: no matching live PID"
    started = started_at(pid)
    assert started, "server identity: unavailable process start time"
    assert computer.port() == record["port"], "server identity: port differs from process record"
    assert computer.status()["server"] == {"state": "running", "pid": pid}, (
        "server identity: status does not confirm the running process"
    )
    return pid, record["generation"], started, record["port"]


def closing_one_by_one(scene: Scene) -> None:
    computer = scene.computer
    brain, main = scene.open_saved("brain")
    family, native_id = scene.open_saved("family")
    survivor = running_tabs(scene, brain, "brain", {"main": main})["main"]
    agent = running_tabs(scene, family, "family", {"main": native_id})["main"]
    saved = computer.saved("brain")
    server = server_identity(scene)

    early = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        closing = pool.submit(family.quit)
        while not closing.done():
            # The server first: an agent that is gone by now may have been gone then.
            registered = computer.tui("family").get("registered") is True
            early += not registered and live_guard(scene, agent)
            concurrent.futures.wait([closing], timeout=0.02)
        closing.result()
    scene.ask(brain)
    owners = identities(computer, {"brain": brain})
    scene.check(
        "other_unaffected",
        early == 0 and server_identity(scene) == server and family.ended()
        and not started_at(agent["agent_pid"]) and not computer.owners("family")
        and running_tabs(scene, brain, "brain", {"main": main})["main"] == survivor
        and computer.saved("brain") == saved and json_windows(computer.status(), owners),
        f"same TUI, agent, saved conversation and server generation; {early} early goodbye(s)",
    )

    brain.quit()

    def ended() -> bool:
        return computer.status()["server"]["state"] == "not-running"

    scene.wait("the server to end", ended)
    scene.wait("the server process to end", lambda: not started_at(server[0]))
    scene.check("last_ends_server", computer.port() is None, "it ended with the last TUI")

    brain = computer.open("brain")
    brain.wait("the server", computer.port)
    opened = computer.brain("-w", "family", "habits")  # No TUI has this one open.
    habits_server = server_identity(scene)
    brain.quit()
    status = computer.status()
    kept = server_identity(scene) == habits_server
    address = validate_loopback_url(computer.opened.read_text(encoding="utf-8").strip())
    with urllib.request.urlopen(address, timeout=10) as page:
        answered = page.status == 200
    stopped = computer.brain("-w", "family", "habits", "kill")
    scene.wait("the habits server to end", ended)
    scene.wait("the habits process to end", lambda: not started_at(habits_server[0]))
    scene.check(
        "habits_keeps_server",
        opened.code == 0 and answered and status["tuis"] == [] and stopped.code == 0
        and kept and computer.port() is None,
        "it served habits without a TUI, until habits kill",
    )


HANDLERS = {
    "O10": lambda run, key: play_case(run, key, opening_together, names=("brain", "family", "work")),
    "O11": lambda run, key: play_case(run, key, closing_one_by_one),
}
