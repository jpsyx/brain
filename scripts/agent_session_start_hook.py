#!/usr/bin/env python3
"""Frontend-neutral session-start bridge for a selected Brain workspace.

Verifies the revocable per-launch grant, exact expected-native/PID/mapping
authority, commits SQLite first, then renews authority before publishing
binding-receipt.json and ready. Failure modes are deliberately silent (exit 0).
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


def _private_reg_ok(st: os.stat_result) -> bool:
    return (
        stat.S_ISREG(st.st_mode)
        and st.st_nlink == 1
        and st.st_uid == os.getuid()
        and (stat.S_IMODE(st.st_mode) & 0o777) == 0o600
    )


def _read_private_json(path: str, max_bytes: int) -> dict | None:
    try:
        fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
    except OSError:
        return None
    try:
        if not _private_reg_ok(os.fstat(fd)):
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


def _load_verified_grant(launch: dict[str, str | None], instance: str | None, pid: int | None, expect_skill: bool = False) -> tuple[bool, dict | None]:
    lifecycle_dir, nonce = os.environ.get("BRAIN_LIFECYCLE_DIR"), os.environ.get("BRAIN_LAUNCH_NONCE")
    if not lifecycle_dir or not nonce or not os.path.isabs(lifecycle_dir):
        return False, None
    try:
        d = os.lstat(lifecycle_dir)
        if not stat.S_ISDIR(d.st_mode) or stat.S_ISLNK(d.st_mode) or d.st_uid != os.getuid():
            return False, None
    except OSError:
        return False, None
    g = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
    if not g or g.get("schema_version") != 1 or g.get("launch_nonce") != nonce:
        return False, None
    gen, role, ch = g.get("generation"), g.get("role"), launch.get("BRAIN_CHANNEL")
    if not isinstance(gen, int) or isinstance(gen, bool) or gen < 1 or role not in ("manual", "skill", "receiver"):
        return False, None
    if (role in ("manual", "skill")) != (ch == "interactive") or not _verify_owner_lock(lifecycle_dir, g.get("owner_lock_id")):
        return False, None
    if g.get("workspace_id") != launch.get("BRAIN_WORKSPACE_ID") or g.get("actor_id") != launch.get("BRAIN_ACTOR_ID") or g.get("channel") != ch or g.get("frontend") != launch.get("BRAIN_AGENT_KIND"):
        return False, None
    if expect_skill:
        return (True, g) if role == "skill" and g.get("instance_id") is None else (False, None)
    gpid = g.get("pid")
    if role == "skill" or not isinstance(instance, str) or not instance or g.get("instance_id") != instance:
        return False, None
    if not isinstance(gpid, int) or isinstance(gpid, bool) or gpid <= 0 or pid != gpid:
        return False, None
    return True, g


def _read_binding_receipt(lifecycle_dir: str, expected_nonce: str) -> str | None:
    r = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.json"), 8192)
    sid = r.get("session_id") if r and r.get("launch_nonce") == expected_nonce else None
    return sid if isinstance(sid, str) and sid else None


def _read_pending_receipt(lifecycle_dir: str, expected_nonce: str) -> tuple[str, str, bool] | None:
    p = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.pending.json"), 8192)
    if not p or p.get("launch_nonce") != expected_nonce:
        return None
    src, dst = p.get("from_session_id"), p.get("to_session_id")
    return (src, dst, p.get("provisional") is True) if isinstance(src, str) and src and isinstance(dst, str) and dst else None


def _preflight_private_file_target(path: str) -> bool:
    try:
        return _private_reg_ok(os.lstat(path))
    except FileNotFoundError:
        return True
    except OSError:
        return False


def _sync_dir_best_effort(directory: str) -> None:
    try:
        fd = os.open(directory, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
    except OSError:
        return
    try:
        os.fsync(fd)
    except OSError:
        pass
    finally:
        os.close(fd)


def _atomic_write_private_json(lifecycle_dir: str, filename: str, payload: dict[str, object]) -> bool:
    if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
        return False
    target = os.path.join(lifecycle_dir, filename)
    if not _preflight_private_file_target(target):
        return False
    tmp = os.path.join(lifecycle_dir, f".{filename}.{os.getpid()}.tmp")
    try:
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
        try:
            os.write(fd, json.dumps(payload).encode("utf-8"))
            os.fsync(fd)
        finally:
            os.close(fd)
        os.replace(tmp, target)
        _sync_dir_best_effort(lifecycle_dir)
        return True
    except OSError:
        _unlink_quiet(tmp)
        return False


def _unlink_quiet(path: str) -> None:
    try:
        os.unlink(path)
    except OSError:
        pass


def _write_ready_marker(kind: str) -> bool:
    lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
    if kind not in ("claude", "codex", "opencode", "pi") or not lifecycle_dir or not os.path.isabs(lifecycle_dir):
        return False
    ready = os.path.join(lifecycle_dir, "ready")
    try:
        fd = os.open(ready, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
        try:
            os.write(fd, f"{kind}\n".encode("ascii"))
            os.fsync(fd)
        finally:
            os.close(fd)
        _sync_dir_best_effort(lifecycle_dir)
        return True
    except FileExistsError:
        return _preflight_private_file_target(ready)
    except OSError:
        _hook_log("session-start", "ready-marker-error")
        return False


def _has_manual_sessions_table(conn: sqlite3.Connection) -> bool:
    return conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='manual_sessions'").fetchone() is not None


_RX_GUARD = (
    "(s.channel='interactive' OR EXISTS(SELECT 1 FROM receiver_session_registrations AS r "
    "WHERE r.workspace_id=s.workspace_id AND r.agent_kind=s.agent_kind AND r.actor_id=s.actor_id "
    "AND r.channel=s.channel AND r.brain_instance_id=s.brain_instance_id))"
)


def _find_locked_session(conn: sqlite3.Connection, scope: tuple[str, str, str, str], instance: str, pid: int | None, session_id: str | None = None) -> tuple[str, str] | None:
    base = f"SELECT s.agent_session_id, s.source FROM brain_sessions AS s WHERE s.agent_kind=? AND s.workspace_id=? AND s.actor_id=? AND s.channel=? AND s.brain_instance_id=? AND s.locked_pid=? AND {_RX_GUARD}"
    if session_id is not None:
        return conn.execute(f"{base} AND s.agent_session_id=? LIMIT 1", (*scope, instance, pid, session_id)).fetchone()
    return conn.execute(f"{base} ORDER BY s.last_active_at DESC LIMIT 1", (*scope, instance, pid)).fetchone()


def _find_manual_mapping(conn: sqlite3.Connection, instance: str, scope: tuple[str, str, str, str]) -> str | None:
    row = conn.execute("SELECT agent_session_id FROM manual_sessions WHERE manual_session_id=? AND agent_kind=? AND workspace_id=? AND actor_id=? AND channel=? LIMIT 1", (instance, *scope)).fetchone()
    return row[0] if row else None


def _session_is_committed_for_launch(conn: sqlite3.Connection, scope: tuple[str, str, str, str], instance: str, pid: int | None, role: str, candidate: str, has_manual: bool, allow_provisional: bool = False) -> bool:
    row = _find_locked_session(conn, scope, instance, pid, candidate)
    if not row:
        return False
    if role == "manual" and has_manual:
        mapped = _find_manual_mapping(conn, instance, scope)
        if mapped is not None and mapped != candidate:
            if (not allow_provisional and row[1] != "provisional") or not _find_locked_session(conn, scope, instance, pid, mapped):
                return False
    return True


def _resolve_active_expected(conn: sqlite3.Connection, lifecycle_dir: str, nonce: str, expected_native: str, scope: tuple[str, str, str, str], instance: str, pid: int | None, role: str, has_manual: bool) -> tuple[str, bool, bool]:
    committed = _read_binding_receipt(lifecycle_dir, nonce) or expected_native
    pending = _read_pending_receipt(lifecycle_dir, nonce)
    if pending is not None and pending[0] == committed and _session_is_committed_for_launch(conn, scope, instance, pid, role, pending[1], has_manual, allow_provisional=pending[2]):
        return pending[1], True, pending[2]
    return committed, False, False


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
        lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
        if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
            _hook_log("session-start", "grant-revoked")
            return
        try:
            dir_st = os.lstat(lifecycle_dir)
        except OSError:
            _hook_log("session-start", "grant-dir-invalid")
            return
        if not stat.S_ISDIR(dir_st.st_mode) or stat.S_ISLNK(dir_st.st_mode) or dir_st.st_uid != os.getuid():
            _hook_log("session-start", "grant-dir-invalid")
            return
        import fcntl
        flags = os.O_RDWR | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        try:
            lock_fd = os.open(os.path.join(lifecycle_dir, "grant.lock"), flags, 0o600)
        except OSError:
            _hook_log("session-start", "grant-lock-error")
            return
        try:
            if not _private_reg_ok(os.fstat(lock_fd)):
                _hook_log("session-start", "grant-lock-invalid")
                return
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            ok, _ = _load_verified_grant(launch, None, pid, expect_skill=True)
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
    lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR") or ""
    pending_path = os.path.join(lifecycle_dir, "binding-receipt.pending.json") if lifecycle_dir else ""
    wrote_pending = False

    try:
        conn = sqlite3.connect(db_path, timeout=5, isolation_level=None)
    except Exception as error:
        _hook_log("session-start", f"db-connect-{type(error).__name__}")
        return
    try:
        conn.execute("PRAGMA busy_timeout = 5000;")
        # Transaction 1: Verify grant + exact authority, preflight filesystem targets,
        # stage binding-receipt.pending.json, mutate SQLite, and COMMIT before any
        # ready/binding-receipt.json publication.
        conn.execute("BEGIN IMMEDIATE")
        grant_ok, grant = _load_verified_grant(launch, instance, pid, expect_skill=False)
        if not grant_ok or not isinstance(grant, dict):
            _hook_log("session-start", "grant-revoked")
            conn.rollback()
            return
        nonce = grant.get("launch_nonce") if isinstance(grant.get("launch_nonce"), str) else ""
        role = grant.get("role") if isinstance(grant.get("role"), str) else ""
        scope = (
            launch["BRAIN_AGENT_KIND"],
            launch["BRAIN_WORKSPACE_ID"],
            launch["BRAIN_ACTOR_ID"],
            launch["BRAIN_CHANNEL"],
        )
        has_manual_table = _has_manual_sessions_table(conn)
        expected_native = grant.get("expected_native_id")
        prior_owned_session: str | None = None
        is_provisional = False
        update_manual_mapping = False

        if isinstance(expected_native, str) and expected_native:
            active_expected, reconciled, reconciled_provisional = _resolve_active_expected(
                conn,
                lifecycle_dir,
                nonce,
                expected_native,
                scope,
                instance,
                pid,
                role,
                has_manual_table,
            )
            expected_row = _find_locked_session(conn, scope, instance, pid, active_expected)
            if not expected_row:
                _hook_log("session-start", "expected-lineage-mismatch")
                conn.rollback()
                return
            prior_owned_session = active_expected
            prior_source = expected_row[1]
            if role == "manual" and has_manual_table:
                mapped_session = _find_manual_mapping(conn, instance, scope)
                if mapped_session is not None:
                    if mapped_session == prior_owned_session:
                        update_manual_mapping = True
                    elif prior_source == "provisional" or reconciled_provisional:
                        if not _find_locked_session(conn, scope, instance, pid, mapped_session):
                            _hook_log("session-start", "mapping-mismatch")
                            conn.rollback()
                            return
                        is_provisional = True
                    else:
                        _hook_log("session-start", "mapping-mismatch")
                        conn.rollback()
                        return
            if reconciled:
                if not _atomic_write_private_json(
                    lifecycle_dir,
                    "binding-receipt.json",
                    {"session_id": prior_owned_session, "launch_nonce": nonce},
                ):
                    _hook_log("session-start", "receipt-reconcile-error")
                    conn.rollback()
                    return
                _unlink_quiet(pending_path)
        else:
            exact = _find_locked_session(conn, scope, instance, pid, session_id)
            lineage = None if exact else _find_locked_session(conn, scope, instance, pid)
            if not exact and not lineage:
                _hook_log("session-start", "no-lineage")
                conn.rollback()
                return
            if role == "manual" and has_manual_table:
                mapped_session = _find_manual_mapping(conn, instance, scope)
                if mapped_session is not None:
                    if not _find_locked_session(conn, scope, instance, pid, mapped_session):
                        _hook_log("session-start", "mapping-mismatch")
                        conn.rollback()
                        return
                    prior_owned_session = mapped_session
                    update_manual_mapping = True
                else:
                    prior_owned_session = session_id if exact else lineage[0]
            else:
                prior_owned_session = session_id if exact else lineage[0]

        # Reject any occupied target row (including same-instance / different-PID).
        target_existed = False
        target_prior_row = None
        if session_id != prior_owned_session:
            target = conn.execute(
                "SELECT brain_instance_id, locked_pid, source, last_active_at, completion_status "
                "FROM brain_sessions WHERE agent_kind = ? AND agent_session_id = ? "
                "AND workspace_id = ? AND actor_id = ? AND channel = ?",
                (scope[0], session_id, scope[1], scope[2], scope[3]),
            ).fetchone()
            if target is not None:
                if target[1] is not None:
                    _hook_log("session-start", "target-conflict")
                    conn.rollback()
                    return
                target_existed, target_prior_row = True, target

        if not _preflight_private_file_target(os.path.join(lifecycle_dir, "binding-receipt.json")):
            _hook_log("session-start", "receipt-path-invalid")
            conn.rollback()
            return
        if not _preflight_private_file_target(os.path.join(lifecycle_dir, "ready")):
            _hook_log("session-start", "ready-path-invalid")
            conn.rollback()
            return
        if nonce and prior_owned_session:
            if not _atomic_write_private_json(
                lifecycle_dir,
                "binding-receipt.pending.json",
                {"launch_nonce": nonce, "from_session_id": prior_owned_session, "to_session_id": session_id, "provisional": is_provisional},
            ):
                _hook_log("session-start", "pending-receipt-error")
                conn.rollback()
                return
            wrote_pending = True

        conn.execute(
            "UPDATE brain_sessions SET source = 'fresh', last_active_at = ? "
            "WHERE agent_kind = ? AND workspace_id = ? AND actor_id = ? AND channel = ? "
            "AND brain_instance_id = ? AND locked_pid = ? AND agent_session_id = ? AND source = 'provisional'",
            (now, *scope, instance, pid, session_id),
        )
        conn.execute(
            "INSERT INTO brain_sessions "
            "(agent_kind, agent_session_id, brain_instance_id, locked_pid, source, "
            "workspace_id, actor_id, channel, created_at, last_active_at, completion_status) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active') "
            "ON CONFLICT(agent_kind, agent_session_id, workspace_id, actor_id, channel) DO UPDATE SET "
            "brain_instance_id = excluded.brain_instance_id, locked_pid = excluded.locked_pid, "
            "source = excluded.source, last_active_at = excluded.last_active_at, completion_status = 'active'",
            (scope[0], session_id, instance, pid, source, scope[1], scope[2], scope[3], now, now),
        )
        if update_manual_mapping and prior_owned_session:
            cursor = conn.execute(
                "UPDATE manual_sessions SET agent_session_id = ? "
                "WHERE manual_session_id = ? AND agent_kind = ? AND workspace_id = ? "
                "AND actor_id = ? AND channel = ? AND agent_session_id = ?",
                (session_id, instance, *scope, prior_owned_session),
            )
            if cursor.rowcount != 1:
                _hook_log("session-start", "mapping-update-mismatch")
                conn.rollback()
                if wrote_pending:
                    _unlink_quiet(pending_path)
                return
        if prior_owned_session and prior_owned_session != session_id:
            conn.execute(
                "UPDATE brain_sessions SET locked_pid = NULL "
                "WHERE brain_instance_id = ? AND agent_kind = ? AND workspace_id = ? "
                "AND actor_id = ? AND channel = ? AND agent_session_id = ? AND locked_pid = ?",
                (instance, *scope, prior_owned_session, pid),
            )
        conn.commit()
    except Exception as error:
        _hook_log("session-start", f"error-{type(error).__name__}")
        try:
            if conn.in_transaction:
                conn.rollback()
        except Exception:
            pass
        if wrote_pending:
            _unlink_quiet(pending_path)
        conn.close()
        return

    # Transaction 2: Renew BEGIN IMMEDIATE + grant + DB authority before publishing.
    try:
        conn.execute("BEGIN IMMEDIATE")
        grant_ok_2, grant_2 = _load_verified_grant(launch, instance, pid, expect_skill=False)
        if not grant_ok_2 or not isinstance(grant_2, dict) or grant_2.get("launch_nonce") != nonce:
            _hook_log("session-start", "grant-revoked-post-commit")
            conn.rollback()
            return
        if not _session_is_committed_for_launch(
            conn, scope, instance, pid, role, session_id, has_manual_table, allow_provisional=is_provisional
        ):
            _hook_log("session-start", "authority-lost-post-commit")
            conn.rollback()
            return
        if nonce:
            if not _atomic_write_private_json(
                lifecycle_dir, "binding-receipt.json", {"session_id": session_id, "launch_nonce": nonce}
            ):
                if prior_owned_session and prior_owned_session != session_id:
                    conn.execute(
                        "UPDATE brain_sessions SET locked_pid = ? WHERE brain_instance_id = ? "
                        "AND agent_kind = ? AND workspace_id = ? AND actor_id = ? AND channel = ? "
                        "AND agent_session_id = ? AND locked_pid IS NULL",
                        (pid, instance, *scope, prior_owned_session),
                    )
                    if update_manual_mapping:
                        conn.execute(
                            "UPDATE manual_sessions SET agent_session_id = ? WHERE manual_session_id = ? "
                            "AND agent_kind = ? AND workspace_id = ? AND actor_id = ? AND channel = ? "
                            "AND agent_session_id = ?",
                            (prior_owned_session, instance, *scope, session_id),
                        )
                    if target_existed and target_prior_row is not None:
                        conn.execute(
                            "UPDATE brain_sessions SET brain_instance_id = ?, locked_pid = ?, source = ?, "
                            "last_active_at = ?, completion_status = ? WHERE agent_kind = ? "
                            "AND agent_session_id = ? AND workspace_id = ? AND actor_id = ? AND channel = ?",
                            (*target_prior_row, scope[0], session_id, scope[1], scope[2], scope[3]),
                        )
                    else:
                        conn.execute(
                            "DELETE FROM brain_sessions WHERE agent_kind = ? AND agent_session_id = ? "
                            "AND workspace_id = ? AND actor_id = ? AND channel = ? "
                            "AND brain_instance_id = ? AND locked_pid = ?",
                            (scope[0], session_id, scope[1], scope[2], scope[3], instance, pid),
                        )
                    conn.commit()
                else:
                    conn.rollback()
                if wrote_pending:
                    _unlink_quiet(pending_path)
                _hook_log("session-start", "receipt-write-error")
                return
            if wrote_pending:
                _unlink_quiet(pending_path)
        if not _write_ready_marker(launch["BRAIN_AGENT_KIND"]):
            conn.commit()
            return
        conn.commit()
        _hook_log("session-start", "recorded")
    except Exception as error:
        _hook_log("session-start", f"post-commit-error-{type(error).__name__}")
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
