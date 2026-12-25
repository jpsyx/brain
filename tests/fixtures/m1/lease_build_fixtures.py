"""Stand-in `brain` binaries for the offline lease-build and scheduler tests."""
from __future__ import annotations

import pathlib

if __package__:
    from .lease_build import MARKER
else:
    from lease_build import MARKER


def write_brain(path: pathlib.Path, *, leased: bool = False, version: str = "1.0.0") -> pathlib.Path:
    """An executable that reports `version` and, when `leased`, holds the build's marker."""
    marker = MARKER.decode() if leased else "shipped"
    path.write_text(f"#!/bin/sh\n# {marker}\necho 'brain {version}'\n")
    path.chmod(0o755)
    return path
