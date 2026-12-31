"""A damaged record permits exact receipt continuation, never record writes."""

import importlib.util
import json
import os
import pathlib
import unittest
from unittest import mock

from test_hooks import FRONTENDS, Launch, OTHER_TUI, REPO

# The Rust ownership tests apply the same file, so both sides refuse the same records.
VECTORS = json.loads((REPO / "tests/fixtures/ownership/damage.json").read_text())

HOOKS = ("agent_session_start_hook.py", "agent_session_stop_hook.py")


def load(hook):
  spec = importlib.util.spec_from_file_location("hook", REPO / "scripts" / hook)
  module = importlib.util.module_from_spec(spec)
  spec.loader.exec_module(module)
  return module


class DamagedRecord(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def receipt(self, launch):
    return json.loads(pathlib.Path(launch.lifecycle, "binding-receipt.json").read_text())

  def damage(self, launch, kind):
    if kind in VECTORS["integrity"]:
      launch.record.executescript(VECTORS["integrity"][kind])
      return
    launch.record.execute("DROP INDEX claims_by_launch")
    if kind == "index":
      launch.record.execute("CREATE INDEX claims_by_launch ON claims(native_id)")
    elif kind == "primary_key":
      rows = launch.record.execute("SELECT * FROM claims").fetchall()
      launch.record.execute("DROP TABLE claims")
      launch.record.execute("CREATE TABLE claims(frontend TEXT, native_id TEXT, launch_nonce TEXT, claimed_at INTEGER, PRIMARY KEY(native_id, frontend))")
      launch.record.execute("CREATE INDEX claims_by_launch ON claims(launch_nonce)")
      launch.record.executemany("INSERT INTO claims VALUES (?, ?, ?, ?)", rows)

  def record(self, launch):
    return pathlib.Path(launch.record_path).read_bytes()

  def test_both_hooks_allow_only_active_exact_receipts_with_damaged_metadata(self):
    for frontend in FRONTENDS:
      for role, channel in (("manual", "interactive"), ("skill", "interactive"), ("receiver", "email"), ("receiver", "sms")):
        for hook in HOOKS:
          for damage in ("missing_index", "index", "primary_key", "missing backing claim"):
            with self.subTest(frontend=frontend, role=role, channel=channel, hook=hook, damage=damage):
              launch = self.launch(frontend=frontend, role=role, channel=channel)
              launch.start("old")
              receipt = self.receipt(launch)
              self.damage(launch, damage)
              before = self.record(launch)
              launch._run(hook, "old", source="startup", last_assistant_message="hi", turn_id="t")
              self.assertIsNone(launch.refusal)
              self.assertEqual(self.receipt(launch), receipt)
              if hook == "agent_session_stop_hook.py" and role != "skill":
                self.assertTrue(launch.answered)
              launch._run(hook, "new", source="startup", last_assistant_message="hi", turn_id="t")
              self.assertEqual(launch.refusal, {"launch_nonce": "n1", "session_id": "new", "reason": "unavailable"})
              self.assertEqual(self.record(launch), before)

  def test_damaged_metadata_does_not_admit_missing_or_foreign_receipts(self):
    for hook in HOOKS:
      for control, value in (("missing", None), ("schema_version", None), ("tui_id", OTHER_TUI),
                             ("launch_nonce", "n2"), ("frontend", "pi"), ("session_id", "foreign"), ("revision", True)):
        with self.subTest(hook=hook, control=control):
          launch = self.launch(role="skill")
          launch.start("old")
          receipt = self.receipt(launch)
          path = pathlib.Path(launch.lifecycle, "binding-receipt.json")
          if control == "missing":
            path.unlink()
          else:
            receipt[control] = value
            path.write_text(json.dumps(receipt))
          self.damage(launch, "index")
          before = self.record(launch)
          launch._run(hook, "old", source="startup", last_assistant_message="hi", turn_id="t")
          self.assertFalse(launch.answered)
          self.assertEqual(launch.refusal["reason"], "unavailable")
          self.assertEqual(self.record(launch), before)

  def test_fallback_after_receipt_before_binding_cannot_clean_up_damaged_record(self):
    launch = self.launch()
    launch.start("old")
    launch._run("agent_session_start_hook.py", "new", source="startup",
                instrument="hook._bind_native = lambda *args: os._exit(0)")
    self.assertEqual((launch.claims, launch.current, launch.saved), (["new", "old"], "old", ("new", ["new"])))
    proof = self.receipt(launch)
    self.assertEqual(proof["revision"], 4)
    self.damage(launch, "index")
    before = self.record(launch)
    launch.start("new")
    self.assertIsNone(launch.refusal)
    self.assertEqual(self.receipt(launch), proof)
    self.assertEqual(self.record(launch), before)
    self.assertEqual((launch.claims, launch.current), (["new", "old"], "old"))

  def test_exact_binding_proof_has_no_cleanup_authority_in_damaged_storage(self):
    for hook in HOOKS:
      for operation in ("_bind_native", "_drop_new_claim"):
        with self.subTest(hook=hook, operation=operation):
          launch = self.launch()
          launch.start("old")
          launch._run("agent_session_start_hook.py", "new", source="startup",
                      instrument="hook._bind_native = lambda *args: os._exit(0)")
          self.damage(launch, "index")
          before = self.record(launch)
          args = "grant, 'new', 'old', receipt" if operation == "_bind_native" else "grant, 'new', receipt"
          launch._run(hook, "new", instrument=f"""
directory = os.environ['BRAIN_LIFECYCLE_DIR']
grant = hook._read_private_json(os.path.join(directory, 'grant.json'), 16384)
receipt = hook._read_private_json(os.path.join(directory, 'binding-receipt.json'), 8192)
hook.{operation}({args})
os._exit(0)
""")
          self.assertEqual(self.record(launch), before)
          self.assertEqual((launch.claims, launch.current), (["new", "old"], "old"))

  def interrupted(self):
    """A launch whose move to `new` is proven by its receipt but not yet bound."""
    launch = self.launch()
    launch.start("old")
    launch._run("agent_session_start_hook.py", "new", source="startup",
                instrument="hook._bind_native = lambda *args: os._exit(0)")
    return launch, self.receipt(launch)

  def test_neither_hook_writes_to_a_record_that_rust_refuses(self):
    hooks = {name: load(name) for name in HOOKS}
    for name, damage in {**VECTORS["integrity"], **VECTORS["rows"]}.items():
      launch, receipt = self.interrupted()
      launch.record.executescript(damage)
      before = self.record(launch)
      for script, hook in hooks.items():
        with self.subTest(damage=name, hook=script), mock.patch.dict(os.environ, BRAIN_LIFECYCLE_DIR=launch.lifecycle):
          self.assertEqual(hook._claim_native(launch.grant, "new"), ("held", receipt))
          self.assertEqual(hook._claim_native(launch.grant, "fresh"), ("unavailable", None))
          hook._drop_new_claim(launch.grant, "new", receipt)
          hook._bind_native(launch.grant, "new", "old", receipt)
          self.assertEqual(self.record(launch), before)

  def test_a_restored_claim_makes_the_record_usable_again(self):
    for script in HOOKS:
      with self.subTest(hook=script):
        launch = self.launch()
        launch.start("old")
        claim = launch.record.execute("SELECT * FROM claims").fetchone()
        launch.record.execute("DELETE FROM claims")
        before = self.record(launch)
        launch._run(script, "new", source="startup", last_assistant_message="hi", turn_id="t")
        self.assertEqual(launch.refusal["reason"], "unavailable")
        self.assertEqual(self.record(launch), before)
        launch.record.execute("INSERT INTO claims VALUES (?, ?, ?, ?)", claim)
        launch.start("new")
        self.assertIsNone(launch.refusal)
        self.assertEqual((launch.claims, launch.current), (["new"], "new"))

  def test_both_hooks_accept_every_record_that_rust_accepts(self):
    for script in HOOKS:
      hook = load(script)
      for name, change in VECTORS["intact"].items():
        with self.subTest(record=name, hook=script):
          launch = self.launch()
          launch.record.execute("UPDATE launches SET native_id = 'old' WHERE launch_nonce = 'n1'")
          launch.record.execute("INSERT INTO claims VALUES (?, 'old', 'n1', 1)", (launch.frontend,))
          launch.record.executescript(change)
          self.assertTrue(hook._usable_record(launch.record))

  def test_intact_storage_still_binds_and_undoes_an_exact_attempt(self):
    for script in HOOKS:
      hook = load(script)
      for undo in (False, True):
        with self.subTest(hook=script, undo=undo):
          launch, receipt = self.interrupted()
          if undo:
            hook._drop_new_claim(launch.grant, "new", receipt)
            self.assertEqual((launch.claims, launch.current), (["old"], "old"))
          else:
            hook._bind_native(launch.grant, "new", "old", receipt)
            self.assertEqual((launch.claims, launch.current), (["new"], "new"))


if __name__ == "__main__":
  unittest.main()
