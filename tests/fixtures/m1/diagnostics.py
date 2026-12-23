"""Content-free launch diagnostics for failed rows.

A case's HOME is disposable, so its logs vanish with it. This keeps only fixed
vocabulary and counts: never free text, paths, prompts or error messages.
"""
from __future__ import annotations

import collections
import re

_HOOK_RE = re.compile(r" hook event=([A-Za-z0-9_-]+) reason=([A-Za-z0-9_-]+) frontend=")
_READINESS_RE = re.compile(r"launch readiness failed .*category=([A-Za-z]+)")
_RESTORE_RE = re.compile(r"manual session restore complete restored=(\d+) failed=(\d+)")


def launch_diagnostics(logs: str) -> str:
    """Summarize hook reasons and Brain launch outcomes as `hook[..];brain[..]`."""
    hooks = collections.Counter(f"{event}:{reason}" for event, reason in _HOOK_RE.findall(logs))
    brain = [
        f"launch_ok={logs.count('manual session launch ok')}",
        f"launch_failed={logs.count('manual session launch failed')}",
        f"pending_failed={logs.count('pending launch failed')}",
    ]
    readiness = collections.Counter(_READINESS_RE.findall(logs))
    brain += [f"readiness_failed:{category}={n}" for category, n in sorted(readiness.items())]
    restores = collections.Counter(_RESTORE_RE.findall(logs))
    brain += [f"restore:{ok}/{bad}={n}" for (ok, bad), n in sorted(restores.items())]
    hook = "|".join(f"{key}={n}" for key, n in sorted(hooks.items()))
    return f"hook[{hook}];brain[{'|'.join(brain)}]"
