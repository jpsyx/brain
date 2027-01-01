"""A08 accepts only a refusal that names the planted managed Start hook."""
from __future__ import annotations

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from runner import _has_fault_specific_refusal

_WORKSPACE = "/private/tmp/m3a.7pZA56/brain-m1-8g3acnox/brain-ws/m1-fixture"
_HOOK = f"{_WORKSPACE}/.brain/hooks/agent_session_start_hook.py"
_TAIL = "; replace with a real file or directory before retrying"


def _refusal(path: str) -> str:
    return f"refusing symlinked managed lifecycle path {path}{_TAIL}"


def _a08(logs: str, output: str = "", row: str = "A08", planted: str = _HOOK) -> bool:
    return _has_fault_specific_refusal(
        row, "codex", logs, output, planted_hook=pathlib.Path(planted)
    )


class A08RefusalTests(unittest.TestCase):
    def test_accepts_the_captured_terminal_and_log_forms(self) -> None:
        output = f"{_refusal(_HOOK)}\r\n"
        logs = f"2027-01-01T08:01:08.736768000-05:00 fatal exit: {_refusal(_HOOK)}\n"
        self.assertTrue(_a08("", output))
        self.assertTrue(_a08(logs))
        self.assertTrue(_a08(logs, output))

    def test_accepts_wrapping_and_control_codes(self) -> None:
        text = _refusal(_HOOK)
        wrapped = "\r\n".join(text[i : i + 40] for i in range(0, len(text), 40))
        word_wrapped = text.replace(" ", "\r\n")
        coloured = f"\x1b[1;31m{text[:20]}\x1b[0m{text[20:]}\x1b[K\r\n"
        for output in (wrapped, word_wrapped, coloured):
            with self.subTest(output=output):
                self.assertTrue(_a08("", output))

    def test_keeps_the_older_launch_time_refusal(self) -> None:
        logs = f"pending launch failed: {_HOOK} resolves outside {_WORKSPACE}\n"
        self.assertTrue(_a08(logs))

    def test_rejects_other_paths_and_other_managed_files(self) -> None:
        for path in (
            "/private/tmp/unrelated/agent_session_start_hook.py",
            f"{_WORKSPACE}/.brain/hooks/agent_session_stop_hook.py",
            f"{_WORKSPACE}/.brain/hooks",
            f"{_WORKSPACE}/.codex/hooks.json",
            f"{_HOOK}.bak",
        ):
            with self.subTest(path=path):
                self.assertFalse(_a08("", _refusal(path)))

    def test_tolerates_either_spelling_of_the_tmp_directory(self) -> None:
        short = _HOOK.removeprefix("/private")
        self.assertTrue(_a08("", _refusal(short)))
        self.assertTrue(_a08("", _refusal(_HOOK), planted=short))

    def test_rejects_start_hooks_other_than_the_planted_one(self) -> None:
        for path in (
            _HOOK.replace("brain-m1-8g3acnox", "brain-m1-other"),
            _HOOK.replace("m1-fixture", "other-workspace"),
            f"{_WORKSPACE}/nested/.brain/hooks/agent_session_start_hook.py",
            f"/elsewhere{_HOOK}",
        ):
            with self.subTest(path=path):
                self.assertFalse(_a08("", _refusal(path)))

    def test_rejects_a_tail_supplied_by_a_second_message(self) -> None:
        cut = f"refusing symlinked managed lifecycle path {_WORKSPACE}/.codex/hooks.json"
        self.assertFalse(_a08("", f"{cut}\r\n{_HOOK}{_TAIL}\r\n"))

    def test_other_negative_control_rows_reject_it(self) -> None:
        for row in ("A06", "A07"):
            for logs in ("", "manual session launch failed\n"):
                with self.subTest(row=row, logs=logs):
                    self.assertFalse(_a08(logs, _refusal(_HOOK), row=row))

    def test_rejects_a_path_borrowed_from_another_message(self) -> None:
        other = _refusal(f"{_WORKSPACE}/.codex/hooks.json")
        self.assertFalse(_a08(f"{other}\ninstalled {_HOOK}{_TAIL}\n"))

    def test_rejects_generic_failures_and_partial_phrases(self) -> None:
        for text in (
            f"fatal exit: could not install workspace hooks: {_HOOK}",
            f"manual session launch failed: {_HOOK}",
            f"refused {_HOOK}",
            f"refusing symlinked managed lifecycle path {_HOOK}",
            f"refusing symlinked managed lifecycle path {_HOOK}; replace with",
            f"symlinked managed lifecycle path {_HOOK}{_TAIL}",
            f"{_HOOK}{_TAIL}",
        ):
            with self.subTest(text=text):
                self.assertFalse(_a08("", text))


if __name__ == "__main__":
    unittest.main()
