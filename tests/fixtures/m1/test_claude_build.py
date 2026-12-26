"""Which Claude builds the live runs accept, and the stand-in for one that is too old."""
from __future__ import annotations

import pathlib
import re
import subprocess
import tempfile
import unittest

if __package__:
    from .claude_build import MINIMUM, is_supported, is_too_old, write_too_old_claude
else:
    from claude_build import MINIMUM, is_supported, is_too_old, write_too_old_claude

REPO = pathlib.Path(__file__).resolve().parents[3]


class ClaudeBuildTests(unittest.TestCase):
    def test_the_minimum_is_the_one_brain_enforces(self) -> None:
        source = (REPO / "src/agent/claude/probe.rs").read_text(encoding="utf-8")
        found = re.search(r"const MINIMUM_VERSION: \(u64, u64, u64\) = \((\d+), (\d+), (\d+)\);", source)
        assert found is not None
        self.assertEqual(MINIMUM, tuple(int(part) for part in found.groups()))

    def test_the_minimum_and_newer_builds_are_supported(self) -> None:
        for version in ("2.1.345", "2.1.358", "2.2.0", "3.0.0"):
            self.assertTrue(is_supported(f"{version} (Claude Code)"), version)
            self.assertFalse(is_too_old(f"{version} (Claude Code)"), version)

    def test_older_builds_are_too_old(self) -> None:
        for version in ("2.1.344", "2.1.196", "1.9.999"):
            self.assertFalse(is_supported(f"{version} (Claude Code)"), version)
            self.assertTrue(is_too_old(f"{version} (Claude Code)"), version)

    def test_anything_but_one_official_record_is_neither(self) -> None:
        for version in (
            None,
            "",
            "2.1.345",
            "2.1.345 (Claude Code) extra",
            "2.1.345 (Claude Code)\n",
            "2.1.344 (Claude Code)\n2.1.358 (Claude Code)",
            "codex-cli 0.178.0",
        ):
            self.assertFalse(is_supported(version), repr(version))
            self.assertFalse(is_too_old(version), repr(version))

    def test_the_stand_in_reports_a_build_that_is_too_old(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            command = write_too_old_claude(pathlib.Path(directory) / "old")
            shown = subprocess.run([command, "--version"], capture_output=True, text=True, check=True)
        self.assertEqual(command.name, "claude")
        self.assertTrue(is_too_old(shown.stdout.strip()), shown.stdout)


if __name__ == "__main__":
    unittest.main()
