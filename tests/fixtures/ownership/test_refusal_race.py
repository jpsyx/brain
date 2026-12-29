"""Independent Stop refusal cannot race Start's exact prior-notice removal."""

import unittest

from test_hooks import Launch, REPO


class RefusalRace(unittest.TestCase):
  def test_busy_workspace_stop_serializes_with_start_compare_and_clear(self):
    launch = Launch()
    self.addCleanup(launch.close)
    launch.start('old')
    launch.other_owns('taken')
    launch.start('taken')
    stop_script = str(REPO / 'scripts/agent_session_stop_hook.py')
    child = f"""
import importlib.util, sqlite3, sys, os, fcntl
spec = importlib.util.spec_from_file_location('stop', {stop_script!r})
stop = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stop)
real_connect, real_flock = sqlite3.connect, fcntl.flock
class Busy(sqlite3.Connection):
  def execute(self, statement, *args, **kwargs):
    if statement.startswith('PRAGMA busy_timeout'):
      statement = 'PRAGMA busy_timeout=1'
    return super().execute(statement, *args, **kwargs)
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = Busy
  return real_connect(path, *args, **kwargs)
def flock(fd, operation):
  lock = os.stat(os.path.join(os.environ['BRAIN_LIFECYCLE_DIR'], 'binding-refused.lock'))
  if os.fstat(fd).st_ino == lock.st_ino and operation == fcntl.LOCK_EX:
    try:
      real_flock(fd, operation | fcntl.LOCK_NB)
    except BlockingIOError:
      print('blocked', flush=True)
    else:
      print('acquired', flush=True)
  return real_flock(fd, operation)
sqlite3.connect, fcntl.flock = connect, flock
stop.main()
"""
    launch._run('agent_session_start_hook.py', 'old', source='startup', instrument=f"""
import subprocess, sys, pathlib
real_unlink, real_update = hook._unlink_quiet, hook._update_refusal
peer = None
def unlink(path):
  global peer
  if path.endswith('/binding-refused.json'):
    peer = subprocess.Popen([sys.executable, '-B', '-c', {child!r}],
      stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=os.environ)
    peer.stdin.write(json.dumps({{'session_id': 'taken', 'last_assistant_message': 'hi'}}))
    peer.stdin.close()
    peer.stdin = None
    outcome = peer.stdout.readline().strip()
    assert outcome in ('blocked', 'acquired'), outcome
    if outcome == 'acquired':
      assert peer.wait(timeout=10) == 0
  real_unlink(path)
def update(*args):
  real_update(*args)
  if peer is not None:
    out, err = peer.communicate(timeout=10)
    assert peer.returncode == 0 and not err, err
hook._unlink_quiet, hook._update_refusal = unlink, update
""")
    self.assertEqual(launch.refusal, {'launch_nonce': 'n1', 'session_id': 'taken', 'reason': 'conflict'})
    self.assertEqual((launch.claims, launch.current), (['old'], 'old'))
    self.assertFalse(launch.answered)


if __name__ == '__main__':
  unittest.main()
