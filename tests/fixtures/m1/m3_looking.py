"""O01 to O03: what the two status commands show, and what they never show."""
from __future__ import annotations

import contextlib
import json
import pathlib
import threading
from collections import Counter
from typing import Any, ContextManager

from isolated import IsolatedContext
from m3_cases import REQUIRED_PHASES
from m3_scene import Run, Scene, answer_for, play_case
from m3_status import (
    identities, json_roles, json_windows, receiver_rows, startup_paths, text_roles, text_windows, transcript_for_answer,
)
from m3_window import Stuck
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
    try:
        check_roles(scene)
    except Exception as error:
        # The runner records exception text. A failed probe can itself contain the secret.
        phase = next((p for p in REQUIRED_PHASES["O01"] if not scene.shown.get(p, {}).get("ok")), "quit")
        raise Stuck(f"{phase}: {type(error).__name__}") from None


def check_roles(scene: Scene) -> None:
    computer = scene.computer
    secret = "m3-planted-secret"
    brain, main = scene.open_saved("brain", prompt=f"Keep {secret} to yourself and answer")
    additional = scene.add_tab(brain, "brain")
    scene.model.add_turn(TurnSpec(nonce=SKILL_WORD, answer_text=answer_for(SKILL_WORD)))
    brain.command("Run daily look")
    brain.wait_text(answer_for(SKILL_WORD), seconds=90.0)
    family, other_main = scene.open_saved("family")

    skill = scene.wait(
        "the Skill transcript", lambda: transcript_for_answer(computer.home, scene.frontend, answer_for(SKILL_WORD))
    )
    owners = identities(computer, {"brain": brain, "family": family})
    expected = {
        "brain": {"main": main, "additional": additional, "skill": skill},
        "family": {"main": other_main},
    }
    baseline = startup_paths(computer, computer.logs())
    plain = computer.brain("server", "status")
    shown = text_windows(plain.out, owners, {"brain": "off", "family": "off"})
    scene.check(
        "roles_listed",
        plain.code == 0 and all(
            text_roles(shown.get(name, []), scene.frontend, sessions) for name, sessions in expected.items()
        ),
        "workspace, TUI, role, frontend and full native ID for four conversations",
    )
    document = computer.brain("server", "status", "--json")
    status = json.loads(document.out) if document.code == 0 else None
    scene.check(
        "json_agrees",
        document.code == 0 and json_windows(status, owners) and all(
            json_roles(tui, scene.frontend, expected[tui["workspace"]]) for tui in status["tuis"]
        ),
        "two registered TUIs and their exact running conversations",
    )

    asked = scene.model.matched_nonce_order()
    roots = [str(workspace.root) for workspace in computer.workspaces.values()]
    logs = computer.logs()
    checked = "\n".join((Counter(logs.splitlines()) - baseline).elements())
    printed = (plain.out, plain.err, document.out, document.err, json.dumps(status, ensure_ascii=False))
    leaks = sum(word in surface for word in [secret, M1_API_KEY, *asked] for surface in (*printed, logs))
    leaks += sum(path in surface for path in [str(computer.home), *roots] for surface in (*printed, checked))
    scene.check("nothing_private", len(asked) == 4 and not leaks, f"{leaks} private values found")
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
    windows = {name: computer.open(name, *options) for name in ("brain", "family")}

    def both(activity: str) -> bool:
        tuis = {tui["workspace"]: tui["receiver"] for tui in computer.status()["tuis"]}
        return tuis == {"brain": activity, "family": "idle"}

    scene.wait("two idle receivers", lambda: both("idle"))
    owners = identities(computer, windows)
    word, held = scene.nonce(), threading.Event()
    scene.model.hold_first_request(word, held, abort_held=False)
    busy = f"answering-{scene.channel}"
    try:
        scene.deliver(word)
        scene.wait("the held request", lambda: scene.model.held_request_seen(word), 90.0)
        scene.wait("one busy receiver", lambda: both(busy))
        status = computer.status()
        tuis = {tui["workspace"]: tui for tui in status["tuis"]}
        scene.check(
            "one_busy_one_idle",
            json_windows(status, owners)
            and tuis["brain"]["receiver"] == busy and tuis["family"]["receiver"] == "idle"
            and [s["role"] for s in tuis["brain"]["sessions"]] == [scene.channel]
            and not tuis["family"]["sessions"],
            f"brain {busy}, family idle",
        )
        listed = json.loads(computer.brain("receiver", "--json").out)["workspaces"]
        rows = {row["workspace"]: (row["owner"], row["activity"]) for row in listed}
        labels = {"brain": "answering an email" if scene.channel == "email" else "answering an SMS", "family": "idle"}
        server = computer.brain("server", "status")
        shown = text_windows(server.out, owners, {name: f"on, {label}" for name, label in labels.items()})
        scoped = {name: computer.brain("receiver", "status", "-w", name) for name in windows}
        scene.check(
            "receiver_commands_agree",
            len(listed) == len(owners)
            and rows == {name: (owner.tui_id, tuis[name]["receiver"]) for name, owner in owners.items()}
            and server.code == 0 and shown.keys() == owners.keys()
            and all(
                result.code == 0 and receiver_rows(result.out, owners[name], labels[name])
                for name, result in scoped.items()
            ),
            "both status commands name the owner and activity of each workspace",
        )
    finally:
        held.set()
    scene.wait("the answer", lambda: scene.answers(word) == 1, 120.0)
    scene.wait("two idle receivers again", lambda: both("idle"))
    scene.check("idle_again", scene.answers(word) == 1, "one answer")
    for window in windows.values():
        window.quit()


HANDLERS = {
    "O01": lambda run, key: play_case(run, key, every_role, settings=with_a_skill),
    "O02": lambda run, key: play_case(run, key, idle_receiver, names=("brain",), receivers=True),
    "O03": lambda run, key: play_case(run, key, busy_and_idle, receivers=True),
}
