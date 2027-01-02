#!/usr/bin/env python3
"""Frontend-neutral session-start bridge for a selected Brain workspace.

Verifies the revocable per-launch grant, exact expected-native/PID/mapping
authority, commits SQLite first, then renews authority before publishing
binding-receipt.json and ready. Failure modes are deliberately silent (exit 0).
"""
from __future__ import annotations

import json
import os
import re
import sqlite3
import stat
import sys
import time
import urllib.parse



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


def _unique_json_object(pairs):
  value = {}
  for key, item in pairs:
    if key in value:
      raise ValueError("duplicate JSON key")
    value[key] = item
  return value


def _read_private_json(path: str, max_bytes: int, *, unique_keys: bool = False) -> dict | None:
  try:
    fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
  except OSError:
    return None
  try:
    st = os.fstat(fd)
    if not _private_reg_ok(st) or st.st_size > max_bytes:
      return None
    raw = os.read(fd, max_bytes + 1)
    if len(raw) > max_bytes:
      return None
  except OSError:
    return None
  finally:
    os.close(fd)
  try:
    parsed = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_json_object if unique_keys else None)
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
  if not g or g.get("schema_version") != 2 or g.get("launch_nonce") != nonce:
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


def _atomic_write_private_bytes(lifecycle_dir: str, filename: str, body: bytes) -> bool:
  if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
    return False
  target = os.path.join(lifecycle_dir, filename)
  if not _preflight_private_file_target(target):
    return False
  tmp = os.path.join(lifecycle_dir, f".{filename}.{os.getpid()}.{os.urandom(6).hex()}.tmp")
  created = False
  try:
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
    created = True
    with os.fdopen(fd, "wb") as handle:
      handle.write(body)
      handle.flush()
      os.fsync(handle.fileno())
    os.replace(tmp, target)
    _sync_dir_best_effort(lifecycle_dir)
    return True
  except OSError:
    if created:
      _unlink_quiet(tmp)
    return False


def _atomic_write_private_json(lifecycle_dir: str, filename: str, payload: dict[str, object]) -> bool:
  return _atomic_write_private_bytes(lifecycle_dir, filename, json.dumps(payload).encode("utf-8"))


def _unlink_quiet(path: str) -> None:
  try:
    os.unlink(path)
  except OSError:
    pass


def _write_ready_marker(kind: str) -> bool:
  lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR")
  if kind not in ("claude", "codex", "pi") or not lifecycle_dir or not os.path.isabs(lifecycle_dir):
    return False
  if _atomic_write_private_bytes(lifecycle_dir, "ready", f"{kind}\n".encode("ascii")):
    return True
  _hook_log("session-start", "ready-marker-error")
  return False


class _RecordBusy(Exception):
  """Another process is writing the machine record. Release shared locks, then try again."""


class _Patience:
  """Wait for the machine record without keeping a lock that revocation needs.

  Brain revokes a launch under the workspace writer or a skill's grant.lock. A
  hook holds either one only for a `HELD` try, then leaves both free until the
  record looks free. Hooks of other launches wait beside it, so a hook that took
  its lock back at every look would fill their gaps and keep Brain out of it.
  The gap is at least `FREE`, which is longer than SQLite's 100 ms between the
  polls of a waiting writer.
  """

  WAIT, HELD, FREE = 5.0, 0.025, 0.12
  # Until when the current try may be repeated. None outside a short try.
  repeat_until = None

  def __init__(self):
    self.boundary_until, self.record_until, self.turn = time.monotonic() + self.WAIT, None, None

  def take_turn(self, lifecycle_dir: str) -> None:
    """Keep one launch's hooks in order while the waiting one holds no shared lock.

    Brain never takes this lock. It only orders hooks, so one that cannot get it
    in time goes ahead: every try still checks its own authority.
    """
    import fcntl
    try:
      self.turn = os.open(lifecycle_dir, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0) | getattr(os, "O_NOFOLLOW", 0))
      while time.monotonic() < self.boundary_until:
        try:
          fcntl.flock(self.turn, fcntl.LOCK_EX | fcntl.LOCK_NB)
          return
        except BlockingIOError:
          time.sleep(0.01)
    except OSError:
      pass

  def end_turn(self) -> None:
    if self.turn is not None:
      os.close(self.turn)
      self.turn = None

  def begin(self, conn: sqlite3.Connection) -> None:
    """Become the workspace writer within what is left of this hook's wait."""
    left = max(self.FREE, self.boundary_until - time.monotonic())
    conn.execute(f"PRAGMA busy_timeout = {int(left * 1000)};")
    conn.execute("BEGIN IMMEDIATE")

  def attempt(self, operation, *args):
    """Try the machine record briefly. The try after the full wait has the ordinary outcome."""
    if self.record_until is None:
      self.record_until = time.monotonic() + self.WAIT
      self.boundary_until += self.WAIT
    _Patience.repeat_until = self.record_until
    try:
      return operation(*args)
    finally:
      _Patience.repeat_until = None

  def wait(self, grant: dict) -> None:
    """Wait for the next try, holding no shared lock. That try still checks everything again."""
    while True:
      time.sleep(self.FREE)
      try:
        return self.attempt(_look_at_record, grant)
      except _RecordBusy:
        pass


def _is_busy(error: Exception) -> bool:
  return isinstance(error, sqlite3.OperationalError) and "database is locked" in str(error)


class _RecordConnection(sqlite3.Connection):
  """Wait for a busy record for `patience` seconds of elapsed time.

  SQLite counts only the sleeps it asked for. macOS stretches short sleeps of a
  low-priority process about eightfold, so SQLite's own timeout of 25 ms kept
  the caller's shared lock for 200 ms.
  """

  patience = _Patience.HELD

  def execute(self, *args):
    until = time.monotonic() + self.patience
    while True:
      try:
        return super().execute(*args)
      except sqlite3.OperationalError as error:
        if not _is_busy(error) or time.monotonic() >= until:
          raise
      time.sleep(0.001)


def _raise_if_busy(error: Exception) -> None:
  if _Patience.repeat_until is not None and time.monotonic() < _Patience.repeat_until and _is_busy(error):
    raise _RecordBusy from error


def _ownership_parent_ok(path: str) -> bool:
  try:
    parent = os.lstat(os.path.dirname(path))
    return (stat.S_ISDIR(parent.st_mode) and parent.st_uid == os.geteuid()
            and stat.S_IMODE(parent.st_mode) & 0o777 == 0o700)
  except OSError:
    return False


def _witness_names_record(grant: dict) -> bool:
  """Use the captured record's home and boot, never ambient home settings."""
  path = grant.get("ownership_db")
  if not isinstance(path, str) or not os.path.isabs(path):
    return False
  boot, extension = os.path.splitext(os.path.basename(path))
  if not boot or extension != ".db":
    return False
  home = os.path.dirname(path)
  for component in ("ownership", "brain", ".cache"):
    if os.path.basename(home) != component:
      return False
    home = os.path.dirname(home)
  note = os.path.join(home, ".config", "brain", "ownership", boot + ".json")
  if not _ownership_parent_ok(note):
    return False
  witness = _read_private_json(note, 8192, unique_keys=True)
  return (
    witness is not None and set(witness) == {"schema_version", "record"}
    and type(witness["schema_version"]) is int and witness["schema_version"] == 1
    and witness["record"] == grant.get("ownership_id")
  )


def _is_the_record(grant: dict, opened: tuple, committed: bool = False) -> bool:
  """Check the pinned file, database identity and this boot's authority note."""
  conn, descriptor = opened
  try:
    held, found = os.fstat(descriptor), os.lstat(grant["ownership_db"])
    if not (
      _ownership_parent_ok(grant["ownership_db"])
      and _witness_names_record(grant)
      and _private_reg_ok(held) and _private_reg_ok(found)
      and (held.st_dev, held.st_ino) == (found.st_dev, found.st_ino)
    ):
      return False
    identities = conn.execute("SELECT record_id FROM meta").fetchall()
    return len(identities) == 1 and grant.get("ownership_id") == f"{identities[0][0]}:{held.st_ino}"
  except sqlite3.Error as error:
    # The commit's own transaction read this ID. The next writer only hides it,
    # and repeating a durable claim would report it as an older one.
    if committed and _is_busy(error):
      return True
    _raise_if_busy(error)
    return False
  except (OSError, KeyError, TypeError):
    return False


def _binding_proof(grant: dict, session_id: str, receipt: object) -> bool:
  if not isinstance(receipt, dict):
    return False
  revision = receipt.get("revision")
  return (
    type(receipt.get("schema_version")) is int and receipt["schema_version"] == 1
    and isinstance(revision, int) and not isinstance(revision, bool) and revision > 0
    and isinstance(grant.get("tui_id"), str) and bool(grant["tui_id"])
    and receipt.get("tui_id") == grant["tui_id"]
    and receipt.get("launch_nonce") == grant.get("launch_nonce")
    and receipt.get("frontend") == grant.get("frontend")
    and receipt.get("session_id") == session_id
  )


def _pending_binding(grant: dict, lifecycle_dir: str, session_id: str) -> dict:
  pending = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.pending.json"), 8192) or {}
  binding = pending.get("binding")
  if _binding_proof(grant, session_id, binding):
    return binding
  return {"session_id": session_id, "launch_nonce": grant.get("launch_nonce")}


def _without_record(grant: dict, session_id: str) -> tuple[str, dict | None]:
  """Only the same already-bound conversation can continue without the record."""
  receipt = _read_private_json(os.path.join(os.environ.get("BRAIN_LIFECYCLE_DIR", ""), "binding-receipt.json"), 8192)
  return ("held", receipt) if _binding_proof(grant, session_id, receipt) else ("unavailable", None)


def _open_ownership(grant: dict, busy: bool | None = None) -> tuple | bool | None:
  path = grant.get("ownership_db")
  if not isinstance(path, str) or not os.path.isabs(path) or not _ownership_parent_ok(path):
    return None
  descriptor, conn = None, None
  try:
    descriptor = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
    found = os.fstat(descriptor)
    identity = grant.get("ownership_id")
    if not _private_reg_ok(found) or not isinstance(identity, str) or identity.rsplit(":", 1)[-1] != str(found.st_ino):
      return None
    wait = {"timeout": _Patience.WAIT} if _Patience.repeat_until is None else {"timeout": 0, "factory": _RecordConnection}
    conn = sqlite3.connect(f"file:{urllib.parse.quote(path)}?mode=rw", uri=True, isolation_level=None, **wait)
    opened = (conn, descriptor)
    if conn.execute("PRAGMA user_version").fetchone()[0] != 1 or not _is_the_record(grant, opened):
      return None
    conn.execute("PRAGMA synchronous = OFF")
    conn.execute("PRAGMA foreign_keys = ON")
    result = opened
    conn, descriptor = None, None
    return result
  except (OSError, sqlite3.Error) as error:
    _raise_if_busy(error)
    return busy if _is_busy(error) else None
  finally:
    if conn is not None:
      conn.close()
    if descriptor is not None:
      os.close(descriptor)


def _close_ownership(opened: tuple) -> None:
  conn, descriptor = opened
  try:
    conn.close()
  finally:
    os.close(descriptor)


def _look_at_record(grant: dict) -> None:
  """Raise `_RecordBusy` while a try under this grant would only meet a busy record.

  A reader lets a writer begin and then blocks its commit, so only an exclusive
  lock shows that a claim can finish. Without a timeout it holds nobody up.
  """
  if _read_private_json(os.path.join(os.environ["BRAIN_LIFECYCLE_DIR"], "grant.json"), 16384) != grant:
    return
  opened = _open_ownership(grant)
  if not opened:
    return
  try:
    opened[0].patience = 0
    opened[0].execute("BEGIN EXCLUSIVE")
  except sqlite3.Error as error:
    _raise_if_busy(error)
  finally:
    _close_ownership(opened)


def _usable_record(conn: sqlite3.Connection) -> bool:
  """Refuse every record that Rust would: changed keys, unreadable values or broken references."""
  conn.execute("SELECT frontend, native_id, launch_nonce, claimed_at FROM claims INDEXED BY claims_by_launch LIMIT 0")
  keys = [r[0] for r in conn.execute("SELECT name FROM pragma_table_info('claims') WHERE pk > 0 ORDER BY pk")]
  index = [r[0] for r in conn.execute("SELECT name FROM pragma_index_info('claims_by_launch') ORDER BY seqno")]
  if keys != ["frontend", "native_id"] or index != ["launch_nonce"]:
    return False

  def text(value):
    return type(value) is str

  def number(value):
    return type(value) is int

  def process(value):
    return number(value) and 0 <= value <= 0xFFFFFFFF

  def tui(value):
    return text(value) and re.fullmatch(r"[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", value) is not None

  def optional(check):
    return lambda value: value is None or check(value)

  def one_of(*names):
    return lambda value: value in names

  frontend = one_of("claude", "codex", "pi")
  columns = {
    "claims": {"frontend": frontend, "native_id": text, "launch_nonce": text, "claimed_at": number},
    "tuis": {
      "tui_id": tui, "workspace_id": text, "workspace_name": text, "brain_version": text, "pid": process,
      "process_started": optional(text), "live_lock": text, "started_at": number,
    },
    "launches": {
      "launch_nonce": text, "tui_id": tui, "workspace_id": text, "instance_id": optional(text), "tab_title": text,
      "role": one_of("main", "additional", "skill", "email", "sms"), "frontend": frontend, "native_id": optional(text),
      "state": one_of("claimed", "spawning", "running", "stopping", "reserved"),
      "agent_pid": optional(process), "agent_started": optional(text), "revision": number,
    },
  }
  for table, checks in columns.items():
    for row in conn.execute(f"SELECT {', '.join(checks)} FROM {table}"):
      if not all(check(value) for check, value in zip(checks.values(), row)):
        return False
  # A launch's own conversation needs its exact claim. More claims, or no conversation yet, are ordinary.
  return conn.execute(
    """SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)
           OR EXISTS (SELECT 1 FROM launches WHERE NOT EXISTS
                      (SELECT 1 FROM tuis WHERE tuis.tui_id = launches.tui_id))
           OR EXISTS (SELECT 1 FROM claims WHERE NOT EXISTS
                      (SELECT 1 FROM launches WHERE launches.launch_nonce = claims.launch_nonce))
           OR EXISTS (SELECT 1 FROM launches WHERE native_id IS NOT NULL AND NOT EXISTS
                      (SELECT 1 FROM claims WHERE claims.frontend = launches.frontend
                       AND claims.native_id = launches.native_id AND claims.launch_nonce = launches.launch_nonce))"""
  ).fetchone() == (0,)


def _claim_native(grant: dict, session_id: str) -> tuple[str, dict | None]:
  """Claim first, capturing the revision inside this exact claim transaction."""
  opened = _open_ownership(grant)
  if opened is None:
    return _without_record(grant, session_id)
  conn, _ = opened
  frontend, nonce = grant["frontend"], grant["launch_nonce"]
  try:
    conn.execute("BEGIN IMMEDIATE")
    if not _is_the_record(grant, opened):
      return _without_record(grant, session_id)
    if not _usable_record(conn):
      return _without_record(grant, session_id)
    launch = conn.execute(
      "SELECT state, revision FROM launches WHERE launch_nonce = ? AND tui_id = ? AND frontend = ? AND workspace_id = ?",
      (nonce, grant.get("tui_id"), frontend, grant["workspace_id"]),
    ).fetchone()
    if launch is None or launch[0] not in ("spawning", "running"):
      return "stale", None
    if type(launch[1]) is not int or launch[1] < 1:
      return "unavailable", None
    added = conn.execute(
      "INSERT INTO claims (frontend, native_id, launch_nonce, claimed_at) VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING",
      (frontend, session_id, nonce, int(time.time())),
    ).rowcount == 1
    owner = conn.execute(
      "SELECT launch_nonce FROM claims WHERE frontend = ? AND native_id = ?", (frontend, session_id)
    ).fetchone()
    if owner != (nonce,):
      return "conflict", None
    revision = launch[1] + 1
    conn.execute("UPDATE launches SET revision = ?, updated_at = ? WHERE launch_nonce = ?", (revision, int(time.time()), nonce))
    receipt = {"schema_version": 1, "tui_id": grant["tui_id"], "launch_nonce": nonce,
               "frontend": frontend, "session_id": session_id, "revision": revision}
    if not _is_the_record(grant, opened):
      return _without_record(grant, session_id)
    conn.execute("COMMIT")
    if not _is_the_record(grant, opened, True):
      return _without_record(grant, session_id)
    return ("new" if added else "held"), receipt
  except sqlite3.Error as error:
    _raise_if_busy(error)
    return _without_record(grant, session_id)
  finally:
    _close_ownership(opened)


def _bind_native(grant: dict, session_id: str, previous: str | None, receipt: dict) -> bool | None:
  """A stale receipt cannot change the current ID or release any old claim.

  False means a busy machine record stopped it, so nothing was decided. None
  covers every other end, including a completed binding.
  """
  if not _binding_proof(grant, session_id, receipt):
    return
  opened = _open_ownership(grant, False)
  if not opened:
    return opened
  conn, _ = opened
  frontend, nonce = grant["frontend"], grant["launch_nonce"]
  try:
    conn.execute("BEGIN IMMEDIATE")
    if not _is_the_record(grant, opened) or not _usable_record(conn):
      return
    current = conn.execute(
      "SELECT native_id FROM launches WHERE launch_nonce = ? AND tui_id = ? AND frontend = ? "
      "AND workspace_id = ? AND revision = ? AND state IN ('spawning', 'running') "
      "AND EXISTS (SELECT 1 FROM claims WHERE frontend = ? AND native_id = ? AND launch_nonce = ?)",
      (nonce, grant["tui_id"], frontend, grant["workspace_id"], receipt["revision"], frontend, session_id, nonce),
    ).fetchone()
    if current is None:
      return
    conn.execute(
      "DELETE FROM claims WHERE launch_nonce = ? AND frontend = ? AND native_id != ? AND native_id IN (?, ?)",
      (nonce, frontend, session_id, previous, current[0]),
    )
    conn.execute(
      "UPDATE launches SET native_id = ?, revision = revision + 1, updated_at = ? WHERE launch_nonce = ?",
      (session_id, int(time.time()), nonce),
    )
    if _is_the_record(grant, opened):
      conn.execute("COMMIT")
  except sqlite3.Error as error:
    _raise_if_busy(error)
    if _is_busy(error):
      return False
  finally:
    _close_ownership(opened)


def _drop_new_claim(grant: dict, session_id: str, receipt: dict) -> None:
  """Undo only this uncommitted attempt, never a later retry of the same ID."""
  if not _binding_proof(grant, session_id, receipt):
    return
  opened = _open_ownership(grant)
  if opened is None:
    return
  conn, _ = opened
  try:
    conn.execute("BEGIN IMMEDIATE")
    if not _is_the_record(grant, opened) or not _usable_record(conn):
      return
    removed = conn.execute(
      "DELETE FROM claims WHERE frontend = ? AND native_id = ? AND launch_nonce = ? "
      "AND EXISTS (SELECT 1 FROM launches WHERE launch_nonce = ? AND tui_id = ? AND frontend = ? "
      "AND revision = ? AND state IN ('spawning', 'running') AND (native_id IS NULL OR native_id != ?))",
      (grant["frontend"], session_id, grant["launch_nonce"], grant["launch_nonce"], grant["tui_id"],
       grant["frontend"], receipt["revision"], session_id),
    ).rowcount
    if removed:
      conn.execute("UPDATE launches SET revision = revision + 1 WHERE launch_nonce = ?", (grant["launch_nonce"],))
    if _is_the_record(grant, opened):
      conn.execute("COMMIT")
  except sqlite3.Error:
    pass
  finally:
    _close_ownership(opened)


def _open_grant_lock(lifecycle_dir: str) -> int | None:
  """Open the lock under which Brain revokes a skill launch. None if it is not private."""
  descriptor = os.open(os.path.join(lifecycle_dir, "grant.lock"),
    os.O_RDWR | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0), 0o600)
  if _private_reg_ok(os.fstat(descriptor)):
    return descriptor
  os.close(descriptor)
  return None


def _refusal_identity(lifecycle_dir: str) -> tuple | None:
  try:
    found = os.lstat(os.path.join(lifecycle_dir, "binding-refused.json"))
    if _private_reg_ok(found):
      return found.st_dev, found.st_ino, found.st_ctime_ns, found.st_mtime_ns, found.st_size
  except OSError:
    pass
  return None


def _update_refusal(lifecycle_dir: str, payload: dict | None, prior: tuple | None = None, authorize=None) -> None:
  # Stop may refuse independently of workspace availability. Serialize its
  # publication with Start's compare-and-clear, without acquiring any DB lock.
  import fcntl
  descriptor = None
  try:
    descriptor = os.open(os.path.join(lifecycle_dir, "binding-refused.lock"),
      os.O_RDWR | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0), 0o600)
    if not _private_reg_ok(os.fstat(descriptor)):
      return
    fcntl.flock(descriptor, fcntl.LOCK_EX)
    if authorize is not None and not authorize():
      return
    if payload is not None:
      _atomic_write_private_json(lifecycle_dir, "binding-refused.json", payload)
    elif prior is not None and _refusal_identity(lifecycle_dir) == prior:
      _unlink_quiet(os.path.join(lifecycle_dir, "binding-refused.json"))
  except OSError:
    pass
  finally:
    if descriptor is not None:
      os.close(descriptor)


def _write_refusal(lifecycle_dir: str, nonce: str, session_id: str, reason: str) -> None:
  """Content-free notice; the TUI independently verifies this launch's refusal."""
  if reason in ("conflict", "unavailable"):
    _update_refusal(lifecycle_dir, {"launch_nonce": nonce, "session_id": session_id, "reason": reason})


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
  if pending is not None and pending[0] == committed and pending[0] != pending[1] and _session_is_committed_for_launch(conn, scope, instance, pid, role, pending[1], has_manual, allow_provisional=pending[2]):
    return pending[1], True, pending[2]
  return committed, False, False


def _receipt_revision(grant, receipt):
  if not isinstance(receipt, dict):
    return None
  session = receipt.get("session_id")
  if not isinstance(session, str) or not session or any(ord(c) < 32 or 127 <= ord(c) < 160 for c in session):
    return None
  if _binding_proof(grant, session, receipt) and receipt["revision"] <= 9223372036854775807:
    return receipt["revision"]
  return None


def _supersedes_failure(grant, failure, receipt, row, claims):
  revision = _receipt_revision(grant, receipt)
  prior, failed = failure["previous_revision"], failure["revision"]
  if revision is None or (prior is not None and revision <= prior):
    return False
  session = receipt["session_id"]
  if failed is not None and (revision < failed or (revision == failed and session != failure["session_id"])):
    return False
  # Once bound, metadata updates leave the native ID and its claim intact.
  return row is not None and session in claims and (
    row[1] == revision or (row[1] > revision and row[2] == session)
  )


def _fail_start(launch, instance, pid, expected, session_id, attempt):
  """Keep acquired protection and ask the controller to stop this exact failed start."""
  lifecycle_dir = os.environ["BRAIN_LIFECYCLE_DIR"]
  prior_revision = _receipt_revision(expected, attempt["prior"])
  revision = _receipt_revision(expected, attempt["binding"])
  payload = {"launch_nonce": expected["launch_nonce"], "session_id": session_id,
             "reason": "binding-failed", "previous_revision": prior_revision, "revision": revision}
  row, claims = None, set()

  def current():
    ok, grant = _load_verified_grant(launch, instance, pid, expect_skill=expected["role"] == "skill")
    bound = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.json"), 8192)
    return ok and grant == expected and not _supersedes_failure(expected, payload, bound, row, claims)

  if not current():
    return
  opened = _open_ownership(expected)
  try:
    if opened is not None:
      conn, _ = opened
      conn.execute("BEGIN")
      row = conn.execute(
        "SELECT state, revision, native_id FROM launches WHERE launch_nonce=? AND tui_id=? AND frontend=? AND workspace_id=?",
        (expected["launch_nonce"], expected.get("tui_id"), expected["frontend"], expected["workspace_id"]),
      ).fetchone()
      if row is None or row[0] not in ("spawning", "running"):
        return
      if not _is_the_record(expected, opened):
        return
      # Capture claims under this read transaction, before the refusal lock.
      claims = {entry[0] for entry in conn.execute(
        "SELECT native_id FROM claims WHERE launch_nonce=? AND frontend=?",
        (expected["launch_nonce"], expected["frontend"]),
      )}
      # A rename or delayed process observation also advances the launch.
      # A higher revision alone cannot supersede a still-held failed claim.
      if revision is not None and (row[1] < revision or session_id not in claims):
        return
    if current():
      _update_refusal(lifecycle_dir, payload, authorize=current)
  except (OSError, sqlite3.Error):
    if current():
      _update_refusal(lifecycle_dir, payload, authorize=current)
  finally:
    if opened is not None:
      _close_ownership(opened)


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
  if not isinstance(data, dict):
    _hook_log("session-start", "bad-stdin-type")
    return
  if data.get("parent_session_id") or data.get("parentID") or data.get("parent_id"):
    _hook_log("session-start", "parent-ignored")
    return
  session_id = data.get("session_id")
  if not session_id and launch["BRAIN_AGENT_KIND"] == "codex":
    session_id = data.get("thread_id")
  if not isinstance(session_id, str) or not session_id or any(ord(c) < 32 or 127 <= ord(c) < 160 for c in session_id):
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

  ok, grant = _load_verified_grant(launch, instance, pid, expect_skill=not db_path or not instance)
  if not ok or not isinstance(grant, dict):
    _hook_log("session-start", "grant-revoked")
    return
  lifecycle_dir = os.environ["BRAIN_LIFECYCLE_DIR"]
  attempt = {"binding": None, "prior": _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.json"), 8192)}
  try:
    handled = _start_session(launch, session_id, source, db_path, instance, pid, attempt)
  except Exception as error:
    _hook_log("session-start", f"operation-{type(error).__name__}")
    handled = False
  if not handled:
    _fail_start(launch, instance, pid, grant, session_id, attempt)


def _start_session(launch, session_id, source, db_path, instance, pid, attempt):
  lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR") or ""
  if not db_path or not instance:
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
    try:
      lock_fd = _open_grant_lock(lifecycle_dir)
    except OSError:
      _hook_log("session-start", "grant-lock-error")
      return
    if lock_fd is None:
      _hook_log("session-start", "grant-lock-invalid")
      return
    try:
      return _start_skill(lock_fd, lifecycle_dir, launch, session_id, pid, attempt)
    finally:
      os.close(lock_fd)

  conn = sqlite3.connect(db_path, timeout=5, isolation_level=None)
  turn = _Patience()
  try:
    # Held across both transactions. A Stop that claimed between them would
    # advance the revision and leave the previous conversation held.
    turn.take_turn(lifecycle_dir)
    return _start_workspace(conn, turn, launch, session_id, source, instance, pid, attempt)
  finally:
    turn.end_turn()
    conn.close()


def _start_skill(lock_fd, lifecycle_dir, launch, session_id, pid, attempt):
  import fcntl

  def lock():
    fcntl.flock(lock_fd, fcntl.LOCK_EX)

  def unlock():
    fcntl.flock(lock_fd, fcntl.LOCK_UN)

  patience, grant = _Patience(), None
  patience.take_turn(lifecycle_dir)
  try:
    while True:
      lock()
      ok, current = _load_verified_grant(launch, None, pid, expect_skill=True)
      if not ok or not isinstance(current, dict) or (grant is not None and current != grant):
        _hook_log("session-start", "grant-revoked")
        return
      if grant is None:
        grant, prior_refusal = current, _refusal_identity(lifecycle_dir)
      try:
        claim, binding = patience.attempt(_claim_native, grant, session_id)
        break
      except _RecordBusy:
        unlock()
        patience.wait(grant)
    attempt["binding"] = binding
    if claim not in ("new", "held"):
      _hook_log("session-start", f"ownership-{claim}")
      _write_refusal(lifecycle_dir, grant["launch_nonce"], session_id, claim)
      return True
    if not _write_ready_marker(launch["BRAIN_AGENT_KIND"]):
      return
    receipt_path = os.path.join(lifecycle_dir, "binding-receipt.json")
    prior = _read_private_json(receipt_path, 8192)
    if not _binding_proof(grant, session_id, prior):
      # Skill binding releases the old claim before the new receipt exists.
      # Never leave the old receipt usable as lost-record authority.
      try:
        os.unlink(receipt_path)
      except FileNotFoundError:
        pass
      except OSError:
        _hook_log("session-start", "receipt-invalidate-error")
        return
    binding_patience, bind = _Patience(), (grant, session_id, None, binding)
    bound = _try_to_bind(binding_patience, bind)
    if not _atomic_write_private_json(lifecycle_dir, "binding-receipt.json", binding):
      return
    _update_refusal(lifecycle_dir, None, prior_refusal)
    _hook_log("session-start", "skill-ready")
    if not bound:
      unlock()
      _finish_binding(binding_patience, bind, lock, unlock, lambda: (
        _load_verified_grant(launch, None, pid, expect_skill=True) == (True, grant)
        and _read_private_json(receipt_path, 8192) == binding))
    return True
  finally:
    patience.end_turn()


def _try_to_bind(patience, bind) -> bool:
  """False only while another writer has the machine record and time is left."""
  try:
    if patience.attempt(_bind_native, *bind) is False:
      _hook_log("session-start", "binding-record-busy")
    return True
  except _RecordBusy:
    return False


def _finish_binding(patience, bind, acquire, release, authorized) -> None:
  """Bind an already published Start once the machine record is free.

  The receipt's revision still decides. A binding that never gets in leaves the
  same state as a crash after publication, which its exact receipt settles.
  """
  bound = False
  while not bound:
    patience.wait(bind[0])
    try:
      acquire()
    except sqlite3.Error as error:
      if _is_busy(error):
        _hook_log("session-start", "binding-workspace-busy")
      return
    try:
      bound = not authorized() or _try_to_bind(patience, bind)
    finally:
      release()


def _start_authority(conn, grant, scope, instance, pid, session_id, has_manual_table, attempt):
  """Return this Start's prior conversation, provisional flag and mapping flag, or None.

  Each try calls it again, because the saved session can change while neither
  lock is held.
  """
  lifecycle_dir = os.environ["BRAIN_LIFECYCLE_DIR"]
  nonce, role, expected_native = grant["launch_nonce"], grant["role"], grant.get("expected_native_id")
  mapped_session = _find_manual_mapping(conn, instance, scope) if role == "manual" and has_manual_table else None
  if not isinstance(expected_native, str) or not expected_native:
    exact = _find_locked_session(conn, scope, instance, pid, session_id)
    lineage = None if exact else _find_locked_session(conn, scope, instance, pid)
    if not exact and not lineage:
      _hook_log("session-start", "no-lineage")
      return None
    if mapped_session is None:
      return session_id if exact else lineage[0], False, False
    if not _find_locked_session(conn, scope, instance, pid, mapped_session):
      _hook_log("session-start", "mapping-mismatch")
      return None
    return mapped_session, False, True

  active_expected, reconciled, provisional = _resolve_active_expected(
    conn, lifecycle_dir, nonce, expected_native, scope, instance, pid, role, has_manual_table)
  expected_row = _find_locked_session(conn, scope, instance, pid, active_expected)
  if not expected_row:
    _hook_log("session-start", "expected-lineage-mismatch")
    return None
  if provisional:
    # Reconciling below removes the pending proof that says so.
    attempt["provisional"] = active_expected
  is_provisional = False
  if mapped_session is not None and mapped_session != active_expected:
    if expected_row[1] != "provisional" and attempt.get("provisional") != active_expected:
      _hook_log("session-start", "mapping-mismatch")
      return None
    if not _find_locked_session(conn, scope, instance, pid, mapped_session):
      _hook_log("session-start", "mapping-mismatch")
      return None
    is_provisional = True
  if reconciled:
    if not _atomic_write_private_json(
      lifecycle_dir, "binding-receipt.json", _pending_binding(grant, lifecycle_dir, active_expected)
    ):
      _hook_log("session-start", "receipt-reconcile-error")
      raise OSError("the committed receipt was not published")
    _unlink_quiet(os.path.join(lifecycle_dir, "binding-receipt.pending.json"))
    attempt["prior"] = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.json"), 8192)
  return active_expected, is_provisional, mapped_session == active_expected


def _start_workspace(conn, patience, launch, session_id, source, instance, pid, attempt):
  now = int(time.time())
  lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR") or ""
  pending_path = os.path.join(lifecycle_dir, "binding-receipt.pending.json") if lifecycle_dir else ""
  scope = (launch["BRAIN_AGENT_KIND"], launch["BRAIN_WORKSPACE_ID"], launch["BRAIN_ACTOR_ID"], launch["BRAIN_CHANNEL"])
  wrote_pending = False
  grant = None

  try:
    conn.execute("PRAGMA foreign_keys = ON;")
    # Transaction 1: Verify grant + exact authority, preflight filesystem targets,
    # stage binding-receipt.pending.json, mutate SQLite, and COMMIT before any
    # ready/binding-receipt.json publication.
    while True:
      patience.begin(conn)
      grant_ok, current = _load_verified_grant(launch, instance, pid, expect_skill=False)
      if not grant_ok or not isinstance(current, dict) or (grant is not None and current != grant):
        _hook_log("session-start", "grant-revoked")
        conn.rollback()
        return True
      if grant is None:
        grant, prior_refusal = current, _refusal_identity(lifecycle_dir)
      nonce, role, has_manual_table = grant["launch_nonce"], grant["role"], _has_manual_sessions_table(conn)
      authority = _start_authority(conn, grant, scope, instance, pid, session_id, has_manual_table, attempt)
      if authority is None:
        conn.rollback()
        return True
      # The machine-wide owner comes first. Lock order: state.db, then ownership.
      try:
        claim, binding = patience.attempt(_claim_native, grant, session_id)
        break
      except _RecordBusy:
        conn.rollback()
        patience.wait(grant)
    prior_owned_session, is_provisional, update_manual_mapping = authority
    attempt["binding"] = binding
    if claim not in ("new", "held"):
      _hook_log("session-start", f"ownership-{claim}")
      _write_refusal(lifecycle_dir, nonce, session_id, claim)
      conn.rollback()
      return True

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
          _write_refusal(lifecycle_dir, nonce, session_id, "conflict")
          conn.rollback()
          if claim == "new":
            _drop_new_claim(grant, session_id, binding)
          return True
        target_existed, target_prior_row = True, target

    if not _preflight_private_file_target(os.path.join(lifecycle_dir, "binding-receipt.json")):
      _hook_log("session-start", "receipt-path-invalid")
      conn.rollback()
      return
    if not _preflight_private_file_target(os.path.join(lifecycle_dir, "ready")):
      _hook_log("session-start", "ready-path-invalid")
      conn.rollback()
      return
    pending_attempt = {
      "launch_nonce": nonce, "from_session_id": prior_owned_session,
      "to_session_id": session_id, "provisional": is_provisional, "binding": binding,
      "attempt": os.urandom(16).hex(),
    }
    if nonce and prior_owned_session:
      if not _atomic_write_private_json(
        lifecycle_dir,
        "binding-receipt.pending.json",
        pending_attempt,
      ):
        _hook_log("session-start", "pending-receipt-error")
        conn.rollback()
        return
      wrote_pending = True

    effective_source = "provisional" if is_provisional else source
    conn.execute(
      "INSERT INTO brain_sessions "
      "(agent_kind, agent_session_id, brain_instance_id, locked_pid, source, "
      "workspace_id, actor_id, channel, created_at, last_active_at, completion_status) "
      "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active') "
      "ON CONFLICT(agent_kind, agent_session_id, workspace_id, actor_id, channel) DO UPDATE SET "
      "brain_instance_id = excluded.brain_instance_id, locked_pid = excluded.locked_pid, "
      "source = excluded.source, last_active_at = excluded.last_active_at, completion_status = 'active'",
      (scope[0], session_id, instance, pid, effective_source, scope[1], scope[2], scope[3], now, now),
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
        if wrote_pending:
          _unlink_quiet(pending_path)
        conn.rollback()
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
    if wrote_pending and conn.in_transaction:
      _unlink_quiet(pending_path)
    try:
      if conn.in_transaction:
        conn.rollback()
    except Exception:
      pass
    return

  # Transaction 2: Renew BEGIN IMMEDIATE + grant + DB authority before publishing.
  turn, patience, bound = patience, _Patience(), True
  bind = (grant, session_id, prior_owned_session, binding)
  try:
    patience.begin(conn)
    grant_ok_2, grant_2 = _load_verified_grant(launch, instance, pid, expect_skill=False)
    if not grant_ok_2 or grant_2 != grant:
      _hook_log("session-start", "grant-revoked-post-commit")
      conn.rollback()
      return True
    # Equal native IDs do not identify an attempt. A newer Start can commit
    # and bind this same conversation while transaction 1's writer is released.
    if not wrote_pending or _read_private_json(pending_path, 8192) != pending_attempt:
      _hook_log("session-start", "attempt-superseded-post-commit")
      conn.rollback()
      return True
    if not _session_is_committed_for_launch(
      conn, scope, instance, pid, role, session_id, has_manual_table, allow_provisional=is_provisional
    ):
      _hook_log("session-start", "authority-lost-post-commit")
      conn.rollback()
      return True
    if nonce:
      if not _atomic_write_private_json(
        lifecycle_dir, "binding-receipt.json", binding
      ):
        # Compensating rollback only if session_id is still active and prior can be cleanly re-locked.
        status_row = conn.execute(
          "SELECT completion_status FROM brain_sessions WHERE agent_kind = ? "
          "AND agent_session_id = ? AND workspace_id = ? AND actor_id = ? AND channel = ? "
          "AND brain_instance_id = ? AND locked_pid = ? LIMIT 1",
          (scope[0], session_id, scope[1], scope[2], scope[3], instance, pid),
        ).fetchone()
        rolled_back = False
        if prior_owned_session and prior_owned_session != session_id and status_row and status_row[0] == "active":
          relocked = conn.execute(
            "UPDATE brain_sessions SET locked_pid = ? WHERE brain_instance_id = ? "
            "AND agent_kind = ? AND workspace_id = ? AND actor_id = ? AND channel = ? "
            "AND agent_session_id = ? AND locked_pid IS NULL",
            (pid, instance, *scope, prior_owned_session),
          )
          if relocked.rowcount == 1:
            map_ok = True
            if update_manual_mapping:
              reverted = conn.execute(
                "UPDATE manual_sessions SET agent_session_id = ? WHERE manual_session_id = ? "
                "AND agent_kind = ? AND workspace_id = ? AND actor_id = ? AND channel = ? "
                "AND agent_session_id = ?",
                (prior_owned_session, instance, *scope, session_id),
              )
              map_ok = reverted.rowcount == 1
            if map_ok:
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
              rolled_back = True
              if wrote_pending:
                _unlink_quiet(pending_path)
        if not rolled_back:
          conn.rollback()
        _hook_log("session-start", "receipt-write-error")
        return
      if wrote_pending:
        _unlink_quiet(pending_path)
      bound = _try_to_bind(patience, bind)
      if bound:
        turn.end_turn()
      _update_refusal(lifecycle_dir, None, prior_refusal)
    ready = _write_ready_marker(launch["BRAIN_AGENT_KIND"])
    conn.commit()
    if ready:
      _hook_log("session-start", "recorded")
    if not bound:
      receipt_path = os.path.join(lifecycle_dir, "binding-receipt.json")
      _finish_binding(patience, bind, lambda: patience.begin(conn), conn.rollback, lambda: (
        _load_verified_grant(launch, instance, pid, expect_skill=False) == (True, grant)
        and _read_private_json(receipt_path, 8192) == binding
        and _session_is_committed_for_launch(
          conn, scope, instance, pid, role, session_id, has_manual_table, allow_provisional=is_provisional)))
    return True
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
