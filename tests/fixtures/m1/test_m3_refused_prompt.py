"""The prompt that O05 types into a switched Codex, against a scripted composer."""
from __future__ import annotations

import threading
import unittest
from unittest import mock

import m3_window
from m3_conversations import REFUSED, ask_and_be_refused
from m3_window import Stuck, Window

PROMPT = "Answer nothing"
SOON = 5.0


class Composer(Window):
    """A Codex panel that does what `on_enter` says with each Enter."""

    def __init__(self, *on_enter: str, history: str = "") -> None:
        self._ended, self._error, self._on_look = threading.Event(), None, lambda: None
        self.on_enter, self.history = list(on_enter), history
        self.composer, self.stopped, self.refused = "", False, False
        self.enters = self.reopened = self.looks = 0
        self.refusal_after = 0

    def send(self, keys: bytes) -> None:
        if keys != b"\r":
            self.composer += keys.decode()
            return
        self.enters += 1
        if self.stopped:
            self.reopened += 1
            return
        outcome = self.on_enter.pop(0) if self.on_enter else "nothing"
        if outcome == "newline":  # Codex took the Enter as the end of a paste.
            return
        if outcome in ("refused", "retired", "submitted"):
            self.history, self.composer = f"› {self.composer}", ""
        if outcome == "refused":
            self.stopped = self.refused = True
        if outcome == "retired":  # The panel goes before the words are drawn.
            self.stopped, self.refusal_after = True, 8
        if outcome == "submitted":
            self.refusal_after = 8

    def panel(self) -> str:
        if self.stopped:
            return "Enter reopen"
        composer = self.composer or "Ask Codex to do anything"
        return f"{self.history}\n\n› {composer}\n\n  m1-test-model default"

    def text(self) -> str:
        if self.refusal_after:
            self.looks += 1
            if self.looks >= self.refusal_after:
                self.stopped = self.refused = True
        return " ".join(f"{self.panel()} {REFUSED if self.refused else ''}".split())


@mock.patch.object(m3_window, "TYPED_SECONDS", 0.1)
class RefusedPromptTests(unittest.TestCase):
    def assert_refused_after(self, codex: Composer, enters: int) -> None:
        ask_and_be_refused(codex, PROMPT, seconds=SOON)
        self.assertTrue(codex.refused)
        self.assertEqual((codex.enters, codex.reopened), (enters, 0))

    def test_an_enter_taken_for_a_paste_is_sent_again(self) -> None:
        self.assert_refused_after(Composer("newline", "refused"), 2)

    def test_a_refusal_ends_the_sending(self) -> None:
        self.assert_refused_after(Composer("refused"), 1)

    def test_a_submitted_prompt_is_not_sent_again(self) -> None:
        # The history then shows the same words above an empty composer.
        self.assert_refused_after(Composer("submitted"), 1)

    def test_a_retired_panel_gets_no_enter_that_would_reopen_it(self) -> None:
        self.assert_refused_after(Composer("retired"), 1)

    def test_a_refusal_that_never_comes_is_still_a_failure(self) -> None:
        codex = Composer("newline", "nothing", "nothing", "nothing", "nothing", "nothing")
        with self.assertRaisesRegex(Stuck, "timed out waiting for .*already open"):
            ask_and_be_refused(codex, PROMPT, seconds=0.35)


if __name__ == "__main__":
    unittest.main()
