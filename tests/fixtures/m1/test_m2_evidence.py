"""Offline mutation and D62 negative-control tests for M1/M2 evidence validation."""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from evidence import expected_case_keys
from m2_cases import REQUIRED_PHASES, expected_m2_keys
from m2_evidence import validate_suite_report

VALID_SHA256 = "a" * 64


def _valid_exec(
    role: str = "session",
    tool: str = "claude",
    *,
    pid: int | None = 4242,
    ppid: int | None = 1001,
) -> dict[str, object]:
    return {
        "role": role,
        "tool": tool,
        "executable": f"/usr/local/bin/{tool}",
        "realpath": f"/opt/tools/{tool}",
        "native_realpath": f"/opt/tools/native/{tool}",
        "version": "codex-cli 0.178.0" if tool == "codex" else "2.1.196",
        "identity": {"dev": 1, "ino": 2, "size": 3, "mtime_ns": 4},
        "pid": pid,
        "ppid": ppid,
        "exit_code": 0,
        "error": None,
    }


def _valid_m2_row(case_key: str, rev: str = "deadbeef") -> dict[str, object]:
    row_id = case_key.split(":", 1)[0]
    parts = case_key.split(":")
    tool = parts[1] if len(parts) > 1 and parts[1] in ("claude", "codex", "opencode", "pi") else "codex"
    phases = list(REQUIRED_PHASES[row_id])
    subchecks = {
        phase: {"ok": True, "measured": True, "detail": f"verified:{phase}"}
        for phase in phases
    }
    is_receiver = row_id in ("P10", "P11", "P12", "P13", "P14")
    return {
        "case_key": case_key,
        "revision": rev,
        "binary_sha256": VALID_SHA256,
        "elapsed_seconds": 0.42,
        "phases": phases,
        "subchecks": subchecks,
        "observed_execs": [
            _valid_exec("probe", tool, pid=4200, ppid=1001),
            _valid_exec("session", tool, pid=4242, ppid=1001),
        ],
        "measured_session_exec_count": 1,
        "terminal_deliveries": 1 if is_receiver else 0,
        "frame_evidence": {
            "frames_observed": 4,
            "max_seq": 4,
            "geometry_checked": True,
            **({"view": parts[2], "side": parts[3]} if row_id == "P01" and len(parts) == 4 else {}),
        },
        "trust_evidence": {
            "checked": True,
            "persistent_trust_changed": False,
        },
        "network_evidence": {
            "outbound_denied_verified": True,
            "unauthorized_network": False,
        },
        "delivery_evidence": {
            "checked": is_receiver,
            "terminal_deliveries": 1 if is_receiver else 0,
            "notices": 1 if row_id == "P11" else 0,
        },
        "cleanup_evidence": {
            "checked": True,
            "child_exited": True,
            "sessions_released": True,
        },
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": True,
        "reason": "ok",
    }


def _valid_m1_row(case_key: str, rev: str = "deadbeef") -> dict[str, object]:
    parts = case_key.split(":")
    row_id = parts[0]
    tool = parts[1] if len(parts) > 1 and parts[1] in ("claude", "codex", "opencode", "pi") else "claude"
    return {
        "case_id": case_key,
        "case_key": case_key,
        "row": row_id,
        "revision": rev,
        "binary_sha256": VALID_SHA256,
        "frontend": tool,
        "frontend_version": "2.1.196",
        "elapsed_ms": 420,
        "counts": {
            "brain_sessions_recorded": 1,
            "frontend_turns": 1,
            "model_matched_requests": 1,
        },
        "checks": {
            "sentinel_triggered": False,
            "trust_prompt_seen": False,
            "frontend_launched": True,
            "ready_marker_verified": True,
            "source_trust_unchanged": True,
        },
        "observed_execs": [
            _valid_exec("session", tool, pid=5100, ppid=1001),
        ],
        "network_evidence": {
            "outbound_denied_verified": True,
            "unauthorized_network": False,
        },
        "passed": True,
        "reason": "ok",
    }


class TestM2EvidenceValidator(unittest.TestCase):
    def test_valid_151_key_m2_report_passes_and_mutations_fail_closed(self) -> None:
        keys = expected_m2_keys()
        self.assertEqual(len(keys), 151)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            valid = root / "valid.jsonl"
            valid.write_text(
                "\n".join(json.dumps(_valid_m2_row(k)) for k in keys) + "\n",
                encoding="utf-8",
            )
            self.assertEqual(
                validate_suite_report(
                    valid,
                    suite="m2",
                    expected_revision="deadbeef",
                    expected_binary_sha256=VALID_SHA256,
                ),
                [],
            )

            # Empty report fails.
            empty = root / "empty.jsonl"
            empty.write_text("", encoding="utf-8")
            self.assertTrue(
                validate_suite_report(empty, suite="m2", expected_revision="deadbeef")
            )

            # Omitting one case fails.
            omitted = root / "omitted.jsonl"
            omitted.write_text(
                "\n".join(json.dumps(_valid_m2_row(k)) for k in keys[:-1]) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(omitted, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("missing 1 m2" in e for e in errs), errs)

            # Out-of-order phases fail.
            reordered_rows = [_valid_m2_row(k) for k in keys]
            reordered_rows[0]["phases"] = list(reversed(reordered_rows[0]["phases"]))  # type: ignore[arg-type]
            reordered = root / "reordered.jsonl"
            reordered.write_text(
                "\n".join(json.dumps(r) for r in reordered_rows) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(reordered, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("out-of-order" in e for e in errs), errs)

            # Wrong revision fails.
            errs = validate_suite_report(valid, suite="m2", expected_revision="cafebabe")
            self.assertTrue(any("revision mismatch" in e for e in errs), errs)

            # Duplicate JSON object key fails.
            dup_key = root / "dup_key.jsonl"
            dup_key.write_text('{"case_key": "P01:a", "case_key": "P01:b"}\n', encoding="utf-8")
            errs = validate_suite_report(dup_key, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("duplicate JSON object key" in e for e in errs), errs)

            # Duplicate healthy terminal deliveries fail.
            dup_deliv = [_valid_m2_row(k) for k in keys]
            dup_deliv[0]["terminal_deliveries"] = 2
            dup_deliv_path = root / "dup_deliv.jsonl"
            dup_deliv_path.write_text(
                "\n".join(json.dumps(r) for r in dup_deliv) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                dup_deliv_path, suite="m2", expected_revision="deadbeef"
            )
            self.assertTrue(any("duplicate healthy terminal" in e for e in errs), errs)

    def test_d62_negative_controls_for_m1_and_m2_fail_closed(self) -> None:
        m1_keys = expected_case_keys()
        m2_keys = expected_m2_keys()
        self.assertEqual(len(m1_keys), 92)
        self.assertEqual(len(m2_keys), 151)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)

            # 1. Coordinator's exact M1 minimal-stub fixture: only case_key + passed=True.
            m1_stub = root / "m1-stub.jsonl"
            m1_stub.write_text(
                "\n".join(json.dumps({"case_key": k, "passed": True}) for k in m1_keys) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                m1_stub,
                suite="m1",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(errs, "M1 minimal stub with only case_key+passed MUST fail")

            # 2. Valid M1 92-key report passes.
            m1_valid = root / "m1-valid.jsonl"
            m1_valid.write_text(
                "\n".join(json.dumps(_valid_m1_row(k)) for k in m1_keys) + "\n",
                encoding="utf-8",
            )
            self.assertEqual(
                validate_suite_report(
                    m1_valid,
                    suite="m1",
                    expected_revision="deadbeef",
                    expected_binary_sha256=VALID_SHA256,
                ),
                [],
            )

            # 3. Coordinator's exact M2 fake fixture: invalid binary hash, zero time,
            #    empty observed_execs, zero sessions, no subchecks/trust/network/delivery.
            m2_fake = root / "m2-fake.jsonl"
            m2_fake.write_text(
                "\n".join(
                    json.dumps(
                        {
                            "case_key": k,
                            "revision": "deadbeef",
                            "binary_sha256": "not-a-valid-sha256",
                            "elapsed_seconds": 0,
                            "phases": list(REQUIRED_PHASES[k.split(":", 1)[0]]),
                            "observed_execs": [],
                            "measured_session_exec_count": 0,
                            "unauthorized_network": False,
                            "persistent_trust_changed": False,
                            "passed": True,
                            "reason": "ok",
                        }
                    )
                    for k in m2_keys
                )
                + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                m2_fake,
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("binary_sha256" in e for e in errs), errs)
            self.assertTrue(any("elapsed_seconds" in e for e in errs), errs)
            self.assertTrue(any("subchecks" in e for e in errs), errs)
            self.assertTrue(any("observed_execs" in e or "session" in e for e in errs), errs)

            # 4. Post-hoc --version probe labeled session with pid=None/ppid=None MUST fail.
            null_pid_rows = [_valid_m2_row(k) for k in m2_keys]
            null_pid_rows[0]["observed_execs"] = [
                _valid_exec("session", "claude", pid=None, ppid=None)
            ]
            null_pid_path = root / "m2-null-pid.jsonl"
            null_pid_path.write_text(
                "\n".join(json.dumps(r) for r in null_pid_rows) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                null_pid_path,
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("pid" in e for e in errs), errs)

            # 5. Missing trust/network/cleanup/frame/delivery evidence MUST fail.
            no_ev_rows = [_valid_m2_row(k) for k in m2_keys]
            no_ev_rows[0].pop("trust_evidence", None)
            no_ev_rows[0].pop("network_evidence", None)
            no_ev_path = root / "m2-no-evidence.jsonl"
            no_ev_path.write_text(
                "\n".join(json.dumps(r) for r in no_ev_rows) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                no_ev_path,
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("trust_evidence" in e for e in errs), errs)
            self.assertTrue(any("network_evidence" in e for e in errs), errs)

            # 6. Raw argv or raw PTY field leaked into evidence MUST fail.
            leak_rows = [_valid_m2_row(k) for k in m2_keys]
            leak_rows[0]["raw_argv"] = ["brain", "--secret"]
            leak_path = root / "m2-raw-leak.jsonl"
            leak_path.write_text(
                "\n".join(json.dumps(r) for r in leak_rows) + "\n",
                encoding="utf-8",
            )
            errs = validate_suite_report(
                leak_path,
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("raw_argv" in e or "forbidden" in e for e in errs), errs)

    def test_d67_five_coordinator_negative_controls_fail_closed(self) -> None:
        m2_keys = expected_m2_keys()
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)

            # 1. P01 claude/tasks/left relabeled as P01:pi:logs:right MUST fail.
            relabeled = [_valid_m2_row(k) for k in m2_keys]
            p01_pi_idx = next(i for i, r in enumerate(relabeled) if r["case_key"] == "P01:pi:logs:right")
            claude_row = _valid_m2_row("P01:claude:tasks:left")
            claude_row["case_key"] = "P01:pi:logs:right"
            relabeled[p01_pi_idx] = claude_row
            p1 = root / "d67-relabel.jsonl"
            p1.write_text("\n".join(json.dumps(r) for r in relabeled) + "\n", encoding="utf-8")
            errs1 = validate_suite_report(
                p1, suite="m2", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
            )
            self.assertTrue(errs1, "relabeled P01 claude/tasks/left -> pi/logs/right MUST fail")

            # 2. cleanup_evidence.sessions_released = False MUST fail.
            unreleased = [_valid_m2_row(k) for k in m2_keys]
            unreleased[0]["cleanup_evidence"]["sessions_released"] = False  # type: ignore[index]
            p2 = root / "d67-unreleased.jsonl"
            p2.write_text("\n".join(json.dumps(r) for r in unreleased) + "\n", encoding="utf-8")
            errs2 = validate_suite_report(
                p2, suite="m2", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
            )
            self.assertTrue(any("sessions_released" in e for e in errs2), errs2)

            # 3. P11 cancellation with zero notices and zero deliveries MUST fail.
            p11_zero = [_valid_m2_row(k) for k in m2_keys]
            p11_idx = next(i for i, r in enumerate(p11_zero) if str(r["case_key"]).startswith("P11:"))
            p11_zero[p11_idx]["terminal_deliveries"] = 0
            p11_zero[p11_idx]["delivery_evidence"] = {
                "checked": True,
                "terminal_deliveries": 0,
                "notices": 0,
            }
            p3 = root / "d67-p11-zero.jsonl"
            p3.write_text("\n".join(json.dumps(r) for r in p11_zero) + "\n", encoding="utf-8")
            errs3 = validate_suite_report(
                p3, suite="m2", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
            )
            self.assertTrue(any("notice" in e or "delivery" in e for e in errs3), errs3)

            # 4. P15 positive codex-cli 0.179.0 where tool is an absolute path MUST fail.
            p15_abs = [_valid_m2_row(k) for k in m2_keys]
            p15_idx = next(i for i, r in enumerate(p15_abs) if str(r["case_key"]).startswith("P15:"))
            p15_abs[p15_idx]["observed_execs"] = [
                {
                    **_valid_exec("session", "/opt/ambient/bin/codex", pid=4242, ppid=1001),
                    "version": "codex-cli 0.179.0",
                }
            ]
            p4 = root / "d67-p15-abs.jsonl"
            p4.write_text("\n".join(json.dumps(r) for r in p15_abs) + "\n", encoding="utf-8")
            errs4 = validate_suite_report(
                p4, suite="m2", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
            )
            self.assertTrue(any("0.179.0" in e or "unsupported" in e for e in errs4), errs4)

            # 5. Positive session reporting error='process_failed' + exit_code=1 MUST fail.
            proc_fail = [_valid_m2_row(k) for k in m2_keys]
            proc_fail[0]["observed_execs"] = [
                {
                    **_valid_exec("session", "claude", pid=4242, ppid=1001),
                    "error": "process_failed",
                    "exit_code": 1,
                }
            ]
            p5 = root / "d67-proc-fail.jsonl"
            p5.write_text("\n".join(json.dumps(r) for r in proc_fail) + "\n", encoding="utf-8")
            errs5 = validate_suite_report(
                p5, suite="m2", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
            )
            self.assertTrue(any("process_failed" in e or "exit_code" in e for e in errs5), errs5)


if __name__ == "__main__":
    unittest.main()
