#!/usr/bin/env python3
"""Frontend-neutral session-start bridge for a selected Brain workspace.

Wired into `<brain-root>/.claude/settings.json` so it fires whenever a Claude
session in that selected workspace starts, resumes, clears (`/new` /
`/clear`), or compacts. It records the *current* session id for the launching
tracked controller lineage so the next launch of that workspace can resume the right
conversation, including a fresh session created mid-run by `/new`. It never
creates a session for an unregistered controller lineage.

`brain` passes the common child-integration identity variables:

  BRAIN_WORKSPACE_ID — immutable selected workspace UUID
  BRAIN_WORKSPACE    — selected canonical workspace name
  BRAIN_ROOT         — selected workspace root
  BRAIN_ACTOR_ID     — actor attributed to this launch
  BRAIN_CHANNEL: initiating channel retained by follow-up turns
  BRAIN_AGENT_KIND: agent frontend (`claude`, `codex`, `opencode`, or `pi`)

The agent session extends that environment with:

  BRAIN_INSTANCE_ID: one tracked controller lineage (a stable manual-session ID
                     for each manual session, or an isolated receiver instance)
  BRAIN_PID         — the brain shell's PID (the session's lock owner)
  BRAIN_STATE_DB    — selected workspace's UUID-scoped SQLite state DB
  BRAIN_RESPONSE_DIR — selected workspace's UUID-scoped response directory

If any common identity variable, BRAIN_STATE_DB, or BRAIN_INSTANCE_ID is
unset, this is not a fully attributed Brain panel launch and the hook is a
no-op. BRAIN_PID remains optional because an invalid or absent PID can safely
produce an unlocked session row. BRAIN_RESPONSE_DIR is consumed by the Stop
hook rather than this SessionStart hook.

The hook updates an exact registered tuple or rotates an already registered
live lineage to the frontend-reported id, then frees any other session this
instance held. A forked session is ignored outright: it is a branch into a new
conversation, not a continuation of this lineage's, and background agents
inherit the panel's environment when they fork it. Receiver tuples additionally require their exact durable
registration and live lock. Ambient, forged, or released workspace/session
tuples are ignored.

Failure modes are deliberately silent — the hook MUST NOT raise. A crash
inside claude is loud and would distract from the session. We swallow
everything and exit 0.
"""
from __future__ import annotations

import json
import os
import sqlite3
import stat
import sys
import time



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
        # Verify the owning Brain process still holds the exclusive kernel lock.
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


def _load_verified_grant(
    launch: dict[str, str | None],
    instance: str | None,
    pid: int | None,
    expect_skill: bool = False,
) -> tuple[bool, dict | None]:
    """Verify the private 0600 per-launch grant inside BRAIN_LIFECYCLE_DIR."""
    lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
    nonce = os.environ.get("BRAIN_LAUNCH_NONCE")
    if not lifecycle_dir or not nonce or not os.path.isabs(lifecycle_dir):
        return False, None
    try:
        dir_st = os.lstat(lifecycle_dir)
        if not stat.S_ISDIR(dir_st.st_mode) or stat.S_ISLNK(dir_st.st_mode):
            return False, None
        if dir_st.st_uid != os.getuid():
            return False, None
        grant_path = os.path.join(lifecycle_dir, "grant.json")
        flags = (
            os.O_RDONLY
            | getattr(os, "O_NOFOLLOW", 0)
            | getattr(os, "O_NONBLOCK", 0)
        )
        fd = os.open(grant_path, flags)
        try:
            st = os.fstat(fd)
            if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1:
                return False, None
            if (stat.S_IMODE(st.st_mode) & 0o777) != 0o600:
                return False, None
            if st.st_uid != os.getuid():
                return False, None
            raw = os.read(fd, 16384)
        finally:
            os.close(fd)
        grant = json.loads(raw.decode("utf-8"))
    except Exception:
        return False, None
    if not isinstance(grant, dict) or grant.get("schema_version") != 1:
        return False, None
    if grant.get("launch_nonce") != nonce:
        return False, None
    generation = grant.get("generation")
    if not isinstance(generation, int) or isinstance(generation, bool) or generation < 1:
        return False, None
    role = grant.get("role")
    if role not in ("manual", "skill", "receiver"):
        return False, None
    channel = launch.get("BRAIN_CHANNEL")
    if role in ("manual", "skill") and channel != "interactive":
        return False, None
    if role == "receiver" and channel == "interactive":
        return False, None
    if not _verify_owner_lock(lifecycle_dir, grant.get("owner_lock_id")):
        return False, None
    if grant.get("workspace_id") != launch.get("BRAIN_WORKSPACE_ID"):
        return False, None
    if grant.get("actor_id") != launch.get("BRAIN_ACTOR_ID"):
        return False, None
    if grant.get("channel") != channel:
        return False, None
    if grant.get("frontend") != launch.get("BRAIN_AGENT_KIND"):
        return False, None
    if expect_skill:
        if role == "skill" and grant.get("instance_id") is None:
            return True, grant
        return False, None
    if role == "skill":
        return False, None
    if not isinstance(instance, str) or not instance or grant.get("instance_id") != instance:
        return False, None
    grant_pid = grant.get("pid")
    if (
        not isinstance(grant_pid, int)
        or isinstance(grant_pid, bool)
        or grant_pid <= 0
        or pid != grant_pid
    ):
        return False, None
    return True, grant


def _read_binding_receipt(lifecycle_dir: str, expected_nonce: str) -> str | None:
    receipt_path = os.path.join(lifecycle_dir, "binding-receipt.json")
    flags = (
        os.O_RDONLY
        | getattr(os, "O_NOFOLLOW", 0)
        | getattr(os, "O_NONBLOCK", 0)
    )
    try:
        fd = os.open(receipt_path, flags)
    except OSError:
        return None
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1:
            return None
        if (stat.S_IMODE(st.st_mode) & 0o777) != 0o600:
            return None
        if st.st_uid != os.getuid():
            return None
        raw = os.read(fd, 8192)
    except OSError:
        return None
    finally:
        os.close(fd)
    try:
        receipt = json.loads(raw.decode("utf-8"))
    except Exception:
        return None
    if (
        not isinstance(receipt, dict)
        or receipt.get("launch_nonce") != expected_nonce
        or not isinstance(receipt.get("session_id"), str)
        or not receipt["session_id"]
    ):
        return None
    return receipt["session_id"]


def _write_binding_receipt(session_id: str, launch_nonce: str) -> None:
    lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
    if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
        return
    receipt_path = os.path.join(lifecycle_dir, "binding-receipt.json")
    tmp_path = os.path.join(lifecycle_dir, f".binding-receipt.{os.getpid()}.tmp")
    body = json.dumps({"session_id": session_id, "launch_nonce": launch_nonce}).encode("utf-8")
    try:
        fd = os.open(tmp_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
        try:
            os.write(fd, body)
            os.fsync(fd)
        finally:
            os.close(fd)
        os.replace(tmp_path, receipt_path)
    except OSError:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass


def _write_ready_marker(kind: str) -> None:
    if kind not in ("claude", "codex", "opencode", "pi"):
        return
    lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
    if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
        return
    ready_path = os.path.join(lifecycle_dir, "ready")
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(ready_path, flags, 0o600)
        try:
            os.write(fd, f"{kind}\n".encode("ascii"))
            os.fsync(fd)
        finally:
            os.close(fd)
    except FileExistsError:
        pass
    except OSError:
        _hook_log("session-start", "ready-marker-error")


def main() -> None:
    common_required = (
        "BRAIN_WORKSPACE_ID",
        "BRAIN_WORKSPACE",
        "BRAIN_ROOT",
        "BRAIN_ACTOR_ID",
        "BRAIN_CHANNEL",
        "BRAIN_AGENT_KIND",
    )
    launch = {name: os.environ.get(name) for name in common_required}
    if not all(launch.values()):
        _hook_log("session-start", "missing-env")
        return

    try:
        data = json.load(sys.stdin)
    except Exception as error:
        _hook_log("session-start", f"bad-stdin-{type(error).__name__}")
        return
    if data.get("parent_session_id") or data.get("parentID") or data.get("parent_id"):
        _hook_log("session-start", "parent-ignored")
        return
    session_id = data.get("session_id")
    if not session_id and launch["BRAIN_AGENT_KIND"] == "codex":
        session_id = data.get("thread_id")
    if not session_id:
        _hook_log("session-start", "no-session")
        return
    source = data.get("source")
    # A fork branches into a *new* conversation rather than continuing this
    # one. Background agents fork the panel's session and inherit its BRAIN_*
    # environment, so without this the fork would take over the lineage's
    # registration and free the panel's own row.
    if source == "fork":
        _hook_log("session-start", "fork-ignored")
        return

    db_path = os.environ.get("BRAIN_STATE_DB")
    instance = os.environ.get("BRAIN_INSTANCE_ID")
    pid_raw = os.environ.get("BRAIN_PID", "")
    pid = int(pid_raw) if pid_raw.isdigit() else None

    if not db_path or not instance:
        # Untracked skill sessions serialize grant verification + ready
        # publication against `revoke_grant_serialized` using a private 0600
        # `grant.lock` flock inside a verified owner-only BRAIN_LIFECYCLE_DIR.
        lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
        if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
            _hook_log("session-start", "grant-revoked")
            return
        try:
            dir_st = os.lstat(lifecycle_dir)
        except OSError:
            _hook_log("session-start", "grant-dir-invalid")
            return
        if (
            not stat.S_ISDIR(dir_st.st_mode)
            or stat.S_ISLNK(dir_st.st_mode)
            or dir_st.st_uid != os.getuid()
        ):
            _hook_log("session-start", "grant-dir-invalid")
            return
        import fcntl
        lock_path = os.path.join(lifecycle_dir, "grant.lock")
        flags = (
            os.O_RDWR
            | os.O_CREAT
            | getattr(os, "O_NOFOLLOW", 0)
            | getattr(os, "O_NONBLOCK", 0)
        )
        try:
            lock_fd = os.open(lock_path, flags, 0o600)
        except OSError:
            _hook_log("session-start", "grant-lock-error")
            return
        try:
            lock_st = os.fstat(lock_fd)
            if (
                not stat.S_ISREG(lock_st.st_mode)
                or lock_st.st_nlink != 1
                or lock_st.st_uid != os.getuid()
                or (stat.S_IMODE(lock_st.st_mode) & 0o777) != 0o600
            ):
                _hook_log("session-start", "grant-lock-invalid")
                return
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            ok, _skill_grant = _load_verified_grant(launch, None, pid, expect_skill=True)
            if ok:
                _write_ready_marker(launch["BRAIN_AGENT_KIND"])
                _hook_log("session-start", "skill-ready")
            else:
                _hook_log("session-start", "grant-revoked")
        finally:
            try:
                fcntl.flock(lock_fd, fcntl.LOCK_UN)
            except OSError:
                pass
            os.close(lock_fd)
        return

    now = int(time.time())

    try:
        conn = sqlite3.connect(db_path, timeout=5, isolation_level=None)
    except Exception as error:
        _hook_log("session-start", f"db-connect-{type(error).__name__}")
        return
    try:
        conn.execute("PRAGMA busy_timeout = 5000;")
        conn.execute("BEGIN IMMEDIATE")
        grant_ok, grant = _load_verified_grant(launch, instance, pid, expect_skill=False)
        if not grant_ok:
            _hook_log("session-start", "grant-revoked")
            conn.rollback()
            return
        scope = (
            launch["BRAIN_AGENT_KIND"],
            launch["BRAIN_WORKSPACE_ID"],
            launch["BRAIN_ACTOR_ID"],
            launch["BRAIN_CHANNEL"],
        )
        expected_native = grant.get("expected_native_id") if isinstance(grant, dict) else None
        if isinstance(expected_native, str) and expected_native:
            # Chain expected_native_id through the private 0600 binding-receipt.json
            # written on earlier binds/rotations in this same launch so `/new`
            # rotations (P -> S1 -> S2 on Fresh Codex/OpenCode and R1 -> S2 -> S3
            # on Claude/pi/Resume) remain authorized while mismatched lineages fail closed.
            lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR", "")
            nonce = grant.get("launch_nonce", "") if isinstance(grant, dict) else ""
            receipt_session = _read_binding_receipt(lifecycle_dir, nonce)
            active_expected = receipt_session or expected_native
            expected_row = conn.execute(
                """
                SELECT 1 FROM brain_sessions
                WHERE agent_kind = ? AND workspace_id = ? AND actor_id = ?
                  AND channel = ? AND brain_instance_id = ? AND locked_pid = ?
                  AND agent_session_id = ?
                LIMIT 1
                """,
                (*scope, instance, pid, active_expected),
            ).fetchone()
            if not expected_row:
                _hook_log("session-start", "expected-lineage-mismatch")
                conn.rollback()
                return
        # Atomically promote any staged provisional row for this exact scope+instance+pid.
        conn.execute(
            """
            UPDATE brain_sessions SET source = 'fresh', last_active_at = ?
            WHERE agent_kind = ? AND workspace_id = ? AND actor_id = ?
              AND channel = ? AND brain_instance_id = ? AND locked_pid = ?
              AND agent_session_id = ? AND source = 'provisional'
            """,
            (now, *scope, instance, pid, session_id),
        )
        # Require an exact live lock matching pid on BOTH interactive and
        # receiver channels (never allow unlocked interactive starts).
        exact = conn.execute(
            """
            SELECT 1 FROM brain_sessions AS session
            WHERE session.agent_kind = ? AND session.agent_session_id = ?
              AND session.workspace_id = ? AND session.actor_id = ?
              AND session.channel = ? AND session.brain_instance_id = ?
              AND session.locked_pid = ?
              AND (
                session.channel = 'interactive'
                OR EXISTS (
                  SELECT 1 FROM receiver_session_registrations AS registration
                  WHERE registration.workspace_id = session.workspace_id
                    AND registration.agent_kind = session.agent_kind
                    AND registration.actor_id = session.actor_id
                    AND registration.channel = session.channel
                    AND registration.brain_instance_id = session.brain_instance_id
                )
              )
            """,
            (scope[0], session_id, scope[1], scope[2], scope[3], instance, pid),
        ).fetchone()
        if not exact:
            lineage = conn.execute(
                """
                SELECT 1 FROM brain_sessions AS session
                WHERE session.agent_kind = ? AND session.workspace_id = ?
                  AND session.actor_id = ? AND session.channel = ?
                  AND session.brain_instance_id = ? AND session.locked_pid = ?
                  AND (
                    session.channel = 'interactive'
                    OR EXISTS (
                      SELECT 1 FROM receiver_session_registrations AS registration
                      WHERE registration.workspace_id = session.workspace_id
                        AND registration.agent_kind = session.agent_kind
                        AND registration.actor_id = session.actor_id
                        AND registration.channel = session.channel
                        AND registration.brain_instance_id = session.brain_instance_id
                    )
                  )
                LIMIT 1
                """,
                (*scope, instance, pid),
            ).fetchone()
            if not lineage:
                _hook_log("session-start", "no-lineage")
                conn.rollback()
                return
            target = conn.execute(
                """
                SELECT brain_instance_id, locked_pid FROM brain_sessions
                WHERE agent_kind = ? AND agent_session_id = ? AND workspace_id = ?
                  AND actor_id = ? AND channel = ?
                """,
                (scope[0], session_id, scope[1], scope[2], scope[3]),
            ).fetchone()
            if target and target[0] != instance and target[1] is not None:
                _hook_log("session-start", "target-conflict")
                conn.rollback()
                return

        conn.execute(
            """
            INSERT INTO brain_sessions
              (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
               workspace_id, actor_id, channel, created_at, last_active_at,
               completion_status)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active')
            ON CONFLICT(agent_kind, agent_session_id, workspace_id, actor_id, channel)
            DO UPDATE SET
              brain_instance_id = excluded.brain_instance_id,
              locked_pid        = excluded.locked_pid,
              source            = excluded.source,
              last_active_at    = excluded.last_active_at,
              completion_status = 'active'
            """,
            (
                launch["BRAIN_AGENT_KIND"],
                session_id,
                instance,
                pid,
                source,
                launch["BRAIN_WORKSPACE_ID"],
                launch["BRAIN_ACTOR_ID"],
                launch["BRAIN_CHANNEL"],
                now,
                now,
            ),
        )
        # Older databases can still receive events from an installed newer hook.
        if conn.execute(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'manual_sessions'"
        ).fetchone():
            conn.execute(
                """
                UPDATE manual_sessions
                SET agent_session_id = ?
                WHERE manual_session_id = ?
                  AND agent_kind = ?
                  AND workspace_id = ?
                  AND actor_id = ?
                  AND channel = ?;
                """,
                (session_id, instance, *scope),
            )
        # Exactly one current session per scoped instance: free only rows in
        # this exact scope so a /new leaves the prior one resumable without
        # touching unrelated workspaces or frontends.
        conn.execute(
            """
            UPDATE brain_sessions SET locked_pid = NULL
            WHERE brain_instance_id = ?
              AND agent_kind = ? AND workspace_id = ?
              AND actor_id = ? AND channel = ?
              AND agent_session_id != ?
            """,
            (
                instance,
                launch["BRAIN_AGENT_KIND"],
                launch["BRAIN_WORKSPACE_ID"],
                launch["BRAIN_ACTOR_ID"],
                launch["BRAIN_CHANNEL"],
                session_id,
            ),
        )
        # Publish binding receipt and ready marker INSIDE the BEGIN IMMEDIATE
        # boundary before commit so retirement can never observe publications after revocation.
        if isinstance(grant, dict) and isinstance(grant.get("launch_nonce"), str):
            _write_binding_receipt(session_id, grant["launch_nonce"])
        _write_ready_marker(launch["BRAIN_AGENT_KIND"])
        conn.commit()
        _hook_log("session-start", "recorded")
    except Exception as error:
        _hook_log("session-start", f"error-{type(error).__name__}")
        try:
            if conn.in_transaction:
                conn.rollback()
        except Exception:
            pass
    finally:
        conn.close()


if __name__ == "__main__":
    try:
        main()
    except Exception:
        pass
    sys.exit(0)
