"""Offline tests for `scripts/gate_scope.py`: which diffs need the live matrices."""
from __future__ import annotations

import pathlib
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = pathlib.Path(__file__).resolve().parents[3] / "scripts"
sys.path.insert(0, str(SCRIPTS))

from gate_scope import paths_needing_matrices  # noqa: E402

CARGO = '[package]\nname = "brain"\nversion = "{version}"\n\n[dependencies]\n{dependencies}'
LOCK = '[[package]]\nname = "brain"\nversion = "{version}"\n\n[[package]]\nname = "serde"\nversion = "{serde}"\n'


class GateScopeTests(unittest.TestCase):
    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.repo = pathlib.Path(scratch.name)
        self.git("init", "-q", "-b", "main")
        self.write("Cargo.toml", CARGO.format(version="0.1.0", dependencies='serde = "1"\n'))
        self.write("Cargo.lock", LOCK.format(version="0.1.0", serde="1.0.0"))
        self.write("docs/testing.md", "# Testing\n")
        self.write("skills/todo/SKILL.md", "# Todo\n")
        self.write("src/main.rs", "fn main() {}\n")
        self.base = self.commit()

    def git(self, *args: str) -> str:
        identity = ("-c", "user.name=t", "-c", "user.email=t@example.com")
        return subprocess.run(
            ["git", *identity, *args], cwd=self.repo, check=True, capture_output=True, text=True
        ).stdout.strip()

    def write(self, path: str, text: str) -> None:
        target = self.repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def commit(self) -> str:
        self.git("add", "-A")
        self.git("commit", "-qm", "change")
        return self.git("rev-parse", "HEAD")

    def needing(self) -> list[str]:
        return paths_needing_matrices(self.repo, self.base, self.commit())

    def bump(self, dependencies: str = 'serde = "1"\n', serde: str = "1.0.0") -> None:
        self.write("Cargo.toml", CARGO.format(version="0.1.1", dependencies=dependencies))
        self.write("Cargo.lock", LOCK.format(version="0.1.1", serde=serde))

    def test_docs_and_a_version_bump_need_no_matrices(self) -> None:
        self.write("docs/testing.md", "# Testing\n\nMore.\n")
        self.write("README.md", "# Brain\n")
        self.bump()
        self.assertEqual(self.needing(), [])

    def test_source_and_bundled_skill_text_need_them(self) -> None:
        self.write("docs/testing.md", "# Testing\n\nMore.\n")
        self.write("src/main.rs", "fn main() { run() }\n")
        self.write("skills/todo/SKILL.md", "# Todos\n")
        self.assertEqual(self.needing(), ["skills/todo/SKILL.md", "src/main.rs"])

    def test_a_dependency_change_beside_the_bump_needs_them(self) -> None:
        self.bump(dependencies='serde = "2"\n', serde="2.0.0")
        self.assertEqual(self.needing(), ["Cargo.lock", "Cargo.toml"])

    def test_another_crates_version_is_not_brains(self) -> None:
        self.bump(serde="1.0.1")
        self.assertEqual(self.needing(), ["Cargo.lock"])

    def test_moving_source_into_docs_needs_them(self) -> None:
        self.git("mv", "src/main.rs", "docs/main.rs")
        self.assertEqual(self.needing(), ["src/main.rs"])


if __name__ == "__main__":
    unittest.main()
