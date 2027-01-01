#!/usr/bin/env bash
# Install or update the command from this checkout.
set -euo pipefail

usage() {
  printf '%s\n' 'Install or update brain as an executable command.

Usage: ./install.sh [--name <command>] [--target-source <checkout>] [-h|--help]

Options:
  --name <command>  Command filename (default: brain).
  --target-source <checkout>  Build a local Brain source with this installer.
  -h, --help        Show this help without installing anything.

Environment:
  BIN_DIR          Installation directory (default: $HOME/.local/bin).

Examples:
  ./install.sh
  BIN_DIR="$HOME/bin" ./install.sh --name brain-dev'
}

for arg in "$@"; do
  case "$arg" in -h|--help) usage; exit 0 ;; esac
done

command_name="brain"
target_source=""
while (($#)); do
  case "$1" in
    --name)
      if (($# < 2)); then usage >&2; exit 2; fi
      command_name="$2"
      shift 2
      ;;
    --target-source)
      if (($# < 2)); then usage >&2; exit 2; fi
      target_source="$2"
      [[ -n "$target_source" ]] || { usage >&2; exit 2; }
      shift 2
      ;;
    *) usage >&2; exit 2 ;;
  esac
done
case "$command_name" in
  ''|[.-]*|*..*|*[!a-zA-Z0-9_.-]*) usage >&2; exit 2 ;;
esac
if ((${#command_name} > 100)); then usage >&2; exit 2; fi

# Owner-only installer log, opened only now that the arguments are known
# valid and non-help, so `--help` and invalid invocations create nothing.
# Logging never fails the install: every write is best-effort, and stdout
# stays exactly the one `installed ...` line.
INSTALL_LOG=""
install_log() {
  if [[ -n "$INSTALL_LOG" ]]; then
    printf '%s %s\n' "$(date '+%Y-%m-%dT%H:%M:%S' 2>/dev/null)" "$*" >>"$INSTALL_LOG" 2>/dev/null || true
  fi
}
if [[ -n "${HOME:-}" ]]; then
  install_log_dir="$HOME/.cache/brain/logs"
  if (umask 077; mkdir -p "$install_log_dir") 2>/dev/null; then
    chmod 700 "$install_log_dir" 2>/dev/null || true
    install_stamp="$(date '+%Y-%m-%dT%H-%M-%S' 2>/dev/null || printf 'unknown-time')"
    INSTALL_LOG="$install_log_dir/${install_stamp}__install__global__p$$.log"
    if ! (umask 077; : >"$INSTALL_LOG") 2>/dev/null; then
      INSTALL_LOG=""
    fi
  fi
fi
trap 'install_log "installer exit status=$?"' EXIT
install_log "installer start command=$command_name target_source=${target_source:-<this checkout>}"

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

SOURCE_DIR="${target_source:-$SCRIPT_DIR}"
if [[ ! -d "$SOURCE_DIR" || ! -f "$SOURCE_DIR/Cargo.toml" ]]; then
  echo 'error: target source must be a local Brain source directory.' >&2
  exit 1
fi
SOURCE_DIR="$(cd -- "$SOURCE_DIR" && pwd)"
if ! command -v python3 >/dev/null 2>&1; then
  echo "error: 'python3' not found; install Python 3 and retry." >&2
  exit 1
fi
# Prints the checkout's `rust-version` as X.Y.Z, or nothing if it is unreadable.
# A function, because bash 3.2 misreads quotes in a heredoc inside `$(...)`.
check_source_manifest() {
  python3 - "$SOURCE_DIR/Cargo.toml" <<'PYTHON'
import pathlib, re, sys
text = pathlib.Path(sys.argv[1]).read_text()
package = re.search(r'^\[package\]\s*$(.*?)(?=^\[|\Z)', text, re.M | re.S)
if not package or not re.search(r'^name\s*=\s*"brain"\s*$', package[1], re.M):
    sys.exit('error: target source package must be brain')
minimum = re.search(r'^rust-version\s*=\s*["\'](\d+\.\d+)(\.\d+)?["\']', package[1], re.M)
if minimum:
    print(minimum[1] + (minimum[2] or '.0'))
PYTHON
}
REQUIRED_RUST="$(check_source_manifest)"

# Where to install the binary. Callers may pass BIN_DIR; otherwise default to the
# conventional user bin dir. Resolved to an absolute path so the $PATH check
# below compares like with like.
BIN_DIR="${BIN_DIR:-$HOME/.local/bin}"
mkdir -p "$BIN_DIR"
BIN_DIR="$(cd -- "$BIN_DIR" && pwd)"
INSTALLED_BINARY="$BIN_DIR/$command_name"
if [[ -d "$INSTALLED_BINARY" ]]; then
  printf 'Cannot replace directory: %s\n' "$INSTALLED_BINARY" >&2
  exit 1
fi

brain_version() {
  local binary="$1"
  local output
  output="$("$binary" --version 2>/dev/null)" || return 1
  [[ "$output" =~ ^brain[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+)([-+][^[:space:]]+)?$ ]] || return 1
  printf '%s\n' "${BASH_REMATCH[1]}"
}

version_is_greater() {
  local left="$1"
  local right="$2"
  local left_major left_minor left_patch
  local right_major right_minor right_patch
  IFS=. read -r left_major left_minor left_patch <<< "$left"
  IFS=. read -r right_major right_minor right_patch <<< "$right"
  ((
    left_major > right_major ||
    (left_major == right_major && left_minor > right_minor) ||
    (left_major == right_major && left_minor == right_minor && left_patch > right_patch)
  ))
}

install_log "installing to $INSTALLED_BINARY from $SOURCE_DIR"
INSTALLED_VERSION=""
if [[ -e "$INSTALLED_BINARY" ]]; then
  if [[ ! -x "$INSTALLED_BINARY" ]]; then
    echo "error: existing $INSTALLED_BINARY is not executable; cannot determine its Brain version." >&2
    exit 1
  fi
  if ! INSTALLED_VERSION="$(brain_version "$INSTALLED_BINARY")"; then
    install_log "version detection failed: $INSTALLED_BINARY reported no supported Brain version"
    echo "error: existing $INSTALLED_BINARY did not report a supported Brain version." >&2
    exit 1
  fi
fi
install_log "installed version detected: ${INSTALLED_VERSION:-none}"

# brain builds from source, so a Rust toolchain is the one prerequisite. Say so
# plainly rather than letting the build die on "cargo: command not found".
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: 'cargo' not found; brain builds from source and needs a Rust toolchain." >&2
  echo "       Install one from https://rustup.rs, then re-run this script." >&2
  exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
  echo "error: 'python3' not found; brain's agent lifecycle hooks need Python 3." >&2
  echo "       Install Python 3 with your system package manager, then re-run this script." >&2
  exit 1
fi

# Cargo rejects an old compiler without saying how to fix it. Ask the compiler
# it will use, from the checkout so directory overrides apply; anything
# unreadable is left to cargo. Cargo ignores a `-nightly` style suffix.
rustc_report="$(cd "$SOURCE_DIR" && "${RUSTC:-${CARGO_BUILD_RUSTC:-rustc}}" --version 2>/dev/null </dev/null)" || rustc_report=""
if [[ -n "$REQUIRED_RUST" && "$rustc_report" =~ ^rustc[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+)([-[:space:]]|$) ]] &&
  version_is_greater "$REQUIRED_RUST" "${BASH_REMATCH[1]}"; then
  install_log "rust too old: detected=${BASH_REMATCH[1]} required=$REQUIRED_RUST"
  echo "error: Rust ${BASH_REMATCH[1]} is too old; this brain checkout needs Rust $REQUIRED_RUST or newer." >&2
  echo "       Update it with \`rustup update\`, then re-run this script." >&2
  exit 1
fi

echo "Building brain (release)…" >&2
# An explicit destination avoids stale artifacts when CARGO_TARGET_DIR is set.
BUILD_DIR="$SOURCE_DIR/target"
install_log "build start: cargo build --release --bin brain --target-dir $BUILD_DIR"
if (cd "$SOURCE_DIR" && cargo build --release --bin brain --target-dir "$BUILD_DIR") >&2; then
  install_log "build exit status=0"
else
  build_status=$?
  install_log "build exit status=$build_status"
  exit "$build_status"
fi

stage="$(mktemp -d "$BIN_DIR/.brain-install.XXXXXXXX")"
trap 'install_log "installer exit status=$?"; rm -rf -- "$stage"' EXIT
chmod 0700 "$stage"
trap 'exit 130' INT
trap 'exit 143' TERM
install -m 0755 "$BUILD_DIR/release/brain" "$stage/target"
if ! BUILT_VERSION="$(brain_version "$stage/target")"; then
  install_log "version detection failed: the built binary reported no supported Brain version"
  echo "error: built binary did not report a supported Brain version." >&2
  exit 1
fi
install_log "built version detected: $BUILT_VERSION"
sha256() {
  python3 - "$1" <<'PYTHON'
import hashlib, sys
with open(sys.argv[1], 'rb') as source:
    digest = hashlib.sha256()
    for chunk in iter(lambda: source.read(1024 * 1024), b''):
        digest.update(chunk)
print(digest.hexdigest())
PYTHON
}
expected_digest="$(sha256 "$stage/target")"
[[ "$expected_digest" =~ ^[0-9a-f]{64}$ ]] || { echo 'error: invalid target digest.' >&2; exit 1; }
installed_digest=""
if [[ -n "$INSTALLED_VERSION" ]]; then installed_digest="$(sha256 "$INSTALLED_BINARY")"; fi
coordinator_version="$BUILT_VERSION"
downgrade=false
if [[ -n "$INSTALLED_VERSION" ]] && version_is_greater "$INSTALLED_VERSION" "$BUILT_VERSION"; then
  downgrade=true
  coordinator_version="$INSTALLED_VERSION"
  install -m 0755 "$INSTALLED_BINARY" "$stage/helper"
else
  install -m 0755 "$stage/target" "$stage/helper"
fi
if [[ -z "$INSTALLED_VERSION" ]]; then
  install_branch="fresh-install"
elif $downgrade; then
  install_branch="downgrade"
elif [[ "$INSTALLED_VERSION" = "$BUILT_VERSION" ]]; then
  install_branch="reinstall"
else
  install_branch="upgrade"
fi
install_log "branch=$install_branch old=${INSTALLED_VERSION:-none} new=$BUILT_VERSION coordinator=$coordinator_version"
if $downgrade && ! version_is_greater 0.106.0 "$coordinator_version" && version_is_greater 0.106.14 "$coordinator_version"; then
  echo 'error: this installed coordinator cannot safely finalize a modern workspace downgrade.' >&2
  echo '       Run the current installer first, then retry the requested --target-source downgrade:' >&2
  printf '       BIN_DIR=%q %q --name %q\n' "$BIN_DIR" "$SCRIPT_DIR/install.sh" "$command_name" >&2
  exit 1
fi
refresh=false
if ! version_is_greater 0.102.25 "$coordinator_version"; then refresh=true; fi
if [[ -n "$target_source" ]] && version_is_greater 0.102.25 "$BUILT_VERSION" && { ! $downgrade || ! $refresh; }; then
  echo 'error: legacy target source requires an installed migration-capable Brain; use the current installer first.' >&2
  exit 1
fi
refresh_skills() {
  local replacement="${3:-}"
  local phase="$2"
  set -- __refresh-workspace-skills --target-binary "$1" \
    --target-version "$BUILT_VERSION" --phase "$2" \
    --expected-target-sha256 "$expected_digest"
  if ! version_is_greater 0.106.0 "$coordinator_version" && [[ -n "$INSTALLED_VERSION" ]]; then
    set -- "$@" --from-version "$INSTALLED_VERSION"
  fi
  if [[ "$phase" = prepare ]]; then
    set -- "$@" --recovery-binary "${recovery_binary}"
  fi
  if [[ -n "$replacement" ]]; then
    set -- "$@" --replace-binary "$replacement"
    if [[ -n "$installed_digest" ]]; then
      set -- "$@" --expected-installed-sha256 "$installed_digest"
    fi
  fi
  install_log "__refresh-workspace-skills phase=$phase target-version=$BUILT_VERSION"
  refresh_status=0
  "$stage/helper" "$@" || refresh_status=$?
  install_log "__refresh-workspace-skills phase=$phase exit status=$refresh_status"
  return "$refresh_status"
}
recovery_binary="$BUILD_DIR/release/brain"
if [[ -n "$INSTALLED_VERSION" ]]; then recovery_binary="$INSTALLED_BINARY"; fi
if ! version_is_greater 0.106.20 "$coordinator_version"; then
  echo "Checking interrupted workspace receives before installation preflight…" >&2
  refresh_skills "$stage/target" prepare
fi
if $refresh; then refresh_skills "$stage/target" preflight; fi
[[ "$(sha256 "$stage/target")" = "$expected_digest" ]] || { echo 'error: frozen target changed; installation stopped.' >&2; exit 1; }
if ! version_is_greater 0.106.14 "$coordinator_version"; then
  echo "Migrating and publishing brain ${BUILT_VERSION} before replacement…" >&2
  refresh_skills "$stage/target" apply "$INSTALLED_BINARY"
else
  if $downgrade; then
    echo "Migrating brain ${INSTALLED_VERSION} -> ${BUILT_VERSION} before downgrade…" >&2
    install_log "__migrate from $INSTALLED_VERSION to $BUILT_VERSION (downgrade, refresh=$refresh)"
    if $refresh; then
      migrate_status=0
      "$stage/helper" __migrate --from-version "$INSTALLED_VERSION" \
        --to-version "$BUILT_VERSION" --installer-refresh-protocol 1 || migrate_status=$?
    else
      migrate_status=0
      "$stage/helper" __migrate --from-version "$INSTALLED_VERSION" --to-version "$BUILT_VERSION" || migrate_status=$?
    fi
    install_log "__migrate exit status=$migrate_status"
    if ((migrate_status != 0)); then exit "$migrate_status"; fi
  else
    MIGRATION_FROM="${INSTALLED_VERSION:-$BUILT_VERSION}"
    echo "Migrating brain ${MIGRATION_FROM} -> ${BUILT_VERSION} before replacement…" >&2
    install_log "__migrate from $MIGRATION_FROM to $BUILT_VERSION"
    migrate_status=0
    "$stage/helper" __migrate --from-version "$MIGRATION_FROM" --to-version "$BUILT_VERSION" || migrate_status=$?
    install_log "__migrate exit status=$migrate_status"
    if ((migrate_status != 0)); then exit "$migrate_status"; fi
  fi
  # Publish the compatible generation while the modern executable remains available
  # to recover any interrupted package transaction.
  if $refresh; then refresh_skills "$stage/target" apply; fi
  [[ "$(sha256 "$stage/target")" = "$expected_digest" ]] || { echo 'error: frozen target changed; installation stopped.' >&2; exit 1; }
  mv -f -- "$stage/target" "$INSTALLED_BINARY"
fi
[[ -f "$INSTALLED_BINARY" && ! -L "$INSTALLED_BINARY" && -x "$INSTALLED_BINARY" ]] || { echo 'error: installed target is not a regular executable.' >&2; exit 1; }
[[ "$(sha256 "$INSTALLED_BINARY")" = "$expected_digest" ]] || { echo 'error: installed target digest changed.' >&2; exit 1; }
[[ "$(brain_version "$INSTALLED_BINARY")" = "$BUILT_VERSION" ]] || { echo 'error: installed target version changed.' >&2; exit 1; }

install_log "installed $command_name -> $INSTALLED_BINARY version=$BUILT_VERSION branch=$install_branch"
echo "installed $command_name -> $INSTALLED_BINARY"

# A binary nobody can invoke is not an install. Say so, with the fix.
case ":${PATH}:" in
  *":$BIN_DIR:"*) ;;
  *)
    echo >&2
    echo "note: $BIN_DIR is not on your \$PATH, so \`$command_name\` won't be found yet." >&2
    echo "      Add it to your shell startup file, e.g.:" >&2
    echo "        echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> ~/.zshrc   # or ~/.bashrc" >&2
    ;;
esac
