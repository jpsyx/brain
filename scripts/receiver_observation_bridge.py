#!/usr/bin/env python3
"""Write content-free receiver lifecycle observations for Brain."""
from __future__ import annotations

import enum
import fcntl
import json
import os
import pathlib
import stat
import sys
import time
import unicodedata
import uuid


VERSION = 1
MAX_SNAPSHOT_BYTES = 4096
MAX_REVISION = (1 << 63) - 1
MAX_TIMESTAMP = (1 << 64) - 1
MAX_IDENTIFIER_BYTES = 256
FIELDS = {
    "version",
    "revision",
    "phase",
    "job_token",
    "instance_id",
    "session_id",
    "turn_id",
    "accepted_at_unix_ms",
    "progressing_at_unix_ms",
    "latest_progress_at_unix_ms",
    "completed_at_unix_ms",
}
AUTHORIZATION_FIELDS = {
    "version",
    "job_token",
    "instance_id",
    "session_id",
    "accepted_turn_id",
}


class TransitionOutcome(enum.Enum):
    WRITE = "write"
    EXACT_TERMINAL_NO_MUTATION = "exact_terminal_no_mutation"
    REJECTED = "rejected"



def _hook_log(event: str, reason: str) -> None:
    """Best-effort content-free daily hook log. Never raises, never prints."""
    try:
        import datetime
        import fcntl

        logs_dir = os.path.join(os.path.expanduser("~"), ".cache", "brain", "logs")
        os.makedirs(logs_dir, mode=0o700, exist_ok=True)
        try:
            os.chmod(logs_dir, 0o700)
        except OSError:
            pass
        raw = (os.environ.get("BRAIN_WORKSPACE") or "global").lower()
        slug = "".join(c if c.isascii() and (c.islower() or c.isdigit()) else "-" for c in raw)
        slug = "-".join(part for part in slug.split("-") if part)[:48].rstrip("-") or "global"
        date = datetime.date.today().isoformat()
        log_path = os.path.join(logs_dir, f"{date}T00-00-00__hook__{slug}__daily.log")
        descriptor = os.open(log_path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
        try:
            fcntl.flock(descriptor, fcntl.LOCK_EX)
            stamp = datetime.datetime.now().astimezone().strftime("%Y-%m-%dT%H:%M:%S%z")
            kind = os.environ.get("BRAIN_AGENT_KIND") or "unknown"
            line = f"{stamp} hook event={event} reason={reason} frontend={kind}\n"
            os.write(descriptor, line.encode())
        finally:
            os.close(descriptor)
    except Exception:
        pass

def canonical_token(value: object) -> str | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = uuid.UUID(value)
    except (ValueError, AttributeError):
        return None
    rendered = str(parsed)
    return rendered if rendered == value else None


def terminal_marker_matches(prompt: object, token: str) -> bool:
    if not isinstance(prompt, str):
        return False
    lines = prompt.splitlines()
    return bool(lines) and lines[-1] == f"<!-- brain:receiver-job-token={token} -->"


def confined_io_available() -> bool:
    return (
        os.name == "posix"
        and hasattr(os, "geteuid")
        and hasattr(os, "fchmod")
        and all(hasattr(os, name) for name in ("O_CLOEXEC", "O_DIRECTORY", "O_NOFOLLOW"))
        and os.open in os.supports_dir_fd
        and os.mkdir in os.supports_dir_fd
        and os.rename in os.supports_dir_fd
        and os.stat in os.supports_dir_fd
        and os.unlink in os.supports_dir_fd
    )


def valid_directory(value: os.stat_result, owner_only: bool) -> bool:
    return (
        stat.S_ISDIR(value.st_mode)
        and (not owner_only or value.st_uid == os.geteuid())
        and (not owner_only or stat.S_IMODE(value.st_mode) & 0o077 == 0)
    )


def _read_private_json(path: str, max_bytes: int) -> dict | None:
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(path, flags)
    except OSError:
        return None
    try:
        st = os.fstat(fd)
        if (
            not stat.S_ISREG(st.st_mode)
            or st.st_nlink != 1
            or (stat.S_IMODE(st.st_mode) & 0o777) != 0o600
            or st.st_uid != os.getuid()
        ):
            return None
        raw = os.read(fd, max_bytes)
    except OSError:
        return None
    finally:
        os.close(fd)
    try:
        parsed = json.loads(raw.decode("utf-8"))
    except Exception:
        return None
    return parsed if isinstance(parsed, dict) else None


def _read_binding_receipt(lifecycle_dir: str, expected_nonce: str) -> str | None:
    receipt = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.json"), 8192)
    if receipt and receipt.get("launch_nonce") == expected_nonce:
        sid = receipt.get("session_id")
        if isinstance(sid, str) and sid:
            return sid
    return None


def _read_pending_receipt(lifecycle_dir: str, expected_nonce: str) -> tuple[str, str] | None:
    pending = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.pending.json"), 8192)
    if not pending or pending.get("launch_nonce") != expected_nonce:
        return None
    src, dst = pending.get("from_session_id"), pending.get("to_session_id")
    if isinstance(src, str) and src and isinstance(dst, str) and dst:
        return src, dst
    return None


def _grant_is_current(
    agent_kind: str,
    instance_id: str,
    session_id: str | None = None,
    db_conn: sqlite3.Connection | None = None,
) -> bool:
    """Verify the private 0600 per-launch grant when BRAIN_LIFECYCLE_DIR or BRAIN_LAUNCH_NONCE is set."""
    lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
    nonce = os.environ.get("BRAIN_LAUNCH_NONCE")
    if not lifecycle_dir or not nonce or not os.path.isabs(lifecycle_dir):
        return False
    try:
        dir_st = os.lstat(lifecycle_dir)
        if not stat.S_ISDIR(dir_st.st_mode) or stat.S_ISLNK(dir_st.st_mode) or dir_st.st_uid != os.getuid():
            return False
    except OSError:
        return False
    grant = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
    if not grant or grant.get("schema_version") != 1 or grant.get("launch_nonce") != nonce:
        return False
    generation = grant.get("generation")
    if not isinstance(generation, int) or isinstance(generation, bool) or generation < 1:
        return False
    if grant.get("role") != "receiver":
        return False
    owner_lock_id = grant.get("owner_lock_id")
    if not isinstance(owner_lock_id, str) or not owner_lock_id:
        return False
    owner_lock_path = os.path.join(os.path.dirname(lifecycle_dir), "owner.lock")
    lock_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        lock_fd = os.open(owner_lock_path, lock_flags)
    except OSError:
        return False
    try:
        lock_st = os.fstat(lock_fd)
        if not stat.S_ISREG(lock_st.st_mode) or lock_st.st_uid != os.getuid():
            return False
        if f"{lock_st.st_dev}:{lock_st.st_ino}" != owner_lock_id:
            return False
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            pass
        except OSError:
            return False
        else:
            try:
                fcntl.flock(lock_fd, fcntl.LOCK_UN)
            except OSError:
                pass
            return False
    finally:
        os.close(lock_fd)
    if grant.get("frontend") != agent_kind or grant.get("instance_id") != instance_id:
        return False
    workspace_id = os.environ.get("BRAIN_WORKSPACE_ID")
    actor_id = os.environ.get("BRAIN_ACTOR_ID")
    channel = os.environ.get("BRAIN_CHANNEL")
    response_id = os.environ.get("BRAIN_RESPONSE_ID")
    pid_raw = os.environ.get("BRAIN_PID", "")
    pid = int(pid_raw) if pid_raw.isdigit() else None
    if not workspace_id or grant.get("workspace_id") != workspace_id:
        return False
    if not actor_id or grant.get("actor_id") != actor_id:
        return False
    if not channel or channel == "interactive" or grant.get("channel") != channel:
        return False
    if not response_id or grant.get("response_id") != response_id:
        return False
    grant_pid = grant.get("pid")
    if not isinstance(grant_pid, int) or isinstance(grant_pid, bool) or grant_pid <= 0 or pid != grant_pid:
        return False
    expected_native = grant.get("expected_native_id")
    if isinstance(expected_native, str) and expected_native and session_id:
        active_expected = _read_binding_receipt(lifecycle_dir, nonce) or expected_native
        if db_conn is not None:
            pending = _read_pending_receipt(lifecycle_dir, nonce)
            if pending is not None and pending[0] == active_expected:
                if db_conn.execute(
                    "SELECT 1 FROM brain_sessions AS s WHERE s.agent_kind = ? AND s.workspace_id = ? "
                    "AND s.actor_id = ? AND s.channel = ? AND s.brain_instance_id = ? AND s.locked_pid = ? "
                    "AND s.agent_session_id = ? AND EXISTS (SELECT 1 FROM receiver_session_registrations AS r "
                    "WHERE r.workspace_id = s.workspace_id AND r.agent_kind = s.agent_kind "
                    "AND r.actor_id = s.actor_id AND r.channel = s.channel "
                    "AND r.brain_instance_id = s.brain_instance_id) LIMIT 1",
                    (agent_kind, workspace_id, actor_id, channel, instance_id, pid, pending[1]),
                ).fetchone():
                    active_expected = pending[1]
        if session_id != active_expected:
            return False
    return True


def open_confined_parent(path: pathlib.Path) -> int | None:
    if not confined_io_available() or not path.is_absolute() or path.name in ("", ".", ".."):
        return None
    parts = path.parent.parts
    if not parts or parts[0] != "/" or any(part in ("", ".", "..") for part in parts[1:]):
        return None
    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_DIRECTORY | os.O_NOFOLLOW
    try:
        descriptor = os.open("/", flags)
    except OSError:
        return None
    keep_open = False
    try:
        for index, part in enumerate(parts[1:], start=1):
            owner_only = index >= len(parts) - 2
            try:
                child = os.open(part, flags, dir_fd=descriptor)
            except FileNotFoundError:
                if not valid_directory(os.fstat(descriptor), True):
                    return None
                os.mkdir(part, 0o700, dir_fd=descriptor)
                child = os.open(part, flags, dir_fd=descriptor)
            facts = os.fstat(child)
            if (
                owner_only
                and stat.S_ISDIR(facts.st_mode)
                and facts.st_uid == os.geteuid()
                and stat.S_IMODE(facts.st_mode) & 0o077 != 0
            ):
                os.fchmod(child, 0o700)
                facts = os.fstat(child)
            if not valid_directory(facts, owner_only):
                os.close(child)
                return None
            os.close(descriptor)
            descriptor = child
        keep_open = True
        return descriptor
    except OSError:
        return None
    finally:
        if not keep_open:
            os.close(descriptor)


def same_entry(directory: int, name: str, identity: os.stat_result) -> bool:
    try:
        current = os.stat(name, dir_fd=directory, follow_symlinks=False)
    except OSError:
        return False
    return opened_file_facts(current) == opened_file_facts(identity)


def owner_only_lock(directory: int, name: str, create: bool = True) -> int | None:
    flags = os.O_RDWR | os.O_CLOEXEC | os.O_NOFOLLOW
    try:
        if create:
            try:
                descriptor = os.open(
                    name,
                    flags | os.O_CREAT | os.O_EXCL,
                    0o600,
                    dir_fd=directory,
                )
            except FileExistsError:
                descriptor = os.open(name, flags, dir_fd=directory)
        else:
            descriptor = os.open(name, flags, dir_fd=directory)
        facts = os.fstat(descriptor)
        if not valid_opened_file(facts) or not same_entry(directory, name, facts):
            os.close(descriptor)
            return None
        return descriptor
    except OSError:
        return None


def read_authorization(descriptor: int) -> tuple[bool, dict[str, object] | None]:
    try:
        before = os.fstat(descriptor)
        if not valid_opened_file(before):
            return False, None
        os.lseek(descriptor, 0, os.SEEK_SET)
        encoded = os.read(descriptor, MAX_SNAPSHOT_BYTES + 1)
        after = os.fstat(descriptor)
        if (
            not valid_opened_file(after)
            or opened_file_facts(before) != opened_file_facts(after)
            or len(encoded) != before.st_size
        ):
            return False, None
    except OSError:
        return False, None
    if not encoded:
        return True, None
    try:
        value = json.loads(encoded, object_pairs_hook=unique_object)
    except (UnicodeDecodeError, ValueError):
        return False, None
    if (
        not isinstance(value, dict)
        or set(value) != AUTHORIZATION_FIELDS
        or value.get("version") != VERSION
        or canonical_token(value.get("job_token")) is None
        or canonical_token(value.get("instance_id")) is None
        or not valid_identifier(value.get("session_id"))
        or not valid_identifier(value.get("accepted_turn_id"))
    ):
        return False, None
    return True, value


def write_authorization(
    descriptor: int,
    authorization: dict[str, object] | None,
) -> bool:
    encoded = b""
    if authorization is not None:
        encoded = json.dumps(
            authorization,
            separators=(",", ":"),
            sort_keys=True,
        ).encode("utf-8")
    if len(encoded) > MAX_SNAPSHOT_BYTES:
        return False
    try:
        os.ftruncate(descriptor, 0)
        os.lseek(descriptor, 0, os.SEEK_SET)
        written = 0
        while written < len(encoded):
            count = os.write(descriptor, encoded[written:])
            if count <= 0:
                return False
            written += count
        os.fsync(descriptor)
        return valid_opened_file(os.fstat(descriptor))
    except OSError:
        return False


def authorization_for(
    token: str,
    instance: str,
    session: str,
    accepted_turn_id: str,
) -> dict[str, object]:
    return {
        "version": VERSION,
        "job_token": token,
        "instance_id": instance,
        "session_id": session,
        "accepted_turn_id": accepted_turn_id,
    }


def same_authorization_scope(
    authorization: dict[str, object],
    token: str,
    instance: str,
    session: str,
) -> bool:
    return (
        authorization.get("job_token") == token
        and authorization.get("instance_id") == instance
        and authorization.get("session_id") == session
    )


def accepted_turn_id(payload: dict[str, object], kind: str) -> object:
    if kind == "claude":
        return payload.get("prompt_id")
    if kind in ("codex", "opencode", "pi"):
        return payload.get("turn_id")
    return None


def write_snapshot(directory: int, name: str, snapshot: dict[str, object]) -> bool:
    body = json.dumps(snapshot, separators=(",", ":"), sort_keys=True)
    encoded = body.encode("utf-8")
    if len(encoded) > MAX_SNAPSHOT_BYTES:
        return False
    temporary_name = None
    descriptor = None
    temporary_identity = None
    try:
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW
        for _ in range(32):
            candidate = f".{name}.{uuid.uuid4().hex}.tmp"
            try:
                descriptor = os.open(candidate, flags, 0o600, dir_fd=directory)
                temporary_name = candidate
                break
            except FileExistsError:
                continue
        if descriptor is None or temporary_name is None:
            return False
        with os.fdopen(descriptor, "wb") as output:
            output.write(encoded)
            output.flush()
            os.fsync(output.fileno())
        descriptor = None
        temporary_identity = os.stat(
            temporary_name,
            dir_fd=directory,
            follow_symlinks=False,
        )
        if not valid_opened_file(temporary_identity):
            return False
        os.replace(
            temporary_name,
            name,
            src_dir_fd=directory,
            dst_dir_fd=directory,
        )
        if not same_entry(directory, name, temporary_identity):
            return False
        os.fsync(directory)
        return True
    except BaseException:
        if descriptor is not None:
            try:
                os.close(descriptor)
            except OSError:
                pass
        raise
    finally:
        if (
            temporary_name is not None
            and temporary_identity is not None
            and same_entry(directory, temporary_name, temporary_identity)
        ):
            try:
                os.unlink(temporary_name, dir_fd=directory)
            except OSError:
                pass


def valid_identifier(value: object) -> bool:
    return (
        isinstance(value, str)
        and bool(value)
        and len(value.encode("utf-8")) <= MAX_IDENTIFIER_BYTES
        and not any(unicodedata.category(character) == "Cc" for character in value)
    )


def valid_timestamp(value: object) -> bool:
    return type(value) is int and 0 <= value <= MAX_TIMESTAMP


def unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    value: dict[str, object] = {}
    for key, item in pairs:
        if key in value:
            raise ValueError("duplicate JSON field")
        value[key] = item
    return value


def opened_file_facts(value: os.stat_result) -> tuple[int, int, int, int, int]:
    return (
        value.st_dev,
        value.st_ino,
        stat.S_IFMT(value.st_mode),
        stat.S_IMODE(value.st_mode),
        value.st_size,
    )


def valid_opened_file(value: os.stat_result) -> bool:
    return (
        stat.S_ISREG(value.st_mode)
        and value.st_uid == os.geteuid()
        and stat.S_IMODE(value.st_mode) & 0o077 == 0
        and 0 <= value.st_size <= MAX_SNAPSHOT_BYTES
    )


def valid_snapshot(value: object) -> bool:
    if not isinstance(value, dict) or set(value) != FIELDS:
        return False
    if type(value.get("version")) is not int or value["version"] != VERSION:
        return False
    revision = value.get("revision")
    if type(revision) is not int or not 1 <= revision <= MAX_REVISION:
        return False
    if canonical_token(value.get("job_token")) is None:
        return False
    if canonical_token(value.get("instance_id")) is None:
        return False
    if not valid_identifier(value.get("session_id")):
        return False
    turn_id = value.get("turn_id")
    if turn_id is not None and not valid_identifier(turn_id):
        return False
    timestamps = [
        value.get("accepted_at_unix_ms"),
        value.get("progressing_at_unix_ms"),
        value.get("latest_progress_at_unix_ms"),
        value.get("completed_at_unix_ms"),
    ]
    if any(timestamp is not None and not valid_timestamp(timestamp) for timestamp in timestamps):
        return False
    accepted, progressing, latest_progress, completed = timestamps
    phase = value.get("phase")
    consistent = (
        phase == "accepted"
        and accepted is not None
        and progressing is None
        and latest_progress is None
        and completed is None
    ) or (
        phase == "progressing"
        and accepted is not None
        and progressing is not None
        and latest_progress is not None
        and completed is None
    ) or (
        phase == "completed"
        and completed is not None
        and not (accepted is None and progressing is not None)
        and (progressing is None) == (latest_progress is None)
    )
    present = [timestamp for timestamp in timestamps if timestamp is not None]
    return consistent and present == sorted(present)


def read_snapshot(directory: int, name: str) -> tuple[bool, dict[str, object] | None]:
    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW
    for flag in ("O_NONBLOCK", "O_NOCTTY"):
        flags |= getattr(os, flag, 0)
    try:
        descriptor = os.open(name, flags, dir_fd=directory)
    except FileNotFoundError:
        return True, None
    except OSError:
        return False, None
    try:
        before = os.fstat(descriptor)
        if not valid_opened_file(before):
            return False, None
        try:
            entry_before = os.stat(name, dir_fd=directory, follow_symlinks=False)
        except OSError:
            return False, None
        if opened_file_facts(entry_before) != opened_file_facts(before):
            return False, None
        encoded = os.read(descriptor, MAX_SNAPSHOT_BYTES + 1)
        after = os.fstat(descriptor)
        try:
            entry_after = os.stat(name, dir_fd=directory, follow_symlinks=False)
        except OSError:
            return False, None
        if (
            not valid_opened_file(after)
            or opened_file_facts(before) != opened_file_facts(after)
            or opened_file_facts(after) != opened_file_facts(entry_after)
            or len(encoded) != before.st_size
        ):
            return False, None
    except OSError:
        return False, None
    finally:
        os.close(descriptor)
    try:
        value = json.loads(encoded, object_pairs_hook=unique_object)
    except (UnicodeDecodeError, ValueError):
        return False, None
    return (True, value) if valid_snapshot(value) else (False, None)


def same_scope(snapshot: dict[str, object], token: str, instance: str, session: str) -> bool:
    return (
        snapshot.get("job_token") == token
        and snapshot.get("instance_id") == instance
        and snapshot.get("session_id") == session
    )


def accepted_snapshot(token: str, instance: str, session: str, now: int) -> dict[str, object]:
    return {
        "version": VERSION,
        "revision": 1,
        "phase": "accepted",
        "job_token": token,
        "instance_id": instance,
        "session_id": session,
        "turn_id": None,
        "accepted_at_unix_ms": now,
        "progressing_at_unix_ms": None,
        "latest_progress_at_unix_ms": None,
        "completed_at_unix_ms": None,
    }


def next_snapshot(
    current: dict[str, object] | None,
    phase: str,
    token: str,
    instance: str,
    session: str,
    turn_id: object,
    now: int,
) -> tuple[TransitionOutcome, dict[str, object] | None]:
    if phase == "accepted":
        if current is None:
            updated = accepted_snapshot(token, instance, session, now)
            if valid_snapshot(updated):
                return TransitionOutcome.WRITE, updated
        return TransitionOutcome.REJECTED, None
    if phase == "completed" and current is None:
        updated = {
            "version": VERSION,
            "revision": 1,
            "phase": "completed",
            "job_token": token,
            "instance_id": instance,
            "session_id": session,
            "turn_id": turn_id if valid_identifier(turn_id) else None,
            "accepted_at_unix_ms": None,
            "progressing_at_unix_ms": None,
            "latest_progress_at_unix_ms": None,
            "completed_at_unix_ms": now,
        }
        if valid_snapshot(updated):
            return TransitionOutcome.WRITE, updated
        return TransitionOutcome.REJECTED, None
    if current is None or not same_scope(current, token, instance, session):
        return TransitionOutcome.REJECTED, None
    if phase == "completed" and current.get("phase") == "completed":
        return TransitionOutcome.EXACT_TERMINAL_NO_MUTATION, None
    if current["revision"] >= MAX_REVISION:
        if phase == "completed" and current.get("phase") in ("accepted", "progressing"):
            return TransitionOutcome.EXACT_TERMINAL_NO_MUTATION, None
        return TransitionOutcome.REJECTED, None
    prior_timestamps = [
        timestamp
        for timestamp in (
            current.get("accepted_at_unix_ms"),
            current.get("progressing_at_unix_ms"),
            current.get("latest_progress_at_unix_ms"),
            current.get("completed_at_unix_ms"),
        )
        if valid_timestamp(timestamp)
    ]
    monotonic_now = max([now, *prior_timestamps])
    if phase == "progressing" and current.get("phase") == "accepted":
        updated = dict(current)
        updated.update(
            revision=current["revision"] + 1,
            phase="progressing",
            turn_id=turn_id if valid_identifier(turn_id) else None,
            progressing_at_unix_ms=monotonic_now,
            latest_progress_at_unix_ms=monotonic_now,
        )
        if valid_snapshot(updated):
            return TransitionOutcome.WRITE, updated
        return TransitionOutcome.REJECTED, None
    if phase == "progressing" and current.get("phase") == "progressing":
        latest_progress = current.get("latest_progress_at_unix_ms")
        if (
            not valid_identifier(turn_id)
            or turn_id == current.get("turn_id")
            or not valid_timestamp(latest_progress)
            or now <= latest_progress
        ):
            return TransitionOutcome.REJECTED, None
        updated = dict(current)
        updated.update(
            revision=current["revision"] + 1,
            turn_id=turn_id,
            latest_progress_at_unix_ms=now,
        )
        if valid_snapshot(updated):
            return TransitionOutcome.WRITE, updated
        return TransitionOutcome.REJECTED, None
    if phase == "completed" and current.get("phase") in ("accepted", "progressing"):
        updated = dict(current)
        updated.update(
            revision=current["revision"] + 1,
            phase="completed",
            turn_id=(
                turn_id
                if valid_identifier(turn_id)
                else current.get("turn_id")
            ),
            completed_at_unix_ms=monotonic_now,
        )
        if valid_snapshot(updated):
            return TransitionOutcome.WRITE, updated
        return TransitionOutcome.REJECTED, None
    return TransitionOutcome.REJECTED, None


def main() -> bool:
    token = canonical_token(os.environ.get("BRAIN_RECEIVER_JOB_TOKEN"))
    observation_path = os.environ.get("BRAIN_RECEIVER_OBSERVATION_PATH")
    instance_id = canonical_token(os.environ.get("BRAIN_INSTANCE_ID"))
    agent_kind = os.environ.get("BRAIN_AGENT_KIND")
    if (
        not token
        or not observation_path
        or not instance_id
        or agent_kind not in ("claude", "codex", "opencode", "pi")
    ):
        _hook_log("observation", "missing-env")
        return False
    try:
        payload = json.load(sys.stdin)
    except Exception as error:
        _hook_log("observation", f"bad-stdin-{type(error).__name__}")
        return False
    if not isinstance(payload, dict):
        _hook_log("observation", "bad-payload")
        return False
    if (
        payload.get("agent_id")
        or payload.get("parent_session_id")
        or payload.get("parentID")
        or payload.get("parent_id")
    ):
        _hook_log("observation", "parent-ignored")
        return False
    session_id = payload.get("session_id")
    if not session_id and os.environ.get("BRAIN_AGENT_KIND") == "codex":
        session_id = payload.get("thread_id")
    if not valid_identifier(session_id):
        _hook_log("observation", "bad-session")
        return False
    event = payload.get("hook_event_name")
    if event == "UserPromptSubmit":
        marker_matches = terminal_marker_matches(payload.get("prompt"), token)
        phase = "accepted" if marker_matches else "revoked"
        turn_id = accepted_turn_id(payload, agent_kind)
        if marker_matches and not valid_identifier(turn_id):
            _hook_log("observation", "bad-turn")
            return False
    elif event == "PostToolUse":
        phase = "progressing"
        turn_id = accepted_turn_id(payload, agent_kind)
        if not valid_identifier(turn_id) or not valid_identifier(payload.get("tool_use_id")):
            _hook_log("observation", "bad-tool")
            return False
    elif event == "Stop":
        phase = "completed"
        turn_id = payload.get("turn_id")
    else:
        _hook_log("observation", "bad-event")
        return False

    # Global lock hierarchy (C1): ALWAYS acquire state.db BEGIN IMMEDIATE
    # BEFORE <observation_path>.lock flock (matching agent_session_stop_hook.py)
    # so concurrent PostToolUse and Stop hooks can never AB-BA deadlock.
    db_conn = None
    db_path = os.environ.get("BRAIN_STATE_DB")
    parent_holds_lock = (
        phase == "completed" and "--parent-holds-db-lock" in sys.argv[1:]
    )
    if not parent_holds_lock:
        if not db_path:
            _hook_log("observation", "missing-state-db")
            return False
        import sqlite3
        try:
            db_conn = sqlite3.connect(db_path, timeout=5, isolation_level=None)
            db_conn.execute("PRAGMA busy_timeout = 5000;")
            db_conn.execute("BEGIN IMMEDIATE")
        except Exception as error:
            _hook_log("observation", f"db-lock-{type(error).__name__}")
            if db_conn is not None:
                try:
                    db_conn.close()
                except Exception:
                    pass
            return False

    target = pathlib.Path(observation_path)
    directory = open_confined_parent(target)
    if directory is None:
        _hook_log("observation", "no-parent-dir")
        if db_conn is not None:
            try:
                db_conn.rollback()
                db_conn.close()
            except Exception:
                pass
        return False
    descriptor = owner_only_lock(
        directory,
        f"{target.name}.lock",
        create=phase != "revoked",
    )
    if descriptor is None:
        _hook_log("observation", "no-lock")
        os.close(directory)
        if db_conn is not None:
            try:
                db_conn.rollback()
                db_conn.close()
            except Exception:
                pass
        return False
    try:
        fcntl.flock(descriptor, fcntl.LOCK_EX)
        try:
            if not _grant_is_current(agent_kind, instance_id, session_id, db_conn=db_conn):
                _hook_log("observation", "grant-revoked")
                if db_conn is not None:
                    db_conn.rollback()
                return False
            authorization_is_trusted, authorization = read_authorization(descriptor)
            if not authorization_is_trusted:
                _hook_log("observation", "untrusted-auth")
                if db_conn is not None:
                    db_conn.rollback()
                return False
            if phase == "revoked":
                if authorization is not None and same_authorization_scope(
                    authorization,
                    token,
                    instance_id,
                    session_id,
                ):
                    write_authorization(descriptor, None)
                _hook_log("observation", "revoked")
                if db_conn is not None:
                    db_conn.commit()
                return False
            if phase == "progressing" and (
                authorization is None
                or not same_authorization_scope(
                    authorization,
                    token,
                    instance_id,
                    session_id,
                )
                or authorization.get("accepted_turn_id") != turn_id
            ):
                _hook_log("observation", "progress-unauthorized")
                if db_conn is not None:
                    db_conn.rollback()
                return False
            now = time.time_ns() // 1_000_000
            prior_is_trusted, current = read_snapshot(directory, target.name)
            if not prior_is_trusted:
                _hook_log("observation", "untrusted-snapshot")
                if db_conn is not None:
                    db_conn.rollback()
                return False
            outcome, updated = next_snapshot(
                current,
                phase,
                token,
                instance_id,
                session_id,
                payload.get("tool_use_id") if phase == "progressing" else turn_id,
                now,
            )
            if outcome is TransitionOutcome.WRITE:
                if updated is None or not valid_snapshot(updated):
                    _hook_log("observation", "invalid-update")
                    if db_conn is not None:
                        db_conn.rollback()
                    return False
                if not write_snapshot(directory, target.name, updated):
                    _hook_log("observation", "write-failed")
                    if db_conn is not None:
                        db_conn.rollback()
                    return False
                _hook_log("observation", phase)
                if phase == "accepted":
                    wrote_auth = write_authorization(
                        descriptor,
                        authorization_for(
                            token,
                            instance_id,
                            session_id,
                            turn_id,
                        ),
                    )
                    if db_conn is not None:
                        db_conn.commit()
                    return wrote_auth
                if db_conn is not None:
                    db_conn.commit()
                return True
            if outcome is TransitionOutcome.EXACT_TERMINAL_NO_MUTATION:
                _hook_log("observation", "exact-terminal")
                if db_conn is not None:
                    db_conn.commit()
                return True
            _hook_log("observation", "rejected-transition")
            if db_conn is not None:
                db_conn.rollback()
            return False
        finally:
            if db_conn is not None:
                try:
                    db_conn.close()
                except Exception:
                    pass
    finally:
        os.close(descriptor)
        os.close(directory)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        succeeded = main()
    except Exception as bridge_error:
        _hook_log("observation", f"error-{type(bridge_error).__name__}")
        succeeded = False
    if "--require-write" in sys.argv[1:] and not succeeded:
        raise SystemExit(1)
