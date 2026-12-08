#!/usr/bin/env bash
# Entry point for the `brain` CLI. Safe to run directly from anywhere: it
# resolves its own directory and hardcodes no machine-specific path.
#
# `brain` is a Rust binary that lives in this repo. On first run (or after the
# sources change) we build it with `cargo build --release`, then exec it,
# forwarding every argument. There are no shell-mutating one-shot commands, so
# the binary needs no wrapper protocol: this script only builds and execs.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BIN="$SCRIPT_DIR/target/release/brain"
MANIFEST="$SCRIPT_DIR/Cargo.toml"
SRC_DIR="$SCRIPT_DIR/src"
CRATES_DIR="$SCRIPT_DIR/crates"

needs_build=0
if [[ ! -x "$BIN" || "$MANIFEST" -nt "$BIN" ]]; then
  needs_build=1
elif [[ -n "$(find "$SRC_DIR" "$CRATES_DIR" \( -name '*.rs' -o -name 'Cargo.toml' \) -newer "$BIN" -print -quit 2>/dev/null)" ]]; then
  needs_build=1
fi

if (( needs_build )); then
  # Diagnostics go to stderr so stdout stays the command's own output.
  echo "Building brain CLI…" >&2
  if ( cd "$SCRIPT_DIR" && cargo build --release ) >&2; then
    echo "brain: rebuild complete" >&2
  else
    build_status=$?
    echo "brain: rebuild failed (cargo build --release exit status $build_status)" >&2
    echo "  Fix the build errors above, then run brain again." >&2
    exit "$build_status"
  fi
  # Cargo leaves the binary untouched when a change does not affect it (a
  # workspace crate brain does not depend on yet), so refresh the stamp or
  # every launch would rebuild.
  touch "$BIN"
fi

exec "$BIN" "$@"
