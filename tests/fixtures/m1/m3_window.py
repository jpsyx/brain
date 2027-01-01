"""One real Brain TUI in its own terminal, driven like a script.

`run_pty` owns the terminal and blocks, so it runs on a thread. The case sends
keys and waits for something it can see. It never sleeps to let Brain catch up.
"""
from __future__ import annotations

import os
import pathlib
import queue
import signal
import threading
import time
from typing import Callable, Protocol, Sequence, TypeVar

from frames import FrameSnapshot
from m2_common import ALT_H, ALT_L, CTRL_P, CTRL_Q
from manual import _extract_brain_panel_text
from terminal import ObservedPtyRun, PtyResult, observed_case_runs, reset_case_observations, run_pty

ROWS, COLS = 32, 160
POLL_SECONDS = 0.05
TYPED_SECONDS = 3.0
CTRL_U = b"\x15"
Found = TypeVar("Found")


class Screen(Protocol):
    def feed(self, chunk: bytes) -> None: ...
    def snapshot(self) -> FrameSnapshot: ...
    def close(self) -> None: ...


class Turns(Protocol):
    def matched_nonce_order(self) -> list[str]: ...
    def held_request_seen(self, nonce: str) -> bool: ...


class Stuck(AssertionError):
    """The case could not see what it waited for."""


def wait_for(
    what: str, ready: Callable[[], Found], seconds: float, ended: threading.Event | None = None
) -> Found:
    """The first truthy answer of `ready`."""
    pause = threading.Event()
    deadline = time.monotonic() + seconds
    while True:
        over = ended is not None and ended.is_set()
        found = ready()
        if found:
            return found
        if over:
            raise Stuck(f"it ended while waiting for {what}")
        if time.monotonic() >= deadline:
            raise Stuck(f"timed out waiting for {what}")
        pause.wait(POLL_SECONDS)


class Window:
    def __init__(
        self,
        executable: pathlib.Path,
        arguments: Sequence[str],
        *,
        frontend: str,
        cwd: pathlib.Path,
        env: dict[str, str],
        screen: Screen,
        limit_seconds: float = 240.0,
        on_look: Callable[[], None] = lambda: None,
    ) -> None:
        self.frontend = frontend
        self.runs: tuple[ObservedPtyRun, ...] = ()
        self.killed = False
        self.frames = 0
        self.last_seq = 0
        self.pid = 0
        self._on_look = on_look
        self._screen = screen
        self._screen_lock = threading.Lock()
        self._keys: queue.SimpleQueue[bytes] = queue.SimpleQueue()
        self._started = threading.Event()
        self._ended = threading.Event()
        self._result: PtyResult | None = None
        self._error: BaseException | None = None
        self._thread = threading.Thread(
            target=self._run,
            args=(executable, list(arguments), cwd, env, limit_seconds),
            daemon=True,
        )
        self._thread.start()
        self._started.wait(10.0)

    def _run(
        self,
        executable: pathlib.Path,
        arguments: list[str],
        cwd: pathlib.Path,
        env: dict[str, str],
        limit_seconds: float,
    ) -> None:
        # What `run_pty` observes is kept per thread.
        reset_case_observations()
        try:
            self._result = run_pty(
                executable,
                arguments,
                cwd=cwd,
                env=env,
                timeout_seconds=limit_seconds,
                rows=ROWS,
                cols=COLS,
                on_chunk=self._feed,
                step_send=self._next_keys,
                on_start=self._has_pid,
                observe_frontend=self.frontend,
            )
        except BaseException as error:  # noqa: BLE001
            self._error = error
        finally:
            self.runs = tuple(observed_case_runs())
            self._started.set()
            self._ended.set()

    def _has_pid(self, pid: int) -> None:
        # `sandbox-exec` replaces itself, so this is Brain.
        self.pid = pid
        self._started.set()

    def _feed(self, chunk: bytes) -> None:
        with self._screen_lock:
            self._screen.feed(chunk)

    def _next_keys(self) -> bytes | None:
        try:
            return self._keys.get_nowait()
        except queue.Empty:
            return None

    def snapshot(self) -> FrameSnapshot:
        with self._screen_lock:
            found = self._screen.snapshot()
        self.frames += 1
        self.last_seq = max(self.last_seq, found.seq)
        return found

    def text(self) -> str:
        """What is on the screen now, with every run of blanks as one space."""
        return " ".join(self.snapshot().text().split())

    def ended(self) -> bool:
        return self._ended.is_set()

    def wait(self, what: str, ready: Callable[[], Found], seconds: float = 30.0) -> Found:
        def look() -> Found:
            self._on_look()
            return ready()

        try:
            return wait_for(what, look, seconds, self._ended)
        except Stuck as stuck:
            raise (Stuck(f"{stuck}: {self._error}") if self._error else stuck) from None

    def wait_text(self, *needles: str, seconds: float = 30.0) -> str:
        def ready() -> str:
            text = self.text()
            return text if all(needle in text for needle in needles) else ""

        return self.wait(f"{needles!r} on the screen", ready, seconds)

    def send(self, keys: bytes) -> None:
        self._keys.put(keys)

    def command(self, words: str) -> None:
        """Run one command from the palette."""
        self.send(ALT_H + CTRL_P)
        self.wait_text("Command palette")
        self.send(words.encode())
        self.wait_text(f"> {words}")
        self.send(b"\r")

    def turn(self, model: Turns, nonce: str, *, prompt: str | None = None, seconds: float = 90.0) -> None:
        """Ask the agent of the selected tab, until its request reaches the model."""
        text = prompt or f"Reply concisely to {nonce}"
        deadline = time.monotonic() + seconds
        self.wait("the brain panel", lambda: self.panel() is not None, seconds)
        # Brain drops what is typed before the agent listens, so look for it.
        while True:
            self.send(ALT_L + CTRL_U + text.encode())
            try:
                self.wait("the prompt in the panel", lambda: nonce in (self.panel() or ""), TYPED_SECONDS)
                break
            except Stuck:
                if self.ended() or time.monotonic() >= deadline:
                    raise

        def asked() -> bool:
            return nonce in model.matched_nonce_order() or model.held_request_seen(nonce)

        self.submit(f"the request for {nonce}", asked, deadline=deadline)

    def submit(
        self,
        what: str,
        done: Callable[[], object],
        *,
        deadline: float,
        pending: Callable[[], object] = lambda: True,
    ) -> None:
        """Enter on a typed prompt until `done`, and only while it is `pending`."""
        while not done():
            # An agent that takes the whole prompt for a paste ignores the first
            # Enter. On an empty line another Enter does nothing. Where it would
            # do something, `pending` must say that the prompt is still there.
            if pending():
                self.send(b"\r")
            try:
                self.wait(what, done, max(0.0, min(TYPED_SECONDS, deadline - time.monotonic())))
            except Stuck:
                if self.ended() or time.monotonic() >= deadline:
                    raise

    def composer_holds(self, prompt: str) -> bool:
        """Whether the Codex composer, the panel's last `›` line, is still `prompt`."""
        lines = (line.strip() for line in (self.panel() or "").splitlines())
        marked = [line for line in lines if line.startswith("›")]
        return marked[-1:] == [f"› {prompt}"]

    def panel(self) -> str | None:
        """The text of the brain panel, or nothing while it is closed."""
        return _extract_brain_panel_text(self.snapshot())

    def quit(self, seconds: float = 40.0) -> str:
        """Ctrl+Q until Brain ends. Returns the end of what it printed."""
        self.send(ALT_H)
        deadline = time.monotonic() + seconds
        while not self._ended.is_set():
            if time.monotonic() >= deadline:
                raise Stuck("timed out waiting for Brain to quit")
            self.send(CTRL_Q)
            self._ended.wait(1.0)
        if self._result is None or self._result.exit_code != 0:
            code = None if self._result is None else self._result.exit_code
            raise Stuck(f"Brain ended with {code}: {self._error}")
        return self._result.output[-4096:].decode("utf-8", "replace")

    def kill(self) -> None:
        """End Brain the way a crash does."""
        self.killed = True
        os.kill(self.pid, signal.SIGKILL)
        if not self._ended.wait(10.0):
            raise Stuck("a killed Brain is still there")

    def close(self) -> None:
        """Always safe: ends whatever is left."""
        if not self._ended.is_set() and self.pid > 1:
            try:
                os.kill(self.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        self._thread.join(15.0)
        with self._screen_lock:
            self._screen.close()
