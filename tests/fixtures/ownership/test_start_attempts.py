"""Post-commit Start publication and compensation belong to one exact attempt."""

import json
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch, REPO


TABLES = ('brain_sessions', 'manual_sessions', 'receiver_session_registrations')


def after_commit(later_session, fail_receipt=False):
  return f"""
import pathlib, subprocess, sys
# The attempt fence must hold on its own, so this older Start takes no turn.
hook._Patience.take_turn = lambda *_: None
real_connect = sqlite3.connect
class Interleaved(sqlite3.Connection):
  committed = False
  def commit(self):
    super().commit()
    if self.committed:
      return
    self.committed = True
    key = 'thread_id' if os.environ['BRAIN_AGENT_KIND'] == 'codex' else 'session_id'
    done = subprocess.run([sys.executable, '-B', {str(REPO / 'scripts/agent_session_start_hook.py')!r}],
      input=json.dumps({{key: {later_session!r}, 'source': 'startup'}}),
      text=True, env=os.environ, capture_output=True, timeout=20)
    assert done.returncode == 0 and not done.stderr, done.stderr
    record = real_connect(json.loads(pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'], 'grant.json').read_text())['ownership_db'])
    snapshot = {{'workspace': [self.execute('SELECT * FROM ' + table).fetchall() for table in {TABLES!r}],
      'ownership': list(record.iterdump()),
      'receipt': pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'], 'binding-receipt.json').read_text(),
      'receipt_inode': pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'], 'binding-receipt.json').stat().st_ino}}
    record.close()
    pathlib.Path(os.environ['HOME'], 'later.json').write_text(json.dumps(snapshot))
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = Interleaved
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
real_write = hook._atomic_write_private_json
def write(directory, filename, value):
  if filename == 'binding-receipt.json' and {fail_receipt!r}:
    return False
  return real_write(directory, filename, value)
hook._atomic_write_private_json = write
"""


class StartAttempts(unittest.TestCase):
  def launches(self):
    for frontend in FRONTENDS:
      for role, channel, expected in (
        ('manual', 'interactive', 'old'),
        ('receiver', 'email', 'pending-receiver-i1'), ('receiver', 'sms', 'pending-receiver-i1'),
        ('receiver', 'email', 'resumed'), ('receiver', 'sms', 'resumed'),
      ):
        launch = Launch(frontend=frontend, role=role, channel=channel, expected_native=expected)
        self.addCleanup(launch.close)
        launch.start('old')
        yield launch, dict(frontend=frontend, role=role, channel=channel, expected=expected)

  def test_newer_refusal_survives_an_older_successful_start(self):
    for launch, case in self.launches():
      with self.subTest(**case):
        launch.other_owns('taken')
        launch._run('agent_session_start_hook.py', 'old', source='startup', instrument=after_commit('taken'))
        self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'taken', 'reason': 'conflict'})
        self.assertEqual(launch.claims, ['old'])

  def test_repeated_identical_refusal_is_not_mistaken_for_the_prior_notice(self):
    for launch, case in self.launches():
      with self.subTest(**case):
        launch.other_owns('taken')
        launch.start('taken')
        launch._run('agent_session_start_hook.py', 'old', source='startup', instrument=after_commit('taken'))
        self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'taken', 'reason': 'conflict'})

  def check_newer_binding(self, fail_receipt, session="new"):
    for launch, case in self.launches():
      with self.subTest(**case):
        launch._run('agent_session_start_hook.py', session, source='startup',
                    instrument=after_commit(session, fail_receipt=fail_receipt))
        newer = json.loads(pathlib.Path(launch.dir, 'later.json').read_text())
        self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_text(), newer['receipt'])
        self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').stat().st_ino, newer['receipt_inode'])
        workspace = [launch.state.execute('SELECT * FROM ' + table).fetchall() for table in TABLES]
        self.assertEqual(json.loads(json.dumps(workspace)), newer['workspace'])
        self.assertEqual(list(launch.record.iterdump()), newer['ownership'])
        self.assertEqual((launch.claims, launch.current), ([session], session))
        self.assertFalse(pathlib.Path(launch.lifecycle, 'binding-receipt.pending.json').exists())
        launch.start(session)
        self.assertEqual((launch.claims, launch.current), ([session], session))

  def test_changed_grant_cannot_publish_the_prior_attempt(self):
    for frontend in FRONTENDS:
      for field, value in (("generation", 2), ("expected_native_id", "new"), ("response_id", "later")):
        with self.subTest(frontend=frontend, field=field):
          launch = Launch(frontend=frontend)
          self.addCleanup(launch.close)
          launch.start('old')
          receipt = pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes()
          launch._run('agent_session_start_hook.py', 'new', source='startup', instrument=f"""
real_connect = sqlite3.connect
class ChangedGrant(sqlite3.Connection):
  def commit(self):
    super().commit()
    path = os.path.join(os.environ['BRAIN_LIFECYCLE_DIR'], 'grant.json')
    with open(path) as stream:
      grant = json.load(stream)
    grant[{field!r}] = {value!r}
    with open(path, 'w') as stream:
      json.dump(grant, stream)
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = ChangedGrant
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
""")
          self.assertEqual(pathlib.Path(launch.lifecycle, 'binding-receipt.json').read_bytes(), receipt)
          self.assertEqual((launch.current, launch.claims, launch.saved), ('old', ['new', 'old'], ('new', ['new'])))
          self.assertTrue(pathlib.Path(launch.lifecycle, 'binding-receipt.pending.json').exists())

  def test_same_conversation_retry_cannot_republish_over_a_later_retry(self):
    self.check_newer_binding(False, session="old")

  def test_stale_start_cannot_replace_the_newer_same_session_receipt(self):
    self.check_newer_binding(False)

  def test_stale_start_cannot_compensate_a_newer_same_session_binding(self):
    self.check_newer_binding(True)


if __name__ == '__main__':
  unittest.main()
