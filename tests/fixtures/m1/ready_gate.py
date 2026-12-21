"""Bounded synchronization gates for deterministic lifecycle, child-sampling, and cancellation evidence."""
from __future__ import annotations

import os
import threading
from collections.abc import Collection, Sequence
from typing import Any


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


def filter_sampled_frontend_children(
    children: Sequence[tuple[int, int, str]],
    *,
    exclude_pids: Collection[int] = (),
    exclude_launcher_comms: Collection[str] = (),
) -> tuple[tuple[int, int, str], ...]:
    """Filter real OS-sampled `(pid, ppid, comm)` tuples to valid non-excluded descendants."""
    excluded_ids = set(exclude_pids)
    excluded_comms = {c.strip().lower() for c in exclude_launcher_comms if c and c.strip()}
    valid: list[tuple[int, int, str]] = []
    for entry in children:
        if not isinstance(entry, (tuple, list)) or len(entry) != 3:
            continue
        pid, ppid, comm = entry
        if (
            not isinstance(pid, int)
            or isinstance(pid, bool)
            or pid <= 0
            or not isinstance(ppid, int)
            or isinstance(ppid, bool)
            or ppid <= 0
            or pid == ppid
            or pid in excluded_ids
            or not isinstance(comm, str)
            or not comm.strip()
        ):
            continue
        base = os.path.basename(comm.strip()).lower()
        if excluded_comms and base in excluded_comms:
            continue
        valid.append((pid, ppid, comm))
    return tuple(valid)


def attempt_observation_ready(
    *,
    verified_ready_ids: Collection[str],
    observed_children: Sequence[tuple[int, int, str]],
    accepted_since: float | None,
    now: float,
    min_ready_count: int = 1,
    exclude_child_pids: Collection[int] = (),
    exclude_launcher_comms: Collection[str] = (),
    timeout_s: float = 5.0,
) -> tuple[float | None, str]:
    """Wait (bounded) until real readiness and real descendant sampling both succeed before interrupting."""
    started = now if accepted_since is None else accepted_since
    sampled = filter_sampled_frontend_children(
        observed_children,
        exclude_pids=exclude_child_pids,
        exclude_launcher_comms=exclude_launcher_comms,
    )
    if len(verified_ready_ids) >= min_ready_count and len(sampled) >= 1:
        return started, "observed"
    if (now - started) >= timeout_s:
        return started, "timed_out"
    return started, "pending"


def advance_turn_observation_hold(
    *,
    gate: threading.Event,
    held_seen: bool,
    verified_ready_ids: Collection[str],
    observed_children: Sequence[tuple[int, int, str]],
    held_since: float | None,
    now: float,
    min_ready_count: int = 1,
    exclude_child_pids: Collection[int] = (),
    exclude_launcher_comms: Collection[str] = (),
    timeout_s: float = 5.0,
) -> tuple[float | None, str]:
    """Hold a loopback model turn until real readiness + real descendant child are sampled (bounded)."""
    if gate.is_set():
        return held_since, "released"
    if not held_seen:
        return held_since, "waiting"
    started, state = attempt_observation_ready(
        verified_ready_ids=verified_ready_ids,
        observed_children=observed_children,
        accepted_since=held_since,
        now=now,
        min_ready_count=min_ready_count,
        exclude_child_pids=exclude_child_pids,
        exclude_launcher_comms=exclude_launcher_comms,
        timeout_s=timeout_s,
    )
    if state in ("observed", "timed_out"):
        gate.set()
    return started, state


def _matches_target_job(
    row: dict[str, Any],
    *,
    prior_job_ids: set[str],
    target_job_id: str | None,
) -> bool:
    jid = row.get("job_id")
    if not isinstance(jid, str) or not jid:
        return False
    if target_job_id is not None:
        return jid == target_job_id
    return jid not in prior_job_ids


def advance_cancel_hold(
    *,
    gate: threading.Event,
    cancel_sent_at: float | None,
    now: float,
    deliveries: Sequence[dict[str, Any]],
    prior_job_ids: Collection[str] = (),
    target_job_id: str | None = None,
    unexpected_answer_count: int = 0,
    hold_timeout_s: float = 10.0,
) -> str:
    """Hold a canceled turn's model gate until SQLite evidences promoted durable cancellation (bounded).

    Checks for an unexpected `final-answer` or provider answer first so a real product defect
    is surfaced immediately (`answer_won`) instead of masked. Waits until the target job's
    `unavailable-notice` leaves `cleanup-gated` (confirming local child shutdown + cleanup)
    before releasing `gate`, with a bounded `hold_timeout_s` so stalled cancel/cleanup fails
    loudly (`timed_out`) while still releasing `gate`.
    """
    prior = {str(j) for j in prior_job_ids if j}
    target_rows = [
        d
        for d in deliveries
        if isinstance(d, dict)
        and _matches_target_job(d, prior_job_ids=prior, target_job_id=target_job_id)
    ]
    if unexpected_answer_count > 0 or any(
        d.get("response_kind") == "final-answer" for d in target_rows
    ):
        gate.set()
        return "answer_won"
    if any(
        d.get("response_kind") == "unavailable-notice"
        and str(d.get("state") or "") not in ("", "cleanup-gated")
        for d in target_rows
    ):
        gate.set()
        return "canceled"
    if cancel_sent_at is not None and (now - cancel_sent_at) >= hold_timeout_s:
        gate.set()
        return "timed_out"
    return "pending"
