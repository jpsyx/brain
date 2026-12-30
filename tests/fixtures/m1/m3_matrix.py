"""Runs the live-ownership cases and writes one line for each."""
from __future__ import annotations

import importlib
import json
import os
import pathlib
from typing import Any, Callable, Sequence

from lease_build import Builds
from m2_matrix import git_head_revision
from m3_cases import AXES, expected_m3_keys
from m3_scene import Run
from schedule import Batch, run_cases

Handler = Callable[[Run, str], dict[str, Any]]
# Each case opens up to three TUIs, so two at a time is enough for one computer.
WORKERS = 2
CASE_MODULES = ("m3_looking", "m3_conversations", "m3_crashes", "m3_windows", "m3_update")


def handlers() -> dict[str, Handler]:
    found: dict[str, Handler] = {}
    for module in CASE_MODULES:
        found |= importlib.import_module(module).HANDLERS
    return found


def select_keys(row: str | None, cases: Sequence[str] | None) -> list[str]:
    known = expected_m3_keys()
    if cases:
        unknown = [key for key in cases if key not in known]
        if unknown:
            raise ValueError(f"unknown M3 case(s): {unknown}")
        return list(cases)
    if row is not None and row not in AXES:
        raise ValueError(f"unknown M3 row: {row}")
    return expected_m3_keys(None if row is None else [row])


def run_m3_matrix(
    *,
    brain: pathlib.Path,
    older_brain: pathlib.Path,
    supported_dir: pathlib.Path,
    results: pathlib.Path,
    repo_root: pathlib.Path,
    row: str | None = None,
    cases: Sequence[str] | None = None,
) -> tuple[int, int]:
    """Returns how many cases passed and failed."""
    keys = select_keys(row, cases)
    if results.exists():
        raise FileExistsError(f"results file already exists: {results}")
    if not supported_dir.is_dir():
        raise FileNotFoundError(f"supported-dir missing: {supported_dir}")
    build = Builds.verified(brain, None).shipped
    run = Run(brain, older_brain, supported_dir, git_head_revision(repo_root), build.sha256)
    known = handlers()
    records = run_cases([Batch(tuple(keys), WORKERS)], lambda key: known[key.split(":")[0]](run, key))
    results.parent.mkdir(parents=True, exist_ok=True)
    descriptor = os.open(results, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, "w", encoding="utf-8") as out:
        for key in keys:
            record = {**records[key], "revision": run.revision, "binary_sha256": run.sha256}
            out.write(json.dumps(record, sort_keys=True) + "\n")
    passed = sum(record.get("passed") is True for record in records.values())
    return passed, len(keys) - passed
