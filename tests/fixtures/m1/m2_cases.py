"""Immutable 88-key M2 public acceptance matrix generator and phase contracts."""
from __future__ import annotations

if __package__:
    from .evidence import FRONTENDS
    from .pairs import all_pairs
else:
    from evidence import FRONTENDS
    from pairs import all_pairs

CHANNELS: tuple[str, ...] = ("email", "sms")
ROLES: tuple[str, ...] = (
    "main",
    "additional",
    "skill",
    "email",
    "sms",
    "email-recovery",
    "sms-recovery",
)

AXES: dict[str, tuple[tuple[str, ...], ...]] = {
    "P01": (FRONTENDS, ("tasks", "search", "logs"), ("left", "right")),
    "P02": (FRONTENDS, ("unset", "tasks", "brain_dir", "brain_llm"), ("empty", "populated")),
    "P03": (FRONTENDS,),
    "P04": (FRONTENDS, ("close", "exit")),
    "P05": (FRONTENDS,),
    "P06": (FRONTENDS,),
    "P07": (FRONTENDS,),
    "P08": (FRONTENDS,),
    "P09": (FRONTENDS, ("close", "complete")),
    "P10": (FRONTENDS, CHANNELS),
    "P11": (FRONTENDS, CHANNELS, ("key", "picker")),
    "P12": (FRONTENDS, CHANNELS),
    "P13": (FRONTENDS, CHANNELS),
    "P14": (FRONTENDS, CHANNELS),
    "P15": (("codex",), ROLES),
    "P16": (FRONTENDS,),
}

REQUIRED_PHASES: dict[str, tuple[str, ...]] = {
    "P01": ("start_suppressed", "open_split", "resize_and_scroll", "close_full_width"),
    "P02": ("seed_saved_set", "suppressed_bare", "suppressed_delegated", "plain_restore"),
    "P03": ("restore_zero", "bulk_preserve", "additional_first", "individual_delete"),
    "P04": ("rotate_and_turn", "close_or_exit", "reserved_check", "reopen_resumed"),
    "P05": ("missing_history_fresh", "competing_recency_ignored", "uncertainty_no_mutation"),
    "P06": ("mixed_tabs", "close_selected_and_bg", "stale_picker", "navigation_and_legacy"),
    "P07": ("cold_request", "queued_request", "cancel_or_uncertain", "single_ordered_nonce"),
    "P08": ("initial_fail", "remedy_visible", "repair_and_retry", "close_during_probe"),
    "P09": ("skill_start", "unmet_gate", "close_or_complete", "stale_token_rejected"),
    "P10": ("suppressed_start", "first_inbound_turn", "second_inbound_turn", "final_full_width"),
    "P11": ("held_preparation_cancel", "held_generation_cancel", "single_notice", "fifo_later_job"),
    "P12": ("capture_close", "answer_committed", "close_confirmed_blocked_io", "answer_preserved"),
    "P13": ("interrupted_recovery", "cancel_recovery", "survives_restart", "later_job_succeeds"),
    "P14": ("definite_failure", "retry_window", "ambiguous_preserved"),
    "P15": ("negative_ambient", "missing_tool", "positive_supported", "reverse_swap"),
    "P16": ("doctor_supported", "fresh_launch", "resumed_launch", "verified_turn"),
}


def expected_m2_keys(rows: tuple[str, ...] | list[str] | None = None) -> list[str]:
    selected = tuple(AXES) if rows is None else tuple(rows)
    return [":".join((row, *case)) for row in selected for case in all_pairs(AXES[row])]


assert [len(expected_m2_keys([r])) for r in AXES] == [
    9, 12, 3, 6, 3, 3, 3, 3, 6, 6, 6, 6, 6, 6, 7, 3,
]
assert len(set(expected_m2_keys())) == 88
