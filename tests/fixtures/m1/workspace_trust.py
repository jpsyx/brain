"""Detects a frontend trust prompt in captured terminal output."""
from __future__ import annotations

TRUST_BANNER_MARKERS = (
    "do you trust",
    "trust this folder",
    "trust this workspace",
    "trust this project",
    "review hooks",
)


def has_trust_banner(output: bytes) -> bool:
    lower = output.decode("utf-8", errors="replace").lower()
    return any(marker in lower for marker in TRUST_BANNER_MARKERS)
