"""An authenticated Start failure cannot leave an unbound second writer running."""

import json
import os
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch, REPO
from test_start_attempts import TABLES
from test_workspace_busy import SHORT_BUSY_WAIT


def fail_write(filename):
  return f"""
real_write = hook._atomic_write_private_json
def write(directory, name, value):
  if name == {filename!r}: return False
  return real_write(directory, name, value)
hook._atomic_write_private_json = write
"""


def fail_database(stage):
  return f"""
real_connect = sqlite3.connect
class Failed(sqlite3.Connection):
  starts = 0
  def execute(self, statement, *args, **kwargs):
    if statement == 'BEGIN IMMEDIATE':
      self.starts += 1
      if {stage!r} == 'second-writer' and self.starts == 2:
        raise sqlite3.OperationalError('synthetic private failure')
    return super().execute(statement, *args, **kwargs)
  def commit(self):
    if {stage!r} == 'commit': raise sqlite3.OperationalError('synthetic private failure')
    return super().commit()
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    if {stage!r} == 'connect': raise sqlite3.OperationalError('synthetic private failure')
    kwargs['factory'] = Failed
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
"""


def fail_connect_after_receipt(copied_revision):
  return f"""
import pathlib, subprocess, sys
real_connect = sqlite3.connect
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    copied_revision = {copied_revision!r}
    if copied_revision is None:
      key = 'thread_id' if os.environ['BRAIN_AGENT_KIND'] == 'codex' else 'session_id'
      subprocess.run([sys.executable, '-B', {str(REPO / 'scripts/agent_session_start_hook.py')!r}],
        input=json.dumps({{key: 'later', 'source': 'startup'}}), text=True, check=True, timeout=20)
    else:
      receipt = pathlib.Path(os.environ['BRAIN_LIFECYCLE_DIR'], 'binding-receipt.json')
      fields = json.loads(receipt.read_text())
      fields.update(session_id='later', revision=copied_revision)
      receipt.write_text(json.dumps(fields))
    raise sqlite3.OperationalError('synthetic private failure')
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
"""


def change_metadata_before_failure(field):
  return f"""
report = hook._fail_start
def report_after_update(launch, instance, pid, grant, session, attempt):
  record = sqlite3.connect(grant['ownership_db'], isolation_level=None)
  try:
    record.execute("UPDATE launches SET {field}='updated', revision=revision+1 "
                   "WHERE launch_nonce=? AND tui_id=? AND state='running'",
                   (grant['launch_nonce'], grant['tui_id']))
  finally:
    record.close()
  report(launch, instance, pid, grant, session, attempt)
hook._fail_start = report_after_update
"""


class StartFailures(unittest.TestCase):
  def launches(self, skill=False):
    roles = [('skill', 'interactive', 'old')] if skill else [
      ('manual', 'interactive', 'old'),
      ('receiver', 'email', 'pending-receiver-i1'), ('receiver', 'sms', 'pending-receiver-i1'),
      ('receiver', 'email', 'resumed'), ('receiver', 'sms', 'resumed'),
    ]
    for frontend in FRONTENDS:
      for role, channel, expected in roles:
        launch = Launch(frontend=frontend, role=role, channel=channel, expected_native=expected)
        self.addCleanup(launch.close)
        launch.start('old')
        yield launch, dict(frontend=frontend, role=role, channel=channel, expected=expected)

  def workspace(self, launch):
    return [launch.state.execute('SELECT * FROM ' + table).fetchall() for table in TABLES]

  def assert_failure(self, launch):
    self.assertEqual(launch.refusal, {
      'launch_nonce': 'n1', 'session_id': 'new', 'reason': 'binding-failed', 'previous_revision': 2,
      'revision': 4 if 'new' in launch.claims else None,
    })
    logs = ''.join(path.read_text() for path in pathlib.Path(launch.dir).glob('.cache/brain/logs/*.log'))
    self.assertNotIn('synthetic private failure', logs)
    self.assertNotIn(launch.dir, logs)

  def test_workspace_contention_stops_a_free_or_occupied_switch_for_every_role(self):
    for mode in ('IMMEDIATE', 'EXCLUSIVE'):
      for occupied in (False, True):
        for launch, case in self.launches():
          with self.subTest(mode=mode, occupied=occupied, **case):
            before = self.workspace(launch)
            if occupied: launch.other_owns('new')
            launch.state.execute('BEGIN ' + mode)
            try:
              launch._run('agent_session_start_hook.py', 'new', instrument=SHORT_BUSY_WAIT)
            finally:
              launch.state.rollback()
            self.assert_failure(launch)
            self.assertEqual(self.workspace(launch), before)
            self.assertEqual((launch.claims, launch.current), (['old'], 'old'))

  def test_only_a_later_binding_proven_by_the_record_supersedes_a_failed_start(self):
    for frontend in FRONTENDS:
      for copied_revision in (3, 4, None):
        with self.subTest(frontend=frontend, copied_revision=copied_revision):
          launch = Launch(frontend=frontend)
          self.addCleanup(launch.close)
          launch.start('old')
          launch._run('agent_session_start_hook.py', 'new', instrument=fail_connect_after_receipt(copied_revision))
          if copied_revision is None:
            self.assertEqual((launch.claims, launch.current, launch.saved), (['later'], 'later', ('later', ['later'])))
            self.assertIsNone(launch.refusal)
          else:
            self.assertEqual((launch.claims, launch.current, launch.saved), (['old'], 'old', ('old', ['old'])))
            self.assert_failure(launch)

  def test_operational_precommit_failures_preserve_the_complete_saved_state(self):
    for stage in ('connect', 'commit', 'pending', 'receipt-preflight', 'ready-preflight'):
      for launch, case in self.launches():
        with self.subTest(stage=stage, **case):
          before = self.workspace(launch)
          instrument = fail_database(stage)
          if stage == 'pending': instrument = fail_write('binding-receipt.pending.json')
          if stage.endswith('-preflight'):
            name = 'ready' if stage == 'ready-preflight' else 'binding-receipt.json'
            instrument = f"real_preflight = hook._preflight_private_file_target\nhook._preflight_private_file_target = lambda path: False if path.endswith('/{name}') else real_preflight(path)"
          launch._run('agent_session_start_hook.py', 'new', instrument=instrument)
          self.assert_failure(launch)
          self.assertEqual(self.workspace(launch), before)
          self.assertEqual(launch.claims, ['old'] if stage == 'connect' else ['new', 'old'])

  def test_launch_metadata_changes_do_not_silence_an_incomplete_switch(self):
    for frontend in FRONTENDS:
      for field in ('tab_title', 'agent_started'):
        with self.subTest(frontend=frontend, field=field):
          launch = Launch(frontend=frontend)
          self.addCleanup(launch.close)
          launch.start('old')
          instrument = fail_write('binding-receipt.pending.json') + change_metadata_before_failure(field)
          launch._run('agent_session_start_hook.py', 'new', instrument=instrument)
          self.assertEqual(launch.record.execute(f"SELECT {field}, revision FROM launches WHERE launch_nonce='n1'").fetchone(),
                           ('updated', 5))
          self.assertEqual((launch.claims, launch.current, launch.saved), (['new', 'old'], 'old', ('old', ['old'])))
          self.assert_failure(launch)

  def test_launch_metadata_changes_preserve_a_later_completed_switch(self):
    for frontend in FRONTENDS:
      for field in ('tab_title', 'agent_started'):
        with self.subTest(frontend=frontend, field=field):
          launch = Launch(frontend=frontend)
          self.addCleanup(launch.close)
          launch.start('old')
          instrument = fail_connect_after_receipt(None) + change_metadata_before_failure(field)
          launch._run('agent_session_start_hook.py', 'new', instrument=instrument)
          self.assertEqual(launch.record.execute(f"SELECT {field}, revision FROM launches WHERE launch_nonce='n1'").fetchone(),
                           ('updated', 6))
          self.assertEqual((launch.claims, launch.current, launch.saved), (['later'], 'later', ('later', ['later'])))
          self.assertIsNone(launch.refusal)

  def test_final_receipt_failure_restores_existing_target_rows_exactly(self):
    for launch, case in self.launches():
      with self.subTest(**case):
        launch.state.execute("INSERT INTO brain_sessions VALUES (?, 'new', 'other', NULL, 'prior', 'w', 'a', ?, 7, 8, 'completed')", (launch.frontend, launch.channel))
        before = self.workspace(launch)
        launch._run('agent_session_start_hook.py', 'new', instrument=fail_write('binding-receipt.json'))
        self.assert_failure(launch)
        self.assertEqual(self.workspace(launch), before)
        self.assertEqual((launch.claims, launch.current), (['new', 'old'], 'old'))

  def test_second_writer_failure_keeps_exact_pending_evidence_for_later_settlement(self):
    for launch, case in self.launches():
      with self.subTest(**case):
        launch._run('agent_session_start_hook.py', 'new', instrument=fail_database('second-writer'))
        self.assert_failure(launch)
        pending = pathlib.Path(launch.lifecycle, 'binding-receipt.pending.json')
        self.assertEqual(json.loads(pending.read_text())['binding']['revision'], 4)
        self.assertEqual((launch.claims, launch.current), (['new', 'old'], 'old'))
        launch.start('new')
        self.assertEqual((launch.claims, launch.current, launch.refusal), (['new'], 'new', None))
        self.assertFalse(pending.exists())

  def test_skill_operational_failures_are_refused_for_every_frontend(self):
    for stage in ('grant-lock', 'ready', 'invalidate', 'receipt'):
      for launch, case in self.launches(skill=True):
        with self.subTest(stage=stage, **case):
          instrument = ''
          if stage == 'grant-lock':
            pathlib.Path(launch.lifecycle, 'grant.lock').unlink()
            pathlib.Path(launch.lifecycle, 'grant.lock').mkdir()
          elif stage == 'ready': instrument = 'hook._write_ready_marker = lambda kind: False'
          elif stage == 'invalidate':
            instrument = "real_unlink = os.unlink\ndef unlink(path, *a, **kw):\n  if path.endswith('/binding-receipt.json'): raise OSError('synthetic private failure')\n  return real_unlink(path, *a, **kw)\nos.unlink = unlink"
          else: instrument = fail_write('binding-receipt.json')
          launch._run('agent_session_start_hook.py', 'new', instrument=instrument)
          self.assert_failure(launch)

  def test_revoked_grants_never_publish_an_operational_refusal(self):
    for field, value in (('launch_nonce', 'later'), ('generation', 2), ('actor_id', 'other'), ('response_id', 'later')):
      for launch, case in self.launches():
        with self.subTest(field=field, **case):
          before = self.workspace(launch)
          instrument = f"""
real_connect = sqlite3.connect
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    grant_path = os.path.join(os.environ['BRAIN_LIFECYCLE_DIR'], 'grant.json')
    with open(grant_path) as handle: grant = json.load(handle)
    grant[{field!r}] = {value!r}
    with open(grant_path, 'w') as handle: json.dump(grant, handle)
    raise sqlite3.OperationalError('synthetic private failure')
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
"""
          launch._run('agent_session_start_hook.py', 'new', instrument=instrument)
          self.assertIsNone(launch.refusal)
          self.assertEqual(self.workspace(launch), before)

  def test_stopping_launches_never_publish_refusals(self):
    for skill in (False, True):
      for launch, case in self.launches(skill=skill):
        with self.subTest(**case):
          launch.record.execute("UPDATE launches SET state='stopping' WHERE launch_nonce='n1'")
          launch.start('new')
          self.assertIsNone(launch.refusal)

  def test_failed_compensation_retains_pending_proof_until_a_later_retry(self):
    for launch, case in self.launches():
      with self.subTest(**case):
        instrument = fail_write('binding-receipt.json') + """
real_connect = sqlite3.connect
class FailedCompensation(sqlite3.Connection):
  commits = 0
  def commit(self):
    self.commits += 1
    if self.commits == 2: raise sqlite3.OperationalError('synthetic private failure')
    return super().commit()
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']: kwargs['factory'] = FailedCompensation
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
"""
        launch._run('agent_session_start_hook.py', 'new', instrument=instrument)
        self.assert_failure(launch)
        self.assertTrue(pathlib.Path(launch.lifecycle, 'binding-receipt.pending.json').exists())
        launch.start('new')
        self.assertEqual((launch.claims, launch.current, launch.refusal), (['new'], 'new', None))


if __name__ == '__main__':
  unittest.main()
