"""Which Claude and Codex builds the live runs accept, and the stand-ins for ones that are too old."""
from __future__ import annotations

import pathlib
import re
import subprocess
import tempfile
import unittest

if __package__:
    from .agent_build import CLAUDE, CODEX
else:
    from agent_build import CLAUDE, CODEX

REPO = pathlib.Path(__file__).resolve().parents[3]


class AgentBuildTests(unittest.TestCase):
    def test_each_minimum_is_the_one_brain_enforces(self) -> None:
        for build in (CLAUDE, CODEX):
            source = (REPO / f"src/agent/{build.command}/probe.rs").read_text(encoding="utf-8")
            found = re.search(r"const MINIMUM_VERSION: \(u64, u64, u64\) = \((\d+), (\d+), (\d+)\);", source)
            assert found is not None, build.command
            self.assertEqual(build.minimum, ".".join(found.groups()), build.command)

    def test_the_minimum_and_newer_builds_are_supported(self) -> None:
        for build, versions in (
            (CLAUDE, ("2.1.345", "2.1.358", "2.2.0", "3.0.0")),
            (CODEX, ("0.178.0", "0.178.1", "0.180.0", "1.0.0")),
        ):
            for version in versions:
                self.assertTrue(build.is_supported(build.record(version)), version)
                self.assertFalse(build.is_too_old(build.record(version)), version)

    def test_older_builds_are_too_old(self) -> None:
        for build, versions in (
            (CLAUDE, ("2.1.344", "2.1.196", "1.9.999")),
            (CODEX, ("0.177.0", "0.177.99", "0.9.0")),
        ):
            for version in versions:
                self.assertFalse(build.is_supported(build.record(version)), version)
                self.assertTrue(build.is_too_old(build.record(version)), version)

    def test_anything_but_one_official_record_is_neither(self) -> None:
        for build in (CLAUDE, CODEX):
            old, new = build.record(build.too_old), build.record(build.minimum)
            for version in (
                None,
                "",
                build.minimum,
                f"{new} extra",
                f"{new}\n",
                f"v{new}",
                f"{old}\n{new}",
                "codex-cli 0.178.00",
                (CODEX if build is CLAUDE else CLAUDE).record("9.9.9"),
            ):
                self.assertFalse(build.is_supported(version), repr(version))
                self.assertFalse(build.is_too_old(version), repr(version))

    def test_the_version_is_read_from_one_official_record(self) -> None:
        self.assertEqual(CLAUDE.version_of("2.1.358 (Claude Code)"), "2.1.358")
        self.assertEqual(CODEX.version_of("codex-cli 0.180.0"), "0.180.0")
        self.assertIsNone(CODEX.version_of("0.180.0"))

    def test_each_stand_in_reports_a_build_that_is_too_old(self) -> None:
        for build in (CLAUDE, CODEX):
            with tempfile.TemporaryDirectory() as directory:
                command = build.write_too_old(pathlib.Path(directory) / "old")
                shown = subprocess.run([command, "--version"], capture_output=True, text=True, check=True)
            self.assertEqual(command.name, build.command)
            self.assertTrue(build.is_too_old(shown.stdout.strip()), shown.stdout)

    def test_a_refusal_names_the_old_build_and_the_minimum(self) -> None:
        refusal = (
            "Codex is incompatible: version 0.177.0 is too old for Brain. "
            "Update Codex to 0.178.0 or later, or set `brain env set codex_cmd <command>`."
        )
        self.assertTrue(CODEX.refuses_too_old(refusal))
        for other in (
            "Codex is unavailable: install codex-cli 0.178.0 or later.",
            refusal.replace("0.177.0", "0.180.0"),
            refusal.replace("0.178.0", "0.180.0"),
            "Codex compatibility: ready (0.177.0)",
        ):
            self.assertFalse(CODEX.refuses_too_old(other), other)


if __name__ == "__main__":
    unittest.main()
