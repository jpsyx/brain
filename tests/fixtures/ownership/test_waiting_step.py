"""Between two tries a hook watches the machine record, and leaves the shared lock alone."""

import concurrent.futures
import itertools
import os
import pathlib
import time
import unittest

from test_busy_record import PROMPT, START, STOP, pause_at, until
from test_hooks import Launch


WAITS = ((START, "_claim_native"), (START, "_bind_native"), (STOP, "_claim_native"))
# A reader lets a hook write its claim, and then blocks the commit.
HOLDS = {
  "writer": ("BEGIN IMMEDIATE",),
  "exclusive writer": ("BEGIN EXCLUSIVE",),
  "reader": ("BEGIN", "SELECT * FROM meta"),
}
# Every try runs under the workspace writer or a skill's grant.lock.
COUNT_TRIES = """
def counted(real):
  def run(*args):
    with open(os.path.join(os.environ['HOME'], 'tries'), 'a') as tries:
      tries.write('.')
    return real(*args)
  return run
hook.{step} = counted(hook.{step})
"""


class Waiting:
  """A real hook that stops at `step` until `meet_the_busy_record`."""

  def __init__(self, pool, role, hook, step, hold):
    self.case, self.hold = f"{role} {hook} {step} {hold}", HOLDS[hold]
    self.launch = Launch(role=role)
    self.launch.start("old")
    self.running = pool.submit(
      self.launch._run, hook, "new" if hook == START else "old",
      instrument=COUNT_TRIES.format(step=step) + pause_at(step),
      source="startup", last_assistant_message="hi", turn_id="t")

  def meet_the_busy_record(self):
    until(lambda: self.running.done() or self.path("reached").exists())
    for statement in self.hold:
      self.launch.record.execute(statement).fetchall()
    self.path("go").write_text("")

  def path(self, name):
    return pathlib.Path(self.launch.dir, name)

  @property
  def tries(self):
    return len(self.path("tries").read_text()) if self.path("tries").exists() else 0

  def release(self):
    if self.launch.record.in_transaction:
      self.launch.record.execute("ROLLBACK")

  def close(self):
    self.path("go").write_text("")
    self.release()
    concurrent.futures.wait([self.running])
    self.launch.close()


class WaitingStep(unittest.TestCase):
  def waiting(self):
    """Every case's hook after its first try, all at once, so the cases share their waits."""
    cases = [(role, *wait, hold) for role, wait, hold in itertools.product(("manual", "skill"), WAITS, HOLDS)]
    pool = concurrent.futures.ThreadPoolExecutor(len(cases))
    self.addCleanup(pool.shutdown)
    hooks = []
    for case in cases:
      hooks.append(Waiting(pool, *case))
      self.addCleanup(hooks[-1].close)
    for hook in hooks:
      hook.meet_the_busy_record()
    until(lambda: all(hook.running.done() or hook.tries for hook in hooks))
    return hooks

  def test_a_hook_tries_again_only_once_the_record_looks_free(self):
    hooks = self.waiting()
    time.sleep(0.8)
    for hook in hooks:
      with self.subTest(hook.case):
        self.assertFalse(hook.running.done(), "the hook gave up instead of waiting")
        self.assertEqual(hook.tries, 1)
    for hook in hooks:
      hook.release()
    for hook in hooks:
      with self.subTest(hook.case):
        hook.running.result()
        self.assertEqual((len(hook.launch.claims), hook.launch.refusal), (1, None))

  def test_a_revoked_hook_stops_waiting_while_the_record_is_still_busy(self):
    hooks = self.waiting()
    for hook in hooks:
      os.unlink(os.path.join(hook.launch.lifecycle, "grant.json"))
    _, late = concurrent.futures.wait([hook.running for hook in hooks], PROMPT)
    self.assertEqual([hook.case for hook in hooks if hook.running in late], [])
    for hook in hooks:
      with self.subTest(hook.case):
        hook.running.result()


if __name__ == "__main__":
  unittest.main()
