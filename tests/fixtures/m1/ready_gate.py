"""Bounded model-turn hold helper for deterministic lifecycle/ready observation."""
from __future__ import annotations

import threading
from collections.abc import Collection


def advance_ready_hold(
    *,
    gate: threading.Event,
    held_seen: bool,
    verified_ids: Collection[str],
    held_since: float | None,
    now: float,
    timeout_s: float = 4.0,
) -> float | None:
    """Hold a loopback model turn until a real `lifecycle/ready` marker is verified (or timeout)."""
    if gate.is_set() or not held_seen:
        return held_since
    started = now if held_since is None else held_since
    if verified_ids or (now - started) >= timeout_s:
        gate.set()
    return started
