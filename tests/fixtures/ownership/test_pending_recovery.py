"""Only a committed, still-authorized binding survives loss before publication."""

import fcntl
import json
import os
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch, OTHER_TUI


class PendingRecovery(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def receipt(self, launch, name="binding-receipt.json"):
    return json.loads(pathlib.Path(launch.lifecycle, name).read_text())

  def crash_start(self, launch, committed=True):
    launch._run("agent_session_start_hook.py", "new", source="startup", instrument=f"""
real = sqlite3.connect
class Crash(sqlite3.Connection):
  def commit(self):
    {'super().commit()' if committed else 'pass'}
    os._exit(0)
def connect(*args, **kwargs):
  kwargs['factory'] = Crash
  return real(*args, **kwargs)
sqlite3.connect = connect
""")
    pending = self.receipt(launch, "binding-receipt.pending.json")
    self.assertEqual(pending["to_session_id"], "new")
    self.assertEqual(pending["binding"]["revision"], 4)
    return pending["binding"]

  def test_stop_recovers_committed_pending_proof_after_record_loss_for_every_launch(self):
    for frontend in FRONTENDS:
      for role, channel, expected in (
        ("manual", "interactive", "old"),
        ("receiver", "email", "pending-receiver-i1"),
        ("receiver", "sms", "pending-receiver-i1"),
        ("receiver", "email", "resumed"),
        ("receiver", "sms", "resumed"),
      ):
        with self.subTest(frontend=frontend, role=role, channel=channel, expected=expected):
          launch = self.launch(frontend=frontend, role=role, channel=channel, expected_native=expected)
          launch.start("old")
          proof = self.crash_start(launch)
          self.assertEqual(launch.claims, ["new", "old"])
          os.unlink(launch.record_path)
          launch.stop("new")
          self.assertTrue(launch.answered)
          self.assertIsNone(launch.refusal)
          self.assertEqual(self.receipt(launch), proof)
          self.assertFalse(pathlib.Path(launch.lifecycle, "binding-receipt.pending.json").exists())
          self.assertFalse(pathlib.Path(launch.record_path).exists())

  def test_precommit_pending_never_authorizes_completion_after_record_loss(self):
    for frontend in FRONTENDS:
      with self.subTest(frontend=frontend):
        launch = self.launch(frontend=frontend)
        launch.start("old")
        receipt = self.receipt(launch)
        self.crash_start(launch, committed=False)
        self.assertEqual(launch.saved, ("old", ["old"]))
        os.unlink(launch.record_path)
        launch.stop("new")
        self.assertFalse(launch.answered)
        self.assertEqual(launch.refusal["reason"], "unavailable")
        self.assertEqual(self.receipt(launch), receipt)

  def test_pending_recovery_rechecks_the_exact_grant_and_workspace_authority(self):
    for control in (
      "workspace_id", "actor_id", "frontend", "instance_id", "pid", "launch_nonce",
      "owner_lock", "target_workspace", "target_actor", "target_frontend", "target_instance",
      "target_pid", "manual_mapping", "receiver_registration",
    ):
      with self.subTest(control=control):
        receiver = control == "receiver_registration"
        launch = self.launch(role="receiver" if receiver else "manual", channel="email" if receiver else "interactive")
        launch.start("old")
        receipt = self.receipt(launch)
        self.crash_start(launch)
        if control in ("workspace_id", "actor_id", "frontend", "instance_id", "pid", "launch_nonce"):
          launch.write_grant(**{control: 88 if control == "pid" else "foreign"})
        elif control == "owner_lock":
          fcntl.flock(launch.lock, fcntl.LOCK_UN)
        elif control.startswith("target_"):
          column = {"target_workspace": "workspace_id", "target_actor": "actor_id", "target_frontend": "agent_kind",
                    "target_instance": "brain_instance_id", "target_pid": "locked_pid"}[control]
          launch.state.execute(f"UPDATE brain_sessions SET {column}=? WHERE agent_session_id='new'", (88 if control == "target_pid" else "foreign",))
        elif control == "manual_mapping":
          launch.state.execute("UPDATE manual_sessions SET agent_session_id='old'")
        else:
          launch.state.execute("DELETE FROM receiver_session_registrations")
        os.unlink(launch.record_path)
        launch.stop("new")
        self.assertFalse(launch.answered)
        self.assertEqual(self.receipt(launch), receipt)
        self.assertTrue(pathlib.Path(launch.lifecycle, "binding-receipt.pending.json").exists())

  def test_foreign_pending_proof_cannot_recover_after_record_loss(self):
    for field, value in (("schema_version", None), ("tui_id", OTHER_TUI), ("launch_nonce", "n2"),
                         ("frontend", "pi"), ("session_id", "foreign"), ("revision", True)):
      with self.subTest(field=field):
        launch = self.launch()
        launch.start("old")
        self.crash_start(launch)
        pending = self.receipt(launch, "binding-receipt.pending.json")
        pending["binding"][field] = value
        pathlib.Path(launch.lifecycle, "binding-receipt.pending.json").write_text(json.dumps(pending))
        os.unlink(launch.record_path)
        launch.stop("new")
        self.assertFalse(launch.answered)
        self.assertEqual(launch.refusal["reason"], "unavailable")

  def test_skill_bind_before_receipt_never_recovers_from_an_unpublished_proof(self):
    for frontend in FRONTENDS:
      with self.subTest(frontend=frontend):
        launch = self.launch(role="skill", frontend=frontend)
        launch.start("old")
        launch._run("agent_session_start_hook.py", "new", instrument="""
real = hook._bind_native
def crash(*args):
  real(*args)
  os._exit(0)
hook._bind_native = crash
""")
        self.assertEqual((launch.claims, launch.current), (["new"], "new"))
        os.unlink(launch.record_path)
        for session in ("old", "new"):
          launch.stop(session)
          self.assertEqual(launch.refusal, {"launch_nonce": "n1", "session_id": session, "reason": "unavailable"})
        self.assertFalse(pathlib.Path(launch.lifecycle, "binding-receipt.json").exists())


if __name__ == "__main__":
  unittest.main()
