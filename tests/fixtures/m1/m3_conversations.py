"""O04 to O06: one conversation, two places that want it."""
from __future__ import annotations

import sqlite3
import time

from m2_common import ALT_1, ALT_2, ALT_L, CTRL_N, CTRL_X, DOWN_ARROW
from m3_computer import started_at
from m3_live_state import bindings, live_guard, running_tabs
from m3_looking import conversation_file
from m3_scene import Scene, play_case
from m3_window import Stuck, Window
from receiver_e2e import find_verified_ready_launch_ids

REFUSED = "This conversation is already open in brain, tab Brain."
CODEX_REFUSED = "This conversation is open in another app"


def two_workspaces(scene: Scene) -> None:
    computer = scene.computer
    brain, shared = scene.open_saved("brain")
    word = scene.model.matched_nonce_order()[0]
    brain.quit()
    family, own = scene.open_saved("family")
    family.quit()
    adopt(scene, own, shared)

    brain = computer.open("brain")
    first = running_tabs(scene, brain, "brain", {"main": shared})["main"]
    scene.check("first_opens", True, "exact Main binding and live guard in brain")
    family_id = computer.workspaces["family"].id
    ready = find_verified_ready_launch_ids(computer.home, family_id, scene.frontend)
    family = computer.open("family")
    family.wait_text(REFUSED)
    scene.check(
        "second_refused",
        running_tabs(scene, brain, "brain", {"main": shared})["main"] == first
        and bindings(scene, "family") == []
        and find_verified_ready_launch_ids(computer.home, family_id, scene.frontend) == ready,
        "family says where it is open and started no agent",
    )
    brain.quit()
    family.command("Retry failed session")
    running_tabs(scene, family, "family", {"main": shared})
    if scene.frontend == "codex":
        use_current_directory(family)
    later = scene.ask(family)
    scene.check(
        "second_opens_later", word in scene.model.request_for(later) and not computer.owners("brain"),
        "family owns the exact conversation and carries the first turn; brain released it",
    )
    family.quit()


def codex_resume_choice(panel: str) -> str | None:
    """Reject trust prompts, persistent preferences and ambiguous highlights."""
    if "Working directory · resume" not in panel or "trust" in panel.casefold():
        return None
    selected = [line.strip() for line in panel.splitlines() if line.lstrip().startswith("› ")]
    if len(selected) == 1:
        if selected[0].startswith("› 1. Use session directory ("):
            return "session"
        if selected[0].startswith("› 2. Use current directory ("):
            return "current"
    return None


def use_current_directory(window: Window) -> None:
    # Codex shares a single rollout across roots. Its default would leave the
    # workspace whose hooks Brain checked, before the composer receives input.
    def choice() -> str | None:
        return codex_resume_choice(window.panel() or "")

    window.send(ALT_L)
    if window.wait("Codex's resume directory choice", choice) == "session":
        window.send(DOWN_ARROW)
        window.wait("the one-time current directory option", lambda: choice() == "current")
    window.send(b"\r")

    def resumed() -> bool:
        panel = window.panel() or ""
        if "trust" in panel.casefold():
            raise Stuck("unexpected Codex trust prompt on resume")
        return "Working directory · resume" not in panel and (
            "OpenAI Codex" in panel or "for shortcuts" in panel
        )

    window.wait("the resumed Codex composer", resumed)


def adopt(scene: Scene, own: str, shared: str) -> None:
    """Make `family` save the conversation of `brain`, as a copied workspace would."""
    computer = scene.computer
    brain, family = (computer.workspaces[name] for name in ("brain", "family"))
    kept, replaced = (conversation_file(computer.home, native_id) for native_id in (shared, own))
    assert kept is not None and replaced is not None
    copy = replaced.with_name(kept.name)
    # Codex groups rollouts by date, so a different folder can mean midnight.
    if scene.frontend != "codex" and copy != kept:
        text = kept.read_text(encoding="utf-8")
        copy.write_text(text.replace(str(brain.root), str(family.root)), encoding="utf-8")
    connection = sqlite3.connect(family.state_db)
    with connection:
        for table in ("brain_sessions", "manual_sessions"):
            connection.execute(
                f"UPDATE {table} SET agent_session_id = ? WHERE agent_session_id = ?", (shared, own)
            )
    connection.close()


def switching(scene: Scene) -> None:
    computer = scene.computer
    window, first = scene.open_saved("brain")
    first_word = scene.model.matched_nonce_order()[0]
    second = scene.add_tab(window, "brain")
    second_word = scene.model.matched_nonce_order()[1]
    before = running_tabs(scene, window, "brain", {"main": first, "additional": second})
    saved = computer.saved("brain")

    resume(window, first, first_word)
    codex = scene.frontend == "codex"
    # Codex itself refuses while another process writes the conversation, and
    # it tells nobody about a switch before the next prompt.
    window.wait_text(CODEX_REFUSED if codex else REFUSED)
    expected = {first, second} if codex else {first}

    def settled() -> bool:
        return {found["native_id"] for found in computer.owners()} == expected

    window.wait("the second agent to be settled", settled)
    active = running_tabs(scene, window, "brain", {"main": first, **({"additional": second} if codex else {})})
    stopped = codex or not started_at(before["additional"]["agent_pid"])
    scene.check(
        "switch_refused", computer.saved("brain") == saved and active["main"] == before["main"]
        and stopped and (not codex or active["additional"] == before["additional"]),
        "owner unchanged, exact saved tabs kept; refused agent stopped or Codex itself refused",
    )

    window.send(ALT_1)
    later = scene.ask(window)
    scene.check(
        "first_keeps_its_turns",
        running_tabs(scene, window, "brain", {"main": first, **({"additional": second} if codex else {})})["main"]
        == before["main"] and first_word in scene.model.request_for(later)
        and second_word not in scene.model.request_for(later),
        "same agent, same history",
    )

    if codex:
        # With Main closed, Codex would switch. Main still keeps its conversation.
        window.send(CTRL_X)
        window.wait_text(CODEX_REFUSED)
        window.send(b"r")
        window.wait("the switch", lambda: CODEX_REFUSED not in window.text())
        ask_and_be_refused(window, "Answer nothing")
    else:
        window.send(ALT_2)
        window.wait_text(REFUSED)
    window.wait("the refused agent to end", lambda: not started_at(before["additional"]["agent_pid"]))
    if codex:
        reserved = bindings(scene, "brain")
        assert len(reserved) == 1 and reserved[0]["role"] == "main", (
            "previous_reopened: expected only Main after the refused switch"
        )
        assert reserved[0]["native_id"] == first and reserved[0]["claim_id"] == first, (
            "previous_reopened: Main lost its original conversation or claim"
        )
        assert reserved[0]["state"] == "reserved" and reserved[0]["tui_id"] == before["main"]["tui_id"], (
            "previous_reopened: Main is no longer reserved by the original TUI"
        )
    else:
        assert running_tabs(scene, window, "brain", {"main": first})["main"] == before["main"]
    assert computer.saved("brain") == saved
    window.send(b"\r")
    reopened = scene.owned(window, "brain", second)
    later = scene.ask(window)
    carried = scene.model.request_for(later)
    scene.check(
        "previous_reopened",
        second_word in carried and first_word not in carried
        and reopened["launch"] != before["additional"]["launch"] and live_guard(scene, reopened)
        and computer.saved("brain") == saved,
        "the second tab is back in its own conversation",
    )
    window.quit()


def ask_and_be_refused(window: Window, prompt: str, *, seconds: float = 30.0) -> None:
    """Type the prompt that makes a switched Codex tell Brain, and wait for the refusal."""
    window.send(prompt.encode())

    def pending() -> bool:
        return window.composer_holds(prompt)

    window.wait("the prompt in the composer", pending)
    # Once the tab has stopped, another Enter would reopen it.
    window.submit(
        f"{(REFUSED,)!r} on the screen",
        lambda: REFUSED in window.text(),
        deadline=time.monotonic() + seconds,
        pending=pending,
    )


def resume(window: Window, native_id: str, word: str) -> None:
    """What a person types to switch the agent of the selected tab."""
    if window.frontend == "claude":
        window.send(f"/resume {native_id}".encode())
        window.wait_text(native_id)
        window.send(b"\r")
        return
    window.send(b"/resume")
    window.wait_text("/resume")
    window.send(b"\r")
    window.wait_text("Resume a previous session" if window.frontend == "codex" else "Resume Session")
    window.send(word.encode())
    # Once in the search field and once in the list.
    window.wait("the conversation in the list", lambda: window.text().count(word) >= 2)
    window.send(b"\r")


def new_conversation(scene: Scene) -> None:
    computer = scene.computer
    window, main = scene.open_saved("brain")
    before = scene.add_tab(window, "brain")
    saved = computer.saved("brain")
    old = running_tabs(scene, window, "brain", {"main": main, "additional": before})
    window.send(CTRL_N)
    if scene.frontend == "codex":
        window.wait_text("/new")  # Brain types it, and the person confirms it.
        window.send(b"\r")
    scene.ask(window)

    def rotated() -> str:
        tabs = [tab["native_id"] for tab in computer.saved("brain")]
        return tabs[1] if tabs[0] == main and tabs[1] != before else ""

    after = window.wait("the new conversation to be saved", rotated)

    def claimed() -> bool:
        return {owner["native_id"] for owner in computer.owners()} == {main, after}

    window.wait("the claims to follow", claimed)
    current = running_tabs(scene, window, "brain", {"main": main, "additional": after})
    expected_saved = [saved[0], saved[1] | {"native_id": after}]
    scene.check(
        "only_that_tab_changed", current["main"] == old["main"]
        and computer.saved("brain") == expected_saved,
        "Main binding and process unchanged; only Additional rotated and its old claim is free",
    )
    window.quit()
    window = computer.open("brain")
    resumed = running_tabs(scene, window, "brain", {"main": main, "additional": after})
    scene.check(
        "restart_keeps_both", computer.saved("brain") == expected_saved
        and all(resumed[role]["tui_id"] != current[role]["tui_id"] for role in resumed),
        "both exact saved tabs and claims returned under the restarted TUI",
    )
    window.quit()


HANDLERS = {
    "O04": lambda run, key: play_case(run, key, two_workspaces),
    "O05": lambda run, key: play_case(run, key, switching, names=("brain",)),
    "O06": lambda run, key: play_case(run, key, new_conversation, names=("brain",)),
}
