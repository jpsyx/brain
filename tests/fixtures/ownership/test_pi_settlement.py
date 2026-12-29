"""An empty successful pi turn still protects its unseen native conversation."""

import json
import os
import pathlib
import shutil
import subprocess
import unittest

from test_hooks import Launch, REPO


class PiSettlement(unittest.TestCase):
  def check_outcome(self, conflict):
    runtimes = [runtime for runtime in ('node', 'bun') if shutil.which(runtime)]
    self.assertTrue(runtimes, 'the pi settlement fixture requires Node or Bun')
    for runtime in runtimes:
      for role, channel, expected in (
        ('manual', 'interactive', 'old'), ('skill', 'interactive', 'old'),
        ('receiver', 'email', 'pending-receiver-i1'), ('receiver', 'sms', 'pending-receiver-i1'),
        ('receiver', 'email', 'resumed'), ('receiver', 'sms', 'resumed'),
      ):
        with self.subTest(runtime=runtime, role=role, channel=channel, expected=expected):
          launch = Launch(frontend='pi', role=role, channel=channel, expected_native=expected)
          self.addCleanup(launch.close)
          launch.start('old')
          if conflict:
            launch.other_owns('missed')
          for name in ('agent_session_start_hook.py', 'agent_session_stop_hook.py'):
            shutil.copyfile(REPO / 'scripts' / name, pathlib.Path(launch.lifecycle, name))
          environment = {
            'PATH': os.environ['PATH'], 'HOME': launch.dir, 'TMPDIR': launch.dir,
            'BRAIN_WORKSPACE_ID': 'w', 'BRAIN_WORKSPACE': 'brain', 'BRAIN_ROOT': launch.dir,
            'BRAIN_ACTOR_ID': 'a', 'BRAIN_CHANNEL': channel, 'BRAIN_AGENT_KIND': 'pi',
            'BRAIN_LIFECYCLE_DIR': launch.lifecycle, 'BRAIN_LAUNCH_NONCE': 'n1',
          }
          if role != 'skill':
            environment.update(BRAIN_STATE_DB=launch.state_path, BRAIN_INSTANCE_ID='i1', BRAIN_PID='77',
                               BRAIN_RESPONSE_ID='r1', BRAIN_RESPONSE_DIR=str(pathlib.Path(launch.dir, 'responses')))
          before = list(launch.state.iterdump())
          receipt = pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes()
          done = subprocess.run([runtime, str(REPO / 'tests/fixtures/pi/empty_settlement.mjs'),
                                 str(REPO / 'scripts/pi_brain_extension.ts'), 'missed'],
                                env=environment, capture_output=True, text=True, timeout=30)
          self.assertEqual(done.returncode, 0, done.stderr)
          self.assertFalse(launch.answered)
          self.assertEqual(list(launch.state.iterdump()), before)
          self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes(), receipt)
          settled = json.loads(done.stdout)
          if conflict:
            self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'missed', 'reason': 'conflict'})
            self.assertIsNotNone(settled['firstRefusal'])
            self.assertEqual(settled['secondRefusal'], settled['firstRefusal'])
          else:
            self.assertEqual(launch.claims, ['missed', 'old'])
            self.assertEqual(launch.record.execute("SELECT revision FROM launches WHERE launch_nonce='n1'").fetchone(), (4,))
            self.assertIsNone(launch.refusal)

  def test_empty_settlement_claims_once_without_an_answer(self):
    self.check_outcome(False)

  def test_empty_settlement_refuses_once_without_an_answer(self):
    self.check_outcome(True)


if __name__ == '__main__':
  unittest.main()
