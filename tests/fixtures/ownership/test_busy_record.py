"""A hook that waits for the machine record never holds the lock that revocation needs."""

import concurrent.futures
import contextlib
import fcntl
import json
import os
import pathlib
import sqlite3
import time
import unittest

from test_hooks import FRONTENDS, Launch


START, STOP = "agent_session_start_hook.py", "agent_session_stop_hook.py"
ROLES = (("manual", "interactive"), ("skill", "interactive"), ("receiver", "email"), ("receiver", "sms"))
# Far below the five seconds a hook may wait for the machine record.
PROMPT = 2.0


def pause_at(step):
  """Stop the hook at its first `step` until the test holds the machine record."""
  return f"""
import pathlib, time
real_step = hook.{step}
def paused(*args):
  reached, go = (pathlib.Path(os.environ['HOME'], name) for name in ('reached', 'go'))
  if not reached.exists():
    reached.write_text('')
    while not go.exists():
      time.sleep(0.005)
  return real_step(*args)
hook.{step} = paused
"""


# Stop a Start after it saved the workspace and before it publishes its receipt.
PAUSE_AFTER_COMMIT = """
import pathlib, time
real_connect = sqlite3.connect
class Paused(sqlite3.Connection):
  def commit(self):
    super().commit()
    reached, go = (pathlib.Path(os.environ['HOME'], name) for name in ('reached', 'go'))
    if not reached.exists():
      reached.write_text('')
      while not go.exists():
        time.sleep(0.005)
def connect(path, *args, **kwargs):
  if path == os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = Paused
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
"""


def until(condition, seconds=20):
  end = time.monotonic() + seconds
  while not condition():
    if time.monotonic() > end:
      raise AssertionError("the hook never got there")
    time.sleep(0.005)


@contextlib.contextmanager
def boundary(launch):
  """The lock Rust takes to revoke this launch: a skill's grant.lock, or the workspace writer."""
  if launch.role == "skill":
    path = os.path.join(launch.lifecycle, "grant.lock")
    descriptor = os.open(path, os.O_RDWR | os.O_CREAT, 0o600)
    end = time.monotonic() + PROMPT
    try:
      while True:
        try:
          fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
          break
        except BlockingIOError:
          if time.monotonic() > end:
            raise AssertionError("a waiting hook held grant.lock") from None
          time.sleep(0.005)
      yield
    finally:
      os.close(descriptor)
    return
  conn = sqlite3.connect(launch.state_path, timeout=PROMPT, isolation_level=None)
  try:
    try:
      conn.execute("BEGIN IMMEDIATE")
    except sqlite3.OperationalError as error:
      raise AssertionError(f"a waiting hook held the workspace writer: {error}") from None
    yield
    conn.execute("COMMIT")
  finally:
    conn.close()


class BusyRecord(unittest.TestCase):
  def setUp(self):
    self.pool = concurrent.futures.ThreadPoolExecutor()
    self.addCleanup(self.pool.shutdown)

  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    launch.start("old")
    return launch

  def each(self, check, **case):
    for frontend in FRONTENDS:
      for role, channel in ROLES:
        with self.subTest(frontend=frontend, role=role, channel=channel, **case):
          check(self.launch(frontend=frontend, role=role, channel=channel))

  @contextlib.contextmanager
  def waiting(self, launch, hook, step="_claim_native", session="new", mode="IMMEDIATE"):
    """Yield while the real hook waits for a writer that this process holds."""
    for name in ("reached", "go"):
      pathlib.Path(launch.dir, name).unlink(missing_ok=True)
    running = self.pool.submit(launch._run, hook, session, instrument=pause_at(step),
                               source="startup", last_assistant_message="hi", turn_id="t")
    until(lambda: running.done() or pathlib.Path(launch.dir, "reached").exists())
    launch.record.execute(f"BEGIN {mode}")
    try:
      pathlib.Path(launch.dir, "go").write_text("")
      yield running
    finally:
      if launch.record.in_transaction:
        launch.record.execute("ROLLBACK")
    running.result()

  def files(self, launch):
    """Every published file but the locks and the grant itself."""
    return {path.name: path.read_bytes() for path in pathlib.Path(launch.lifecycle).iterdir()
            if path.suffix != ".lock" and path.name != "grant.json"}

  def everything(self, launch):
    return list(launch.state.iterdump()), self.files(launch)

  def revoke_while_waiting(self, hook, step="_claim_native", mode="IMMEDIATE"):
    def check(launch):
      with self.waiting(launch, hook, step, mode=mode) as running:
        record = list(launch.record.iterdump())
        with boundary(launch):
          self.assertFalse(running.done(), "the hook gave up instead of waiting")
          os.unlink(os.path.join(launch.lifecycle, "grant.json"))
          before = self.everything(launch)
      self.assertEqual(list(launch.record.iterdump()), record)
      self.assertEqual(self.everything(launch), before)
      self.assertFalse(launch.answered)

    self.each(check, hook=hook, step=step, mode=mode)

  def test_revocation_interrupts_a_start_that_waits_to_claim(self):
    self.revoke_while_waiting(START)

  def test_revocation_interrupts_a_start_that_waits_to_bind(self):
    self.revoke_while_waiting(START, "_bind_native")

  def test_revocation_interrupts_a_stop_that_waits_to_protect_its_turn(self):
    self.revoke_while_waiting(STOP)

  def test_readers_blocked_by_an_exclusive_writer_do_not_hold_the_boundary_either(self):
    for hook, step in ((START, "_claim_native"), (START, "_bind_native"), (STOP, "_claim_native")):
      self.revoke_while_waiting(hook, step, mode="EXCLUSIVE")

  def test_a_start_finishes_normally_once_the_record_is_free(self):
    for mode in ("IMMEDIATE", "EXCLUSIVE"):
      for step in ("_claim_native", "_bind_native"):
        def check(launch):
          with self.waiting(launch, START, step, mode=mode):
            with boundary(launch):
              pass
          receipt = json.loads(self.files(launch)["binding-receipt.json"])
          self.assertEqual((receipt["session_id"], launch.claims, launch.current), ("new", ["new"], "new"))
          self.assertEqual((launch.ready, launch.refusal), (True, None))
          self.assertNotIn("binding-receipt.pending.json", self.files(launch))
          if launch.role == "manual":
            self.assertEqual(launch.saved, ("new", ["new"]))

        self.each(check, step=step, mode=mode)

  def test_a_stop_finishes_normally_once_the_record_is_free(self):
    for mode in ("IMMEDIATE", "EXCLUSIVE"):
      def check(launch):
        with self.waiting(launch, STOP, session="old", mode=mode):
          with boundary(launch):
            pass
        self.assertEqual((launch.claims, launch.refusal, launch.answered), (["old"], None, launch.role != "skill"))

      self.each(check, mode=mode)

  def test_a_start_checks_its_registration_again_before_each_try(self):
    launch = self.launch()
    record = list(launch.record.iterdump())
    with self.waiting(launch, START):
      with boundary(launch):
        pass
      launch.state.execute("UPDATE brain_sessions SET locked_pid = NULL")
      before = self.everything(launch)
    self.assertEqual((list(launch.record.iterdump()), self.everything(launch)), (record, before))

  def test_a_start_never_claims_under_a_replaced_grant(self):
    for role in ("manual", "skill"):
      with self.subTest(role=role):
        launch = self.launch(role=role)
        record = list(launch.record.iterdump())
        with self.waiting(launch, START):
          with boundary(launch):
            launch.write_grant(generation=2)
            before = self.everything(launch)
        self.assertEqual((list(launch.record.iterdump()), self.everything(launch)), (record, before))

  def test_a_waiting_start_keeps_a_refusal_that_appeared_meanwhile(self):
    for role in ("manual", "skill"):
      with self.subTest(role=role):
        launch = self.launch(role=role)
        notice = pathlib.Path(launch.lifecycle, "binding-refused.json")
        with self.waiting(launch, START):
          with boundary(launch):
            notice.write_text(json.dumps({"launch_nonce": "n1", "session_id": "later", "reason": "conflict"}))
            notice.chmod(0o600)
        self.assertEqual((launch.claims, launch.refusal["session_id"]), (["new"], "later"))

  def follow(self, launch, hook, session):
    """Run a second hook of the same launch, and return once it has begun."""
    arrived = pathlib.Path(launch.dir, "arrived")
    running = self.pool.submit(
      launch._run, hook, session, source="startup", last_assistant_message="hi", turn_id="t",
      instrument="import pathlib; pathlib.Path(os.environ['HOME'], 'arrived').write_text('')")
    until(lambda: running.done() or arrived.exists())
    time.sleep(0.4)
    return running

  def test_a_newer_start_never_overtakes_a_waiting_one(self):
    for step in ("_claim_native", "_bind_native"):
      for role in ("manual", "skill"):
        with self.subTest(step=step, role=role):
          launch = self.launch(role=role)
          with self.waiting(launch, START, step):
            newer = self.follow(launch, START, "newer")
          newer.result()
          self.assertEqual((launch.claims, launch.current, launch.refusal), (["newer"], "newer", None))
          if role == "manual":
            self.assertEqual(launch.saved, ("newer", ["newer"]))

  def test_a_turn_that_ends_during_its_start_is_still_published(self):
    # Which hook polls first after the release would otherwise be luck.
    for delay in range(0, 160, 20):
      with self.subTest(delay=delay):
        launch = self.launch()
        with self.waiting(launch, START):
          ended = self.follow(launch, STOP, "new")
          time.sleep(delay / 1000)
        ended.result()
        self.assertEqual((launch.claims, launch.saved, launch.answered), (["new"], ("new", ["new"]), True))

  def test_a_stop_never_claims_between_the_two_transactions_of_a_start(self):
    """Its claim would advance the revision, and the old conversation would stay held."""
    launch = self.launch()
    running = self.pool.submit(launch._run, START, "new", source="startup", instrument=PAUSE_AFTER_COMMIT)
    until(lambda: running.done() or pathlib.Path(launch.dir, "reached").exists())
    ended = self.follow(launch, STOP, "new")
    pathlib.Path(launch.dir, "go").write_text("")
    running.result()
    ended.result()
    self.assertEqual((launch.claims, launch.current), (["new"], "new"))
    self.assertEqual((launch.saved, launch.answered), (("new", ["new"]), True))

  def stay_busy(self, hook, session, role):
    """How a hook ends, and after how long, when the machine record never frees."""
    launch = self.launch(role=role)
    record = list(launch.record.iterdump())
    with self.waiting(launch, hook, session=session) as running:
      began = time.monotonic()
      running.result()
      waited = time.monotonic() - began
    self.assertEqual(list(launch.record.iterdump()), record)
    return launch, waited

  def test_a_record_that_stays_busy_ends_in_the_same_bounded_outcome(self):
    for role in ("manual", "skill"):
      for hook in (START, STOP):
        with self.subTest(role=role, hook=hook):
          launch, waited = self.stay_busy(hook, "new", role)
          self.assertEqual(launch.refusal, {"launch_nonce": "n1", "session_id": "new", "reason": "unavailable"})
          self.assertFalse(launch.answered)
          self.assertTrue(4.5 < waited < 7.5, waited)
    launch, waited = self.stay_busy(STOP, "old", "manual")
    self.assertEqual((launch.refusal, launch.answered), (None, True))
    self.assertTrue(4.5 < waited < 7.5, waited)

  def test_a_writer_that_follows_the_claim_cannot_make_it_look_older(self):
    # The workspace refuses `busy`, so this Start must drop the claim it just
    # made. A try that forgot that its commit succeeded would keep it.
    for mode in ("IMMEDIATE", "EXCLUSIVE"):
      with self.subTest(mode=mode):
        launch = self.launch()
        launch.lock_session("busy", "i2", 88)
        launch._run(START, "busy", source="startup", instrument=f"""
import threading, time
real_connect = sqlite3.connect
class Followed(sqlite3.Connection):
  def execute(self, statement, *args):
    result = super().execute(statement, *args)
    if statement == 'COMMIT' and not followers:
      follower = real_connect(json.loads(open(os.path.join(os.environ['BRAIN_LIFECYCLE_DIR'], 'grant.json')).read())['ownership_db'],
                              isolation_level=None, check_same_thread=False)
      follower.execute('BEGIN {mode}')
      followers.append(threading.Timer(0.3, follower.close))
      followers[0].start()
    return result
followers = []
def connect(path, *args, **kwargs):
  if path != os.environ['BRAIN_STATE_DB']:
    kwargs['factory'] = Followed
  return real_connect(path, *args, **kwargs)
sqlite3.connect = connect
""")
        self.assertEqual((launch.claims, launch.refusal["reason"]), (["old"], "conflict"))


if __name__ == "__main__":
  unittest.main()
