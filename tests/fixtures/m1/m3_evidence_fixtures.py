"""One valid made-up row per case, for the tests of the validator."""
from __future__ import annotations

from typing import Any

from m2_evidence_fixtures import VALID_SHA256, valid_exec
from m3_cases import ANSWERS, KILLED, REQUIRED_PHASES


def valid_m3_row(case_key: str, revision: str = "deadbeef") -> dict[str, Any]:
    row_id, tool = case_key.split(":")[:2]
    phases = list(REQUIRED_PHASES[row_id])
    answers = ANSWERS.get(row_id, 0)
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": VALID_SHA256,
        "elapsed_seconds": 1.5,
        "real_components": ["brain-binary", f"installed-{tool}-binary"],
        "simulated_components": ["local-loopback-model"],
        "phases": phases,
        "subchecks": {
            phase: {"ok": True, "measured": True, "detail": f"seen:{phase}"} for phase in phases
        },
        "observed_execs": [
            valid_exec("probe", tool, pid=4200, ppid=1001),
            valid_exec("session", tool, pid=4242, ppid=4201),
        ],
        "measured_session_exec_count": 1,
        "terminal_deliveries": answers,
        "frame_evidence": {"frames_observed": 9, "max_seq": 12, "geometry_checked": False},
        "readiness_evidence": {
            "checked": True,
            "ready_marker_verified": True,
            "verified_launch_count": 1,
        },
        "trust_evidence": {"checked": True, "persistent_trust_changed": False},
        "network_evidence": {"outbound_denied_verified": True, "unauthorized_network": False},
        "delivery_evidence": {"checked": answers > 0, "terminal_deliveries": answers, "notices": 0},
        "cleanup_evidence": {"checked": True, "child_exited": True, "sessions_released": True},
        "ownership_evidence": {
            "owners_left": 0,
            "agents_left": 0,
            "server_ended": True,
            "tuis_killed": KILLED.get(row_id, 0),
        },
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": True,
        "reason": "ok",
    }
