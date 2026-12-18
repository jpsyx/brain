"""Real end-to-end Brain `--with-receiver` webhook & delivery driver (D22 + D23).

Drives real `target/release/brain --with-receiver -w m1-fixture --<frontend>` with
signed Twilio `/sms` and Resend `/email` webhooks against Brain's running shared
HTTP server, capturing Brain-originated outbound provider calls through a
fixture-only PATH-prepended `curl` shim routed to `LoopbackProviderServer`.
"""
from __future__ import annotations

import json
import os
import pathlib
import sqlite3
import stat
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from typing import Any

from isolated import IsolatedContext
from model import LoopbackModelServer, TurnSpec
from opencode_workspace import has_trust_banner, resolve_opencode_binary
from providers import LoopbackProviderServer, sign_resend_webhook, sign_twilio_webhook
from registry import LoopbackNpmRegistry
from terminal import run_pty
from workspace import create_disposable_workspace

M1_API_KEY = "test-only-m1-key"
M1_PUBLIC_BASE_URL = "https://receiver.example.test"
M1_TWILIO_FROM = "+15550100001"
M1_MEMBER_PHONE = "+15550100002"
M1_RESEND_FROM = "brain-m1@example.test"
M1_MEMBER_EMAIL = "sender-m1@example.test"
M1_RESEND_WEBHOOK_SECRET = "whsec_dGVzdC1tMS1yZWNlaXZlci1zZWNyZXQ="

FRONTEND_CLI_FLAGS: dict[str, str] = {
    "claude": "--claude",
    "codex": "--codex",
    "opencode": "--open-code",
    "pi": "--pi",
}


@dataclass(frozen=True)
class ReceiverE2EResult:
    frontend: str
    channel: str
    brain_sessions_recorded: int
    registration_rows_count: int
    ready_marker_verified: bool
    negative_control_zero_deliveries: bool
    webhook_http_status: int
    duplicate_webhook_http_status: int
    duplicate_webhook_blocked: bool
    followup_http_status: int
    model_matched_requests: int
    durable_final_answers_count: int
    provider_matched_final_deliveries: int
    provider_deliveries_total: int
    matched_answer_delivered: bool
    durable_delivered_state: bool
    accepted_before_stop: bool
    trust_prompt_seen: bool
    elapsed_ms: int
    reason: str


def find_verified_ready_launch_ids(
    home: pathlib.Path,
    ws_id: str,
    frontend: str,
) -> set[str]:
    """Return launch bundle IDs whose `lifecycle/ready` matches `readiness.rs::verify_ready_marker`.

    Requires: regular file (no symlink), nlink == 1, mode == 0600, uid matches
    `lifecycle/` directory uid, and exact contents `f"{frontend}\\n"`.
    """
    launches_dir = home / ".cache" / "brain" / "workspaces" / ws_id / "launches"
    if not launches_dir.is_dir():
        return set()
    expected_bytes = f"{frontend}\n".encode("utf-8")
    verified: set[str] = set()
    for entry in launches_dir.iterdir():
        if not entry.is_dir():
            continue
        lifecycle_dir = entry / "lifecycle"
        ready_path = lifecycle_dir / "ready"
        try:
            dir_stat = os.lstat(lifecycle_dir)
            file_stat = os.lstat(ready_path)
        except OSError:
            continue
        if not stat.S_ISDIR(dir_stat.st_mode):
            continue
        if not stat.S_ISREG(file_stat.st_mode):
            continue
        if file_stat.st_nlink != 1:
            continue
        if stat.S_IMODE(file_stat.st_mode) != 0o600:
            continue
        if file_stat.st_uid != dir_stat.st_uid:
            continue
        try:
            if ready_path.read_bytes() == expected_bytes:
                verified.add(entry.name)
        except OSError:
            continue
    return verified


def _install_curl_shim(base_dir: pathlib.Path) -> pathlib.Path:
    """Create a private 0700 directory containing an executable `curl` shim."""
    shim_dir = base_dir / "curl-shim-bin"
    shim_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    os.chmod(shim_dir, 0o700)
    shim_py = pathlib.Path(__file__).resolve().parent / "curl_shim.py"
    wrapper = shim_dir / "curl"
    wrapper.write_text(
        f'#!/bin/sh\nexec "{sys.executable}" -B "{shim_py}" "$@"\n',
        encoding="utf-8",
    )
    os.chmod(wrapper, 0o755)
    return shim_dir


def _read_server_port(home: pathlib.Path) -> int | None:
    record = home / ".cache" / "brain" / "server" / "process.json"
    if not record.is_file():
        return None
    try:
        data = json.loads(record.read_text(encoding="utf-8"))
        port = int(data.get("port", 0))
        return port if port > 0 else None
    except (OSError, ValueError, json.JSONDecodeError):
        return None


def _count_sessions(state_db: pathlib.Path, frontend: str) -> int:
    if not state_db.is_file():
        return 0
    try:
        conn = sqlite3.connect(state_db)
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


def _inspect_durable_receiver_state(
    state_db: pathlib.Path,
) -> tuple[int, int, int, int]:
    """Return (acknowledged_final_answers, accepted_done_jobs, total_jobs, registrations) from state.db."""
    if not state_db.is_file():
        return 0, 0, 0, 0
    try:
        conn = sqlite3.connect(state_db)
        try:
            tables = {
                row[0]
                for row in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type='table'"
                ).fetchall()
            }
            ack_finals = 0
            if "receiver_deliveries" in tables:
                row = conn.execute(
                    "SELECT COUNT(*) FROM receiver_deliveries "
                    "WHERE response_kind = 'final-answer' AND state = 'acknowledged'"
                ).fetchone()
                ack_finals = int(row[0]) if row else 0
            done_jobs = 0
            total_jobs = 0
            if "receiver_jobs" in tables:
                row = conn.execute(
                    "SELECT COUNT(*) FROM receiver_jobs "
                    "WHERE state = 'done' "
                    "AND accepted_at_unix_ms IS NOT NULL "
                    "AND completed_at_unix_ms IS NOT NULL "
                    "AND accepted_at_unix_ms <= completed_at_unix_ms"
                ).fetchone()
                done_jobs = int(row[0]) if row else 0
                row_all = conn.execute("SELECT COUNT(*) FROM receiver_jobs").fetchone()
                total_jobs = int(row_all[0]) if row_all else 0
            regs = 0
            if "receiver_session_registrations" in tables:
                row_r = conn.execute(
                    "SELECT COUNT(*) FROM receiver_session_registrations"
                ).fetchone()
                regs = int(row_r[0]) if row_r else 0
            if regs == 0 and "receiver_conversations" in tables:
                row_c = conn.execute(
                    "SELECT COUNT(*) FROM receiver_conversations "
                    "WHERE agent_session_id IS NOT NULL"
                ).fetchone()
                regs = int(row_c[0]) if row_c else 0
            return ack_finals, done_jobs, total_jobs, regs
        finally:
            conn.close()
    except sqlite3.Error:
        return 0, 0, 0, 0


def _post_signed_sms(
    port: int,
    *,
    auth_token: str,
    body_text: str,
    message_sid: str,
) -> int:
    fields = {
        "Body": body_text,
        "From": M1_MEMBER_PHONE,
        "MessageSid": message_sid,
        "To": M1_TWILIO_FROM,
    }
    sig = sign_twilio_webhook(auth_token, f"{M1_PUBLIC_BASE_URL}/sms", fields)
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


def _post_signed_email(
    port: int,
    *,
    email_id: str,
    webhook_id: str,
) -> int:
    payload = {
        "type": "email.received",
        "data": {
            "from": M1_MEMBER_EMAIL,
            "to": [M1_RESEND_FROM],
            "email_id": email_id,
        },
    }
    raw_body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    ts = str(int(time.time()))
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
        with urllib.request.urlopen(req, timeout=8.0) as resp:
            return int(resp.status)
    except urllib.error.HTTPError as err:
        code = int(err.code)
        err.close()
        return code
    except OSError:
        return 0


def run_brain_receiver_webhook_e2e(
    *,
    brain_bin: pathlib.Path,
    frontend: str,
    channel: str,
    configure_home_fn: Any,
    send_followup: bool = True,
    timeout_seconds: float = 40.0,
) -> ReceiverE2EResult:
    """Drive real `brain --with-receiver` from signed webhook (+ duplicate + follow-up) to `curl` shim."""
    started = time.monotonic()
    uid = uuid.uuid4().hex[:8]
    nonce1 = f"m1rx1{channel}{frontend}{uid}"
    answer1 = f"m1rx1ans{channel}{frontend}{uid[:6]}"
    nonce2 = f"m1rx2{channel}{frontend}{uid}"
    answer2 = f"m1rx2ans{channel}{frontend}{uid[:6]}"
    expected_turns = 2 if send_followup else 1
    turns = [TurnSpec(nonce=nonce1, answer_text=answer1)]
    if send_followup:
        turns.append(TurnSpec(nonce=nonce2, answer_text=answer2))
    oc_bin = resolve_opencode_binary()

    with (
        LoopbackModelServer(turns, api_key=M1_API_KEY) as model_srv,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as npm_reg,
        IsolatedContext.create(
            extra_path_dirs=[oc_bin.parent],
            registry_url=npm_reg.base_url,
        ) as ctx,
    ):
        shim_dir = _install_curl_shim(ctx.base)
        home, _ws, ws_id = create_disposable_workspace(
            ctx.base / "brain-ws",
            receiver_enabled=True,
            member_phones=[M1_MEMBER_PHONE],
            member_emails=[M1_MEMBER_EMAIL],
            machine_env={"brain_receiver_public_url": M1_PUBLIC_BASE_URL},
            extra_env={
                "twilio_account_sid": provider.twilio_account_sid,
                "twilio_auth_token": provider.twilio_auth_token,
                "twilio_from_number": M1_TWILIO_FROM,
                "resend_webhook_signing_secret": M1_RESEND_WEBHOOK_SECRET,
                "resend_full_access_api_key": provider.resend_full_access_key,
                "resend_sending_api_key": provider.api_key,
                "resend_from_email": M1_RESEND_FROM,
            },
        )
        if channel == "email":
            provider.register_inbound_email(
                f"em_in1_{uid}",
                {
                    "id": f"em_in1_{uid}",
                    "from": M1_MEMBER_EMAIL,
                    "to": [M1_RESEND_FROM],
                    "subject": f"M1 Receiver {uid}",
                    "text": f"Reply concisely to {nonce1}",
                    "message_id": f"<m1-1-{uid}@example.test>",
                    "attachments": [],
                },
            )
            if send_followup:
                provider.register_inbound_email(
                    f"em_in2_{uid}",
                    {
                        "id": f"em_in2_{uid}",
                        "from": M1_MEMBER_EMAIL,
                        "to": [M1_RESEND_FROM],
                        "subject": f"Re: M1 Receiver {uid}",
                        "text": f"Reply concisely to {nonce2}",
                        "message_id": f"<m1-2-{uid}@example.test>",
                        "attachments": [],
                    },
                )

        env = dict(ctx.env)
        env.update(
            {
                "HOME": str(home),
                "XDG_CONFIG_HOME": str(home / ".config"),
                "XDG_CACHE_HOME": str(home / ".cache"),
                "XDG_DATA_HOME": str(home / ".local" / "share"),
                "XDG_STATE_HOME": str(home / ".local" / "state"),
                # Prepend private curl shim + pinned M1_OPENCODE_BIN_DIR ahead of host PATH.
                "PATH": f"{shim_dir}:{oc_bin.parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                "M1_PROVIDER_BASE_URL": provider.base_url,
            }
        )
        configure_home_fn(
            frontend=frontend,
            home=home,
            model_srv=model_srv,
            npm_reg=npm_reg,
            env=env,
        )

        state_db = home / ".cache" / "brain" / "workspaces" / ws_id / "state.db"
        flag = FRONTEND_CLI_FLAGS[frontend]

        hook_state: dict[str, Any] = {
            "sent1": False,
            "sent2": False,
            "neg_zero": False,
            "status1": 0,
            "status_dup": 0,
            "jobs_after_dup": 0,
            "status_followup": 0,
            "delivered_at": None,
            "ready_at": None,
            "ready_verified": False,
            "max_regs": 0,
        }

        def _stop_when() -> bool:
            if not hook_state["ready_verified"] and find_verified_ready_launch_ids(
                home, ws_id, frontend
            ):
                hook_state["ready_verified"] = True
            _, _, _, cur_regs = _inspect_durable_receiver_state(state_db)
            if cur_regs > hook_state["max_regs"]:
                hook_state["max_regs"] = cur_regs
            port = _read_server_port(home)
            if not hook_state["sent1"] and port is not None and _count_sessions(state_db, frontend) > 0:
                if hook_state["ready_at"] is None:
                    hook_state["ready_at"] = time.monotonic()
                if (time.monotonic() - hook_state["ready_at"]) >= 1.2:
                    hook_state["neg_zero"] = provider.metrics().total_deliveries == 0
                    if channel == "sms":
                        sid = f"SM_IN1_{uid}"
                        hook_state["status1"] = _post_signed_sms(
                            port,
                            auth_token=provider.twilio_auth_token,
                            body_text=f"Reply concisely to {nonce1}",
                            message_sid=sid,
                        )
                        hook_state["status_dup"] = _post_signed_sms(
                            port,
                            auth_token=provider.twilio_auth_token,
                            body_text=f"Reply concisely to {nonce1}",
                            message_sid=sid,
                        )
                    else:
                        wh_id = f"msg_m1_1_{uid}"
                        hook_state["status1"] = _post_signed_email(
                            port,
                            email_id=f"em_in1_{uid}",
                            webhook_id=wh_id,
                        )
                        hook_state["status_dup"] = _post_signed_email(
                            port,
                            email_id=f"em_in1_{uid}",
                            webhook_id=wh_id,
                        )
                    _, _, total_j, _ = _inspect_durable_receiver_state(state_db)
                    hook_state["jobs_after_dup"] = total_j
                    hook_state["sent1"] = True

            if hook_state["sent1"]:
                ack_finals, _, _, _ = _inspect_durable_receiver_state(state_db)
                if send_followup and not hook_state["sent2"] and ack_finals >= 1 and port is not None:
                    if channel == "sms":
                        hook_state["status_followup"] = _post_signed_sms(
                            port,
                            auth_token=provider.twilio_auth_token,
                            body_text=f"Reply concisely to {nonce2}",
                            message_sid=f"SM_IN2_{uid}",
                        )
                    else:
                        hook_state["status_followup"] = _post_signed_email(
                            port,
                            email_id=f"em_in2_{uid}",
                            webhook_id=f"msg_m1_2_{uid}",
                        )
                    hook_state["sent2"] = True
                if ack_finals >= expected_turns:
                    if hook_state["delivered_at"] is None:
                        hook_state["delivered_at"] = time.monotonic()
                    return (time.monotonic() - hook_state["delivered_at"]) >= 0.5
            return False

        pty_res = run_pty(
            brain_bin.resolve(),
            ["--with-receiver", "-w", "m1-fixture", flag],
            cwd=home,
            env=env,
            timeout_seconds=timeout_seconds,
            loopback_only=True,
            stop_when=_stop_when,
        )
        elapsed_ms = int((time.monotonic() - started) * 1000)
        sessions = _count_sessions(state_db, frontend)
        ready_ok = bool(
            hook_state["ready_verified"]
            or find_verified_ready_launch_ids(home, ws_id, frontend)
        )
        deliveries = provider.deliveries()
        expected_answers = [answer1, answer2] if send_followup else [answer1]
        matched_finals = [
            ans
            for ans in expected_answers
            if any(
                d.get("channel") == channel
                and (ans in str(d.get("body", "")) or ans in str(d.get("text", "")))
                for d in deliveries
            )
        ]
        matched_answer = len(matched_finals) == expected_turns
        ack_finals, done_jobs, total_jobs, regs = _inspect_durable_receiver_state(state_db)
        regs = max(regs, int(hook_state["max_regs"]))
        durable_delivered = ack_finals == expected_turns
        accepted_before_stop = done_jobs == expected_turns
        trust_seen = has_trust_banner(pty_res.output)
        pmetrics = provider.metrics()
        mmetrics = model_srv.metrics()
        dup_blocked = (
            hook_state["sent1"]
            and hook_state["status1"] in (200, 202)
            and hook_state["status_dup"] in (200, 202, 409)
            and hook_state["jobs_after_dup"] == 1
            and total_jobs == expected_turns
        )
        followup_ok = (not send_followup) or (hook_state["status_followup"] in (200, 202))

        ok = (
            sessions >= 1
            and regs >= 1
            and ready_ok
            and hook_state["neg_zero"]
            and hook_state["status1"] in (200, 202)
            and dup_blocked
            and followup_ok
            and mmetrics.matched_requests == expected_turns
            and len(matched_finals) == expected_turns
            and matched_answer
            and durable_delivered
            and accepted_before_stop
            and not trust_seen
        )
        reason = (
            "ok"
            if ok
            else (
                f"sessions={sessions},regs={regs},ready={ready_ok},neg0={hook_state['neg_zero']},"
                f"s1={hook_state['status1']},sdup={hook_state['status_dup']},jdup={hook_state['jobs_after_dup']},"
                f"sf={hook_state['status_followup']},matched={mmetrics.matched_requests},"
                f"pfinals={len(matched_finals)},ack={ack_finals},done={done_jobs},jobs={total_jobs},"
                f"trust={trust_seen}"
            )
        )
        return ReceiverE2EResult(
            frontend=frontend,
            channel=channel,
            brain_sessions_recorded=sessions,
            registration_rows_count=regs,
            ready_marker_verified=ready_ok,
            negative_control_zero_deliveries=bool(hook_state["neg_zero"]),
            webhook_http_status=int(hook_state["status1"]),
            duplicate_webhook_http_status=int(hook_state["status_dup"]),
            duplicate_webhook_blocked=dup_blocked,
            followup_http_status=int(hook_state["status_followup"]),
            model_matched_requests=mmetrics.matched_requests,
            durable_final_answers_count=ack_finals,
            provider_matched_final_deliveries=len(matched_finals),
            provider_deliveries_total=pmetrics.total_deliveries,
            matched_answer_delivered=matched_answer,
            durable_delivered_state=durable_delivered,
            accepted_before_stop=accepted_before_stop,
            trust_prompt_seen=trust_seen,
            elapsed_ms=elapsed_ms,
            reason=reason,
        )
