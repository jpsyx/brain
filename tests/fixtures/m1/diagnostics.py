"""Content-free launch diagnostics for failed rows.

A case's HOME is disposable, so its logs vanish with it. This keeps only counts
over an allowlisted vocabulary. Log text is untrusted here (error messages may
span lines and imitate a hook line), so every unknown token becomes `other`.
"""
from __future__ import annotations

import collections
import re

_HOOK_RE = re.compile(r" hook event=([A-Za-z0-9_-]+) reason=([A-Za-z0-9_-]+) frontend=")
_READINESS_RE = re.compile(r"launch readiness failed [^\n]*category=([A-Za-z-]+)")
_RESTORE_RE = re.compile(r"manual session restore complete restored=(\d{1,3}) failed=(\d{1,3})\b")

_EVENTS = frozenset(
    ("session-start", "session-stop", "stop-bridge", "observation", "opencode", "pi")
)
_CATEGORIES = frozenset(
    (
        "missing-auth",
        "policy-refused",
        "changed-bytes",
        "dependency-startup",
        "unsupported-version",
        "absent-event",
    )
)
_REASONS = frozenset(
    """
    authority-lost-post-commit bad-event bad-payload bad-session bad-stdin-type bad-tool
    bad-turn exact-terminal expected-lineage-mismatch fork-ignored grant-dir-invalid
    grant-lock-error grant-lock-invalid grant-revoked grant-revoked-post-commit
    incomplete-payload invalid-update mapping-mismatch mapping-update-mismatch missing-env
    missing-hook-path missing-state-db no-lineage no-lock no-parent-dir no-session
    not-registered parent-ignored partial-env pending-receipt-error progress-unauthorized
    published ready-marker-error ready-path-invalid receipt-path-invalid
    receipt-reconcile-error receipt-write-error recorded recorded-deferred-ready
    rejected-transition revoked session-start-no-session settled-incomplete skill-ready
    skill-ready-deferred target-conflict timeout untrusted-auth untrusted-snapshot
    write-failed session_lookup session_lookup_response message_lookup
    message_lookup_response accepted progressing completed
    """.split()
)
# Reasons ending in an exception type or exit status keep only their family.
_FAMILIES = ("bad-stdin", "db-connect", "db-lock", "post-commit-error", "error", "exit")
_BRIDGE_RE = re.compile(
    r"(session_start_bridge|session_stop_bridge|receiver_acceptance_bridge|receiver_progress_bridge)"
    r"(?:-(.*))?"
)


def _reason(reason: str) -> str:
    if reason in _REASONS:
        return reason
    bridge = _BRIDGE_RE.fullmatch(reason)
    if bridge:
        name, outcome = bridge.groups()
        if outcome is None:
            return name
        return f"{name}-{outcome if outcome in ('ok', 'grant-revoked', 'failed') else 'error'}"
    return next((family for family in _FAMILIES if reason.startswith(f"{family}-")), "other")


def launch_diagnostics(logs: str) -> str:
    """Summarize hook reasons and Brain launch outcomes as `hook[..];brain[..]`.

    `launch_errors` counts every `manual session launch failed` line, which
    Brain also writes for each pending or readiness failure.
    """
    hooks = collections.Counter(
        f"{event if event in _EVENTS else 'other'}:{_reason(reason)}"
        for event, reason in _HOOK_RE.findall(logs)
    )
    brain = [
        f"launch_ok={logs.count('manual session launch ok')}",
        f"launch_errors={logs.count('manual session launch failed')}",
        f"pending_failed={logs.count('pending launch failed')}",
    ]
    readiness = collections.Counter(
        category if category in _CATEGORIES else "other"
        for category in _READINESS_RE.findall(logs)
    )
    brain += [f"readiness_failed:{category}={n}" for category, n in sorted(readiness.items())]
    restores = collections.Counter(_RESTORE_RE.findall(logs))
    brain += [f"restore:{ok}/{bad}={n}" for (ok, bad), n in sorted(restores.items())]
    hook = "|".join(f"{key}={n}" for key, n in sorted(hooks.items()))
    return f"hook[{hook}];brain[{'|'.join(brain)}]"
