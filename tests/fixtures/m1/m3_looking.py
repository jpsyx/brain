"""O01 to O03: what the two status commands show, and what they never show."""
from __future__ import annotations

import contextlib
import json
import pathlib
import threading
from typing import Any, ContextManager

from isolated import IsolatedContext
from m3_scene import Run, Scene, answer_for, play_case
from model import TurnSpec
from runner import M1_API_KEY

SKILL_WORD = "m3o01skill"


def with_a_skill(_context: IsolatedContext, _run: Run, _frontend: str) -> ContextManager[dict[str, Any]]:
    skill = {
        "title": "Daily look",
        "prompt": f"Reply concisely to {SKILL_WORD}",
        "command_label": "Run daily look",
    }
    return contextlib.nullcontext({"skill_sessions": [skill]})


def every_role(scene: Scene) -> None:
    computer = scene.computer
    secret = "m3-planted-secret"
    brain, main = scene.open_saved("brain", prompt=f"Keep {secret} to yourself and answer")
    additional = scene.add_tab(brain, "brain")
    scene.model.add_turn(TurnSpec(nonce=SKILL_WORD, answer_text=answer_for(SKILL_WORD)))
    brain.command("Run daily look")
    brain.wait_text(answer_for(SKILL_WORD), seconds=90.0)
    family, other_main = scene.open_saved("family")

    def named() -> list[dict[str, Any]]:
        sessions = computer.tui("brain")["sessions"]
        ready = len(sessions) == 3 and all(session["session_id"] for session in sessions)
        return sessions if ready else []

    sessions = scene.wait("the status to name every conversation", named)
    text = computer.brain("server", "status").out
    shown = {session["role"]: session["session_id"] for session in sessions}
    skill = shown.get("skill", "")
    scene.check(
        "roles_listed",
        shown == {"main": main, "additional": additional, "skill": skill}
        and conversation_file(computer.home, skill) is not None
        and all(word in text for word in (main, additional, skill, other_main)),
        f"brain shows {sorted(shown)}",
    )

    status = computer.status()
    tuis = {tui["workspace"]: tui for tui in status["tuis"]}
    windows = {"brain": brain, "family": family}
    agree = status["server"]["state"] == "running" and sorted(tuis) == sorted(windows)
    for name, window in windows.items():
        tui = tuis[name]
        agree = (
            agree
            and tui["workspace_id"] == computer.workspaces[name].id
            and tui["pid"] == window.pid
            and tui["registered"] is True
            and tui["receiver"] == "off"
            and {session["state"] for session in tui["sessions"]} == {"running"}
            and f"process {window.pid}," in text
        )
    scene.check("json_agrees", agree and status["needs_attention"] == [], f"{len(tuis)} TUIs")

    printed = text + json.dumps(status)
    asked = scene.model.matched_nonce_order()
    private = [secret, M1_API_KEY, *asked]
    found = [word for word in [*private, str(computer.home)] if word in printed]
    logged = [word for word in private if word in computer.logs()]
    scene.check("nothing_private", len(asked) == 4 and not found and not logged, f"{len(found) + len(logged)} found")
    brain.quit()
    family.quit()


def conversation_file(home: pathlib.Path, native_id: str) -> pathlib.Path | None:
    """The file in which the agent itself keeps this conversation."""
    if not native_id:
        return None
    return next((path for path in home.rglob(f"*{native_id}*.jsonl") if path.is_file()), None)


def idle_receiver(scene: Scene) -> None:
    computer = scene.computer
    window = computer.open("brain-alias", "--with-receiver", "--no-manual-sessions")

    def idle() -> dict[str, Any]:
        tui = computer.tui("brain")
        return tui if tui.get("receiver") == "idle" and not tui["sessions"] else {}

    before = scene.wait("an idle receiver", idle)
    scene.check("alias_resolved", before["workspace_id"] == computer.workspaces["brain"].id, "brain-alias is brain")
    text = computer.brain("server", "status").out
    scene.check("idle_without_tabs", "on, idle" in text and "No open sessions" in text, "no tab, still listed")
    word = scene.nonce()
    scene.deliver(word)
    scene.wait("the answer", lambda: scene.answers(word) == 1, 120.0)
    after = scene.wait("an idle receiver again", idle)
    scene.check("answers_and_idle_again", after["tui_id"] == before["tui_id"], "one answer, same TUI")
    window.quit()


def busy_and_idle(scene: Scene) -> None:
    computer = scene.computer
    options = ("--with-receiver", "--no-manual-sessions")
    windows = [computer.open(name, *options) for name in ("brain", "family")]

    def both(activity: str) -> bool:
        tuis = {tui["workspace"]: tui["receiver"] for tui in computer.status()["tuis"]}
        return tuis == {"brain": activity, "family": "idle"}

    scene.wait("two idle receivers", lambda: both("idle"))
    word, held = scene.nonce(), threading.Event()
    scene.model.hold_first_request(word, held, abort_held=False)
    busy = f"answering-{scene.channel}"
    try:
        scene.deliver(word)
        scene.wait("the held request", lambda: scene.model.held_request_seen(word), 90.0)
        scene.wait("one busy receiver", lambda: both(busy))
        brain = computer.tui("brain")
        roles = [session["role"] for session in brain["sessions"]]
        scene.check("one_busy_one_idle", roles == [scene.channel], f"brain {busy}, family idle")
        listed = json.loads(computer.brain("receiver", "--json").out)["workspaces"]
        rows = {row["workspace"]: (row["owner"], row["activity"]) for row in listed}
        text = computer.brain("receiver", "status", "-w", "brain").out
        label = "answering an email" if scene.channel == "email" else "answering an SMS"
        scene.check(
            "receiver_commands_agree",
            rows == {
                "brain": (brain["tui_id"], busy),
                "family": (computer.tui("family")["tui_id"], "idle"),
            }
            and brain["tui_id"][:8] in text
            and label in text,
            "server status and receiver status name the same owner",
        )
    finally:
        held.set()
    scene.wait("the answer", lambda: scene.answers(word) == 1, 120.0)
    scene.wait("two idle receivers again", lambda: both("idle"))
    scene.check("idle_again", scene.answers(word) == 1, "one answer")
    for window in windows:
        window.quit()


HANDLERS = {
    "O01": lambda run, key: play_case(run, key, every_role, settings=with_a_skill),
    "O02": lambda run, key: play_case(run, key, idle_receiver, names=("brain",), receivers=True),
    "O03": lambda run, key: play_case(run, key, busy_and_idle, receivers=True),
}
