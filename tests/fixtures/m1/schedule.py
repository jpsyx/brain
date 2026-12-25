"""Runs live matrix cases: bounded batches, progress lines, and flake reruns.

A case that drives a real terminal, a real agent and a real clock fails now and
then on a busy machine. Rerunning a whole matrix for one such case costs up to
an hour and fails on a different case next time, so only that case is rerun,
alone, and it must pass `RERUNS` times in a row. The row keeps the first
failure, so a flake is never silent. More than `RERUN_LIMIT` failures are not
bad luck: they are reported as they are.
"""
from __future__ import annotations

import concurrent.futures
import dataclasses
import re
import sys
import time
from typing import Any, Callable, Sequence

RERUNS = 3
RERUN_LIMIT = 5
# The validators refuse a row that holds one anywhere but in its executables.
_HOME_PATH = re.compile(r"/(?:Users|home)/[^/\s'\"]*")

Record = dict[str, Any]


@dataclasses.dataclass(frozen=True)
class Batch:
    """Cases that run at most `workers` at a time, before the next batch."""

    keys: tuple[str, ...]
    workers: int


def report_to_stderr(line: str) -> None:
    print(line, file=sys.stderr, flush=True)


def run_cases(
    batches: Sequence[Batch],
    run_one: Callable[[str], Record],
    *,
    report: Callable[[str], None] = report_to_stderr,
) -> dict[str, Record]:
    """Run every case, reporting each as it finishes, then settle the failures."""
    total = sum(len(batch.keys) for batch in batches)
    results: dict[str, Record] = {}
    for batch in batches:
        if not batch.keys:
            continue
        with concurrent.futures.ThreadPoolExecutor(max_workers=batch.workers) as executor:
            running = [executor.submit(_run_guarded, run_one, key) for key in batch.keys]
            try:
                for done in concurrent.futures.as_completed(running):
                    key, record, seconds = done.result()
                    results[key] = record
                    report(f"[{len(results)}/{total}] {_outcome(record, key, seconds)}")
            finally:
                # Leaving the pool waits for every queued case, even on Ctrl+C.
                executor.shutdown(cancel_futures=True)
    failed = [key for batch in batches for key in batch.keys if not _passed(results[key])]
    if len(failed) > RERUN_LIMIT:
        report(f"{len(failed)} cases failed, over the limit of {RERUN_LIMIT}: not rerunning them")
        return results
    for key in failed:
        results[key] = _rerun(key, results[key], run_one, report)
    for line in describe_flakes(list(results.values())):
        report(line)
    return results


def check_flake_record(row: Record, case_key: str) -> list[str]:
    """Violations in a row's `flaked` field, which most rows do not have."""
    if "flaked" not in row:
        return []
    flaked = row["flaked"]
    if isinstance(flaked, dict):
        reason = flaked.get("first_reason")
        passes = flaked.get("consecutive_passes")
        if (
            isinstance(reason, str)
            and reason.strip()
            and isinstance(passes, int)
            and not isinstance(passes, bool)
            and passes >= RERUNS
        ):
            return []
    return [f"{case_key}: flaked needs a first_reason and {RERUNS} consecutive passes ({flaked!r})"]


def describe_flakes(rows: Sequence[Record]) -> list[str]:
    """One line for each case that failed first and then passed alone."""
    return [
        f"{row.get('case_key')} flaked ({row['flaked']['first_reason']}), "
        f"then passed {row['flaked']['consecutive_passes']} times alone"
        for row in rows
        if "flaked" in row
    ]


def _rerun(
    key: str,
    failure: Record,
    run_one: Callable[[str], Record],
    report: Callable[[str], None],
) -> Record:
    first_reason = _HOME_PATH.sub("~", _reason(failure))
    report(f"rerunning {key} alone")
    record = failure
    for attempt in range(1, RERUNS + 1):
        _, record, seconds = _run_guarded(run_one, key)
        report(f"[rerun {attempt}/{RERUNS}] {_outcome(record, key, seconds)}")
        if not _passed(record):
            return record
    return {**record, "flaked": {"first_reason": first_reason, "consecutive_passes": RERUNS}}


def _run_guarded(run_one: Callable[[str], Record], key: str) -> tuple[str, Record, float]:
    """Run one case. A crash fails that case, not the hour of work around it."""
    started = time.monotonic()
    try:
        record = run_one(key)
    except Exception as exc:  # noqa: BLE001
        record = {
            "case_id": key,
            "case_key": key,
            "passed": False,
            "reason": f"handler_error:{type(exc).__name__}:{exc}",
        }
    return key, record, time.monotonic() - started


def _passed(record: Record) -> bool:
    return record.get("passed") is True


def _reason(failure: Record) -> str:
    return str(failure.get("reason") or "no reason recorded")


def _outcome(record: Record, key: str, seconds: float) -> str:
    if _passed(record):
        return f"PASS {key} {seconds:.1f} s"
    return f"FAIL {key} {seconds:.1f} s: {_reason(record)}"
