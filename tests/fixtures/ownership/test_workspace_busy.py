"""Workspace contention must not leave a missed Start conversation unprotected."""

import pathlib
import unittest

from test_hooks import FRONTENDS, Launch


SHORT_BUSY_WAIT = """
real_connect = sqlite3.connect
class ShortBusyWait(sqlite3.Connection):
  def execute(self, statement, *args, **kwargs):
    if statement.startswith('PRAGMA busy_timeout'):
      statement = 'PRAGMA busy_timeout = 10;'
    return super().execute(statement, *args, **kwargs)
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = ShortBusyWait
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
"""


class WorkspaceBusy(unittest.TestCase):
  def launches(self):
    for frontend in FRONTENDS:
      for role, channel, expected in (
        ("manual", "interactive", "old"),
        ("receiver", "email", "pending-receiver-i1"),
        ("receiver", "sms", "pending-receiver-i1"),
        ("receiver", "email", "resumed"),
        ("receiver", "sms", "resumed"),
      ):
        for mode in ("IMMEDIATE", "EXCLUSIVE"):
          launch = Launch(frontend=frontend, role=role, channel=channel, expected_native=expected)
          self.addCleanup(launch.close)
          launch.start("old")
          yield launch, mode, dict(frontend=frontend, role=role, channel=channel, expected=expected, mode=mode)

  def stop_while_busy(self, launch, mode):
    tables = ("brain_sessions", "manual_sessions", "receiver_session_registrations")
    before = [launch.state.execute(f"SELECT * FROM {table}").fetchall() for table in tables]
    receipt_path = pathlib.Path(launch.lifecycle, "binding-receipt.json")
    receipt = receipt_path.read_bytes()
    launch.state.execute(f"BEGIN {mode}")
    try:
      # Only shorten SQLite's wait; the competing transaction remains held
      # until the real Stop hook exits, including any protective fallback.
      launch._run("agent_session_stop_hook.py", "missed", instrument=SHORT_BUSY_WAIT,
                  last_assistant_message="hi", turn_id="t")
      self.assertTrue(launch.state.in_transaction)
      self.assertEqual([launch.state.execute(f"SELECT * FROM {table}").fetchall() for table in tables], before)
      self.assertEqual(receipt_path.read_bytes(), receipt)
      self.assertFalse(launch.answered)
      self.assertFalse(pathlib.Path(launch.lifecycle, "binding-receipt.pending.json").exists())
    finally:
      launch.state.rollback()

  def test_busy_workspace_still_claims_a_free_missed_start_conversation(self):
    for launch, mode, case in self.launches():
      with self.subTest(**case):
        self.stop_while_busy(launch, mode)
        self.assertEqual((launch.claims, launch.current, launch.refusal), (["missed", "old"], "old", None))

  def test_busy_workspace_still_refuses_a_missed_start_owned_by_another_launch(self):
    for launch, mode, case in self.launches():
      with self.subTest(**case):
        launch.other_owns("missed")
        self.stop_while_busy(launch, mode)
        self.assertEqual(launch.refusal, {"launch_nonce": "n1", "session_id": "missed", "reason": "conflict"})
        self.assertEqual((launch.claims, launch.current), (["old"], "old"))
        self.assertEqual(launch.record.execute(
          "SELECT launch_nonce FROM claims WHERE frontend=? AND native_id='missed'", (launch.frontend,)
        ).fetchone(), ("n2",))


if __name__ == "__main__":
  unittest.main()
