"""The 29 live-ownership cases and what each must show, in order."""
from __future__ import annotations

from evidence import FRONTENDS
from m2_cases import CHANNELS
from pairs import all_pairs

# A row that runs on one frontend names it. Together they cover all three.
AXES: dict[str, tuple[tuple[str, ...], ...]] = {
    "O01": (FRONTENDS,),
    "O02": (("codex",),),
    "O03": (FRONTENDS, CHANNELS),
    "O04": (FRONTENDS,),
    "O05": (FRONTENDS,),
    "O06": (FRONTENDS,),
    "O07": (FRONTENDS,),
    "O08": (("pi",),),
    "O09": (FRONTENDS,),
    "O10": (("claude",),),
    "O11": (("claude",),),
    "O12": (("codex",),),
}

REQUIRED_PHASES: dict[str, tuple[str, ...]] = {
    "O01": ("roles_listed", "json_agrees", "nothing_private"),
    "O02": ("alias_resolved", "idle_without_tabs", "answers_and_idle_again"),
    "O03": ("one_busy_one_idle", "receiver_commands_agree", "idle_again"),
    "O04": ("first_opens", "second_refused", "second_opens_later"),
    "O05": ("switch_refused", "first_keeps_its_turns", "previous_reopened"),
    "O06": ("only_that_tab_changed", "restart_keeps_both"),
    "O07": ("agent_survives", "only_that_agent_stopped", "resumed"),
    "O08": ("protected", "release_refused", "new_boot_clears"),
    "O09": ("running_answer_finishes", "waiting_job_waits", "both_return", "waiting_job_answered"),
    "O10": ("one_server", "three_listed"),
    "O11": ("other_unaffected", "last_ends_server", "habits_keeps_server"),
    "O12": ("update_waits", "update_settles", "downgrade_refused", "downgrade_restores"),
}

# How many TUIs a case kills on purpose, and how many answers it delivers.
KILLED: dict[str, int] = {"O07": 1, "O08": 1, "O12": 1}
ANSWERS: dict[str, int] = {"O02": 1, "O03": 1, "O09": 2}


def expected_m3_keys(rows: tuple[str, ...] | list[str] | None = None) -> list[str]:
    selected = tuple(AXES) if rows is None else tuple(rows)
    return [":".join((row, *case)) for row in selected for case in all_pairs(AXES[row])]


assert set(AXES) == set(REQUIRED_PHASES)
assert len(set(expected_m3_keys())) == 29
