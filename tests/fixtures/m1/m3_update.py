"""O12: 0.124.0 and this Brain on one computer, there and back."""
from __future__ import annotations

import hashlib

from m3_computer import Computer
from m3_crashes import killed_while_starting
from m3_live_state import running_tabs
from m3_scene import Scene, play_case

WORKSPACE_HOOKS = (
    ".brain/hooks/agent_session_start_hook.py",
    ".brain/hooks/agent_session_stop_hook.py",
    ".brain/hooks/receiver_observation_bridge.py",
    ".brain/hooks/pi_brain_extension.ts",
    ".claude/brain-hooks/agent_session_start_hook.py",
    ".claude/brain-hooks/agent_turn_complete_hook.py",
    ".claude/brain-hooks/claude_session_start_hook.py",
    ".claude/brain-hooks/claude_stop_hook.py",
    ".claude/settings.json",
    ".codex/hooks.json",
)
WAITS_FOR_OLDER_TUIS = 75


def there_and_back(scene: Scene) -> None:
    computer, older = scene.computer, scene.run.older_brain
    computer.settle(program=older)
    window, native_id = scene.open_saved("brain", program=older)
    word = scene.model.matched_nonce_order()[0]
    hooks = installed_hooks(computer)
    assert hooks, "0.124.0 installed no hook"
    folders = computer.ownership_folders()

    waiting = computer.brain("workspace", "list")
    scene.check(
        "update_waits",
        waiting.code == WAITS_FOR_OLDER_TUIS and "brain" in waiting.err and not any(folder.exists() for folder in folders),
        f"exit {waiting.code} while the older TUI is open",
    )
    window.quit()
    computer.settle()
    updated = folders[0].is_dir() and installed_hooks(computer) != hooks
    window = computer.open("brain")
    running_tabs(scene, window, "brain", {"main": native_id})
    later = scene.ask(window)
    scene.check(
        "update_settles", updated and word in scene.model.request_for(later), "the older conversation resumes"
    )
    window.quit()

    killed_while_starting(scene, native_id)
    scene.wait("the server to end", lambda: computer.port() is None)
    down = ("__migrate", "--from-version", version(computer), "--to-version", "0.124.0")
    protected = computer.owners()
    current_hooks = installed_hooks(computer)
    refused = computer.brain(*down)
    scene.check(
        "downgrade_refused",
        refused.code != 0 and "restart this computer" in refused.err.lower()
        and f"brain server release {scene.frontend} {native_id}" in refused.err
        and all(folder.is_dir() for folder in folders)
        and computer.owners() == protected and installed_hooks(computer) == current_hooks,
        f"exit {refused.code} with a protected conversation",
    )
    computer.restart()
    restored = computer.brain(*down)
    clean = restored.code == 0 and not any(folder.exists() for folder in folders)
    clean = clean and installed_hooks(computer) == hooks
    window = computer.open("brain", program=older)
    later = scene.ask(window)
    scene.check(
        "downgrade_restores", clean and word in scene.model.request_for(later), "0.124.0 has its hooks and conversation"
    )
    window.quit()


def version(computer: Computer) -> str:
    return computer.brain("--version").out.split()[-1]


def installed_hooks(computer: Computer) -> dict[str, str]:
    """Hash the persistent bridges, forwarding scripts and settings across launches."""
    paths = (workspace.root / relative for workspace in computer.workspaces.values() for relative in WORKSPACE_HOOKS)
    return {str(path): hashlib.sha256(path.read_bytes()).hexdigest() for path in paths}


HANDLERS = {"O12": lambda run, key: play_case(run, key, there_and_back, names=("brain",), settled=False)}
