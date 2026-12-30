"""O07 to O09: a TUI or the server ends without a goodbye."""
from __future__ import annotations

import contextlib
import os
import signal
import threading
from typing import Any, Iterator

from isolated import IsolatedContext, build_child_path
from launcher import CompiledFixtureLauncher
from m2_state import query_receiver_jobs
from m3_computer import started_at
from m3_live_state import live_guard, running_tabs
from m3_scene import Run, Scene, play_case
from m3_status import identities, json_windows
from m3_window import Stuck, wait_for
from m3_windows import server_identity
from runner import _resolve_frontend_binary

LOST_SERVER = "shared-server heartbeat failed"


@contextlib.contextmanager
def with_a_surviving_agent(context: IsolatedContext, run: Run, frontend: str) -> Iterator[dict[str, Any]]:
    """An agent whose terminal is gone usually ends by itself. This one stays."""
    real = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[run.supported_dir]))
    with CompiledFixtureLauncher(
        real_binary=real, binary_name=frontend, out_dir=context.base / "launcher", outlives_brain=True
    ) as launcher:
        yield {f"{frontend}_cmd": str(launcher.launcher_path)}


def surviving_agent(scene: Scene) -> None:
    computer = scene.computer
    scene.simulated.append("agent-that-outlives-its-tui")
    brain, native_id = scene.open_saved("brain")
    word = scene.model.matched_nonce_order()[0]
    family, other_id = scene.open_saved("family")
    left = running_tabs(scene, brain, "brain", {"main": native_id})["main"]
    other = running_tabs(scene, family, "family", {"main": other_id})["main"]
    saved_other = computer.saved("family")
    brain.kill()

    def noticed() -> dict[str, Any]:
        stuck = computer.status()["needs_attention"]
        return stuck[0] if len(stuck) == 1 else {}

    stuck = scene.wait("the status to notice", noticed)
    scene.check(
        "agent_survives",
        (stuck["workspace"], stuck["session_id"], stuck["reason"]) == ("brain", native_id, "agent-running")
        and live_guard(scene, left),
        "its TUI is gone and the agent still runs",
    )

    scene.wait("the old lease to end", lambda: computer.lease_ended("brain"))
    brain = computer.open("brain")
    brain.wait("the old agent to stop", lambda: started_at(left["agent_pid"]) != left["agent_started"])
    scene.ask(family)
    scene.check(
        "only_that_agent_stopped",
        running_tabs(scene, family, "family", {"main": other_id})["main"] == other
        and computer.saved("family") == saved_other,
        "the agent of the other workspace answered again",
    )
    again = running_tabs(scene, brain, "brain", {"main": native_id})["main"]
    later = scene.ask(brain)
    scene.check(
        "resumed",
        again["agent_pid"] != left["agent_pid"] and word in scene.model.request_for(later),
        "the same conversation in a new agent",
    )
    brain.quit()
    family.quit()


def killed_while_starting(scene: Scene, native_id: str) -> None:
    """Kill a TUI after it recorded a start and before there is an agent."""
    computer = scene.computer
    scene.simulated.append("held-agent-start")
    with scene.gate() as gate:
        window = computer.open("brain", variables={"BRAIN_TEST_SPAWN_GATE": str(gate.path)})
        window.wait("the start of the agent", lambda: gate.arrived == 1)
        states = [(owner["native_id"], owner["state"], owner["agent_pid"]) for owner in computer.owners()]
        window.kill()
    if states != [(native_id, "spawning", None)]:
        raise Stuck(f"the record held {states}")
    scene.wait("the old lease to end", lambda: computer.lease_ended("brain"))


def interrupted_start(scene: Scene) -> None:
    computer = scene.computer
    window, native_id = scene.open_saved("brain")
    word = scene.model.matched_nonce_order()[0]
    window.quit()
    killed_while_starting(scene, native_id)

    window = computer.open("brain")
    window.wait_text("Restart this computer to open it again.")
    stuck = computer.status()["needs_attention"]
    scene.check(
        "protected",
        [(one["session_id"], one["reason"]) for one in stuck] == [(native_id, "restart-needed")],
        "no agent started, and the status says why",
    )
    released = computer.brain("server", "release", scene.frontend, native_id, "--yes")
    scene.check(
        "release_refused",
        released.code == 1
        and "Restart this computer" in released.out + released.err
        and computer.status()["needs_attention"] == stuck,
        f"exit {released.code}",
    )
    window.quit()

    computer.restart()
    window = computer.open("brain")
    later = scene.ask(window)
    running_tabs(scene, window, "brain", {"main": native_id})
    scene.check("new_boot_clears", word in scene.model.request_for(later), "the same conversation opens")
    window.quit()


def lost_server(scene: Scene) -> None:
    computer = scene.computer
    scene.simulated.append("held-server-start")
    with scene.gate(passes=1) as gate:
        variables = {"BRAIN_TEST_SERVER_STARTUP_GATE": str(gate.path)}
        options = ("--with-receiver", "--no-manual-sessions")
        windows = [computer.open(name, *options, variables=variables) for name in ("brain", "family")]

        def registered() -> dict[str, str]:
            tuis = computer.status()["tuis"]
            ids = {tui["workspace"]: tui["tui_id"] for tui in tuis if tui["registered"]}
            return ids if len(ids) == 2 else {}

        before = scene.wait("two registered TUIs", registered, 60.0)
        tui_identity = identities(computer, dict(zip(("brain", "family"), windows, strict=True)))
        first, second = scene.nonce(), scene.nonce()
        held = threading.Event()
        scene.model.hold_first_request(first, held, abort_held=False)
        jobs = computer.workspaces["brain"].state_db
        try:
            scene.deliver(first)
            scene.wait("the held request", lambda: scene.model.held_request_seen(first), 90.0)
            scene.deliver(second)
            scene.wait("two jobs", lambda: len(query_receiver_jobs(jobs)) == 2)
            lost = computer.logs().count(LOST_SERVER)
            server = server_identity(scene)
            assert computer.server() == server[0], "the server generation changed before the kill"
            os.kill(server[0], signal.SIGKILL)
            scene.wait("both TUIs to miss it", lambda: computer.logs().count(LOST_SERVER) >= lost + 2)
        finally:
            held.set()
        scene.wait("the first answer", lambda: scene.answers(first) == 1, 60.0)
        scene.check(
            "running_answer_finishes",
            computer.status()["server"]["state"] == "not-running",
            "delivered while there was no server",
        )
        try:
            wait_for("the second job", lambda: second in scene.model.matched_nonce_order(), 5.0)
            waited = False
        except Stuck:
            waited = scene.answers(second) == 0
        scene.check("waiting_job_waits", waited, "not started in five seconds without a server")
        gate.open()
        after = scene.wait("both TUIs to come back", registered, 60.0)
        replacement = server_identity(scene)
        scene.check(
            "both_return",
            after == before and json_windows(computer.status(), tui_identity)
            and replacement[1] != server[1] and not started_at(server[0]),
            "same two TUIs registered with a new server generation; old server exited",
        )
        scene.wait("the second answer", lambda: scene.answers(second) == 1, 120.0)
        scene.check("waiting_job_answered", scene.answers(first) == scene.answers(second) == 1, "each answered once")
        for window in windows:
            window.quit()


HANDLERS = {
    "O07": lambda run, key: play_case(run, key, surviving_agent, settings=with_a_surviving_agent),
    "O08": lambda run, key: play_case(run, key, interrupted_start, names=("brain",)),
    "O09": lambda run, key: play_case(run, key, lost_server, receivers=True),
}
