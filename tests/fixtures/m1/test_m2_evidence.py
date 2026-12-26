"""Offline mutation, D62, D67, and B4/B6 negative-control tests for M1/M2 evidence validation."""
from __future__ import annotations

import os
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from evidence import expected_case_keys
from exec_observer import validate_exec_provenance
from m2_cases import expected_m2_keys
from m2_evidence import validate_m1_row, validate_m2_row, validate_suite_report
from m2_evidence_fixtures import (
    VALID_SHA256,
    valid_exec,
    valid_m1_row,
    valid_m2_row,
    write_rows,
)


class TestM2EvidenceValidator(unittest.TestCase):
    def test_valid_full_m2_report_passes_and_mutations_fail_closed(self) -> None:
        keys = expected_m2_keys()
        self.assertEqual(len(keys), 88)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            valid = write_rows(root / "valid.jsonl", [valid_m2_row(k) for k in keys])
            self.assertEqual(
                validate_suite_report(
                    valid,
                    suite="m2",
                    expected_revision="deadbeef",
                    expected_binary_sha256=VALID_SHA256,
                ),
                [],
            )

            empty = root / "empty.jsonl"
            empty.write_text("", encoding="utf-8")
            self.assertTrue(validate_suite_report(empty, suite="m2", expected_revision="deadbeef"))

            omitted = write_rows(root / "omitted.jsonl", [valid_m2_row(k) for k in keys[:-1]])
            errs = validate_suite_report(omitted, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("missing 1 m2" in e for e in errs), errs)

            reordered = [valid_m2_row(k) for k in keys]
            reordered[0]["phases"] = list(reversed(reordered[0]["phases"]))  # type: ignore[arg-type]
            errs = validate_suite_report(
                write_rows(root / "reordered.jsonl", reordered),
                suite="m2",
                expected_revision="deadbeef",
            )
            self.assertTrue(any("out-of-order" in e for e in errs), errs)

            errs = validate_suite_report(valid, suite="m2", expected_revision="cafebabe")
            self.assertTrue(any("revision mismatch" in e for e in errs), errs)

            dup_key = root / "dup_key.jsonl"
            dup_key.write_text('{"case_key": "P01:a", "case_key": "P01:b"}\n', encoding="utf-8")
            errs = validate_suite_report(dup_key, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("duplicate JSON object key" in e for e in errs), errs)

            dup_deliv = [valid_m2_row(k) for k in keys]
            p12_idx = next(i for i, r in enumerate(dup_deliv) if str(r["case_key"]).startswith("P12:"))
            dup_deliv[p12_idx]["terminal_deliveries"] = 2
            dup_deliv[p12_idx]["delivery_evidence"]["terminal_deliveries"] = 2  # type: ignore[index]
            errs = validate_suite_report(
                write_rows(root / "dup_deliv.jsonl", dup_deliv),
                suite="m2",
                expected_revision="deadbeef",
            )
            self.assertTrue(any("duplicate healthy terminal" in e or "P12" in e for e in errs), errs)

    def test_d62_and_b3_negative_controls_for_m1_and_m2_fail_closed(self) -> None:
        m1_keys = expected_case_keys()
        m2_keys = expected_m2_keys()
        self.assertEqual(len(m1_keys), 56)
        self.assertEqual(len(m2_keys), 88)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)

            m1_stub = write_rows(root / "m1-stub.jsonl", [{"case_key": k, "passed": True} for k in m1_keys])
            self.assertTrue(
                validate_suite_report(
                    m1_stub, suite="m1", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
                )
            )

            m1_valid = write_rows(root / "m1-valid.jsonl", [valid_m1_row(k) for k in m1_keys])
            self.assertEqual(
                validate_suite_report(
                    m1_valid, suite="m1", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
                ),
                [],
            )

            # M1 cross-frontend relabeling MUST fail.
            m1_relabel = [valid_m1_row(k) for k in m1_keys]
            m1_relabel[0]["observed_execs"] = [
                valid_exec("probe", "codex", pid=5000, ppid=1001),
                valid_exec("session", "codex", pid=5102, ppid=5101),
            ]
            errs = validate_suite_report(
                write_rows(root / "m1-relabel.jsonl", m1_relabel),
                suite="m1",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("does not match case frontend" in e for e in errs), errs)

            # Missing real_components/simulated_components on M2 MUST fail.
            no_comp = [valid_m2_row(k) for k in m2_keys]
            no_comp[0].pop("real_components", None)
            no_comp[0].pop("simulated_components", None)
            errs = validate_suite_report(
                write_rows(root / "m2-no-comp.jsonl", no_comp),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("real_components" in e for e in errs), errs)
            self.assertTrue(any("simulated_components" in e for e in errs), errs)

            # Boolean masquerading as int in frame_evidence or terminal_deliveries MUST fail.
            bool_int = [valid_m2_row(k) for k in m2_keys]
            bool_int[0]["frame_evidence"]["frames_observed"] = True  # type: ignore[index]
            bool_int[0]["terminal_deliveries"] = False
            errs = validate_suite_report(
                write_rows(root / "m2-bool-int.jsonl", bool_int),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("frame_evidence" in e for e in errs), errs)
            self.assertTrue(any("terminal_deliveries" in e for e in errs), errs)

            # Same-frontend P01 relabeling (omitted view/side AND wrong view/side) MUST fail.
            same_fe = [valid_m2_row(k) for k in m2_keys]
            p01_idx = next(i for i, r in enumerate(same_fe) if r["case_key"] == "P01:claude:logs:left")
            same_fe[p01_idx]["frame_evidence"] = {"frames_observed": 4, "max_seq": 4, "geometry_checked": True}
            errs = validate_suite_report(
                write_rows(root / "m2-p01-omit.jsonl", same_fe),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("frame_evidence.view" in e and "P01:claude:logs:left" in e for e in errs), errs)

            # P10 single-turn (terminal_deliveries=1) MUST fail (P10 requires 2 turns).
            p10_one = [valid_m2_row(k) for k in m2_keys]
            p10_idx = next(i for i, r in enumerate(p10_one) if str(r["case_key"]).startswith("P10:"))
            p10_one[p10_idx]["terminal_deliveries"] = 1
            p10_one[p10_idx]["delivery_evidence"]["terminal_deliveries"] = 1  # type: ignore[index]
            errs = validate_suite_report(
                write_rows(root / "m2-p10-one.jsonl", p10_one),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("P10" in e for e in errs), errs)

            # Wrapper PID (session.ppid == probe.pid) MUST fail.
            wrap_ppid = [valid_m2_row(k) for k in m2_keys]
            wrap_ppid[0]["observed_execs"] = [
                valid_exec("probe", "claude", pid=4200, ppid=1001),
                valid_exec("session", "claude", pid=4242, ppid=4200),
            ]
            errs = validate_suite_report(
                write_rows(root / "m2-wrap-ppid.jsonl", wrap_ppid),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("wrapper" in e or "probe pid" in e for e in errs), errs)

    def test_d67_five_coordinator_negative_controls_fail_closed(self) -> None:
        m2_keys = expected_m2_keys()
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)

            # 1. P01 claude/tasks/left relabeled as P01:pi:logs:left MUST fail.
            relabeled = [valid_m2_row(k) for k in m2_keys]
            p01_pi_idx = next(i for i, r in enumerate(relabeled) if r["case_key"] == "P01:pi:logs:left")
            claude_row = valid_m2_row("P01:claude:tasks:left")
            claude_row["case_key"] = "P01:pi:logs:left"
            relabeled[p01_pi_idx] = claude_row
            self.assertTrue(
                validate_suite_report(
                    write_rows(root / "d67-1.jsonl", relabeled),
                    suite="m2",
                    expected_revision="deadbeef",
                    expected_binary_sha256=VALID_SHA256,
                )
            )

            # 2. cleanup_evidence.sessions_released = False MUST fail.
            unreleased = [valid_m2_row(k) for k in m2_keys]
            unreleased[0]["cleanup_evidence"]["sessions_released"] = False  # type: ignore[index]
            errs2 = validate_suite_report(
                write_rows(root / "d67-2.jsonl", unreleased),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("sessions_released" in e for e in errs2), errs2)

            # 3. P11 cancellation with zero notices and zero deliveries MUST fail.
            p11_zero = [valid_m2_row(k) for k in m2_keys]
            p11_idx = next(i for i, r in enumerate(p11_zero) if str(r["case_key"]).startswith("P11:"))
            p11_zero[p11_idx]["terminal_deliveries"] = 0
            p11_zero[p11_idx]["delivery_evidence"] = {"checked": True, "terminal_deliveries": 0, "notices": 0}
            errs3 = validate_suite_report(
                write_rows(root / "d67-3.jsonl", p11_zero),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("notice" in e or "delivery" in e for e in errs3), errs3)

            # 4. P15 positive session on a too-old codex, where tool is an absolute path, MUST fail.
            p15_abs = [valid_m2_row(k) for k in m2_keys]
            p15_idx = next(i for i, r in enumerate(p15_abs) if str(r["case_key"]).startswith("P15:"))
            p15_abs[p15_idx]["observed_execs"] = [
                valid_exec("probe", "codex", pid=4200, ppid=1001, version="codex-cli 0.177.0"),
                valid_exec("probe", "claude", pid=4200, ppid=1001, version="2.1.344 (Claude Code)"),
                valid_exec("probe", "codex", pid=4200, ppid=1001),
                valid_exec("session", "/opt/ambient/bin/codex", pid=4242, ppid=4201, version="codex-cli 0.177.0"),
            ]
            errs4 = validate_suite_report(
                write_rows(root / "d67-4.jsonl", p15_abs),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("0.177.0" in e and "unsupported" in e for e in errs4), errs4)

            # 5. Positive session reporting error='process_failed' + exit_code=1 MUST fail.
            proc_fail = [valid_m2_row(k) for k in m2_keys]
            proc_fail[0]["observed_execs"] = [
                valid_exec("probe", "claude", pid=4200, ppid=1001),
                {
                    **valid_exec("session", "claude", pid=4242, ppid=4201),
                    "error": "process_failed",
                    "exit_code": 1,
                },
            ]
            errs5 = validate_suite_report(
                write_rows(root / "d67-5.jsonl", proc_fail),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("process_failed" in e or "exit_code" in e for e in errs5), errs5)

    def test_b6_v1_probeless_runner_pid_spoof_fails_closed(self) -> None:
        spoofed = [valid_exec("session", "claude", pid=os.getpid(), ppid=os.getppid())]
        errs = validate_exec_provenance(spoofed, expected_session_execs=1, expected_frontend="claude")
        self.assertTrue(any("probe" in e.lower() for e in errs), errs)

        row = valid_m2_row("P01:claude:tasks:left")
        row["observed_execs"] = spoofed
        row_errs = validate_m2_row(row, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256)
        self.assertTrue(any("probe" in e.lower() for e in row_errs), row_errs)

    def test_b6_v2_multiline_and_substring_version_spoofs_fail_closed(self) -> None:
        probe_cl = valid_exec("probe", "claude", pid=4200, ppid=1001)
        for spoof_ver in (
            "2.1.345 (Claude Code)\n2.1.358 (Claude Code)",
            "2.1.344 (Claude Code)",
            "v2.1.345 (Claude Code)",
            "2.1.345 (Claude Code) extra",
        ):
            sess = valid_exec("session", "claude", pid=4242, ppid=4201, version=spoof_ver)
            errs = validate_exec_provenance(
                [probe_cl, sess], expected_session_execs=1, expected_frontend="claude"
            )
            self.assertTrue(errs, f"expected rejection for spoofed claude version {spoof_ver!r}")

        probe_cx = valid_exec("probe", "codex", pid=4200, ppid=1001)
        for spoof_ver in (
            "codex-cli 0.177.0",
            "codex-cli 0.178.0\ncodex-cli 0.180.0",
            "codex-cli 0.178.00",
            "0.178.0",
        ):
            sess = valid_exec("session", "codex", pid=4242, ppid=4201, version=spoof_ver)
            errs = validate_exec_provenance(
                [probe_cx, sess], expected_session_execs=1, expected_frontend="codex"
            )
            self.assertTrue(errs, f"expected rejection for spoofed codex version {spoof_ver!r}")

    def test_b4_and_b6_m1_components_forced_failure_readiness_notices_and_ambient_probes(self) -> None:
        # M1 missing component lists MUST fail.
        m1_no_comp = valid_m1_row("A01:claude:fresh-canonical-default")
        m1_no_comp.pop("real_components", None)
        m1_errs = validate_m1_row(m1_no_comp, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256)
        self.assertTrue(any("real_components" in e for e in m1_errs), m1_errs)

        # M1 A03 forced-failure with spurious session exec MUST fail.
        m1_forced = valid_m1_row("A03:claude:sms:forced-failure")
        m1_forced["observed_execs"] = [
            valid_exec("probe", "claude", pid=5000, ppid=1001),
            valid_exec("session", "claude", pid=5102, ppid=5101),
        ]
        f_errs = validate_m1_row(m1_forced, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256)
        self.assertTrue(any("forced-failure" in e or "session" in e for e in f_errs), f_errs)

        # M2 missing/false/zero/bool readiness_evidence MUST fail.
        for bad_ready in (
            None,
            {"checked": True, "ready_marker_verified": False, "verified_launch_count": 0},
            {"checked": True, "ready_marker_verified": True, "verified_launch_count": True},
        ):
            r = valid_m2_row("P03:claude")
            if bad_ready is None:
                r.pop("readiness_evidence", None)
            else:
                r["readiness_evidence"] = bad_ready
            errs = validate_m2_row(r, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256)
            self.assertTrue(any("readiness_evidence" in e for e in errs), (bad_ready, errs))

        # P10 nonzero notices, P11 fabricated notices=1, P14 zero notices MUST fail.
        p10 = valid_m2_row("P10:claude:sms")
        p10["delivery_evidence"]["notices"] = 1  # type: ignore[index]
        self.assertTrue(validate_m2_row(p10, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256))

        p11 = valid_m2_row("P11:claude:sms:key")
        p11["delivery_evidence"]["notices"] = 1  # type: ignore[index]
        self.assertTrue(validate_m2_row(p11, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256))

        p14 = valid_m2_row("P14:claude:sms")
        p14["delivery_evidence"]["notices"] = 0  # type: ignore[index]
        self.assertTrue(validate_m2_row(p14, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256))

        # P15 without the two too-old probes or with only a newer Codex there, and
        # P16:claude without the too-old probe or with only a newer build there, MUST fail.
        p15 = valid_m2_row("P15:codex:main")
        p15["observed_execs"] = [
            valid_exec("probe", "codex", pid=4200, ppid=1001),
            valid_exec("session", "codex", pid=4242, ppid=4201),
        ]
        self.assertTrue(validate_m2_row(p15, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256))
        p15["observed_execs"][:0] = [  # type: ignore[index]
            valid_exec("probe", "codex", pid=4200, ppid=1001, version="codex-cli 0.180.0"),
            valid_exec("probe", "claude", pid=4200, ppid=1001, version="2.1.344 (Claude Code)"),
        ]
        errs_newer = validate_m2_row(p15, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256)
        self.assertTrue(any("too-old codex" in e for e in errs_newer), errs_newer)

        p16_cl = valid_m2_row("P16:claude")
        p16_cl["observed_execs"] = [
            valid_exec("probe", "claude", pid=4200, ppid=1001),
            valid_exec("session", "claude", pid=4242, ppid=4201),
        ]
        self.assertTrue(validate_m2_row(p16_cl, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256))
        p16_cl["observed_execs"].insert(  # type: ignore[attr-defined]
            0, valid_exec("probe", "claude", pid=4200, ppid=1001, version="2.1.358 (Claude Code)")
        )
        self.assertTrue(validate_m2_row(p16_cl, expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256))


if __name__ == "__main__":
    unittest.main()
