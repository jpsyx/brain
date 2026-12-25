#!/usr/bin/env python3
"""Says whether a change needs the live M1 and M2 matrices.

    scripts/gate_scope.py <base> [<head>]

`base` is the last commit whose matrices passed. Documentation and Brain's own
version number cannot change what the matrices observe, so a diff of only those
keeps the earlier evidence. Everything else needs a new run, including
`skills/` and `templates/`, which are compiled into the binary.
"""
from __future__ import annotations

import argparse
import pathlib
import re
import subprocess

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFESTS = ("Cargo.lock", "Cargo.toml")
# Brain's version, on a later line of the table that starts with its name.
BRAIN_VERSION = re.compile(r'^(name = "brain"\n(?:[^\[\n].*\n)*?version = ")[^"]*', re.MULTILINE)


def paths_needing_matrices(repo: pathlib.Path, base: str, head: str) -> list[str]:
    """The changed paths that can change what the live matrices observe."""
    changed = _git(repo, "diff", "--name-only", "--no-renames", "-z", base, head)
    return sorted(
        path
        for path in changed.split("\0")
        if path and not _is_docs(path) and not _is_version_bump(repo, base, head, path)
    )


def _is_docs(path: str) -> bool:
    return path.startswith("docs/") or ("/" not in path and path.endswith(".md"))


def _is_version_bump(repo: pathlib.Path, base: str, head: str, path: str) -> bool:
    if path not in MANIFESTS:
        return False
    before, after = (
        BRAIN_VERSION.sub(r"\1", _git(repo, "show", f"{revision}:{path}"))
        for revision in (base, head)
    )
    return before == after


def _git(repo: pathlib.Path, *args: str) -> str:
    return subprocess.run(
        ["git", *args], cwd=repo, check=True, capture_output=True, text=True
    ).stdout


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("base", help="the last commit whose live matrices passed")
    parser.add_argument("head", nargs="?", default="HEAD", help="the commit to check (HEAD)")
    args = parser.parse_args()
    paths = paths_needing_matrices(REPO_ROOT, args.base, args.head)
    if not paths:
        print("live matrices: not needed (only docs and Brain's version changed)")
        return 0
    print(f"live matrices: needed, {len(paths)} changed path(s) can affect them:")
    for path in paths[:10]:
        print(f"  {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
