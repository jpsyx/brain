"""Ordinary and recovery receiver launches share the same ownership contract."""

import json
import pathlib
import unittest

from test_hooks import FRONTENDS, Launch


class Receiver(unittest.TestCase):
  def test_ordinary_and_recovery_receivers_claim_bind_and_refuse_in_both_channels(self):
    for frontend in FRONTENDS:
      for channel in ("email", "sms"):
        for expected in ("pending-receiver-i1", "resumed"):
          with self.subTest(frontend=frontend, channel=channel, expected=expected):
            launch = Launch(role="receiver", frontend=frontend, channel=channel, expected_native=expected)
            self.addCleanup(launch.close)
            launch.start("actual")
            self.assertEqual((launch.claims, launch.current, launch.ready), (["actual"], "actual", True))
            receipt = json.loads(pathlib.Path(launch.lifecycle, "binding-receipt.json").read_text())
            self.assertEqual((receipt["frontend"], receipt["session_id"], receipt["revision"]), (frontend, "actual", 2))
            launch.other_owns("taken")
            launch.start("taken")
            launch.stop("taken")
            self.assertEqual(launch.refusal["reason"], "conflict")
            self.assertFalse(launch.answered)
            launch.stop("actual")
            self.assertTrue(launch.answered)


if __name__ == "__main__":
  unittest.main()
