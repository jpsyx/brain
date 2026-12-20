"""Incremental current-cell terminal frame tracking for M2 public PTY tests."""
from __future__ import annotations

import json
import pathlib
import subprocess
from dataclasses import dataclass
from typing import Callable, Sequence


@dataclass(frozen=True)
class FrameSnapshot:
    """One sequence-checked snapshot of only the current visible terminal cells."""

    seq: int
    rows: int
    cols: int
    cursor: tuple[int, int]
    lines: tuple[str, ...]

    def text(self) -> str:
        return "\n".join(self.lines)

    def contains(self, needle: str) -> bool:
        return any(needle in line for line in self.lines)


class ScreenHelper:
    """Private-pipe client for `target/release/examples/m2_screen`."""

    def __init__(
        self,
        helper_path: pathlib.Path,
        *,
        rows: int = 32,
        cols: int = 120,
    ) -> None:
        if not helper_path.is_file():
            raise FileNotFoundError(
                f"m2_screen helper missing at {helper_path}; build with `cargo build --release --locked --example m2_screen`"
            )
        self._proc = subprocess.Popen(
            [str(helper_path)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            close_fds=True,
        )
        self._seq = 0
        self._closed = False
        self._rpc({"op": "init", "rows": rows, "cols": cols})

    def _rpc(self, payload: dict[str, object]) -> dict[str, object]:
        if self._closed or self._proc.stdin is None or self._proc.stdout is None:
            raise RuntimeError("ScreenHelper is closed")
        self._seq += 1
        expected_seq = self._seq
        payload = dict(payload, seq=expected_seq)
        self._proc.stdin.write(json.dumps(payload) + "\n")
        self._proc.stdin.flush()
        line = self._proc.stdout.readline()
        if not line:
            raise RuntimeError("ScreenHelper exited unexpectedly")
        reply = json.loads(line)
        if reply.get("seq") != expected_seq:
            raise RuntimeError(
                f"ScreenHelper seq mismatch: expected {expected_seq}, got {reply.get('seq')}"
            )
        if not reply.get("ok"):
            raise RuntimeError(f"ScreenHelper error: {reply.get('error')}")
        return reply

    def feed(self, chunk: bytes) -> None:
        if not chunk:
            return
        self._rpc({"op": "feed", "hex": chunk.hex()})

    def resize(self, rows: int, cols: int) -> None:
        self._rpc({"op": "resize", "rows": rows, "cols": cols})

    def snapshot(self) -> FrameSnapshot:
        reply = self._rpc({"op": "snapshot"})
        cursor_raw = reply["cursor"]
        return FrameSnapshot(
            seq=int(reply["seq"]),
            rows=int(reply["rows"]),
            cols=int(reply["cols"]),
            cursor=(int(cursor_raw[0]), int(cursor_raw[1])),
            lines=tuple(str(line) for line in reply["lines"]),
        )

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            if self._proc.stdin is not None:
                self._seq += 1
                self._proc.stdin.write(
                    json.dumps({"op": "quit", "seq": self._seq}) + "\n"
                )
                self._proc.stdin.flush()
                self._proc.stdin.close()
        except OSError:
            pass
        try:
            self._proc.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            self._proc.kill()
            self._proc.wait(timeout=2.0)
        finally:
            if self._proc.stdout is not None:
                self._proc.stdout.close()
            if self._proc.stderr is not None:
                self._proc.stderr.close()

    def __enter__(self) -> "ScreenHelper":
        return self

    def __exit__(self, exc_type, exc, tb) -> None:
        self.close()


class CannedFrameAdapter:
    """Offline frame adapter for unit tests that need no prebuilt Rust example."""

    def __init__(self, frames: Sequence[FrameSnapshot]) -> None:
        self._frames = list(frames)
        self._index = 0
        self._last_seq = 0

    def next_frame(self) -> FrameSnapshot:
        if self._index >= len(self._frames):
            raise IndexError("no more canned frames")
        frame = self._frames[self._index]
        if frame.seq <= self._last_seq:
            raise ValueError(
                f"stale or non-monotonic frame seq {frame.seq} <= {self._last_seq}"
            )
        self._last_seq = frame.seq
        self._index += 1
        return frame

    def wait_for(self, predicate: Callable[[FrameSnapshot], bool]) -> FrameSnapshot:
        while self._index < len(self._frames):
            frame = self.next_frame()
            if predicate(frame):
                return frame
        raise TimeoutError("frame predicate not satisfied before end of stream")


def default_m2_screen_path(repo_root: pathlib.Path) -> pathlib.Path:
    return repo_root / "target" / "release" / "examples" / "m2_screen"
