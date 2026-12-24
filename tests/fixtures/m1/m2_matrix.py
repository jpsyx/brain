"""M2 public PTY matrix dispatcher: fails closed on missing row handlers."""
from __future__ import annotations

import concurrent.futures
import hashlib
import json
import os
import pathlib
import subprocess
import time
from typing import Any, Callable, Sequence

if __package__:
    from .m2_cases import AXES, expected_m2_keys
    from .terminal import reset_last_observed_child_pid
else:
    from m2_cases import AXES, expected_m2_keys
    from terminal import reset_last_observed_child_pid

Handler = Callable[[str, pathlib.Path, pathlib.Path, str, str], dict[str, Any]]
_HANDLERS: dict[str, Handler] = {}


def register_row_handler(row_id: str, handler: Handler) -> None:
    _HANDLERS[row_id] = handler


def git_head_revision(repo_root: pathlib.Path) -> str:
    proc = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        cwd=repo_root,
        capture_output=True,
        text=True,
        check=True,
    )
    return proc.stdout.strip()


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65_536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _is_slow_lease_case(case_key: str) -> bool:
    row_id = case_key.split(":", 1)[0]
    if row_id in ("P13", "P14"):
        return True
    if row_id == "P15" and case_key.endswith("-recovery"):
        return True
    return False


def _run_one_case(
    case_key: str,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    revision: str,
    binary_sha: str,
) -> dict[str, Any]:
    reset_last_observed_child_pid()
    row_id = case_key.split(":", 1)[0]
    handler = _HANDLERS.get(row_id)
    started = time.monotonic()
    if handler is None:
        return {
            "case_key": case_key,
            "revision": revision,
            "binary_sha256": binary_sha,
            "elapsed_seconds": round(time.monotonic() - started, 4),
            "phases": [],
            "observed_execs": [],
            "measured_session_exec_count": 0,
            "passed": False,
            "reason": f"missing_handler:{row_id}",
        }
    try:
        return handler(case_key, brain_bin, supported_dir, revision, binary_sha)
    except Exception as exc:  # noqa: BLE001
        return {
            "case_key": case_key,
            "revision": revision,
            "binary_sha256": binary_sha,
            "elapsed_seconds": round(time.monotonic() - started, 4),
            "phases": [],
            "observed_execs": [],
            "measured_session_exec_count": 0,
            "passed": False,
            "reason": f"handler_error:{type(exc).__name__}:{exc}",
        }


def run_m2_matrix(
    *,
    brain_bin: pathlib.Path,
    supported_dir: pathlib.Path,
    results_path: pathlib.Path,
    row: str | None = None,
    cases: Sequence[str] | None = None,
    repo_root: pathlib.Path | None = None,
) -> tuple[int, int]:
    """Execute selected M2 cases, row, or full 115-key matrix, writing exclusive JSONL."""
    if results_path.exists():
        raise FileExistsError(f"results file already exists: {results_path}")
    if not brain_bin.is_file():
        raise FileNotFoundError(f"brain binary missing: {brain_bin}")
    if not supported_dir.is_dir():
        raise FileNotFoundError(f"supported-dir missing: {supported_dir}")

    root = repo_root or pathlib.Path(__file__).resolve().parents[3]
    revision = git_head_revision(root)
    binary_sha = sha256_file(brain_bin)

    all_keys = set(expected_m2_keys())
    if cases:
        keys = [c.strip() for c in cases if c.strip()]
        invalid = [c for c in keys if c not in all_keys]
        if invalid:
            raise ValueError(f"unknown M2 case_key(s): {invalid}")
    elif row is not None:
        if row not in AXES:
            raise ValueError(f"unknown M2 row: {row!r}")
        keys = expected_m2_keys([row])
    else:
        keys = expected_m2_keys()

    results_by_key: dict[str, dict[str, Any]] = {}
    fast_keys = [k for k in keys if not _is_slow_lease_case(k)]
    slow_keys = [k for k in keys if _is_slow_lease_case(k)]

    for case_key in fast_keys:
        results_by_key[case_key] = _run_one_case(
            case_key, brain_bin, supported_dir, revision, binary_sha
        )

    if slow_keys:
        max_workers = min(4, len(slow_keys))
        with concurrent.futures.ThreadPoolExecutor(max_workers=max_workers) as executor:
            futures = {
                executor.submit(
                    _run_one_case, ck, brain_bin, supported_dir, revision, binary_sha
                ): ck
                for ck in slow_keys
            }
            for fut in concurrent.futures.as_completed(futures):
                ck = futures[fut]
                results_by_key[ck] = fut.result()

    results_path.parent.mkdir(parents=True, exist_ok=True)
    passed = 0
    failed = 0
    fd = os.open(str(results_path), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as out:
        for case_key in keys:
            record = results_by_key[case_key]
            if record.get("passed") is True:
                passed += 1
            else:
                failed += 1
            out.write(json.dumps(record, sort_keys=True) + "\n")
            out.flush()
    return (passed, failed)
