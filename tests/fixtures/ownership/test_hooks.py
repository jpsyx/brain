"""The real agent hooks against a real ownership record and a real state.db shape."""

import fcntl
import json
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parents[3]
CREATE = re.search(r'const CREATE: &str = "(.*?)";', (REPO / "src/ownership/schema/record.rs").read_text(), re.S).group(1)
SHARED = (
  "_unique_json_object", "_read_private_json",
  "_witness_names_record", "_is_the_record", "_without_record", "_open_ownership", "_claim_native", "_bind_native", "_drop_new_claim",
  "_RecordBusy", "_Patience", "_is_busy", "_RecordConnection", "_raise_if_busy", "_open_grant_lock",
  "_refusal_identity", "_update_refusal", "_ownership_parent_ok", "_write_refusal", "_binding_proof", "_pending_binding", "_close_ownership", "_look_at_record", "_usable_record",
)
FRONTENDS = ("claude", "codex", "pi")
# Rust reads a TUI only under a UUID, so an intact record holds nothing else.
TUI, OTHER_TUI = "7f3a5c21-0000-4000-8000-000000000001", "7f3a5c21-0000-4000-8000-000000000002"


class Launch:
  """One launch `n1` of `TUI`, and `OTHER_TUI`'s launch `n2`."""

  def __init__(self, role="manual", frontend="claude", channel="interactive", expected_native="old"):
    self.dir = os.path.realpath(tempfile.mkdtemp(dir="/tmp", prefix="brain-hook-"))
    self.role, self.frontend, self.channel = role, frontend, channel
    self.lifecycle = os.path.join(self.dir, "bundle/lifecycle")
    os.makedirs(self.lifecycle, 0o700)
    self.lock = open(os.path.join(self.dir, "bundle/owner.lock"), "w")
    os.chmod(self.lock.name, 0o600)
    fcntl.flock(self.lock, fcntl.LOCK_EX)
    self.record_path = os.path.join(self.dir, ".cache/brain/ownership/test-boot.db")
    os.makedirs(os.path.dirname(self.record_path), mode=0o700)
    os.close(os.open(self.record_path, os.O_CREAT | os.O_WRONLY, 0o600))
    self.record = sqlite3.connect(self.record_path, isolation_level=None)
    self.record.executescript(CREATE)
    self.record.execute("INSERT INTO meta VALUES ('record-1')")
    for tui, nonce in ((TUI, "n1"), (OTHER_TUI, "n2")):
      self.record.execute("INSERT INTO tuis VALUES (?, 'w', 'brain', '0', 99, 'x', 'l', 1)", (tui,))
      self.record.execute(
        "INSERT INTO launches VALUES (?, ?, 'w', NULL, 'T', 'main', ?, NULL, 'running', NULL, NULL, 1, 1, 1)",
        (nonce, tui, frontend),
      )
    self.state_path = os.path.join(self.dir, "state.db")
    self.state = sqlite3.connect(self.state_path, isolation_level=None)
    self.state.executescript(
      """CREATE TABLE brain_sessions (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
           workspace_id, actor_id, channel, created_at, last_active_at, completion_status,
           PRIMARY KEY (agent_kind, agent_session_id, workspace_id, actor_id, channel));
         CREATE TABLE manual_sessions (manual_session_id, agent_kind, agent_session_id, workspace_id, actor_id, channel);
         CREATE TABLE receiver_session_registrations (workspace_id, agent_kind, actor_id, channel, brain_instance_id);"""
    )
    owner = os.fstat(self.lock.fileno())
    self.grant = {
      "schema_version": 2, "launch_nonce": "n1", "generation": 1, "role": role, "workspace_id": "w", "actor_id": "a",
      "channel": channel, "frontend": frontend, "owner_lock_id": f"{owner.st_dev}:{owner.st_ino}",
      "tui_id": TUI, "ownership_db": self.record_path,
      "ownership_id": f"record-1:{os.stat(self.record_path).st_ino}",
    }
    self.witness_path = pathlib.Path(self.dir, ".config/brain/ownership/test-boot.json")
    self.witness_path.parent.mkdir(parents=True, mode=0o700)
    self.witness_path.write_text(json.dumps({"schema_version": 1, "record": self.grant["ownership_id"]}))
    self.witness_path.chmod(0o600)
    if role != "skill":
      self.lock_session("old", "i1", 77)
      self.state.execute("INSERT INTO manual_sessions VALUES ('i1', ?, 'old', 'w', 'a', 'interactive')", (frontend,))
      self.grant.update(instance_id="i1", pid=77, expected_native_id=expected_native, response_id="r1")
      if role == "receiver":
        self.state.execute("UPDATE brain_sessions SET agent_session_id=?, channel=?", (expected_native, channel))
        self.state.execute("INSERT INTO receiver_session_registrations VALUES ('w', ?, 'a', ?, 'i1')", (frontend, channel))
    self.write_grant()

  def close(self):
    self.record.close()
    self.state.close()
    self.lock.close()
    shutil.rmtree(self.dir)

  def lock_session(self, session, instance, pid):
    self.state.execute(
      "INSERT INTO brain_sessions VALUES (?, ?, ?, ?, 'startup', 'w', 'a', 'interactive', 1, 1, 'active')",
      (self.frontend, session, instance, pid),
    )

  def write_grant(self, **changes):
    self.grant.update(changes)
    path = os.path.join(self.lifecycle, "grant.json")
    pathlib.Path(path).write_text(json.dumps(self.grant))
    os.chmod(path, 0o600)

  def _run(self, hook, session, instrument="", **payload):
    environment = {
      "PATH": os.environ["PATH"], "HOME": self.dir, "BRAIN_WORKSPACE_ID": "w", "BRAIN_WORKSPACE": "brain",
      "BRAIN_ROOT": self.dir, "BRAIN_ACTOR_ID": "a", "BRAIN_CHANNEL": self.channel,
      "BRAIN_AGENT_KIND": self.frontend, "BRAIN_LIFECYCLE_DIR": self.lifecycle, "BRAIN_LAUNCH_NONCE": "n1",
    }
    if self.role != "skill":
      environment.update(
        BRAIN_STATE_DB=self.state_path, BRAIN_INSTANCE_ID="i1", BRAIN_PID="77", BRAIN_RESPONSE_ID="r1",
        BRAIN_RESPONSE_DIR=os.path.join(self.dir, "responses"),
      )
    key = "thread_id" if self.frontend == "codex" else "session_id"
    script = str(REPO / "scripts" / hook)
    command = [sys.executable, "-B", script]
    if instrument:
      setup = f"import importlib.util, os, sqlite3, json; spec=importlib.util.spec_from_file_location('hook', {script!r}); hook=importlib.util.module_from_spec(spec); spec.loader.exec_module(hook)\n"
      command = [sys.executable, "-B", "-c", setup + instrument + "\nhook.main()"]
    done = subprocess.run(
      command,
      input=json.dumps({key: session, **payload}), text=True, env=environment, capture_output=True, timeout=60,
    )
    if done.returncode or done.stderr:
      raise AssertionError(f"{hook}: {done.returncode} {done.stderr}")

  def start(self, session):
    self._run("agent_session_start_hook.py", session, source="startup")

  def stop(self, session):
    self._run("agent_session_stop_hook.py", session, last_assistant_message="hi", turn_id="t")

  def other_owns(self, session):
    self.record.execute("INSERT INTO claims VALUES (?, ?, 'n2', 1)", (self.frontend, session))

  @property
  def claims(self):
    return sorted(row[0] for row in self.record.execute("SELECT native_id FROM claims WHERE launch_nonce = 'n1'"))

  @property
  def current(self):
    return self.record.execute("SELECT native_id FROM launches WHERE launch_nonce = 'n1'").fetchone()[0]

  @property
  def saved(self):
    """What the workspace database says about this tab."""
    locked = self.state.execute("SELECT agent_session_id FROM brain_sessions WHERE locked_pid = 77").fetchall()
    return self.state.execute("SELECT agent_session_id FROM manual_sessions").fetchone()[0], sorted(r[0] for r in locked)

  @property
  def refusal(self):
    path = pathlib.Path(self.lifecycle, "binding-refused.json")
    return json.loads(path.read_text()) if path.exists() else None

  @property
  def ready(self):
    return os.path.exists(os.path.join(self.lifecycle, "ready"))

  @property
  def answered(self):
    return os.path.exists(os.path.join(self.dir, "responses/r1.json"))


class Hooks(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def each(self, **options):
    for frontend in FRONTENDS:
      yield self.launch(frontend=frontend, **options)

  def test_a_new_conversation_moves_the_claim_and_the_saved_tab(self):
    for launch in self.each():
      launch.start("old")
      self.assertEqual((launch.claims, launch.current, launch.saved), (["old"], "old", ("old", ["old"])))
      launch.start("new")
      self.assertEqual((launch.claims, launch.current, launch.saved), (["new"], "new", ("new", ["new"])))
      launch.stop("new")
      self.assertTrue(launch.answered)

  def test_a_refused_switch_changes_nothing_and_publishes_nothing(self):
    for launch in self.each():
      launch.start("old")
      launch.other_owns("taken")
      launch.start("taken")
      self.assertEqual(launch.refusal, {"launch_nonce": "n1", "session_id": "taken", "reason": "conflict"})
      self.assertEqual((launch.claims, launch.current, launch.saved), (["old"], "old", ("old", ["old"])))
      launch.stop("taken")
      self.assertFalse(launch.answered)

  def test_a_later_allowed_switch_takes_the_refusal_back(self):
    launch = self.launch()
    launch.start("old")
    launch.other_owns("taken")
    launch.start("taken")
    launch.start("free")
    self.assertIsNone(launch.refusal)
    self.assertEqual(launch.claims, ["free"])

  def test_a_turn_without_a_start_event_is_held_but_not_saved(self):
    for launch in self.each():
      launch.start("old")
      launch.stop("lost")
      self.assertEqual((launch.claims, launch.saved), (["lost", "old"], ("old", ["old"])))
      self.assertFalse(launch.answered)
      self.assertIsNone(launch.refusal)

  def test_a_skill_session_claims_before_it_counts_as_ready(self):
    for launch in self.each(role="skill"):
      launch.start("s1")
      self.assertEqual((launch.claims, launch.ready), (["s1"], True))
      launch.start("s2")
      self.assertEqual(launch.claims, ["s2"])
      launch.stop("s3")
      self.assertEqual(launch.claims, ["s2", "s3"])

  def test_a_refused_skill_session_is_never_ready(self):
    for launch in self.each(role="skill"):
      launch.other_owns("s1")
      launch.start("s1")
      self.assertIsNotNone(launch.refusal)
      self.assertEqual((launch.refusal["reason"], launch.ready), ("conflict", False))

  def lose(self, launch, how):
    path = launch.record_path
    if how == "deleted":
      os.unlink(path)
    elif how == "copied":
      # Valid, and the same rows. Only its file number tells.
      shutil.copy2(path, path + ".copy")
      os.replace(path + ".copy", path)
    elif how == "another":
      launch.record.execute("UPDATE meta SET record_id = 'record-2'")

  def test_a_lost_record_refuses_a_switch_and_lets_the_running_conversation_go_on(self):
    for how in ("deleted", "copied", "another"):
      for role in ("manual", "skill"):
        with self.subTest(how=how, role=role):
          launch = self.launch(role=role)
          launch.start("old")
          self.lose(launch, how)
          before = os.path.exists(launch.record_path) and pathlib.Path(launch.record_path).read_bytes()
          launch.start("old")
          launch.stop("old")
          self.assertIsNone(launch.refusal)
          self.assertEqual(launch.answered, role == "manual")
          launch.start("new")
          self.assertIsNotNone(launch.refusal)
          self.assertEqual(launch.refusal["reason"], "unavailable")
          self.assertEqual(launch.saved if role == "manual" else None, ("old", ["old"]) if role == "manual" else None)
          launch.stop("new")
          self.assertIsNotNone(launch.refusal)
          self.assertEqual(launch.refusal["session_id"], "new")
          after = os.path.exists(launch.record_path) and pathlib.Path(launch.record_path).read_bytes()
          self.assertEqual(after, before)

  def test_a_record_that_was_never_there_starts_nothing(self):
    launch = self.launch(role="skill")
    os.unlink(launch.record_path)
    launch.start("s1")
    self.assertIsNotNone(launch.refusal)
    self.assertEqual((launch.refusal["reason"], launch.ready), ("unavailable", False))

  def test_a_conversation_from_before_a_loss_belongs_to_its_own_launch_only(self):
    launch = self.launch()
    launch.start("old")
    os.unlink(launch.record_path)
    receipt = pathlib.Path(launch.lifecycle, "binding-receipt.json")
    receipt.write_text(json.dumps({"session_id": "old", "launch_nonce": "n2"}))
    launch.stop("old")
    self.assertIsNotNone(launch.refusal)
    self.assertEqual((launch.refusal["reason"], launch.answered), ("unavailable", False))

  def test_events_of_a_stopping_or_older_launch_change_nothing(self):
    launch = self.launch()
    launch.start("old")
    launch.record.execute("UPDATE launches SET state = 'stopping' WHERE launch_nonce = 'n1'")
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved), (["old"], ("old", ["old"])))
    launch = self.launch()
    launch.start("old")
    launch.write_grant(launch_nonce="later")
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved, launch.refusal), (["old"], ("old", ["old"]), None))

  def test_a_claim_is_dropped_when_the_workspace_database_refuses(self):
    launch = self.launch()
    launch.start("old")
    launch.lock_session("busy", "i2", 88)
    launch.start("busy")
    self.assertIsNotNone(launch.refusal)
    self.assertEqual((launch.claims, launch.refusal["reason"]), (["old"], "conflict"))

  def test_a_failed_receipt_keeps_protection_until_the_controller_stops(self):
    launch = self.launch()
    launch.start("old")
    os.mkdir(os.path.join(launch.lifecycle, "binding-receipt.pending.json"))
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved), (["new", "old"], ("old", ["old"])))
    self.assertEqual(launch.refusal["reason"], "binding-failed")

  def test_both_hooks_carry_the_same_ownership_code(self):
    def functions(name):
      source = (REPO / "scripts" / name).read_text()
      return [re.search(rf"^(?:def|class) {shared}\b.*?(?=^\S)", source, re.S | re.M).group(0).rstrip() for shared in SHARED]

    self.assertEqual(functions("agent_session_start_hook.py"), functions("agent_session_stop_hook.py"))


if __name__ == "__main__":
  unittest.main()
