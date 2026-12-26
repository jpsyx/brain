"""Which Claude and Codex builds Brain supports, and stand-ins for ones that are too old."""
from __future__ import annotations

import pathlib
import re
import subprocess
from dataclasses import dataclass


@dataclass(frozen=True)
class AgentBuild:
    """One agent's version rule, as `src/agent/<command>/probe.rs` enforces it."""

    command: str
    minimum: str
    too_old: str
    template: str

    def record(self, version: str) -> str:
        """The official `--version` line for a build."""
        return self.template.format(version)

    def version_of(self, record: object) -> str | None:
        """The build in one official version record, or None for anything else."""
        number = r"(?:0|[1-9][0-9]*)"
        pattern = re.escape(self.template).replace(r"\{\}", rf"({number}\.{number}\.{number})")
        found = re.fullmatch(pattern, record) if isinstance(record, str) else None
        return found.group(1) if found else None

    def is_supported(self, record: object) -> bool:
        """One official version record at or above the minimum."""
        version = self.version_of(record)
        return version is not None and _parts(version) >= _parts(self.minimum)

    def is_too_old(self, record: object) -> bool:
        """One official version record below the minimum."""
        version = self.version_of(record)
        return version is not None and _parts(version) < _parts(self.minimum)

    def refuses_too_old(self, text: str) -> bool:
        """Whether Brain said that the stand-in is too old and which build it needs."""
        return f"version {self.too_old} is too old" in text and f"{self.minimum} or later" in text

    def write_too_old(self, directory: pathlib.Path) -> pathlib.Path:
        """Compile a command that only reports a build Brain must refuse.

        It is compiled because Brain does not run a script as an agent command, and
        refusing the script would hide whether the version was refused.
        """
        directory.mkdir(parents=True, exist_ok=True)
        source = directory / f"{self.command}.c"
        source.write_text(
            f'#include <stdio.h>\nint main(void) {{ puts("{self.record(self.too_old)}"); return 0; }}\n',
            encoding="utf-8",
        )
        command = directory / self.command
        subprocess.run(["cc", "-O2", "-Wall", "-Wextra", str(source), "-o", str(command)], check=True)
        # macOS inspects a new program the first time it runs. Pay for that here,
        # not inside Brain's bounded version check.
        subprocess.run([str(command)], stdout=subprocess.DEVNULL, check=True)
        return command


def _parts(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.split("."))


CLAUDE = AgentBuild("claude", "2.1.345", "2.1.344", "{} (Claude Code)")
CODEX = AgentBuild("codex", "0.178.0", "0.177.0", "codex-cli {}")
