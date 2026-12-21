"""Offline mutation, D62, and D67 negative-control tests for M1/M2 evidence validation."""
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


def _valid_version(tool: str) -> str:
    return {
        "claude": "2.1.345 (Claude Code)",
        "codex": "codex-cli 0.178.0",
        "opencode": "1.19.5",
        "pi": "1.10.0",
    }.get(tool, "2.1.345 (Claude Code)")


def _valid_exec(
    role: str = "session",
    tool: str = "claude",
    *,
    pid: int | None = 4242,
    ppid: int | None = 4201,
) -> dict[str, object]:
    return {
        "role": role,
        "tool": tool,
        "executable": f"/usr/local/bin/{tool}",
        "realpath": f"/opt/tools/{tool}",
        "native_realpath": f"/opt/tools/native/{tool}",
        "version": _valid_version(tool),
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
        phase: {"ok": True, "measured": True, "detail": f"verified:{row_id}:{phase}"}
        for phase in phases
    }
    is_receiver = row_id in ("P10", "P11", "P12", "P13", "P14")
    deliveries = 2 if row_id == "P10" else (1 if is_receiver else 0)
    notices = 1 if row_id in ("P11", "P13") else 0
    return {
        "case_key": case_key,
        "revision": rev,
        "binary_sha256": VALID_SHA256,
        "elapsed_seconds": 0.42,
        "real_components": ["brain-binary", f"installed-{tool}-binary", "m2-screen-vt100"],
        "simulated_components": ["local-loopback-model"],
        "phases": phases,
        "subchecks": subchecks,
        "observed_execs": [
            _valid_exec("probe", tool, pid=4200, ppid=1001),
            _valid_exec("session", tool, pid=4242, ppid=4201),
        ],
        "measured_session_exec_count": 1,
        "terminal_deliveries": deliveries,
        "frame_evidence": {
            "frames_observed": 4,
            "max_seq": 4,
            "geometry_checked": True,
            **({"view": parts[2], "side": parts[3]} if row_id == "P01" and len(parts) == 4 else {}),
        },
        "trust_evidence": {"checked": True, "persistent_trust_changed": False},
        "network_evidence": {"outbound_denied_verified": True, "unauthorized_network": False},
        "delivery_evidence": {
            "checked": is_receiver,
            "terminal_deliveries": deliveries,
            "notices": notices,
        },
        "cleanup_evidence": {"checked": True, "child_exited": True, "sessions_released": True},
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": True,
        "reason": "ok",
    }


def _valid_m1_row(case_key: str, rev: str = "deadbeef") -> dict[str, object]:
    parts = case_key.split(":")
    row_id = parts[0]
    tool = parts[1] if len(parts) > 1 and parts[1] in ("claude", "codex", "opencode", "pi") else "claude"
    is_forced = row_id == "A03" and case_key.endswith(":forced-failure")
    execs = [_valid_exec("probe", tool, pid=5000, ppid=1001)]
    if not is_forced:
        execs.append(_valid_exec("session", tool, pid=5102, ppid=5101))
    return {
        "case_id": case_key,
        "case_key": case_key,
        "row": row_id,
        "revision": rev,
        "binary_sha256": VALID_SHA256,
        "frontend": tool,
        "frontend_version": _valid_version(tool),
        "real_components": ["brain-binary", f"installed-{tool}-binary"],
        "simulated_components": ["local-loopback-model"],
        "elapsed_ms": 420,
        "counts": {
            "brain_sessions_recorded": 0 if is_forced else 1,
            "frontend_turns": 0 if is_forced else 1,
            "model_matched_requests": 0 if is_forced else 1,
        },
        "checks": {
            "sentinel_triggered": False,
            "trust_prompt_seen": False,
            "frontend_launched": not is_forced,
            "ready_marker_verified": not is_forced,
            "source_trust_unchanged": True,
        },
        "observed_execs": execs,
        "network_evidence": {"outbound_denied_verified": True, "unauthorized_network": False},
        "passed": True,
        "reason": "ok",
    }


def _write_rows(path: pathlib.Path, rows: list[dict[str, object]]) -> pathlib.Path:
    path.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
    return path


class TestM2EvidenceValidator(unittest.TestCase):
    def test_valid_151_key_m2_report_passes_and_mutations_fail_closed(self) -> None:
        keys = expected_m2_keys()
        self.assertEqual(len(keys), 151)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            valid = _write_rows(root / "valid.jsonl", [_valid_m2_row(k) for k in keys])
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

            omitted = _write_rows(root / "omitted.jsonl", [_valid_m2_row(k) for k in keys[:-1]])
            errs = validate_suite_report(omitted, suite="m2", expected_revision="deadbeef")
            self.assertTrue(any("missing 1 m2" in e for e in errs), errs)

            reordered = [_valid_m2_row(k) for k in keys]
            reordered[0]["phases"] = list(reversed(reordered[0]["phases"]))  # type: ignore[arg-type]
            errs = validate_suite_report(
                _write_rows(root / "reordered.jsonl", reordered),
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

            dup_deliv = [_valid_m2_row(k) for k in keys]
            p12_idx = next(i for i, r in enumerate(dup_deliv) if str(r["case_key"]).startswith("P12:"))
            dup_deliv[p12_idx]["terminal_deliveries"] = 2
            dup_deliv[p12_idx]["delivery_evidence"]["terminal_deliveries"] = 2  # type: ignore[index]
            errs = validate_suite_report(
                _write_rows(root / "dup_deliv.jsonl", dup_deliv),
                suite="m2",
                expected_revision="deadbeef",
            )
            self.assertTrue(any("duplicate healthy terminal" in e or "P12" in e for e in errs), errs)

    def test_d62_and_b3_negative_controls_for_m1_and_m2_fail_closed(self) -> None:
        m1_keys = expected_case_keys()
        m2_keys = expected_m2_keys()
        self.assertEqual(len(m1_keys), 92)
        self.assertEqual(len(m2_keys), 151)
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)

            m1_stub = _write_rows(root / "m1-stub.jsonl", [{"case_key": k, "passed": True} for k in m1_keys])
            self.assertTrue(
                validate_suite_report(
                    m1_stub, suite="m1", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
                )
            )

            m1_valid = _write_rows(root / "m1-valid.jsonl", [_valid_m1_row(k) for k in m1_keys])
            self.assertEqual(
                validate_suite_report(
                    m1_valid, suite="m1", expected_revision="deadbeef", expected_binary_sha256=VALID_SHA256
                ),
                [],
            )

            # M1 cross-frontend relabeling MUST fail.
            m1_relabel = [_valid_m1_row(k) for k in m1_keys]
            m1_relabel[0]["observed_execs"] = [
                _valid_exec("probe", "codex", pid=5000, ppid=1001),
                _valid_exec("session", "codex", pid=5102, ppid=5101),
            ]
            errs = validate_suite_report(
                _write_rows(root / "m1-relabel.jsonl", m1_relabel),
                suite="m1",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("does not match case frontend" in e for e in errs), errs)

            # Missing real_components/simulated_components on M2 MUST fail.
            no_comp = [_valid_m2_row(k) for k in m2_keys]
            no_comp[0].pop("real_components", None)
            no_comp[0].pop("simulated_components", None)
            errs = validate_suite_report(
                _write_rows(root / "m2-no-comp.jsonl", no_comp),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("real_components" in e for e in errs), errs)
            self.assertTrue(any("simulated_components" in e for e in errs), errs)

            # Boolean masquerading as int in frame_evidence or terminal_deliveries MUST fail.
            bool_int = [_valid_m2_row(k) for k in m2_keys]
            bool_int[0]["frame_evidence"]["frames_observed"] = True  # type: ignore[index]
            bool_int[0]["terminal_deliveries"] = False
            errs = validate_suite_report(
                _write_rows(root / "m2-bool-int.jsonl", bool_int),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("frame_evidence" in e for e in errs), errs)
            self.assertTrue(any("terminal_deliveries" in e for e in errs), errs)

            # Same-frontend P01 relabeling (omitted view/side AND wrong view/side) MUST fail.
            same_fe = [_valid_m2_row(k) for k in m2_keys]
            p01_idx = next(i for i, r in enumerate(same_fe) if r["case_key"] == "P01:claude:logs:right")
            same_fe[p01_idx]["frame_evidence"] = {"frames_observed": 4, "max_seq": 4, "geometry_checked": True}
            errs = validate_suite_report(
                _write_rows(root / "m2-p01-omit.jsonl", same_fe),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("frame_evidence.view" in e and "P01:claude:logs:right" in e for e in errs), errs)

            # P10 single-turn (terminal_deliveries=1) MUST fail (P10 requires 2 turns).
            p10_one = [_valid_m2_row(k) for k in m2_keys]
            p10_idx = next(i for i, r in enumerate(p10_one) if str(r["case_key"]).startswith("P10:"))
            p10_one[p10_idx]["terminal_deliveries"] = 1
            p10_one[p10_idx]["delivery_evidence"]["terminal_deliveries"] = 1  # type: ignore[index]
            errs = validate_suite_report(
                _write_rows(root / "m2-p10-one.jsonl", p10_one),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("P10" in e for e in errs), errs)

            # Wrapper PID (session.ppid == probe.pid) MUST fail.
            wrap_ppid = [_valid_m2_row(k) for k in m2_keys]
            wrap_ppid[0]["observed_execs"] = [
                _valid_exec("probe", "claude", pid=4200, ppid=1001),
                _valid_exec("session", "claude", pid=4242, ppid=4200),
            ]
            errs = validate_suite_report(
                _write_rows(root / "m2-wrap-ppid.jsonl", wrap_ppid),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("wrapper" in e or "probe pid" in e for e in errs), errs)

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
            errs1 = validate_suite_report(
                _write_rows(root / "d67-1.jsonl", relabeled),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(errs1)

            # 2. cleanup_evidence.sessions_released = False MUST fail.
            unreleased = [_valid_m2_row(k) for k in m2_keys]
            unreleased[0]["cleanup_evidence"]["sessions_released"] = False  # type: ignore[index]
            errs2 = validate_suite_report(
                _write_rows(root / "d67-2.jsonl", unreleased),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("sessions_released" in e for e in errs2), errs2)

            # 3. P11 cancellation with zero notices and zero deliveries MUST fail.
            p11_zero = [_valid_m2_row(k) for k in m2_keys]
            p11_idx = next(i for i, r in enumerate(p11_zero) if str(r["case_key"]).startswith("P11:"))
            p11_zero[p11_idx]["terminal_deliveries"] = 0
            p11_zero[p11_idx]["delivery_evidence"] = {"checked": True, "terminal_deliveries": 0, "notices": 0}
            errs3 = validate_suite_report(
                _write_rows(root / "d67-3.jsonl", p11_zero),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("notice" in e or "delivery" in e for e in errs3), errs3)

            # 4. P15 positive codex-cli 0.179.0 where tool is an absolute path MUST fail.
            p15_abs = [_valid_m2_row(k) for k in m2_keys]
            p15_idx = next(i for i, r in enumerate(p15_abs) if str(r["case_key"]).startswith("P15:"))
            p15_abs[p15_idx]["observed_execs"] = [
                _valid_exec("probe", "codex", pid=4200, ppid=1001),
                {
                    **_valid_exec("session", "/opt/ambient/bin/codex", pid=4242, ppid=4201),
                    "version": "codex-cli 0.179.0",
                },
            ]
            errs4 = validate_suite_report(
                _write_rows(root / "d67-4.jsonl", p15_abs),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("0.179.0" in e or "unsupported" in e for e in errs4), errs4)

            # 5. Positive session reporting error='process_failed' + exit_code=1 MUST fail.
            proc_fail = [_valid_m2_row(k) for k in m2_keys]
            proc_fail[0]["observed_execs"] = [
                _valid_exec("probe", "claude", pid=4200, ppid=1001),
                {
                    **_valid_exec("session", "claude", pid=4242, ppid=4201),
                    "error": "process_failed",
                    "exit_code": 1,
                },
            ]
            errs5 = validate_suite_report(
                _write_rows(root / "d67-5.jsonl", proc_fail),
                suite="m2",
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )
            self.assertTrue(any("process_failed" in e or "exit_code" in e for e in errs5), errs5)


if __name__ == "__main__":
    unittest.main()
