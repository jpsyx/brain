"""Existing launches lose authority with their note, without losing exact completion."""

import json
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch
from test_record_paths import HOOKS


LOSSES = ('missing', 'unreadable', 'invalid', 'mismatched')
ROLES = (('manual', 'interactive'), ('skill', 'interactive'), ('receiver', 'email'), ('receiver', 'sms'))


def lose_note(launch, loss):
  if loss == 'missing':
    launch.witness_path.unlink()
  elif loss == 'unreadable':
    launch.witness_path.chmod(0)
  else:
    launch.witness_path.write_text('not a note' if loss == 'invalid' else '{"schema_version":1,"record":"another:1"}')


def restore_note(launch, original):
  if launch.witness_path.exists():
    launch.witness_path.chmod(0o600)
  launch.witness_path.write_bytes(original)
  launch.witness_path.chmod(0o600)


class WitnessLoss(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def test_missing_or_unusable_note_refuses_switches_but_keeps_exact_completion(self):
    for frontend in FRONTENDS:
      for role, channel in ROLES:
        for loss in LOSSES:
          with self.subTest(frontend=frontend, role=role, channel=channel, loss=loss):
            launch = self.launch(frontend=frontend, role=role, channel=channel)
            launch.start('old')
            original = launch.witness_path.read_bytes()
            receipt = pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes()
            before = pathlib.Path(launch.record_path).read_bytes()
            lose_note(launch, loss)
            launch.start('old')
            launch.stop('old')
            self.assertIsNone(launch.refusal)
            self.assertEqual(launch.answered, role != 'skill')
            self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes(), receipt)
            self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)
            for hook in HOOKS:
              launch._run(hook, 'new', source='startup', last_assistant_message='hi', turn_id='t')
              self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'unavailable'})
              self.assertEqual(launch.claims, ['old'])
              self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)
            restore_note(launch, original)
            launch.start('new')
            self.assertIsNone(launch.refusal)
            self.assertEqual((launch.current, launch.claims), ('new', ['new']))

  def test_note_loss_after_open_or_before_commit_rolls_back_claims(self):
    for frontend in FRONTENDS:
      for hook in HOOKS:
        for boundary in ('after-open', 'before-commit'):
          with self.subTest(frontend=frontend, hook=hook, boundary=boundary):
            launch = self.launch(frontend=frontend)
            launch.start('old')
            before = pathlib.Path(launch.record_path).read_bytes()
            instrument = f"note = {str(launch.witness_path)!r}\n" + ('''
real_open = hook._open_ownership
def opened(grant):
  result = real_open(grant)
  os.unlink(note)
  return result
hook._open_ownership = opened
''' if boundary == 'after-open' else '''
real_check = hook._is_the_record
checks = 0
def checked(grant, opened):
  global checks
  checks += 1
  if checks == 3:
    os.unlink(note)
  return real_check(grant, opened)
hook._is_the_record = checked
''')
            launch._run(hook, 'new', instrument=instrument, source='startup', last_assistant_message='hi', turn_id='t')
            self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'unavailable'})
            self.assertEqual((launch.claims, launch.saved), (['old'], ('old', ['old'])))
            self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)

  def test_a_missing_note_never_upgrades_an_inexact_receipt_to_completion(self):
    for frontend in FRONTENDS:
      for role, channel in ROLES:
        with self.subTest(frontend=frontend, role=role, channel=channel):
          launch = self.launch(frontend=frontend, role=role, channel=channel)
          launch.start('old')
          launch.witness_path.unlink()
          pathlib.Path(launch.lifecycle, 'binding-receipt.json').write_text('{"launch_nonce":"later","session_id":"old"}')
          before = pathlib.Path(launch.record_path).read_bytes()
          launch.stop('old')
          self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'old', 'reason': 'unavailable'})
          self.assertFalse(launch.answered)
          self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)

  def test_note_identity_comes_from_the_captured_record_not_ambient_home(self):
    for hook in HOOKS:
      with self.subTest(hook=hook):
        launch = self.launch()
        launch.start('old')
        other_home = pathlib.Path(launch.dir, 'other-home')
        other_note = other_home / '.config/brain/ownership/test-boot.json'
        other_note.parent.mkdir(parents=True, mode=0o700)
        other_note.write_bytes(launch.witness_path.read_bytes())
        other_note.chmod(0o600)
        instrument = f"os.environ['HOME'] = {str(other_home)!r}\nos.environ['XDG_CONFIG_HOME'] = {str(other_home / '.config')!r}\n"
        launch._run(hook, 'new', instrument=instrument, source='startup', last_assistant_message='hi', turn_id='t')
        self.assertIn('new', launch.claims)
        self.assertIsNone(launch.refusal)
        launch.witness_path.unlink()
        before = pathlib.Path(launch.record_path).read_bytes()
        launch._run(hook, 'another', instrument=instrument, source='startup', last_assistant_message='hi', turn_id='t')
        self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'another', 'reason': 'unavailable'})
        self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)

  def test_note_format_matches_the_rust_authority_reader(self):
    for hook in HOOKS:
      for shape in ('duplicate-schema', 'duplicate-record', 'extra-field', 'unfinished', 'missing-record', 'array', 'boolean-schema'):
        with self.subTest(hook=hook, shape=shape):
          launch = self.launch()
          launch.start('old')
          identity = json.dumps(launch.grant['ownership_id'])
          malformed = {
            'duplicate-schema': '{"schema_version":1,"schema_version":1,"record":' + identity + '}',
            'duplicate-record': '{"schema_version":1,"record":' + identity + ',"record":' + identity + '}',
            'extra-field': '{"schema_version":1,"record":' + identity + ',"extra":1}',
            'unfinished': '{"schema_version":1,"record":null}',
            'missing-record': '{"schema_version":1}',
            'array': '[1,' + identity + ']',
            'boolean-schema': '{"schema_version":true,"record":' + identity + '}',
          }[shape]
          launch.witness_path.write_text(malformed)
          before = pathlib.Path(launch.record_path).read_bytes()
          launch._run(hook, 'new', source='startup', last_assistant_message='hi', turn_id='t')
          self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'unavailable'})
          self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)


  def test_lost_note_grants_no_binding_or_cleanup_authority(self):
    for hook in HOOKS:
      for operation in ('_bind_native', '_drop_new_claim'):
        for loss in LOSSES:
          with self.subTest(hook=hook, operation=operation, loss=loss):
            launch = self.launch()
            launch.start('old')
            launch._run('agent_session_start_hook.py', 'new', source='startup',
                        instrument='hook._bind_native = lambda *args: os._exit(0)')
            lose_note(launch, loss)
            before = pathlib.Path(launch.record_path).read_bytes()
            args = "grant, 'new', 'old', receipt" if operation == '_bind_native' else "grant, 'new', receipt"
            launch._run(hook, 'new', instrument=f'''
directory = os.environ['BRAIN_LIFECYCLE_DIR']
grant = hook._read_private_json(os.path.join(directory, 'grant.json'), 16384)
receipt = hook._read_private_json(os.path.join(directory, 'binding-receipt.json'), 8192)
hook.{operation}({args})
os._exit(0)
''')
            self.assertEqual(pathlib.Path(launch.record_path).read_bytes(), before)
            self.assertEqual((launch.claims, launch.current), (['new', 'old'], 'old'))


if __name__ == '__main__':
  unittest.main()
