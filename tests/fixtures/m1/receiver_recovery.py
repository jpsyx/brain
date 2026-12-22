"""Per-case real public-Brain A03 receiver lifecycle, pre-acceptance retry, interrupted recovery, and forced failure."""
from __future__ import annotations

import json
import os
import pathlib
import re
import signal
import sqlite3
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from typing import Any, Callable

from isolated import IsolatedContext, build_child_path
from launcher import CompiledFixtureLauncher
from model import LoopbackModelServer, TurnSpec
from opencode_workspace import has_trust_banner, resolve_opencode_binary
from providers import LoopbackProviderServer, sign_resend_webhook, sign_twilio_webhook
from ready_gate import (
    advance_turn_observation_hold,
    attempt_observation_ready,
    launcher_comms_for_frontend,
)
from receiver_e2e import (
    M1_API_KEY,
    M1_MEMBER_EMAIL,
    M1_MEMBER_PHONE,
    M1_PUBLIC_BASE_URL,
    M1_RESEND_FROM,
    M1_RESEND_WEBHOOK_SECRET,
    M1_TWILIO_FROM,
    _install_curl_shim,
    _read_server_port,
    find_verified_ready_launch_ids,
)
from registry import LoopbackNpmRegistry
from runner import _resolve_frontend_binary
from terminal import live_observed_frontend_children, run_pty
from workspace import create_disposable_workspace

M1_PEER_PHONE = "+15550100099"
M1_PEER_EMAIL = "peer-m1@example.test"

FRONTEND_CLI_FLAGS: dict[str, str] = {
    "claude": "--claude",
    "codex": "--codex",
    "opencode": "--open-code",
    "pi": "--pi",
}


@dataclass(frozen=True)
class ReceiverCaseResult:
    passed: bool
    frontend: str
    channel: str
    scenario: str
    brain_sessions_recorded: int
    registration_rows_count: int
    ready_marker_verified: bool
    model_matched_requests: int
    durable_final_answers_count: int
    provider_final_deliveries_count: int
    provider_failure_notices_count: int
    provider_total_requests: int
    accepted_before_stop: bool | None
    durable_observation_verified: bool
    per_answer_exact_once: bool | None
    duplicate_deliveries_blocked: int
    same_conversation_verified: bool | None
    same_native_session_verified: bool | None
    new_attempt_instance_verified: bool | None
    unrelated_job_verified: bool | None
    trust_prompt_seen: bool
    elapsed_ms: int
    reason: str


def _query_jobs(state_db: pathlib.Path) -> list[dict[str, Any]]:
    if not state_db.is_file():
        return []
    try:
        conn = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
        conn.row_factory = sqlite3.Row
        try:
            tables = {
                r[0]
                for r in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type='table'"
                ).fetchall()
            }
            if "receiver_jobs" not in tables:
                return []
            rows = conn.execute(
                "SELECT job_id, job_token, conversation_id, state, retry_count, attempt_kind, "
                "accepted_at_unix_ms, completed_at_unix_ms, observation_instance, observation_session_id "
                "FROM receiver_jobs ORDER BY received_at_unix_ms ASC"
            ).fetchall()
            return [dict(r) for r in rows]
        finally:
            conn.close()
    except sqlite3.Error:
        return []


def _query_conversations(state_db: pathlib.Path) -> dict[str, dict[str, Any]]:
    if not state_db.is_file():
        return {}
    try:
        conn = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
        conn.row_factory = sqlite3.Row
        try:
            tables = {
                r[0]
                for r in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type='table'"
                ).fetchall()
            }
            if "receiver_conversations" not in tables:
                return {}
            rows = conn.execute(
                "SELECT conversation_id, agent_kind, agent_session_id, transcript_markdown "
                "FROM receiver_conversations"
            ).fetchall()
            return {str(r["conversation_id"]): dict(r) for r in rows}
        finally:
            conn.close()
    except sqlite3.Error:
        return {}


def _query_deliveries_summary(state_db: pathlib.Path) -> tuple[int, int, int]:
    """Return `(ack_final_answers, ack_failure_notices, registration_rows)`."""
    if not state_db.is_file():
        return 0, 0, 0
    try:
        conn = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
        try:
            tables = {
                r[0]
                for r in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type='table'"
                ).fetchall()
            }
            finals = 0
            notices = 0
            regs = 0
            if "receiver_deliveries" in tables:
                r1 = conn.execute(
                    "SELECT COUNT(*) FROM receiver_deliveries "
                    "WHERE response_kind = 'final-answer' AND state = 'acknowledged'"
                ).fetchone()
                finals = int(r1[0]) if r1 else 0
                r2 = conn.execute(
                    "SELECT COUNT(*) FROM receiver_deliveries "
                    "WHERE response_kind IN ('fallback-notice', 'unavailable-notice') "
                    "AND state = 'acknowledged'"
                ).fetchone()
                notices = int(r2[0]) if r2 else 0
            if "receiver_session_registrations" in tables:
                r3 = conn.execute(
                    "SELECT COUNT(*) FROM receiver_session_registrations"
                ).fetchone()
                regs = int(r3[0]) if r3 else 0
            return finals, notices, regs
        finally:
            conn.close()
    except sqlite3.Error:
        return 0, 0, 0


def _count_sessions(state_db: pathlib.Path, frontend: str) -> int:
    if not state_db.is_file():
        return 0
    try:
        conn = sqlite3.connect(f"file:{state_db}?mode=ro", uri=True)
        try:
            row = conn.execute(
                "SELECT COUNT(*) FROM brain_sessions WHERE agent_kind = ?",
                (frontend,),
            ).fetchone()
            return int(row[0]) if row else 0
        finally:
            conn.close()
    except sqlite3.Error:
        return 0


def _delivery_text(delivery: dict[str, Any]) -> str:
    raw_body = str(delivery.get("body", ""))
    raw_text = str(delivery.get("text", ""))
    meta = delivery.get("meta")
    if isinstance(meta, dict):
        return f"{raw_body} {raw_text} {json.dumps(meta, sort_keys=True)}"
    return f"{raw_body} {raw_text}"


def _per_answer_provider_counts(
    deliveries: list[dict[str, Any]],
    channel: str,
    answers: list[str],
) -> dict[str, int]:
    ch_deliveries = [d for d in deliveries if d.get("channel") == channel]
    counts: dict[str, int] = {}
    for ans in answers:
        counts[ans] = sum(1 for d in ch_deliveries if ans in _delivery_text(d))
    return counts


def _kill_receiver_child(pid: int) -> bool:
    """Kill one measured receiver frontend child and its isolated PTY process group without touching Brain."""
    if pid <= 1 or pid == os.getpid():
        return False
    killed = False
    try:
        pgid = os.getpgid(pid)
        if pgid == pid and pgid != os.getpgrp():
            os.killpg(pgid, signal.SIGKILL)
            killed = True
    except OSError:
        pass
    try:
        subprocess.run(
            ["pkill", "-KILL", "-P", str(pid)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        pass
    try:
        os.kill(pid, signal.SIGKILL)
        killed = True
    except OSError:
        pass
    return killed


def _find_brain_pid(home: pathlib.Path) -> int | None:
    """Find the PID of the `brain --with-receiver` TUI process scoped to `home`."""
    try:
        out = subprocess.check_output(
            ["ps", "axeww", "-o", "pid=,command="],
            text=True,
            errors="replace",
            stderr=subprocess.DEVNULL,
            timeout=2.0,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    home_needle = f"HOME={home}"
    for line in out.splitlines():
        if home_needle not in line or "--with-receiver" not in line:
            continue
        if "server run" in line:
            continue
        parts = line.lstrip().split(None, 1)
        if not parts:
            continue
        try:
            pid = int(parts[0])
        except ValueError:
            continue
        if pid != os.getpid():
            return pid
    return None


def _new_brain_child_pids(brain_pid: int | None, baseline_pids: set[int]) -> list[int]:
    """Return direct child PIDs of `brain_pid` created after `baseline_pids`, excluding `server run`."""
    if brain_pid is None:
        return []
    try:
        out = subprocess.check_output(
            ["ps", "-eo", "pid=,ppid=,command="],
            text=True,
            errors="replace",
            stderr=subprocess.DEVNULL,
            timeout=2.0,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    found: list[int] = []
    for line in out.splitlines():
        parts = line.lstrip().split(None, 2)
        if len(parts) < 3:
            continue
        try:
            pid = int(parts[0])
            ppid = int(parts[1])
        except ValueError:
            continue
        if ppid != brain_pid or pid in baseline_pids or pid == os.getpid():
            continue
        if "server run" in parts[2]:
            continue
        found.append(pid)
    return found


def _find_receiver_child_pids(
    job_token: str,
    *,
    instance_id: str | None = None,
) -> list[tuple[int, str | None]]:
    """Find running frontend child `(pid, instance_id)` carrying `BRAIN_RECEIVER_JOB_TOKEN` or `BRAIN_INSTANCE_ID`."""
    try:
        out = subprocess.check_output(
            ["ps", "axeww", "-o", "pid=,command="],
            text=True,
            errors="replace",
            stderr=subprocess.DEVNULL,
            timeout=2.0,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    token_needle = f"BRAIN_RECEIVER_JOB_TOKEN={job_token}"
    inst_needle = f"BRAIN_INSTANCE_ID={instance_id}" if instance_id else None
    inst_pat = re.compile(r"BRAIN_INSTANCE_ID=([0-9a-fA-F-]+)")
    found: list[tuple[int, str | None]] = []
    for line in out.splitlines():
        if token_needle not in line and (inst_needle is None or inst_needle not in line):
            continue
        stripped = line.lstrip()
        parts = stripped.split(None, 1)
        if not parts:
            continue
        try:
            pid = int(parts[0])
        except ValueError:
            continue
        if pid == os.getpid():
            continue
        m_inst = inst_pat.search(line)
        found.append((pid, m_inst.group(1) if m_inst else instance_id))
    return found


def _send_inbound(
    port: int,
    *,
    channel: str,
    provider_srv: LoopbackProviderServer,
    sender_phone: str,
    sender_email: str,
    msg_id: str,
    text: str,
    subject: str = "M1 Receiver Test",
    in_reply_to: str | None = None,
) -> int:
    if channel == "sms":
        fields = {
            "Body": text,
            "From": sender_phone,
            "MessageSid": msg_id,
            "To": M1_TWILIO_FROM,
        }
        sig = sign_twilio_webhook(
            provider_srv.twilio_auth_token, f"{M1_PUBLIC_BASE_URL}/sms", fields
        )
        encoded = urllib.parse.urlencode(fields).encode("utf-8")
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}/sms",
            data=encoded,
            headers={
                "Content-Type": "application/x-www-form-urlencoded",
                "X-Twilio-Signature": sig,
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=5.0) as resp:
                return int(resp.status)
        except urllib.error.HTTPError as err:
            code = int(err.code)
            err.close()
            return code
        except OSError:
            return 0

    inbound_doc: dict[str, Any] = {
        "id": msg_id,
        "from": sender_email,
        "to": [M1_RESEND_FROM],
        "subject": subject,
        "text": text,
        "message_id": f"<{msg_id}@example.test>",
        "attachments": [],
    }
    if in_reply_to:
        inbound_doc["in_reply_to"] = in_reply_to
        inbound_doc["references"] = [in_reply_to]
    provider_srv.register_inbound_email(msg_id, inbound_doc)
    payload = {
        "type": "email.received",
        "data": {
            "from": sender_email,
            "to": [M1_RESEND_FROM],
            "email_id": msg_id,
        },
    }
    raw_body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    ts = str(int(time.time()))
    webhook_id = f"msg_{msg_id}"
    sig = sign_resend_webhook(M1_RESEND_WEBHOOK_SECRET, webhook_id, ts, raw_body)
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}/email",
        data=raw_body,
        headers={
            "Content-Type": "application/json",
            "svix-id": webhook_id,
            "svix-timestamp": ts,
            "svix-signature": sig,
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5.0) as resp:
            return int(resp.status)
    except urllib.error.HTTPError as err:
        code = int(err.code)
        err.close()
        return code
    except OSError:
        return 0


def _setup_receiver_workspace(
    ctx: IsolatedContext,
    *,
    frontend: str,
    model_srv: LoopbackModelServer,
    npm_reg: LoopbackNpmRegistry,
    provider_srv: LoopbackProviderServer,
    configure_home_fn: Callable[..., None],
    override_cmd: str | None = None,
) -> tuple[pathlib.Path, pathlib.Path, str, dict[str, str]]:
    oc_bin = resolve_opencode_binary()
    shim_dir = _install_curl_shim(ctx.base / "curl-shim")
    extra_env: dict[str, Any] = {
        "twilio_account_sid": provider_srv.twilio_account_sid,
        "twilio_auth_token": provider_srv.twilio_auth_token,
        "twilio_from_number": M1_TWILIO_FROM,
        "resend_webhook_signing_secret": M1_RESEND_WEBHOOK_SECRET,
        "resend_full_access_api_key": provider_srv.resend_full_access_key,
        "resend_sending_api_key": provider_srv.api_key,
        "resend_from_email": M1_RESEND_FROM,
    }
    if override_cmd is not None:
        extra_env[f"{frontend}_cmd"] = override_cmd

    home, ws, ws_id = create_disposable_workspace(
        ctx.base / "brain-ws",
        extra_env=extra_env,
        machine_env={"brain_receiver_public_url": M1_PUBLIC_BASE_URL},
        receiver_enabled=True,
        member_phones=[M1_MEMBER_PHONE],
        member_emails=[M1_MEMBER_EMAIL],
        extra_users=[
            {
                "id": "m1peer",
                "name": "M1 Peer",
                "phones": [{"value": M1_PEER_PHONE, "inbound_allowed": True}],
                "emails": [{"value": M1_PEER_EMAIL, "inbound_allowed": True}],
                "response_email": M1_PEER_EMAIL,
            }
        ],
    )
    env = dict(ctx.env)
    env.update(
        {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "PATH": build_child_path(prepend_dirs=[shim_dir, oc_bin.parent]),
            "BRAIN_M1_PROVIDER_URL": provider_srv.base_url,
            "BRAIN_M1_CURL_SHIM_PROVIDER": provider_srv.base_url,
            "M1_PROVIDER_BASE_URL": provider_srv.base_url,
            "M1_REAL_CURL": "/usr/bin/curl",
        }
    )
    configure_home_fn(
        frontend=frontend,
        home=home,
        model_srv=model_srv,
        npm_reg=npm_reg,
        env=env,
    )
    return home, ws, ws_id, env


def run_a03_fresh_followup_dup_unrelated(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    channel: str,
    configure_home_fn: Callable[..., None],
    timeout_seconds: float = 90.0,
) -> ReceiverCaseResult:
    """Per-case A03: fresh + duplicate + same-conversation follow-up + unrelated queued job."""
    started = time.monotonic()
    n1 = f"m1r1{frontend}{channel}{uuid.uuid4().hex[:6]}"
    a1 = f"ans1-{frontend}-{channel}-{uuid.uuid4().hex[:5]}"
    n2 = f"m1r2{frontend}{channel}{uuid.uuid4().hex[:6]}"
    a2 = f"ans2-{frontend}-{channel}-{uuid.uuid4().hex[:5]}"
    n3 = f"m1r3{frontend}{channel}{uuid.uuid4().hex[:6]}"
    a3 = f"ans3-{frontend}-{channel}-{uuid.uuid4().hex[:5]}"
    turns = [
        TurnSpec(nonce=n1, answer_text=a1),
        TurnSpec(nonce=n2, answer_text=a2),
        TurnSpec(nonce=n3, answer_text=a3),
    ]
    oc_bin = resolve_opencode_binary()
    flag = FRONTEND_CLI_FLAGS[frontend]
    launcher_comms = launcher_comms_for_frontend(frontend)
    g1 = threading.Event()
    g2 = threading.Event()
    g3 = threading.Event()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        LoopbackProviderServer(api_key=M1_API_KEY) as provider_srv,
    ):
        model_srv.hold_first_request(n1, g1, abort_held=False)
        model_srv.hold_first_request(n2, g2, abort_held=False)
        model_srv.hold_first_request(n3, g3, abort_held=False)
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            home, _, ws_id, env = _setup_receiver_workspace(
                ctx,
                frontend=frontend,
                model_srv=model_srv,
                npm_reg=npm_reg,
                provider_srv=provider_srv,
                configure_home_fn=configure_home_fn,
            )
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
            st: dict[str, Any] = {
                "stage": "wait_ready",
                "port": None,
                "max_regs": 0,
                "verified_ids": set(),
                "baseline_ready_count": 0,
                "baseline_child_pids": set(),
                "n1_obs_since": None,
                "n1_child_pids": set(),
                "n1_ready_count": 0,
                "n2_obs_since": None,
                "n2_child_pids": set(),
                "n2_ready_count": 0,
                "n3_obs_since": None,
                "s1": 0,
                "sdup": 0,
                "jdup": 0,
                "s2": 0,
                "s3": 0,
                "m1_id": f"SM{uuid.uuid4().hex}" if channel == "sms" else f"em-{uuid.uuid4().hex[:12]}",
                "done_at": None,
            }

            def _stop() -> bool:
                st["verified_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                live_children = live_observed_frontend_children()
                now = time.monotonic()
                finals, _, regs = _query_deliveries_summary(state_db)
                st["max_regs"] = max(st["max_regs"], regs)
                jobs = _query_jobs(state_db)
                port = _read_server_port(home)
                if port is not None:
                    st["port"] = port

                if st["stage"] == "wait_ready":
                    ready_ok = True if frontend in ("codex", "opencode") else bool(st["verified_ids"])
                    if port is not None and _count_sessions(state_db, frontend) > 0 and ready_ok:
                        st["baseline_ready_count"] = len(st["verified_ids"])
                        st["baseline_child_pids"] = {c[0] for c in live_children}
                        st["s1"] = _send_inbound(
                            port,
                            channel=channel,
                            provider_srv=provider_srv,
                            sender_phone=M1_MEMBER_PHONE,
                            sender_email=M1_MEMBER_EMAIL,
                            msg_id=st["m1_id"],
                            text=f"Reply concisely to {n1}",
                        )
                        st["sdup"] = _send_inbound(
                            port,
                            channel=channel,
                            provider_srv=provider_srv,
                            sender_phone=M1_MEMBER_PHONE,
                            sender_email=M1_MEMBER_EMAIL,
                            msg_id=st["m1_id"],
                            text=f"Reply concisely to {n1}",
                        )
                        st["jdup"] = len(_query_jobs(state_db))
                        st["stage"] = "wait_job1"
                    return False

                if st["stage"] == "wait_job1":
                    if not g1.is_set():
                        st["n1_obs_since"], obs1 = advance_turn_observation_hold(
                            gate=g1,
                            held_seen=model_srv.held_request_seen(n1),
                            verified_ready_ids=st["verified_ids"],
                            observed_children=live_children,
                            held_since=st["n1_obs_since"],
                            now=now,
                            min_ready_count=max(1, int(st["baseline_ready_count"]) + 1),
                            exclude_child_pids=st["baseline_child_pids"],
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                        if obs1 in ("observed", "timed_out"):
                            st["n1_child_pids"] = {c[0] for c in live_children}
                            st["n1_ready_count"] = len(st["verified_ids"])
                    if finals >= 1 and len([j for j in jobs if j["state"] == "done"]) >= 1:
                        st["n1_child_pids"].update(c[0] for c in live_children)
                        st["n1_ready_count"] = max(int(st["n1_ready_count"]), len(st["verified_ids"]))
                        m2_id = f"SM{uuid.uuid4().hex}" if channel == "sms" else f"em-{uuid.uuid4().hex[:12]}"
                        st["s2"] = _send_inbound(
                            port,
                            channel=channel,
                            provider_srv=provider_srv,
                            sender_phone=M1_MEMBER_PHONE,
                            sender_email=M1_MEMBER_EMAIL,
                            msg_id=m2_id,
                            text=f"Follow up concisely to {n2}",
                        )
                        st["stage"] = "wait_job2"
                    return False

                if st["stage"] == "wait_job2":
                    if not g2.is_set():
                        st["n2_obs_since"], obs2 = advance_turn_observation_hold(
                            gate=g2,
                            held_seen=model_srv.held_request_seen(n2),
                            verified_ready_ids=st["verified_ids"],
                            observed_children=live_children,
                            held_since=st["n2_obs_since"],
                            now=now,
                            min_ready_count=max(2, int(st["n1_ready_count"]) + 1),
                            exclude_child_pids=st["n1_child_pids"],
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                        if obs2 in ("observed", "timed_out"):
                            st["n2_child_pids"] = {c[0] for c in live_children}
                            st["n2_ready_count"] = len(st["verified_ids"])
                    if finals >= 2 and len([j for j in jobs if j["state"] == "done"]) >= 2:
                        st["n2_child_pids"].update(c[0] for c in live_children)
                        st["n2_ready_count"] = max(int(st["n2_ready_count"]), len(st["verified_ids"]))
                        m3_id = f"SM{uuid.uuid4().hex}" if channel == "sms" else f"em-{uuid.uuid4().hex[:12]}"
                        st["s3"] = _send_inbound(
                            port,
                            channel=channel,
                            provider_srv=provider_srv,
                            sender_phone=M1_PEER_PHONE,
                            sender_email=M1_PEER_EMAIL,
                            msg_id=m3_id,
                            text=f"Unrelated concisely to {n3}",
                            subject="Unrelated M1 Thread",
                        )
                        st["stage"] = "wait_job3"
                    return False

                if st["stage"] == "wait_job3":
                    if not g3.is_set():
                        st["n3_obs_since"], _ = advance_turn_observation_hold(
                            gate=g3,
                            held_seen=model_srv.held_request_seen(n3),
                            verified_ready_ids=st["verified_ids"],
                            observed_children=live_children,
                            held_since=st["n3_obs_since"],
                            now=now,
                            min_ready_count=max(3, int(st["n2_ready_count"]) + 1),
                            exclude_child_pids=st["n2_child_pids"],
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                    if finals >= 3 and len([j for j in jobs if j["state"] == "done"]) >= 3:
                        if st["done_at"] is None:
                            st["done_at"] = time.monotonic()
                        return (time.monotonic() - st["done_at"]) >= 0.8
                    return False
                return False

            try:
                pty_res = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag],
                    cwd=home,
                    env=env,
                    timeout_seconds=timeout_seconds,
                    loopback_only=True,
                    stop_when=_stop,
                    step_send=None,  # ZERO keyboard input
                )
            finally:
                g1.set()
                g2.set()
                g3.set()
            elapsed_ms = int((time.monotonic() - started) * 1000)
            jobs = _query_jobs(state_db)
            convs = _query_conversations(state_db)
            finals, _, regs = _query_deliveries_summary(state_db)
            st["max_regs"] = max(st["max_regs"], regs)
            deliveries = provider_srv.deliveries()
            pmetrics = provider_srv.metrics()
            mmetrics = model_srv.metrics()
            per_ans = _per_answer_provider_counts(deliveries, channel, [a1, a2, a3])
            per_ans_ok = all(v == 1 for v in per_ans.values())
            prov_finals = sum(per_ans.values())

            if channel == "sms":
                same_conv = len(jobs) == 3 and jobs[0]["conversation_id"] == jobs[1]["conversation_id"]
                unrelated_ok = (
                    len(jobs) == 3 and jobs[2]["conversation_id"] != jobs[0]["conversation_id"]
                )
            else:
                # Resend webhooks carry EmailLineage::Uncertain (distinct fresh conversation per email).
                same_conv = len(jobs) == 3 and jobs[0]["conversation_id"] != jobs[1]["conversation_id"]
                unrelated_ok = len(jobs) == 3 and jobs[2]["conversation_id"] not in (
                    jobs[0]["conversation_id"],
                    jobs[1]["conversation_id"],
                )
            new_inst = (
                len(jobs) == 3
                and bool(jobs[0]["observation_instance"])
                and bool(jobs[1]["observation_instance"])
                and jobs[0]["observation_instance"] != jobs[1]["observation_instance"]
            )
            accepted_before_stop = len(jobs) == 3 and all(
                j["accepted_at_unix_ms"] is not None
                and j["completed_at_unix_ms"] is not None
                and j["accepted_at_unix_ms"] <= j["completed_at_unix_ms"]
                for j in jobs
            )
            durable_obs = finals == 3 and len(jobs) == 3 and all(j["state"] == "done" for j in jobs)
            if channel == "sms":
                same_native: bool | None = (
                    len(jobs) == 3
                    and bool(jobs[0].get("observation_session_id"))
                    and jobs[0].get("observation_session_id")
                    == jobs[1].get("observation_session_id")
                )
                native_ok = bool(same_native)
            else:
                # Email follow-up mints a fresh conversation (EmailLineage::Uncertain); require
                # distinct observed native sessions rather than reporting same_native_session=True.
                same_native = None
                native_ok = (
                    len(jobs) == 3
                    and bool(jobs[0].get("observation_session_id"))
                    and bool(jobs[1].get("observation_session_id"))
                    and jobs[0].get("observation_session_id")
                    != jobs[1].get("observation_session_id")
                )
            dup_ok = st["s1"] in (200, 202) and st["sdup"] in (200, 202) and st["jdup"] == 1
            trust_seen = has_trust_banner(pty_res.output)

            passed = (
                dup_ok
                and st["s2"] in (200, 202)
                and st["s3"] in (200, 202)
                and len(jobs) == 3
                and finals == 3
                and prov_finals == 3
                and per_ans_ok
                and accepted_before_stop
                and durable_obs
                and same_conv
                and native_ok
                and new_inst
                and unrelated_ok
                and st["max_regs"] >= 1
                and bool(st["verified_ids"])
                and not trust_seen
            )
            reason = (
                "ok"
                if passed
                else (
                    f"stage={st['stage']},jobs={len(jobs)},jdup={st['jdup']},finals={finals},"
                    f"prov={prov_finals},per_ans={per_ans_ok},same_conv={same_conv},"
                    f"same_native={same_native},new_inst={new_inst},unrel={unrelated_ok},"
                    f"regs={st['max_regs']},ready={bool(st['verified_ids'])},trust={trust_seen}"
                )
            )
            return ReceiverCaseResult(
                passed=passed,
                frontend=frontend,
                channel=channel,
                scenario="fresh-followup-dup-unrelated",
                brain_sessions_recorded=_count_sessions(state_db, frontend),
                registration_rows_count=st["max_regs"],
                ready_marker_verified=bool(st["verified_ids"]),
                model_matched_requests=mmetrics.matched_requests,
                durable_final_answers_count=finals,
                provider_final_deliveries_count=prov_finals,
                provider_failure_notices_count=0,
                provider_total_requests=pmetrics.total_deliveries,
                accepted_before_stop=accepted_before_stop,
                durable_observation_verified=durable_obs,
                per_answer_exact_once=per_ans_ok,
                duplicate_deliveries_blocked=1 if dup_ok else 0,
                same_conversation_verified=same_conv,
                same_native_session_verified=same_native,
                new_attempt_instance_verified=new_inst,
                unrelated_job_verified=unrelated_ok,
                trust_prompt_seen=trust_seen,
                elapsed_ms=elapsed_ms,
                reason=reason,
            )


def run_a03_pre_acceptance_retry(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    channel: str,
    configure_home_fn: Callable[..., None],
    timeout_seconds: float = 155.0,
) -> ReceiverCaseResult:
    """Per-case A03: fail Attempt 1 before acceptance via compiled launcher; verify retry on same token + new instance."""
    started = time.monotonic()
    n1 = f"m1pre{frontend}{channel}{uuid.uuid4().hex[:6]}"
    a1 = f"anspre-{frontend}-{channel}-{uuid.uuid4().hex[:5]}"
    turns = [TurnSpec(nonce=n1, answer_text=a1)]
    oc_bin = resolve_opencode_binary()
    flag = FRONTEND_CLI_FLAGS[frontend]

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        LoopbackProviderServer(api_key=M1_API_KEY) as provider_srv,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            with CompiledFixtureLauncher(
                real_binary=_resolve_frontend_binary(frontend),
                binary_name=frontend,
                out_dir=ctx.base / "a03-pre-launcher",
                fail_receiver_attempts={1},
            ) as launcher:
                home, _, ws_id, env = _setup_receiver_workspace(
                    ctx,
                    frontend=frontend,
                    model_srv=model_srv,
                    npm_reg=npm_reg,
                    provider_srv=provider_srv,
                    configure_home_fn=configure_home_fn,
                    override_cmd=str(launcher.launcher_path),
                )
                state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
                launcher_comms = launcher_comms_for_frontend(frontend)
                ready_gate = threading.Event()
                model_srv.hold_first_request(n1, ready_gate, abort_held=False)
                st: dict[str, Any] = {
                    "sent": False,
                    "verified_ids": set(),
                    "baseline_ready_count": 0,
                    "baseline_child_pids": set(),
                    "max_regs": 0,
                    "done_at": None,
                    "held_since": None,
                }

                def _stop() -> bool:
                    st["verified_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                    live_children = live_observed_frontend_children()
                    now = time.monotonic()
                    if st["sent"] and not ready_gate.is_set():
                        st["held_since"], _ = advance_turn_observation_hold(
                            gate=ready_gate,
                            held_seen=model_srv.held_request_seen(n1),
                            verified_ready_ids=st["verified_ids"],
                            observed_children=live_children,
                            held_since=st["held_since"],
                            now=now,
                            min_ready_count=max(1, int(st["baseline_ready_count"]) + 1),
                            exclude_child_pids=st["baseline_child_pids"],
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                    finals, _, regs = _query_deliveries_summary(state_db)
                    st["max_regs"] = max(st["max_regs"], regs)
                    jobs = _query_jobs(state_db)
                    port = _read_server_port(home)

                    if not st["sent"]:
                        ready_ok = True if frontend in ("codex", "opencode") else bool(st["verified_ids"])
                        if port is not None and _count_sessions(state_db, frontend) > 0 and ready_ok:
                            mid = (
                                f"SM{uuid.uuid4().hex}"
                                if channel == "sms"
                                else f"em-{uuid.uuid4().hex[:12]}"
                            )
                            code = _send_inbound(
                                port,
                                channel=channel,
                                provider_srv=provider_srv,
                                sender_phone=M1_MEMBER_PHONE,
                                sender_email=M1_MEMBER_EMAIL,
                                msg_id=mid,
                                text=f"Reply concisely to {n1}",
                            )
                            if code in (200, 202):
                                st["baseline_ready_count"] = len(st["verified_ids"])
                                st["baseline_child_pids"] = {c[0] for c in live_children}
                                st["sent"] = True
                        return False

                    if finals >= 1 and jobs and jobs[0]["state"] == "done":
                        if st["done_at"] is None:
                            st["done_at"] = time.monotonic()
                        return (time.monotonic() - st["done_at"]) >= 0.8
                    return False

                try:
                    pty_res = run_pty(
                        brain_bin.resolve(),
                        ["--with-receiver", "-w", "m1-fixture", flag],
                        cwd=home,
                        env=env,
                        timeout_seconds=timeout_seconds,
                        loopback_only=True,
                        stop_when=_stop,
                        step_send=None,
                    )
                finally:
                    ready_gate.set()
                attempts = launcher.receiver_attempts()

            elapsed_ms = int((time.monotonic() - started) * 1000)
            jobs = _query_jobs(state_db)
            finals, _, regs = _query_deliveries_summary(state_db)
            st["max_regs"] = max(st["max_regs"], regs)
            deliveries = provider_srv.deliveries()
            per_ans = _per_answer_provider_counts(deliveries, channel, [a1])
            per_ans_ok = per_ans.get(a1) == 1
            job = jobs[0] if jobs else {}
            final_inst = job.get("observation_instance")
            att1 = attempts[0] if len(attempts) >= 1 else None
            att2 = attempts[1] if len(attempts) >= 2 else None
            injected_pre_accept = (
                len(attempts) == 2
                and att1 is not None
                and att2 is not None
                and att1.action == "fail"
                and att2.action == "exec"
                and bool(att1.job_token)
                and att1.job_token == att2.job_token == job.get("job_token")
            )
            new_inst = (
                att1 is not None
                and att2 is not None
                and bool(att1.instance_id)
                and bool(att2.instance_id)
                and att1.instance_id != att2.instance_id
                and final_inst == att2.instance_id
            )
            accepted_before_stop = (
                job.get("accepted_at_unix_ms") is not None
                and job.get("completed_at_unix_ms") is not None
                and job["accepted_at_unix_ms"] <= job["completed_at_unix_ms"]
            )
            durable_obs = finals == 1 and job.get("state") == "done"
            retried_same_job = (
                len(jobs) == 1
                and int(job.get("retry_count", 0)) >= 1
                and accepted_before_stop
            )
            trust_seen = has_trust_banner(pty_res.output)
            passed = (
                st["sent"]
                and injected_pre_accept
                and retried_same_job
                and new_inst
                and durable_obs
                and per_ans_ok
                and provider_srv.metrics().duplicate_deliveries_blocked == 0
                and st["max_regs"] >= 1
                and bool(st["verified_ids"])
                and not trust_seen
            )
            reason = (
                "ok"
                if passed
                else (
                    f"sent={st['sent']},attempts={len(attempts)},injected={injected_pre_accept},"
                    f"retry_cnt={job.get('retry_count')},new_inst={new_inst},"
                    f"finals={finals},per_ans={per_ans},ready={bool(st['verified_ids'])},trust={trust_seen}"
                )
            )
            return ReceiverCaseResult(
                passed=passed,
                frontend=frontend,
                channel=channel,
                scenario="pre-accept-retry",
                brain_sessions_recorded=_count_sessions(state_db, frontend),
                registration_rows_count=st["max_regs"],
                ready_marker_verified=bool(st["verified_ids"]),
                model_matched_requests=model_srv.metrics().matched_requests,
                durable_final_answers_count=finals,
                provider_final_deliveries_count=per_ans.get(a1, 0),
                provider_failure_notices_count=0,
                provider_total_requests=provider_srv.metrics().total_deliveries,
                accepted_before_stop=accepted_before_stop,
                durable_observation_verified=durable_obs,
                per_answer_exact_once=per_ans_ok,
                duplicate_deliveries_blocked=0,
                same_conversation_verified=None,
                same_native_session_verified=None,
                new_attempt_instance_verified=new_inst,
                unrelated_job_verified=None,
                trust_prompt_seen=trust_seen,
                elapsed_ms=elapsed_ms,
                reason=reason,
            )


def run_a03_interrupted_accepted_recovery(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    channel: str,
    configure_home_fn: Callable[..., None],
    timeout_seconds: float = 365.0,
) -> ReceiverCaseResult:
    """Per-case A03: hold model until durable acceptance, kill frontend child, verify same-session recovery."""
    started = time.monotonic()
    n1 = f"m1rec{frontend}{channel}{uuid.uuid4().hex[:6]}"
    a1 = f"ansrec-{frontend}-{channel}-{uuid.uuid4().hex[:5]}"
    turns = [TurnSpec(nonce=n1, answer_text=a1)]
    gate = threading.Event()
    gate2 = threading.Event()
    oc_bin = resolve_opencode_binary()
    flag = FRONTEND_CLI_FLAGS[frontend]
    launcher_comms = launcher_comms_for_frontend(frontend)

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        LoopbackProviderServer(api_key=M1_API_KEY) as provider_srv,
    ):
        model_srv.hold_first_request(n1, gate, abort_held=True)
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            home, _, ws_id, env = _setup_receiver_workspace(
                ctx,
                frontend=frontend,
                model_srv=model_srv,
                npm_reg=npm_reg,
                provider_srv=provider_srv,
                configure_home_fn=configure_home_fn,
            )
            state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
            st: dict[str, Any] = {
                "stage": "wait_ready",
                "verified_ids": set(),
                "baseline_ready_count": 0,
                "baseline_child_pids": set(),
                "att1_obs_since": None,
                "att1_child_pids": set(),
                "att1_ready_count": 0,
                "att2_obs_since": None,
                "max_regs": 0,
                "orig_conv_id": None,
                "orig_session_id": None,
                "attempt1_inst": None,
                "brain_pid": None,
                "baseline_pids": set(),
                "interrupted": False,
                "done_at": None,
            }

            def _stop() -> bool:
                st["verified_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                live_children = live_observed_frontend_children()
                now = time.monotonic()
                finals, _, regs = _query_deliveries_summary(state_db)
                st["max_regs"] = max(st["max_regs"], regs)
                jobs = _query_jobs(state_db)
                convs = _query_conversations(state_db)
                port = _read_server_port(home)

                if st["stage"] == "wait_ready":
                    ready_ok = True if frontend in ("codex", "opencode") else bool(st["verified_ids"])
                    if port is not None and _count_sessions(state_db, frontend) > 0 and ready_ok:
                        st["baseline_ready_count"] = len(st["verified_ids"])
                        st["baseline_child_pids"] = {c[0] for c in live_children}
                        bpid = _find_brain_pid(home)
                        st["brain_pid"] = bpid
                        st["baseline_pids"] = set(_new_brain_child_pids(bpid, set()))
                        mid = f"SM{uuid.uuid4().hex}" if channel == "sms" else f"em-{uuid.uuid4().hex[:12]}"
                        _send_inbound(
                            port,
                            channel=channel,
                            provider_srv=provider_srv,
                            sender_phone=M1_MEMBER_PHONE,
                            sender_email=M1_MEMBER_EMAIL,
                            msg_id=mid,
                            text=f"Reply concisely to {n1}",
                        )
                        st["stage"] = "wait_accepted_and_interrupt"
                    return False

                if st["stage"] == "wait_accepted_and_interrupt":
                    if jobs:
                        job = jobs[0]
                        conv = convs.get(job["conversation_id"], {})
                        if (
                            job["accepted_at_unix_ms"] is not None
                            and job.get("observation_session_id")
                            and model_srv.held_request_seen(n1)
                        ):
                            st["att1_obs_since"], obs_state = attempt_observation_ready(
                                verified_ready_ids=st["verified_ids"],
                                observed_children=live_children,
                                accepted_since=st["att1_obs_since"],
                                now=now,
                                min_ready_count=max(1, int(st["baseline_ready_count"]) + 1),
                                exclude_child_pids=st["baseline_child_pids"],
                                exclude_launcher_comms=launcher_comms,
                                timeout_s=5.0,
                            )
                            if obs_state == "pending":
                                return False
                            st["att1_child_pids"] = {c[0] for c in live_children}
                            st["att1_ready_count"] = len(st["verified_ids"])
                            st["orig_conv_id"] = job["conversation_id"]
                            st["orig_session_id"] = job["observation_session_id"]
                            st["attempt1_inst"] = job["observation_instance"]
                            children = _find_receiver_child_pids(
                                str(job["job_token"]),
                                instance_id=str(job["observation_instance"])
                                if job.get("observation_instance")
                                else None,
                            )
                            for epid in _new_brain_child_pids(st["brain_pid"], st["baseline_pids"]):
                                if all(p != epid for p, _ in children):
                                    children.append((epid, st["attempt1_inst"]))
                            for pid, inst in children:
                                if inst and st["attempt1_inst"] is None:
                                    st["attempt1_inst"] = inst
                                if _kill_receiver_child(pid):
                                    st["interrupted"] = True
                            if st["interrupted"]:
                                # Re-arm non-aborting hold for Recovery Attempt 2 BEFORE releasing gate.
                                model_srv.hold_first_request(n1, gate2, abort_held=False)
                                gate.set()
                                st["stage"] = "wait_recovery_done"
                    return False

                if st["stage"] == "wait_recovery_done":
                    if not gate2.is_set():
                        rec_active = bool(jobs and jobs[0].get("attempt_kind") == "recovery")
                        st["att2_obs_since"], _ = advance_turn_observation_hold(
                            gate=gate2,
                            held_seen=(rec_active and model_srv.held_request_seen(n1)),
                            verified_ready_ids=st["verified_ids"],
                            observed_children=live_children,
                            held_since=st["att2_obs_since"],
                            now=now,
                            min_ready_count=max(2, int(st["att1_ready_count"]) + 1),
                            exclude_child_pids=st["att1_child_pids"],
                            exclude_launcher_comms=launcher_comms,
                            timeout_s=5.0,
                        )
                    if finals >= 1 and jobs and jobs[0]["state"] == "done":
                        if st["done_at"] is None:
                            st["done_at"] = time.monotonic()
                        return (time.monotonic() - st["done_at"]) >= 0.8
                    return False
                return False

            try:
                pty_res = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag],
                    cwd=home,
                    env=env,
                    timeout_seconds=timeout_seconds,
                    loopback_only=True,
                    stop_when=_stop,
                    step_send=None,
                )
            finally:
                gate.set()
                gate2.set()

            elapsed_ms = int((time.monotonic() - started) * 1000)
            jobs = _query_jobs(state_db)
            convs = _query_conversations(state_db)
            finals, _, regs = _query_deliveries_summary(state_db)
            st["max_regs"] = max(st["max_regs"], regs)
            deliveries = provider_srv.deliveries()
            per_ans = _per_answer_provider_counts(deliveries, channel, [a1])
            per_ans_ok = per_ans.get(a1) == 1
            job = jobs[0] if jobs else {}
            conv = convs.get(job.get("conversation_id", ""), {})
            final_native_session = conv.get("agent_session_id") or job.get("observation_session_id")
            same_conv = bool(st["orig_conv_id"]) and job.get("conversation_id") == st["orig_conv_id"]
            same_native = bool(st["orig_session_id"]) and final_native_session == st["orig_session_id"]
            new_inst = (
                bool(st["attempt1_inst"])
                and bool(job.get("observation_instance"))
                and job.get("observation_instance") != st["attempt1_inst"]
            )
            accepted_before_stop = (
                job.get("accepted_at_unix_ms") is not None
                and job.get("completed_at_unix_ms") is not None
                and job["accepted_at_unix_ms"] <= job["completed_at_unix_ms"]
            )
            durable_obs = finals == 1 and job.get("state") == "done"
            trust_seen = has_trust_banner(pty_res.output)
            passed = (
                st["interrupted"]
                and len(jobs) == 1
                and durable_obs
                and accepted_before_stop
                and per_ans_ok
                and same_conv
                and same_native
                and new_inst
                and st["max_regs"] >= 1
                and bool(st["verified_ids"])
                and not trust_seen
            )
            reason = (
                "ok"
                if passed
                else (
                    f"stage={st['stage']},interrupted={st['interrupted']},"
                    f"state={job.get('state')},same_conv={same_conv},"
                    f"same_native={same_native},new_inst={new_inst},"
                    f"finals={finals},per_ans={per_ans},ready={bool(st['verified_ids'])},trust={trust_seen}"
                )
            )
            return ReceiverCaseResult(
                passed=passed,
                frontend=frontend,
                channel=channel,
                scenario="interrupted-recovery",
                brain_sessions_recorded=_count_sessions(state_db, frontend),
                registration_rows_count=st["max_regs"],
                ready_marker_verified=bool(st["verified_ids"]),
                model_matched_requests=model_srv.metrics().matched_requests,
                durable_final_answers_count=finals,
                provider_final_deliveries_count=per_ans.get(a1, 0),
                provider_failure_notices_count=0,
                provider_total_requests=provider_srv.metrics().total_deliveries,
                accepted_before_stop=accepted_before_stop,
                durable_observation_verified=durable_obs,
                per_answer_exact_once=per_ans_ok,
                duplicate_deliveries_blocked=0,
                same_conversation_verified=same_conv,
                same_native_session_verified=same_native,
                new_attempt_instance_verified=new_inst,
                unrelated_job_verified=None,
                trust_prompt_seen=trust_seen,
                elapsed_ms=elapsed_ms,
                reason=reason,
            )


def run_a03_forced_terminal_failure(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    channel: str,
    configure_home_fn: Callable[..., None],
    timeout_seconds: float = 340.0,
) -> ReceiverCaseResult:
    """Per-case A03: fail all 3 receiver attempts pre-acceptance via compiled launcher; verify exact 1 unavailable-notice."""
    started = time.monotonic()
    n1 = f"m1fail{frontend}{channel}{uuid.uuid4().hex[:6]}"
    oc_bin = resolve_opencode_binary()
    flag = FRONTEND_CLI_FLAGS[frontend]

    with (
        LoopbackModelServer([], api_key=M1_API_KEY) as model_srv,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        LoopbackProviderServer(api_key=M1_API_KEY) as provider_srv,
    ):
        with IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx:
            with CompiledFixtureLauncher(
                real_binary=_resolve_frontend_binary(frontend),
                binary_name=frontend,
                out_dir=ctx.base / "a03-fail-launcher",
                fail_receiver_attempts={1, 2, 3},
            ) as launcher:
                home, _, ws_id, env = _setup_receiver_workspace(
                    ctx,
                    frontend=frontend,
                    model_srv=model_srv,
                    npm_reg=npm_reg,
                    provider_srv=provider_srv,
                    configure_home_fn=configure_home_fn,
                    override_cmd=str(launcher.launcher_path),
                )
                state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
                st: dict[str, Any] = {
                    "sent": False,
                    "verified_ids": set(),
                    "done_at": None,
                }

                def _stop() -> bool:
                    st["verified_ids"].update(find_verified_ready_launch_ids(home, ws_id, frontend))
                    port = _read_server_port(home)
                    ready_ok = True if frontend in ("codex", "opencode") else bool(st["verified_ids"])
                    if (
                        not st["sent"]
                        and port is not None
                        and _count_sessions(state_db, frontend) > 0
                        and ready_ok
                    ):
                        mid = (
                            f"SM{uuid.uuid4().hex}"
                            if channel == "sms"
                            else f"em-{uuid.uuid4().hex[:12]}"
                        )
                        code = _send_inbound(
                            port,
                            channel=channel,
                            provider_srv=provider_srv,
                            sender_phone=M1_MEMBER_PHONE,
                            sender_email=M1_MEMBER_EMAIL,
                            msg_id=mid,
                            text=f"Forced terminal exhaustion probe {n1}",
                        )
                        if code in (200, 202):
                            st["sent"] = True
                        return False

                    _, notices, _ = _query_deliveries_summary(state_db)
                    if notices >= 1:
                        if st["done_at"] is None:
                            st["done_at"] = time.monotonic()
                        return (time.monotonic() - st["done_at"]) >= 1.5
                    return False

                pty_res = run_pty(
                    brain_bin.resolve(),
                    ["--with-receiver", "-w", "m1-fixture", flag],
                    cwd=home,
                    env=env,
                    timeout_seconds=timeout_seconds,
                    loopback_only=True,
                    stop_when=_stop,
                    step_send=None,
                )
                attempts = launcher.receiver_attempts()

            elapsed_ms = int((time.monotonic() - started) * 1000)
            jobs = _query_jobs(state_db)
            job = jobs[0] if jobs else {}
            finals, notices, regs = _query_deliveries_summary(state_db)
            ch_deliveries = [d for d in provider_srv.deliveries() if d.get("channel") == channel]
            prov_failure_notices = sum(
                1
                for d in ch_deliveries
                if any(
                    kw in _delivery_text(d).lower()
                    for kw in (
                        "process that message",
                        "try sending it again",
                        "unavailable",
                        "could not",
                        "couldn't",
                        "couldn\u2019t",
                    )
                )
            )
            distinct_failed_instances = {
                a.instance_id for a in attempts if a.action == "fail" and a.instance_id
            }
            all_same_token = (
                len(attempts) == 3
                and all(a.action == "fail" and a.job_token == job.get("job_token") for a in attempts)
                and len(distinct_failed_instances) == 3
            )
            sessions = _count_sessions(state_db, frontend)
            trust_seen = has_trust_banner(pty_res.output)
            ready_ok = True if frontend in ("codex", "opencode") else bool(st["verified_ids"])
            passed = (
                st["sent"]
                and all_same_token
                and sessions >= 1
                and ready_ok
                and finals == 0
                and notices == 1
                and prov_failure_notices == 1
                and provider_srv.metrics().duplicate_deliveries_blocked == 0
                and not trust_seen
            )
            reason = (
                "ok"
                if passed
                else (
                    f"sent={st['sent']},attempts={len(attempts)},distinct_inst={len(distinct_failed_instances)},"
                    f"sessions={sessions},finals={finals},notices={notices},"
                    f"prov_fail={prov_failure_notices},prov_total={len(ch_deliveries)},trust={trust_seen}"
                )
            )
            return ReceiverCaseResult(
                passed=passed,
                frontend=frontend,
                channel=channel,
                scenario="forced-failure",
                brain_sessions_recorded=sessions,
                registration_rows_count=regs,
                ready_marker_verified=bool(st["verified_ids"]),
                model_matched_requests=0,
                durable_final_answers_count=finals,
                provider_final_deliveries_count=0,
                provider_failure_notices_count=prov_failure_notices,
                provider_total_requests=provider_srv.metrics().total_deliveries,
                accepted_before_stop=None,
                durable_observation_verified=notices == 1,
                per_answer_exact_once=None,
                duplicate_deliveries_blocked=0,
                same_conversation_verified=None,
                same_native_session_verified=None,
                new_attempt_instance_verified=len(distinct_failed_instances) == 3,
                unrelated_job_verified=None,
                trust_prompt_seen=trust_seen,
                elapsed_ms=elapsed_ms,
                reason=reason,
            )
