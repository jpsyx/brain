"""The window driver against small stand-ins for Brain, without a frontend."""
from __future__ import annotations

import os
import pathlib
import signal
import sys
import tempfile
import textwrap
import threading
import unittest

from frames import FrameSnapshot
from m3_window import Stuck, Window, wait_for

SOON = 5.0

# Prints what it reads and ends with Ctrl+Q, like a very small TUI.
ECHO = """
import os, sys, tty
tty.setraw(0)
os.write(1, b"ready ")
while True:
    keys = os.read(0, 64)
    if b"\\x11" in keys:
        os.write(1, b"bye")
        raise SystemExit(int(sys.argv[1]))
    if b"\\x10" in keys:
        os.write(1, b"Command palette > ")
    elif keys == b"\\r":
        os.write(1, b" entered ")
    else:
        os.write(1, keys.replace(b"\\x1b", b""))
"""


class PlainScreen:
    """Everything ever printed, as one line."""

    def __init__(self) -> None:
        self.seen = b""
        self.seq = 0

    def feed(self, chunk: bytes) -> None:
        self.seen += chunk

    def snapshot(self) -> FrameSnapshot:
        self.seq += 1
        return FrameSnapshot(self.seq, 32, 160, (0, 0), (self.seen.decode("utf-8", "replace"),))

    def close(self) -> None:
        pass


class PanelScreen(PlainScreen):
    """The same, inside an open brain panel."""

    def snapshot(self) -> FrameSnapshot:
        printed = " ".join(super().snapshot().lines[0].split())[-70:]
        rows = [" " * 80 + "┌" + "─" * 79, *[" " * 80 + "│" + printed] * 12]
        return FrameSnapshot(self.seq, 32, 160, (0, 0), tuple(rows))


class HardOfHearing(PanelScreen):
    """Shows nothing of the first prompt, like an agent that does not listen yet."""

    def feed(self, chunk: bytes) -> None:
        lost = b"to word" in chunk and not self.seen.endswith(b"lost ")
        super().feed(b"lost " if lost and b"lost" not in self.seen else chunk)


class Model:
    """Got the request once the stand-in saw Enter."""

    def __init__(self, screen: PlainScreen) -> None:
        self.screen = screen

    def matched_nonce_order(self) -> list[str]:
        return ["word"] if b"entered" in self.screen.seen else []

    def held_request_seen(self, _nonce: str) -> bool:
        return False


class WindowTests(unittest.TestCase):
    def open(self, code: int = 0, screen: PlainScreen | None = None) -> Window:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        base = pathlib.Path(folder.name)
        script = base / "echo.py"
        script.write_text(textwrap.dedent(ECHO), encoding="utf-8")
        window = Window(
            pathlib.Path(sys.executable),
            ["-I", "-B", str(script), str(code)],
            frontend="claude",
            cwd=base,
            env={"PATH": "/usr/bin:/bin", "HOME": str(base), "TERM": "xterm-256color"},
            screen=screen or PlainScreen(),
            limit_seconds=30.0,
        )
        self.addCleanup(window.close)
        window.wait_text("ready", seconds=SOON)
        return window

    def test_a_palette_command_waits_for_each_step(self) -> None:
        window = self.open()
        window.command("Rename")
        window.wait_text("Rename entered", seconds=SOON)
        self.assertTrue(window.quit(seconds=SOON).endswith("bye"))
        self.assertEqual(len(window.runs), 1)
        self.assertGreater(window.frames, 0)

    def test_a_prompt_that_got_lost_is_typed_again(self) -> None:
        for screen in (PanelScreen(), HardOfHearing()):
            with self.subTest(type(screen).__name__):
                window = self.open(screen=screen)
                window.turn(Model(screen), "word", seconds=4 * SOON)
                self.assertEqual(screen.seen.count(b"to word"), 1)
                self.assertEqual(b"lost" in screen.seen, isinstance(screen, HardOfHearing))
                window.quit(seconds=SOON)

    def test_a_bad_exit_and_a_missing_text_are_failures(self) -> None:
        with self.assertRaisesRegex(Stuck, "ended with 3"):
            self.open(code=3).quit(seconds=SOON)
        window = self.open()
        with self.assertRaisesRegex(Stuck, "timed out waiting for .*nowhere"):
            window.wait_text("nowhere", seconds=0.2)
        window.quit(seconds=SOON)
        with self.assertRaisesRegex(Stuck, "it ended while waiting for .*nowhere"):
            window.wait_text("nowhere", seconds=SOON)

    def test_a_killed_window_ends_at_once_and_says_so(self) -> None:
        window = self.open()
        window.kill()
        self.assertTrue(window.ended() and window.killed)
        self.assertEqual(window.runs[0].exit_code, -signal.SIGKILL)
        with self.assertRaises(ProcessLookupError):
            os.kill(window.pid, 0)

    def test_two_windows_do_not_share_what_they_observed(self) -> None:
        first, second = self.open(), self.open()
        first.quit(seconds=SOON)
        self.assertFalse(second.ended())
        second.quit(seconds=SOON)
        self.assertNotEqual(first.runs[0].sandbox_pid, second.runs[0].sandbox_pid)

    def test_a_wait_sees_what_came_with_the_end(self) -> None:
        ended = threading.Event()
        ended.set()
        self.assertEqual(wait_for("it", lambda: "last words", 1.0, ended), "last words")


if __name__ == "__main__":
    unittest.main()
