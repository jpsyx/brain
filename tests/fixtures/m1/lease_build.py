"""The test-lease build: the cases it runs, and the proof of which build ran.

Receiver recovery waits for real leases (90 s to be accepted, 300 s to make
progress), so a live recovery case spends its minutes asleep. A Brain built
with the `test-leases` Cargo feature waits seconds instead and is otherwise the
same program. Cases that wait for a lease run on it when the runner is given
one. `CANARIES` stay on the shipped binary, so its real leases are still proved
end to end, and so does everything that does not wait.
"""
from __future__ import annotations

import dataclasses
import hashlib
import pathlib
import re
import subprocess
from typing import Any

# Logged by such a build (`src/test_leases.rs`), so it is in the binary.
MARKER = b"brain-build: test-leases"
COMPONENT = "test-lease-build"

CANARIES: tuple[str, ...] = (
    "A03:claude:sms:interrupted-recovery",
    "A03:codex:sms:pre-accept-retry",
)
A03_LEASE_SCENARIOS = frozenset({"pre-accept-retry", "interrupted-recovery", "forced-failure"})
_SHA256 = re.compile(r"[0-9a-f]{64}")


def uses_test_leases(case_key: str) -> bool:
    """Whether the case only waits for a lease, so a shorter one is as good.

    P14 is absent on purpose: it checks the delivery retry schedule itself.
    """
    if case_key in CANARIES:
        return False
    parts = case_key.split(":")
    if parts[0] == "A03":
        return parts[-1] in A03_LEASE_SCENARIOS
    return parts[0] == "P13" or (parts[0] == "P15" and parts[-1].endswith("-recovery"))


@dataclasses.dataclass(frozen=True)
class Build:
    path: pathlib.Path
    sha256: str
    test_leases: bool

    def label(self, record: dict[str, Any]) -> dict[str, Any]:
        """`record`, naming the shortened waits as one of its simulated parts."""
        if not self.test_leases:
            return record
        simulated = [*record.get("simulated_components", []), COMPONENT]
        return {**record, "simulated_components": simulated}


@dataclasses.dataclass(frozen=True)
class Builds:
    shipped: Build
    leased: Build | None

    @classmethod
    def verified(cls, brain: pathlib.Path, lease_brain: pathlib.Path | None) -> Builds:
        """Read both binaries, refusing one that is not the build it is given as."""
        shipped = _read_build(brain)
        if shipped.test_leases:
            raise ValueError(f"--brain is a test-lease build, not a shipped one: {brain}")
        leased = None if lease_brain is None else _read_build(lease_brain)
        if leased is not None and not leased.test_leases:
            raise ValueError(f"--lease-brain is not a test-lease build: {lease_brain}")
        if leased is not None:
            # Every commit bumps the version, so this catches a build left from
            # an earlier commit.
            versions = (_read_version(leased.path), _read_version(brain))
            if versions[0] != versions[1]:
                raise ValueError(f"--lease-brain is {versions[0]}, but --brain is {versions[1]}")
        return cls(shipped, leased)

    def for_case(self, case_key: str) -> Build:
        if self.leased is not None and uses_test_leases(case_key):
            return self.leased
        return self.shipped


def check_build(
    row: dict[str, Any],
    case_key: str,
    expected_sha256: str | None,
    expected_lease_sha256: str | None,
) -> list[str]:
    """Violations in the row's record of the binary it ran."""
    digest = row.get("binary_sha256")
    if not isinstance(digest, str) or not _SHA256.fullmatch(digest):
        return [f"{case_key}: invalid or missing 64-hex binary_sha256 ({digest!r})"]
    leased = expected_lease_sha256 is not None and uses_test_leases(case_key)
    expected = expected_lease_sha256 if leased else expected_sha256
    if expected is not None and digest != expected:
        return [f"{case_key}: binary_sha256 mismatch ({digest} != {expected})"]
    declared = COMPONENT in (row.get("simulated_components") or [])
    if expected is not None and declared != leased:
        verb = "must" if leased else "must not"
        return [f"{case_key}: simulated_components {verb} name {COMPONENT}"]
    return []


def _read_build(path: pathlib.Path) -> Build:
    data = path.read_bytes()
    return Build(path, hashlib.sha256(data).hexdigest(), MARKER in data)


def _read_version(path: pathlib.Path) -> str:
    return subprocess.run(
        [path.resolve(), "--version"], check=True, capture_output=True, text=True, timeout=60
    ).stdout.strip()
