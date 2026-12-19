#!/usr/bin/env python3
"""Record a frontend's final assistant message when its session stops."""
from __future__ import annotations

import json
import os
import pathlib
import sqlite3
import stat
import subprocess
import sys
import tempfile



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

def assistant_text(content: object) -> str:
    """Join the text blocks of one assistant message's content."""
    if isinstance(content, str):
        return content
    if not isinstance(content, list):
        return ""
    parts = []
    for block in content:
        if isinstance(block, dict) and block.get("type") == "text":
            value = block.get("text")
            if isinstance(value, str) and value:
                parts.append(value)
    return "\n\n".join(parts)


def transcript_final_message(transcript_path: object) -> str | None:
    """Read the last assistant text message from a Claude transcript JSONL.

    Each line is one event; assistant turns carry
    `{"type": "assistant", "message": {"role": "assistant", "content": [...]}}`
    with `text` blocks holding the spoken reply. Returns the last such message
    that has any text, or None when the transcript is unreadable or has none.
    """
    if not isinstance(transcript_path, str) or not transcript_path:
        return None
    try:
        with open(transcript_path, encoding="utf-8") as handle:
            lines = handle.readlines()
    except OSError:
        return None
    latest = None
    for line in lines:
        line = line.strip()
        if not line:
            continue
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if not isinstance(record, dict) or record.get("type") != "assistant":
            continue
        message = record.get("message")
        if not isinstance(message, dict) or message.get("role") != "assistant":
            continue
        text = assistant_text(message.get("content"))
        if text.strip():
            latest = text
    return latest


def resolve_final_message(payload: dict, agent_kind: str) -> str | None:
    """The turn's final assistant text, preferring the payload convenience
    field and falling back to the transcript so a Claude Code build that omits
    `last_assistant_message` still delivers instead of silently no-op'ing."""
    candidate = payload.get("last_assistant_message")
    if isinstance(candidate, str) and candidate.strip():
        return candidate
    if agent_kind != "claude":
        return None
    fallback = transcript_final_message(payload.get("transcript_path"))
    if fallback and fallback.strip():
        return fallback
    return None


def stage_response(target: pathlib.Path, body: str) -> pathlib.Path:
    target.parent.mkdir(parents=True, exist_ok=True)
    descriptor, name = tempfile.mkstemp(
        dir=target.parent,
        prefix=f".{target.name}.",
        suffix=".tmp",
    )
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as staged:
            staged.write(body)
            staged.flush()
            os.fsync(staged.fileno())
    except Exception:
        try:
            os.close(descriptor)
        except Exception:
            pass
        pathlib.Path(name).unlink(missing_ok=True)
        raise
    return pathlib.Path(name)


def backup_target(target: pathlib.Path) -> pathlib.Path | None:
    if not target.exists():
        return None
    descriptor, name = tempfile.mkstemp(
        dir=target.parent,
        prefix=f".{target.name}.",
        suffix=".backup",
    )
    os.close(descriptor)
    backup = pathlib.Path(name)
    backup.unlink()
    try:
        os.link(target, backup)
    except Exception:
        backup.unlink(missing_ok=True)
        raise
    return backup


def sync_directory(path: pathlib.Path) -> None:
    descriptor = os.open(path, os.O_RDONLY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def same_file(path: pathlib.Path, identity: os.stat_result) -> bool:
    try:
        current = path.stat()
    except OSError:
        return False
    return (current.st_dev, current.st_ino) == (identity.st_dev, identity.st_ino)


def rollback_publication(
    target: pathlib.Path,
    identity: os.stat_result,
    backup: pathlib.Path | None,
) -> None:
    if not same_file(target, identity):
        return
    try:
        if backup is None:
            target.unlink()
        else:
            os.replace(backup, target)
        sync_directory(target.parent)
    except Exception:
        pass


def publish_completed_observation(session_id: str, turn_id: object) -> bool:
    token = os.environ.get("BRAIN_RECEIVER_JOB_TOKEN")
    observation_path = os.environ.get("BRAIN_RECEIVER_OBSERVATION_PATH")
    if not token and not observation_path:
        return True
    if not token or not observation_path:
        _hook_log("stop-bridge", "partial-env")
        return False
    payload = {
        "hook_event_name": "Stop",
        "session_id": session_id,
        "turn_id": turn_id if isinstance(turn_id, str) and turn_id else None,
    }
    try:
        result = subprocess.run(
            [
                "python3",
                pathlib.Path(__file__).with_name("receiver_observation_bridge.py"),
                "--require-write",
                "--parent-holds-db-lock",
            ],
            input=json.dumps(payload),
            text=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            check=False,
            timeout=5,
        )
        _hook_log("stop-bridge", f"exit-{result.returncode}")
        return result.returncode == 0
    except subprocess.TimeoutExpired:
        _hook_log("stop-bridge", "timeout")
        return False
    except Exception as error:
        _hook_log("stop-bridge", f"error-{type(error).__name__}")
        return False


def _verify_owner_lock(lifecycle_dir: str, expected_lock_id: object) -> bool:
    if not isinstance(expected_lock_id, str) or not expected_lock_id:
        return False
    owner_lock_path = os.path.join(os.path.dirname(lifecycle_dir), "owner.lock")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(owner_lock_path, flags)
    except OSError:
        return False
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_uid != os.getuid():
            return False
        if f"{st.st_dev}:{st.st_ino}" != expected_lock_id:
            return False
        import fcntl
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        except OSError:
            return False
        else:
            try:
                fcntl.flock(fd, fcntl.LOCK_UN)
            except OSError:
                pass
            return False
    finally:
        os.close(fd)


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


def _read_pending_receipt(lifecycle_dir: str, expected_nonce: str) -> tuple[str, str, bool] | None:
    pending = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.pending.json"), 8192)
    if not pending or pending.get("launch_nonce") != expected_nonce:
        return None
    src, dst = pending.get("from_session_id"), pending.get("to_session_id")
    if isinstance(src, str) and src and isinstance(dst, str) and dst:
        return src, dst, pending.get("provisional") is True
    return None


def _reconcile_expected_native(
    conn: sqlite3.Connection | None,
    lifecycle_dir: str,
    nonce: str,
    expected_native: str,
    launch: dict[str, str | None],
    pid: int | None,
    role: str,
) -> str:
    committed = _read_binding_receipt(lifecycle_dir, nonce) or expected_native
    if conn is None:
        return committed
    pending = _read_pending_receipt(lifecycle_dir, nonce)
    if pending is None or pending[0] != committed:
        return committed
    candidate, allow_provisional = pending[1], pending[2]
    scope = (launch["BRAIN_AGENT_KIND"], launch["BRAIN_WORKSPACE_ID"], launch["BRAIN_ACTOR_ID"], launch["BRAIN_CHANNEL"])
    inst = launch["BRAIN_INSTANCE_ID"]
    row = conn.execute(
        "SELECT s.source FROM brain_sessions AS s WHERE s.agent_kind = ? AND s.workspace_id = ? "
        "AND s.actor_id = ? AND s.channel = ? AND s.brain_instance_id = ? AND s.locked_pid = ? "
        "AND s.agent_session_id = ? AND (s.channel = 'interactive' OR EXISTS ("
        "SELECT 1 FROM receiver_session_registrations AS r WHERE r.workspace_id = s.workspace_id "
        "AND r.agent_kind = s.agent_kind AND r.actor_id = s.actor_id AND r.channel = s.channel "
        "AND r.brain_instance_id = s.brain_instance_id)) LIMIT 1",
        (*scope, inst, pid, candidate),
    ).fetchone()
    if not row:
        return committed
    if role == "manual" and conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'manual_sessions'"
    ).fetchone():
        manual_row = conn.execute(
            "SELECT agent_session_id FROM manual_sessions WHERE manual_session_id = ? "
            "AND agent_kind = ? AND workspace_id = ? AND actor_id = ? AND channel = ? LIMIT 1",
            (inst, *scope),
        ).fetchone()
        if manual_row is not None and manual_row[0] != candidate:
            if not allow_provisional and row[0] != "provisional":
                return committed
            prior_locked = conn.execute(
                "SELECT 1 FROM brain_sessions WHERE agent_kind = ? AND workspace_id = ? "
                "AND actor_id = ? AND channel = ? AND brain_instance_id = ? AND locked_pid = ? "
                "AND agent_session_id = ? LIMIT 1",
                (*scope, inst, pid, manual_row[0]),
            ).fetchone()
            if not prior_locked:
                return committed
    return candidate


def _grant_is_current(
    launch: dict[str, str | None],
    pid: int | None,
    response_id: str,
    session_id: str | None = None,
    conn: sqlite3.Connection | None = None,
) -> bool:
    """Verify the private 0600 per-launch grant inside BRAIN_LIFECYCLE_DIR."""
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
    role = grant.get("role")
    channel = launch.get("BRAIN_CHANNEL")
    if role not in ("manual", "receiver") or (role == "manual") != (channel == "interactive"):
        return False
    if not _verify_owner_lock(lifecycle_dir, grant.get("owner_lock_id")):
        return False
    if (
        grant.get("workspace_id") != launch.get("BRAIN_WORKSPACE_ID")
        or grant.get("actor_id") != launch.get("BRAIN_ACTOR_ID")
        or grant.get("channel") != channel
        or grant.get("frontend") != launch.get("BRAIN_AGENT_KIND")
        or grant.get("instance_id") != launch.get("BRAIN_INSTANCE_ID")
    ):
        return False
    grant_pid = grant.get("pid")
    if not isinstance(grant_pid, int) or isinstance(grant_pid, bool) or grant_pid <= 0 or pid != grant_pid:
        return False
    grant_resp = grant.get("response_id")
    if role == "receiver" and (not isinstance(grant_resp, str) or grant_resp != response_id):
        return False
    if grant_resp is not None and grant_resp != response_id:
        return False
    expected_native = grant.get("expected_native_id")
    if isinstance(expected_native, str) and expected_native and session_id:
        active_expected = _reconcile_expected_native(
            conn, lifecycle_dir, nonce, expected_native, launch, pid, role
        )
        if session_id != active_expected:
            return False
    return True


def main() -> None:
    required = (
        "BRAIN_RESPONSE_DIR",
        "BRAIN_STATE_DB",
        "BRAIN_WORKSPACE_ID",
        "BRAIN_AGENT_KIND",
        "BRAIN_INSTANCE_ID",
        "BRAIN_ACTOR_ID",
        "BRAIN_CHANNEL",
    )
    launch = {name: os.environ.get(name) for name in required}
    if not all(launch.values()):
        _hook_log("session-stop", "missing-env")
        return
    conn = None
    temporary = None
    target = None
    backup = None
    published_identity = None
    published = False
    committed = False
    try:
        payload = json.load(sys.stdin)
        if payload.get("parent_session_id") or payload.get("parentID") or payload.get("parent_id"):
            _hook_log("session-stop", "parent-ignored")
            return
        session_id = payload.get("session_id")
        if not session_id and launch["BRAIN_AGENT_KIND"] == "codex":
            session_id = payload.get("thread_id")
        response_id = os.environ.get("BRAIN_RESPONSE_ID") or session_id
        message = resolve_final_message(payload, launch["BRAIN_AGENT_KIND"])
        if not session_id or not response_id or not message:
            _hook_log("session-stop", "incomplete-payload")
            return
        target_dir = pathlib.Path(launch["BRAIN_RESPONSE_DIR"])
        target = target_dir / f"{response_id}.json"
        artifact = {
            "session_id": session_id,
            "response_id": response_id,
            "frontend": launch["BRAIN_AGENT_KIND"],
            "workspace_id": launch["BRAIN_WORKSPACE_ID"],
            "actor_id": launch["BRAIN_ACTOR_ID"],
            "channel": launch["BRAIN_CHANNEL"],
            "completion_status": "completed",
            "message": message,
        }
        job_token = os.environ.get("BRAIN_RECEIVER_JOB_TOKEN")
        if job_token:
            artifact["job_token"] = job_token
        scope = (
            launch["BRAIN_AGENT_KIND"],
            session_id,
            launch["BRAIN_WORKSPACE_ID"],
            launch["BRAIN_ACTOR_ID"],
            launch["BRAIN_CHANNEL"],
            launch["BRAIN_INSTANCE_ID"],
        )
        pid_raw = os.environ.get("BRAIN_PID", "")
        pid = int(pid_raw) if pid_raw.isdigit() else None
        conn = sqlite3.connect(
            launch["BRAIN_STATE_DB"],
            timeout=5,
            isolation_level=None,
        )
        conn.execute("PRAGMA foreign_keys = ON;")
        conn.execute("PRAGMA busy_timeout = 5000;")
        conn.execute("BEGIN IMMEDIATE")
        if not _grant_is_current(launch, pid, response_id, session_id, conn=conn):
            _hook_log("session-stop", "grant-revoked")
            conn.rollback()
            return
        temporary = stage_response(target, json.dumps(artifact))
        registered = conn.execute(
            """
            SELECT 1 FROM brain_sessions
            WHERE agent_kind = ? AND agent_session_id = ? AND workspace_id = ?
              AND actor_id = ? AND channel = ? AND brain_instance_id = ?
              AND locked_pid = ?
              AND completion_status = 'active'
            """,
            (*scope, pid),
        ).fetchone()
        if not registered:
            _hook_log("session-stop", "not-registered")
            conn.rollback()
            return
        if not publish_completed_observation(session_id, payload.get("turn_id")):
            raise RuntimeError("receiver completion observation was not published")
        updated = conn.execute(
            """
            UPDATE brain_sessions SET completion_status = 'completed'
            WHERE agent_kind = ? AND agent_session_id = ? AND workspace_id = ?
              AND actor_id = ? AND channel = ? AND brain_instance_id = ?
              AND locked_pid IS NOT NULL
              AND completion_status = 'active'
            """,
            scope,
        )
        if updated.rowcount != 1:
            raise RuntimeError("completion authorization changed")
        backup = backup_target(target)
        published_identity = temporary.stat()
        os.replace(temporary, target)
        published = True
        sync_directory(target.parent)
        conn.commit()
        committed = True
        _hook_log("session-stop", "published")
    except Exception as error:
        _hook_log("session-stop", f"error-{type(error).__name__}")
        if published and not committed and target is not None and published_identity is not None:
            rollback_publication(target, published_identity, backup)
        if conn is not None:
            try:
                if conn.in_transaction:
                    conn.rollback()
            except Exception:
                pass
    finally:
        if conn is not None:
            try:
                conn.close()
            except Exception:
                pass
        if temporary is not None:
            temporary.unlink(missing_ok=True)
        if backup is not None:
            backup.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
