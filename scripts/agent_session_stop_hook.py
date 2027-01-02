#!/usr/bin/env python3
"""Record a frontend's final assistant message when its session stops."""
from __future__ import annotations

import json
import os
import pathlib
import re
import sqlite3
import stat
import subprocess
import sys
import tempfile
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


def _private_reg_ok(st: os.stat_result) -> bool:
  return (
    stat.S_ISREG(st.st_mode)
    and st.st_nlink == 1
    and st.st_uid == os.getuid()
    and (stat.S_IMODE(st.st_mode) & 0o777) == 0o600
  )


def _preflight_private_file_target(path: str) -> bool:
  try:
    return _private_reg_ok(os.lstat(path))
  except FileNotFoundError:
    return True
  except OSError:
    return False


def _unlink_quiet(path: str) -> None:
  try:
    os.unlink(path)
  except OSError:
    pass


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


def _turn_grant() -> dict | None:
  """Return the grant that currently authorizes this launch's turns."""
  lifecycle_dir, nonce = os.environ.get("BRAIN_LIFECYCLE_DIR"), os.environ.get("BRAIN_LAUNCH_NONCE")
  if not lifecycle_dir or not nonce or not os.path.isabs(lifecycle_dir):
    return None
  grant = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
  if not grant or grant.get("schema_version") != 2 or grant.get("launch_nonce") != nonce:
    return None
  if not _verify_owner_lock(lifecycle_dir, grant.get("owner_lock_id")):
    return None
  generation, role = grant.get("generation"), grant.get("role")
  if type(generation) is not int or generation < 1 or role not in ("manual", "skill", "receiver"):
    return None
  if (role in ("manual", "skill")) != (os.environ.get("BRAIN_CHANNEL") == "interactive"):
    return None
  for field, env in (("frontend", "BRAIN_AGENT_KIND"), ("workspace_id", "BRAIN_WORKSPACE_ID"),
                     ("actor_id", "BRAIN_ACTOR_ID"), ("channel", "BRAIN_CHANNEL"), ("instance_id", "BRAIN_INSTANCE_ID")):
    if grant.get(field) != os.environ.get(env):
      return None
  if role != "skill" and (type(grant.get("pid")) is not int or str(grant["pid"]) != os.environ.get("BRAIN_PID")):
    return None
  return grant


def _protect_turn(session_id: str, first: dict | None) -> bool:
  """Hold the conversation of a finished turn, in case its start event never came.

  A grant other than the `first` one this hook read authorizes nothing here.
  It never changes which conversation the tab is saved under: the turn may
  belong to another agent that runs inside this one.
  """
  grant = _turn_grant()
  if grant is None or grant != first:
    return False
  claim, _ = _claim_native(grant, session_id)
  if claim in ("new", "held"):
    return True
  _write_refusal(os.environ["BRAIN_LIFECYCLE_DIR"], grant["launch_nonce"], session_id, claim)
  return False


def _protect_without_workspace(patience: _Patience, session_id: str, first: dict | None) -> bool:
  """Protect a turn while the workspace is unavailable, checking the grant at every try."""
  grant = first or _turn_grant()
  while True:
    try:
      return patience.attempt(_protect_turn, session_id, grant)
    except _RecordBusy:
      patience.wait(grant)


def _protect_skill_session(session_id: str) -> bool:
  """Protect a turn under the lock that revokes its skill, held only during each try."""
  import fcntl
  grant = _turn_grant()
  if grant is None:
    return False
  lifecycle_dir = os.environ["BRAIN_LIFECYCLE_DIR"]
  patience, descriptor = _Patience(), None
  try:
    descriptor = _open_grant_lock(lifecycle_dir)
  except OSError:
    pass
  if descriptor is None:
    # Nothing could stop a claim made without this lock from following a revocation.
    _write_refusal(lifecycle_dir, grant["launch_nonce"], session_id, "unavailable")
    return False
  patience.take_turn(lifecycle_dir)
  try:
    while True:
      fcntl.flock(descriptor, fcntl.LOCK_EX)
      try:
        return patience.attempt(_protect_turn, session_id, grant)
      except _RecordBusy:
        fcntl.flock(descriptor, fcntl.LOCK_UN)
        patience.wait(grant)
  finally:
    patience.end_turn()
    os.close(descriptor)


def _protect_skill_turn() -> None:
  """A skill session publishes no answer, so its launch has no state.db scope."""
  try:
    payload = json.load(sys.stdin)
  except ValueError:
    return
  if not isinstance(payload, dict) or payload.get("parent_session_id") or payload.get("parentID") or payload.get("parent_id"):
    return
  session_id = payload.get("session_id") or payload.get("thread_id")
  if isinstance(session_id, str) and session_id and not _protect_skill_session(session_id):
    _hook_log("session-stop", "ownership-refused")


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
  if pending is None or pending[0] != committed or pending[0] == pending[1]:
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
  # Preserve the claim-transaction proof. Never derive one from current ownership.
  grant = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
  binding = _pending_binding(grant or {}, lifecycle_dir, candidate)
  if _atomic_write_private_json(lifecycle_dir, "binding-receipt.json", binding):
    _unlink_quiet(os.path.join(lifecycle_dir, "binding-receipt.pending.json"))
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
  if not grant or grant.get("schema_version") != 2 or grant.get("launch_nonce") != nonce:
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
    if not launch["BRAIN_INSTANCE_ID"] and os.environ.get("BRAIN_LAUNCH_NONCE"):
      _protect_skill_turn()
    _hook_log("session-stop", "missing-env")
    return
  patience = None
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
    pid_raw = os.environ.get("BRAIN_PID", "")
    pid = int(pid_raw) if pid_raw.isdigit() else None
    patience = _Patience()
    patience.take_turn(os.environ.get("BRAIN_LIFECYCLE_DIR") or "")
    grant = protected = None
    while protected is None:
      try:
        if conn is None:
          conn = sqlite3.connect(launch["BRAIN_STATE_DB"], timeout=5, isolation_level=None)
          conn.execute("PRAGMA foreign_keys = ON;")
        patience.begin(conn)
      except sqlite3.Error:
        # Opening, setup and locking can all fail before workspace authority.
        # Close first so independent missed-Start protection cannot reverse locks.
        if conn is not None:
          conn.close()
        conn = None
        if session_id and not _protect_without_workspace(patience, session_id, grant):
          _hook_log("session-stop", "ownership-refused")
        raise
      # Reconcile committed pending proof before lost-record protection needs it.
      # The workspace transaction remains first in the ownership lock order.
      # A grant replaced since the first try authorizes neither.
      grant_current = (grant is None or _turn_grant() == grant) and _grant_is_current(
        launch, pid, response_id, session_id, conn=conn,
      )
      grant = grant or _turn_grant()
      try:
        protected = not session_id or patience.attempt(_protect_turn, session_id, grant)
      except _RecordBusy:
        conn.rollback()
        patience.wait(grant)
    # From here the workspace writer itself keeps later hooks in order.
    patience.end_turn()
    if not protected:
      _hook_log("session-stop", "ownership-refused")
      return
    if not grant_current:
      _hook_log("session-stop", "grant-revoked")
      return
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
    if patience is not None:
      patience.end_turn()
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
