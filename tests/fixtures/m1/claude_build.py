"""Which Claude builds Brain supports, and a stand-in for one that is too old."""
from __future__ import annotations

import pathlib
import re
import subprocess

# The same minimum as `MINIMUM_VERSION` in `src/agent/claude/probe.rs`.
MINIMUM = (2, 1, 345)
TOO_OLD = "2.1.344"

_RECORD = re.compile(r"([0-9]+)\.([0-9]+)\.([0-9]+) \(Claude Code\)")


def _build(version: object) -> tuple[int, ...] | None:
    found = _RECORD.fullmatch(version) if isinstance(version, str) else None
    return tuple(int(part) for part in found.groups()) if found else None


def is_supported(version: object) -> bool:
    """One official version record at or above the minimum."""
    build = _build(version)
    return build is not None and build >= MINIMUM


def is_too_old(version: object) -> bool:
    """One official version record below the minimum."""
    build = _build(version)
    return build is not None and build < MINIMUM


def write_too_old_claude(directory: pathlib.Path) -> pathlib.Path:
    """Compile a `claude` that only reports a build Brain must refuse.

    It is compiled because Brain does not run a script as an agent command, and
    refusing the script would hide whether the version was refused.
    """
    directory.mkdir(parents=True, exist_ok=True)
    source = directory / "claude.c"
    source.write_text(
        f'#include <stdio.h>\nint main(void) {{ puts("{TOO_OLD} (Claude Code)"); return 0; }}\n',
        encoding="utf-8",
    )
    command = directory / "claude"
    subprocess.run(["cc", "-O2", "-Wall", "-Wextra", str(source), "-o", str(command)], check=True)
    # macOS inspects a new program the first time it runs. Pay for that here,
    # not inside Brain's bounded version check.
    subprocess.run([str(command)], stdout=subprocess.DEVNULL, check=True)
    return command
