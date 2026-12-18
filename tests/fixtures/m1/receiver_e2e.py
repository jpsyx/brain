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
    ready_marker_verified: bool
    negative_control_zero_deliveries: bool
    webhook_http_status: int
    duplicate_webhook_blocked: bool
    model_matched_requests: int
    provider_deliveries_total: int
    matched_answer_delivered: bool
    durable_delivered_state: bool
    accepted_before_stop: bool
    trust_prompt_seen: bool
    elapsed_ms: int
    reason: str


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


def _inspect_durable_receiver_state(state_db: pathlib.Path) -> tuple[bool, bool]:
    """Return (durable_delivered_state, accepted_before_stop) from Brain's own state.db."""
    if not state_db.is_file():
        return False, False
    try:
        conn = sqlite3.connect(state_db)
        try:
            tables = {
                row[0]
                for row in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type='table'"
                ).fetchall()
            }
            delivered = False
            if "receiver_deliveries" in tables:
                row = conn.execute(
                    "SELECT COUNT(*) FROM receiver_deliveries "
                    "WHERE response_kind = 'final-answer' AND state = 'acknowledged'"
                ).fetchone()
                delivered = bool(row and int(row[0]) >= 1)
            accepted = False
            if "receiver_jobs" in tables:
                row = conn.execute(
                    "SELECT COUNT(*) FROM receiver_jobs "
                    "WHERE state = 'done' "
                    "AND accepted_at_unix_ms IS NOT NULL "
                    "AND completed_at_unix_ms IS NOT NULL "
                    "AND accepted_at_unix_ms <= completed_at_unix_ms"
                ).fetchone()
                accepted = bool(row and int(row[0]) >= 1)
            return delivered, accepted
        finally:
            conn.close()
    except sqlite3.Error:
        return False, False


def _has_launch_bundle_ready_evidence(home: pathlib.Path, ws_id: str) -> bool:
    """Verify actual per-launch bundle artifacts (`owner.json`, `lifecycle/`) exist."""
    launches_dir = home / ".cache" / "brain" / "workspaces" / ws_id / "launches"
    if not launches_dir.is_dir():
        return False
    for entry in launches_dir.iterdir():
        if (
            entry.is_dir()
            and (entry / "owner.json").is_file()
            and (entry / "lifecycle").is_dir()
        ):
            return True
    return False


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
    timeout_seconds: float = 35.0,
) -> ReceiverE2EResult:
    """Drive real `brain --with-receiver` from signed webhook through model turn to `curl` shim."""
    started = time.monotonic()
    uid = uuid.uuid4().hex[:8]
    nonce = f"m1rx{channel}{frontend}{uid}"
    answer = f"m1rxans{channel}{frontend}{uid[:6]}"
    oc_bin = resolve_opencode_binary()

    with (
        LoopbackModelServer(
            [TurnSpec(nonce=nonce, answer_text=answer)], api_key=M1_API_KEY
        ) as model_srv,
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
                f"em_in_{uid}",
                {
                    "id": f"em_in_{uid}",
                    "from": M1_MEMBER_EMAIL,
                    "to": [M1_RESEND_FROM],
                    "subject": f"M1 Receiver {uid}",
                    "text": f"Reply concisely to {nonce}",
                    "message_id": f"<m1-{uid}@example.test>",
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
                # Prepend private curl shim dir AFTER resolving real frontend binaries.
                "PATH": f"{shim_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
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
            "sent": False,
            "neg_zero": False,
            "status1": 0,
            "status2": 0,
            "delivered_at": None,
            "ready_at": None,
        }

        def _stop_when() -> bool:
            port = _read_server_port(home)
            if not hook_state["sent"] and port is not None and _count_sessions(state_db, frontend) > 0:
                if hook_state["ready_at"] is None:
                    hook_state["ready_at"] = time.monotonic()
                if (time.monotonic() - hook_state["ready_at"]) >= 1.2:
                    # Negative control BEFORE Brain dispatch: 0 deliveries.
                    hook_state["neg_zero"] = provider.metrics().total_deliveries == 0
                    if channel == "sms":
                        sid = f"SM_IN_{uid}"
                        hook_state["status1"] = _post_signed_sms(
                            port,
                            auth_token=provider.twilio_auth_token,
                            body_text=f"Reply concisely to {nonce}",
                            message_sid=sid,
                        )
                        hook_state["status2"] = _post_signed_sms(
                            port,
                            auth_token=provider.twilio_auth_token,
                            body_text=f"Reply concisely to {nonce}",
                            message_sid=sid,
                        )
                    else:
                        wh_id = f"msg_m1_{uid}"
                        hook_state["status1"] = _post_signed_email(
                            port,
                            email_id=f"em_in_{uid}",
                            webhook_id=wh_id,
                        )
                        hook_state["status2"] = _post_signed_email(
                            port,
                            email_id=f"em_in_{uid}",
                            webhook_id=wh_id,
                        )
                    hook_state["sent"] = True
            if hook_state["sent"]:
                delivered_ok, _ = _inspect_durable_receiver_state(state_db)
                if delivered_ok:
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
        ready_ok = _has_launch_bundle_ready_evidence(home, ws_id)
        deliveries = provider.deliveries()
        final_deliveries = [
            d
            for d in deliveries
            if d.get("channel") == channel
            and (answer in str(d.get("body", "")) or answer in str(d.get("text", "")))
        ]
        matched_answer = len(final_deliveries) == 1
        durable_delivered, accepted_before_stop = _inspect_durable_receiver_state(state_db)
        trust_seen = has_trust_banner(pty_res.output)
        pmetrics = provider.metrics()
        mmetrics = model_srv.metrics()
        dup_blocked = (
            hook_state["sent"]
            and len(final_deliveries) == 1
            and hook_state["status1"] in (200, 202)
        )

        ok = (
            sessions >= 1
            and ready_ok
            and hook_state["neg_zero"]
            and hook_state["status1"] in (200, 202)
            and dup_blocked
            and mmetrics.matched_requests == 1
            and len(final_deliveries) == 1
            and matched_answer
            and durable_delivered
            and accepted_before_stop
            and not trust_seen
        )
        reason = (
            "ok"
            if ok
            else (
                f"sessions={sessions},ready={ready_ok},neg0={hook_state['neg_zero']},"
                f"s1={hook_state['status1']},s2={hook_state['status2']},"
                f"matched={mmetrics.matched_requests},deliv={pmetrics.total_deliveries},"
                f"ans={matched_answer},durable={durable_delivered},trust={trust_seen}"
            )
        )
        return ReceiverE2EResult(
            frontend=frontend,
            channel=channel,
            brain_sessions_recorded=sessions,
            ready_marker_verified=ready_ok,
            negative_control_zero_deliveries=bool(hook_state["neg_zero"]),
            webhook_http_status=int(hook_state["status1"]),
            duplicate_webhook_blocked=dup_blocked,
            model_matched_requests=mmetrics.matched_requests,
            provider_deliveries_total=pmetrics.total_deliveries,
            matched_answer_delivered=matched_answer,
            durable_delivered_state=durable_delivered,
            accepted_before_stop=accepted_before_stop,
            trust_prompt_seen=trust_seen,
            elapsed_ms=elapsed_ms,
            reason=reason,
        )
