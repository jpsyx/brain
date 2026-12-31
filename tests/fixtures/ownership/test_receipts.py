"""Binding proof survives crashes, and stale proof never releases a claim."""

import json
import os
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch, OTHER_TUI, TUI


class Receipts(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def receipt(self, launch, name="binding-receipt.json"):
    return json.loads(pathlib.Path(launch.lifecycle, name).read_text())

  def revision(self, launch):
    return launch.record.execute("SELECT revision FROM launches WHERE launch_nonce='n1'").fetchone()[0]

  def test_each_frontend_receipt_names_the_claim_transaction_and_exact_owner(self):
    for frontend in FRONTENDS:
      for role in ("manual", "skill"):
        with self.subTest(frontend=frontend, role=role):
          launch = self.launch(frontend=frontend, role=role)
          launch.start("old")
          receipt = self.receipt(launch)
          self.assertEqual(receipt, {
            "schema_version": 1, "tui_id": TUI, "launch_nonce": "n1",
            "frontend": frontend, "session_id": "old", "revision": 2,
          })
          self.assertEqual(self.revision(launch), 3)

  def test_manual_crash_after_receipt_retains_the_exact_transition_for_maintenance(self):
    launch = self.launch()
    launch.start("old")
    launch._run("agent_session_start_hook.py", "new", instrument="hook._bind_native = lambda *args: os._exit(0)")
    self.assertEqual((launch.claims, launch.current, launch.saved), (["new", "old"], "old", ("new", ["new"])))
    self.assertEqual(self.receipt(launch)["revision"], self.revision(launch))
    launch.start("new")
    self.assertEqual((launch.claims, launch.current), (["new"], "new"))

  def test_skill_crash_after_binding_retains_the_claim_without_fabricating_a_receipt(self):
    launch = self.launch(role="skill")
    launch.start("old")
    launch._run("agent_session_start_hook.py", "new", instrument="""
real = hook._bind_native
def crash(*args):
  real(*args)
  os._exit(0)
hook._bind_native = crash
"""
    )
    self.assertEqual((launch.claims, launch.current), (["new"], "new"))
    self.assertFalse(pathlib.Path(launch.lifecycle, "binding-receipt.json").exists())
    launch.start("new")
    self.assertEqual(self.receipt(launch)["session_id"], "new")

  def test_newer_claim_invalidates_final_binding_even_when_its_id_was_already_held(self):
    for role in ("manual", "skill"):
      launch = self.launch(role=role)
      launch.start("old")
      launch._run("agent_session_start_hook.py", "new", instrument="""
real = hook._bind_native
def changed(grant, session, previous, receipt):
  hook._claim_native(grant, session)
  return real(grant, session, previous, receipt)
hook._bind_native = changed
"""
      )
      self.assertEqual((launch.claims, launch.current), (["new", "old"], "old"))
      self.assertLess(self.receipt(launch)["revision"], self.revision(launch))

  def test_skill_crash_cannot_reuse_a_receipt_for_a_released_conversation_after_loss(self):
    launch = self.launch(role="skill")
    launch.start("old")
    launch._run("agent_session_start_hook.py", "new", instrument="""
real = hook._bind_native
def crash(*args):
  real(*args)
  os._exit(0)
hook._bind_native = crash
"""
    )
    self.assertEqual(launch.claims, ["new"])
    os.unlink(launch.record_path)
    launch.start("old")
    self.assertIsNotNone(launch.refusal)
    self.assertEqual(launch.refusal["reason"], "unavailable")

  def test_post_commit_reconciliation_preserves_pending_proof_in_start_and_stop(self):
    for hook in ("agent_session_start_hook.py", "agent_session_stop_hook.py"):
      launch = self.launch()
      launch.start("old")
      launch._run("agent_session_start_hook.py", "new", instrument="""
real = sqlite3.connect
class Crash(sqlite3.Connection):
  def commit(self):
    super().commit()
    os._exit(0)
def connect(*args, **kwargs):
  kwargs['factory'] = Crash
  return real(*args, **kwargs)
sqlite3.connect = connect
"""
      )
      pending = self.receipt(launch, "binding-receipt.pending.json")
      self.assertIn("binding", pending)
      proof = pending["binding"]
      self.assertEqual((proof["session_id"], proof["revision"]), ("new", self.revision(launch)))
      launch._run(hook, "new", last_assistant_message="hi", turn_id="t", instrument="""
real = hook._atomic_write_private_json
def publish(directory, filename, value):
  result = real(directory, filename, value)
  if filename == 'binding-receipt.json':
    os._exit(0)
  return result
hook._atomic_write_private_json = publish
"""
      )
      self.assertEqual(self.receipt(launch), proof)
      self.assertEqual(launch.claims, ["new", "old"])

  def test_record_swapped_after_open_or_claim_cannot_bind_or_write_replacement(self):
    for boundary in ("_open_ownership", "_is_the_record"):
      launch = self.launch()
      launch.start("old")
      launch._run("agent_session_start_hook.py", "new", instrument=f"""
import shutil
real = hook.{boundary}
calls = 0
def swapped(*args):
  global calls
  result = real(*args)
  calls += 1
  if calls == {1 if boundary == '_open_ownership' else 3}:
    path = args[0]['ownership_db']
    shutil.copy2(path, path + '.copy')
    os.replace(path + '.copy', path)
  return result
hook.{boundary} = swapped
"""
      )
      self.assertEqual(launch.saved, ("old", ["old"]))
      self.assertEqual(launch.refusal["reason"], "unavailable")

  def test_lost_record_fallback_requires_the_same_versioned_owner_tuple(self):
    for field, value in (("schema_version", None), ("tui_id", OTHER_TUI), ("frontend", "pi"), ("revision", True)):
      launch = self.launch()
      launch.start("old")
      receipt = self.receipt(launch)
      receipt[field] = value
      pathlib.Path(launch.lifecycle, "binding-receipt.json").write_text(json.dumps(receipt))
      os.unlink(launch.record_path)
      launch.stop("old")
      self.assertFalse(launch.answered)
      self.assertEqual(launch.refusal["reason"], "unavailable")

  def test_a_failed_retry_does_not_drop_an_existing_claim(self):
    launch = self.launch()
    launch.start("old")
    launch._run("agent_session_start_hook.py", "new", instrument="""
real = hook._claim_native
def crash(*args):
  real(*args)
  os._exit(0)
hook._claim_native = crash
"""
    )
    self.assertEqual(launch.claims, ["new", "old"])
    os.mkdir(os.path.join(launch.lifecycle, "binding-receipt.pending.json"))
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved), (["new", "old"], ("old", ["old"])))

  def test_malformed_claim_storage_refuses_before_workspace_commit(self):
    launch = self.launch()
    launch.record.execute("DROP TABLE claims")
    launch.record.execute("CREATE TABLE claims (frontend, native_id, launch_nonce, claimed_at)")
    launch.start("new")
    self.assertEqual(launch.saved, ("old", ["old"]))
    self.assertEqual(launch.refusal["reason"], "unavailable")


if __name__ == "__main__":
  unittest.main()
