"""The stand-in for an agent that is still there after its TUI was killed."""
from __future__ import annotations

import os
import pathlib
import signal
import subprocess
import sys
import tempfile
import unittest

from launcher import CompiledFixtureLauncher
from m3_window import wait_for

# Holds a terminal with the launcher in it, as Brain does.
OWNER = """
import os, pty, sys
pid, terminal = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], [sys.argv[1], *sys.argv[2:]])
print(pid, flush=True)
try:
    while os.read(terminal, 1024):
        pass
except OSError:
    pass
print(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]), flush=True)
"""


def group_of(pid: int) -> list[int]:
    found = subprocess.run(["pgrep", "-g", str(pid)], capture_output=True, text=True)
    return [int(member) for member in found.stdout.split()]


def runs(launcher: pathlib.Path, pid: int) -> bool:
    """Whether this process is this test's launcher. Its folder has a random name."""
    found = subprocess.run(["ps", "-ww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True)
    return found.stdout.startswith(str(launcher))


def end(launcher: pathlib.Path, group: int) -> None:
    """End what a failed test left, and nothing else."""
    if runs(launcher, group):
        os.killpg(group, signal.SIGKILL)


class OutlivingLauncherTests(unittest.TestCase):
    def start(self, *arguments: str) -> tuple[subprocess.Popen[str], pathlib.Path, int]:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        launcher = CompiledFixtureLauncher(
            real_binary=pathlib.Path("/bin/sh"),
            binary_name="claude",
            out_dir=pathlib.Path(folder.name) / "bin",
            outlives_brain=True,
        )
        launcher.__enter__()
        self.addCleanup(launcher.__exit__)
        owner = subprocess.Popen(
            [sys.executable, "-I", "-B", "-c", OWNER, str(launcher.launcher_path), *arguments],
            stdout=subprocess.PIPE,
            text=True,
        )
        self.addCleanup(owner.stdout.close)
        self.addCleanup(owner.wait)
        self.addCleanup(owner.kill)
        agent = int(owner.stdout.readline())
        self.addCleanup(end, launcher.launcher_path, agent)
        return owner, launcher.launcher_path, agent

    def test_it_stays_after_a_kill_and_ends_with_a_normal_stop(self) -> None:
        owner, launcher, agent = self.start("-c", "read forever")
        wait_for("the real program", lambda: len(group_of(agent)) == 2, 5.0)
        owner.kill()
        owner.wait()
        wait_for("the real program to end", lambda: group_of(agent) == [agent], 5.0)
        self.assertTrue(runs(launcher, agent))
        os.killpg(agent, signal.SIGHUP)
        self.assertTrue(runs(launcher, agent))
        os.killpg(agent, signal.SIGTERM)
        wait_for("the launcher to end", lambda: not runs(launcher, agent), 5.0)

    def test_a_normal_end_passes_through(self) -> None:
        owner, _launcher, _agent = self.start("-c", "exit 7")
        self.assertEqual(owner.stdout.readline().strip(), "7")


if __name__ == "__main__":
    unittest.main()
