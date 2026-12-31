"""Stop protects missed Starts even if workspace open or setup fails."""

import os
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch


SETUP_FAILURE = """
real_connect, real_protect = sqlite3.connect, hook._protect_turn
open_workspaces = set()
class SetupFailure(sqlite3.Connection):
  def execute(self, statement, *args, **kwargs):
    if statement.startswith('PRAGMA foreign_keys'):
      raise sqlite3.OperationalError('workspace setup unavailable')
    return super().execute(statement, *args, **kwargs)
  def close(self):
    super().close()
    open_workspaces.discard(self)
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = SetupFailure
  conn = real_connect(path, *args, **kwargs)
  if path == os.environ['BRAIN_STATE_DB']:
    open_workspaces.add(conn)
  return conn
def protect(session, *args):
  assert not open_workspaces, 'workspace must close before independent protection'
  return real_protect(session, *args)
sqlite3.connect, hook._protect_turn = connect, protect
"""


class WorkspaceUnavailable(unittest.TestCase):
  def check_outcome(self, conflict):
    for frontend in FRONTENDS:
      for role, channel, expected in (
        ('manual', 'interactive', 'old'),
        ('receiver', 'email', 'pending-receiver-i1'),
        ('receiver', 'sms', 'pending-receiver-i1'),
        ('receiver', 'email', 'resumed'),
        ('receiver', 'sms', 'resumed'),
      ):
        for boundary in ('open', 'setup'):
          with self.subTest(frontend=frontend, role=role, channel=channel, expected=expected, boundary=boundary):
            launch = Launch(frontend=frontend, role=role, channel=channel, expected_native=expected)
            self.addCleanup(launch.close)
            launch.start('old')
            if conflict:
              launch.other_owns('missed')
            before = list(launch.state.iterdump())
            receipt = pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes()
            instrument = SETUP_FAILURE if boundary == 'setup' else ''
            if boundary == 'open':
              os.rename(launch.state_path, launch.state_path + '.saved')
              os.mkdir(launch.state_path)
            launch._run('agent_session_stop_hook.py', 'missed', instrument=instrument,
                        last_assistant_message='hi', turn_id='t')
            self.assertEqual(list(launch.state.iterdump()), before)
            self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes(), receipt)
            self.assertFalse(launch.answered)
            self.assertFalse(pathlib.Path(launch.lifecycle, 'binding-receipt.pending.json').exists())
            self.assertEqual(launch.current, 'old')
            if conflict:
              self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'missed', 'reason': 'conflict'})
              self.assertEqual(launch.claims, ['old'])
            else:
              self.assertEqual(launch.claims, ['missed', 'old'])
              self.assertIsNone(launch.refusal)

  def test_unavailable_workspace_still_claims_a_free_missed_start(self):
    self.check_outcome(False)

  def test_unavailable_workspace_still_refuses_another_launchs_conversation(self):
    self.check_outcome(True)


if __name__ == '__main__':
  unittest.main()
