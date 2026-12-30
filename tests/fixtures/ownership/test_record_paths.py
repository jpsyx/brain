"""Hook ownership access obeys the Rust record's private immediate parent."""

import os
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch


HOOKS = ('agent_session_start_hook.py', 'agent_session_stop_hook.py')


class RecordPaths(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def test_nonprivate_parent_allows_only_exact_active_receipt_without_record_writes(self):
    for frontend in FRONTENDS:
      for role, channel in (('manual', 'interactive'), ('skill', 'interactive'), ('receiver', 'email'), ('receiver', 'sms')):
        for hook in HOOKS:
          with self.subTest(frontend=frontend, role=role, channel=channel, hook=hook):
            launch = self.launch(frontend=frontend, role=role, channel=channel)
            launch.start('old')
            receipt = pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes()
            os.chmod(os.path.dirname(launch.record_path), 0o750)
            before = pathlib.Path(launch.record_path).read_bytes()
            launch._run(hook, 'old', source='startup', last_assistant_message='hi', turn_id='t')
            self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)
            self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes(), receipt)
            self.assertIsNone(launch.refusal)
            launch._run(hook, 'new', source='startup', last_assistant_message='hi', turn_id='t')
            self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'unavailable'})
            self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)
            self.assertEqual(launch.claims, ['old'])
            if role == 'manual':
              self.assertEqual(launch.saved, ('old', ['old']))

  def test_parent_changed_after_open_or_during_claim_rolls_back_machine_writes(self):
    for hook in HOOKS:
      for boundary in ('after-open', 'before-commit'):
        with self.subTest(hook=hook, boundary=boundary):
          launch = self.launch()
          launch.start('old')
          before = pathlib.Path(launch.record_path).read_bytes()
          instrument = """
real_open = hook._open_ownership
def opened(grant):
  result = real_open(grant)
  os.chmod(os.path.dirname(grant['ownership_db']), 0o750)
  return result
hook._open_ownership = opened
""" if boundary == 'after-open' else """
real_check = hook._is_the_record
checks = 0
def checked(grant, opened):
  global checks
  checks += 1
  if checks == 3:
    os.chmod(os.path.dirname(grant['ownership_db']), 0o750)
  return real_check(grant, opened)
hook._is_the_record = checked
"""
          launch._run(hook, 'new', instrument=instrument, source='startup', last_assistant_message='hi', turn_id='t')
          self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'unavailable'})
          self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)
          self.assertEqual((launch.claims, launch.saved), (['old'], ('old', ['old'])))

  def test_symlink_immediate_parent_never_authorizes_a_new_claim(self):
    for hook in HOOKS:
      launch = self.launch()
      launch.start('old')
      alias = pathlib.Path(launch.dir, 'alias')
      record = pathlib.Path(launch.record_path)
      alias.symlink_to(record.parent, target_is_directory=True)
      launch.write_grant(ownership_db=str(alias / record.name))
      before = pathlib.Path(launch.record_path).read_bytes()
      launch._run(hook, 'new', source='startup', last_assistant_message='hi', turn_id='t')
      self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'unavailable'})
      self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)


if __name__ == '__main__':
  unittest.main()
