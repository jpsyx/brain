"""Shared receiver workspace setup, signed webhook senders, and delivery classifiers for M2 P10-P15."""
from __future__ import annotations

import json
import pathlib
import time
import urllib.error
import urllib.parse
import urllib.request
from typing import Any

if __package__:
    from .isolated import IsolatedContext
    from .m2_common import CANCEL_NOTICE_TEXT, build_m2_child_env, seed_tasks_csv, seed_workspace_notes
    from .providers import LoopbackProviderServer, sign_resend_webhook, sign_twilio_webhook
    from .receiver_e2e import (
        M1_MEMBER_EMAIL, M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_RESEND_FROM,
        M1_RESEND_WEBHOOK_SECRET, M1_TWILIO_FROM, _install_curl_shim,
    )
    from .workspace import create_disposable_workspace
else:
    from isolated import IsolatedContext
    from m2_common import CANCEL_NOTICE_TEXT, build_m2_child_env, seed_tasks_csv, seed_workspace_notes
    from providers import LoopbackProviderServer, sign_resend_webhook, sign_twilio_webhook
    from receiver_e2e import (
        M1_MEMBER_EMAIL, M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, M1_RESEND_FROM,
        M1_RESEND_WEBHOOK_SECRET, M1_TWILIO_FROM, _install_curl_shim,
    )
    from workspace import create_disposable_workspace

M2_PEER_PHONE = "+15550100009"
M2_PEER_EMAIL = "peer-m2@example.test"


def provider_settings(provider: LoopbackProviderServer) -> dict[str, Any]:
    """The workspace settings that point SMS and email at the simulated provider."""
    return {
        "twilio_account_sid": provider.twilio_account_sid,
        "twilio_auth_token": provider.twilio_auth_token,
        "twilio_from_number": M1_TWILIO_FROM,
        "resend_webhook_signing_secret": M1_RESEND_WEBHOOK_SECRET,
        "resend_full_access_api_key": provider.resend_full_access_key,
        "resend_sending_api_key": provider.api_key,
        "resend_from_email": M1_RESEND_FROM,
    }


def provider_variables(provider: LoopbackProviderServer) -> dict[str, str]:
    """The environment that sends Brain's `curl` calls to the simulated provider."""
    return {
        "BRAIN_M1_PROVIDER_URL": provider.base_url,
        "BRAIN_M1_CURL_SHIM_PROVIDER": provider.base_url,
        "M1_PROVIDER_BASE_URL": provider.base_url,
        "M1_REAL_CURL": "/usr/bin/curl",
    }


def setup_m2_receiver_workspace(
    ctx: IsolatedContext,
    *,
    frontend: str,
    supported_dir: pathlib.Path,
    model_srv: Any,
    npm_reg: Any,
    provider: LoopbackProviderServer,
    override_cmd: str | None = None,
    include_supported: bool = True,
    extra_ws_env: dict[str, Any] | None = None,
) -> tuple[pathlib.Path, pathlib.Path, str, dict[str, str]]:
    """Create disposable receiver-enabled workspace + exact child env (zero global PATH mutation)."""
    shim_dir = _install_curl_shim(ctx.base / "curl-shim")
    ws_env = provider_settings(provider)
    if override_cmd is not None:
        ws_env[f"{frontend}_cmd"] = override_cmd
    if extra_ws_env:
        ws_env.update(extra_ws_env)

    home, ws, ws_id = create_disposable_workspace(
        ctx.base / "rx-ws",
        receiver_enabled=True,
        member_phones=[M1_MEMBER_PHONE],
        member_emails=[M1_MEMBER_EMAIL],
        extra_users=[
            {
                "id": "m2peer",
                "name": "M2 Peer",
                "phones": [{"value": M2_PEER_PHONE, "inbound_allowed": True}],
                "emails": [{"value": M2_PEER_EMAIL, "inbound_allowed": True}],
                "response_email": M2_PEER_EMAIL,
            }
        ],
        machine_env={
            "markdown_to_pdf_path": "/usr/bin/true",
            "brain_receiver_public_url": M1_PUBLIC_BASE_URL,
        },
        extra_env=ws_env,
    )
    seed_tasks_csv(ws, count=4)
    seed_workspace_notes(ws, count=4)
    env = build_m2_child_env(
        ctx.env,
        home=home,
        frontend=frontend,
        supported_dir=supported_dir,
        model_srv=model_srv,
        npm_reg=npm_reg,
        include_supported=include_supported,
        extra_prepend=[shim_dir],
        extra_vars=provider_variables(provider),
    )
    return home, ws, ws_id, env


def _post_request(req: urllib.request.Request, timeout: float = 8.0) -> int:
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return int(resp.status)
    except urllib.error.HTTPError as err:
        code = int(err.code)
        err.close()
        return code
    except OSError:
        return 0


def send_signed_inbound(
    port: int,
    *,
    channel: str,
    provider: LoopbackProviderServer,
    msg_id: str,
    body_text: str,
    subject: str = "M2 Receiver",
    peer: bool = False,
) -> int:
    """Register (for email) and POST one signed synthetic inbound webhook."""
    if channel == "sms":
        fields = {
            "Body": body_text,
            "From": M2_PEER_PHONE if peer else M1_MEMBER_PHONE,
            "MessageSid": f"SM_{msg_id}",
            "To": M1_TWILIO_FROM,
        }
        sig = sign_twilio_webhook(provider.twilio_auth_token, f"{M1_PUBLIC_BASE_URL}/sms", fields)
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}/sms",
            data=urllib.parse.urlencode(fields).encode("utf-8"),
            headers={
                "Content-Type": "application/x-www-form-urlencoded",
                "X-Twilio-Signature": sig,
            },
            method="POST",
        )
        return _post_request(req, timeout=5.0)

    sender = M2_PEER_EMAIL if peer else M1_MEMBER_EMAIL
    email_id = f"em_{msg_id}"
    provider.register_inbound_email(
        email_id,
        {
            "id": email_id,
            "from": sender,
            "to": [M1_RESEND_FROM],
            "subject": subject,
            "text": body_text,
            "message_id": f"<{email_id}@example.test>",
            "attachments": [],
        },
    )
    payload = {
        "type": "email.received",
        "data": {"from": sender, "to": [M1_RESEND_FROM], "email_id": email_id},
    }
    raw_body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    ts = str(int(time.time()))
    wh_id = f"wh_{msg_id}"
    sig = sign_resend_webhook(M1_RESEND_WEBHOOK_SECRET, wh_id, ts, raw_body)
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}/email",
        data=raw_body,
        headers={
            "Content-Type": "application/json",
            "svix-id": wh_id,
            "svix-timestamp": ts,
            "svix-signature": sig,
        },
        method="POST",
    )
    return _post_request(req, timeout=8.0)


def delivery_body(entry: dict[str, Any]) -> str:
    return str(entry.get("body") or entry.get("text") or "")


def count_matching_answers(provider: LoopbackProviderServer, channel: str, needle: str) -> int:
    return sum(
        1
        for d in provider.deliveries()
        if d.get("channel") == channel and needle in delivery_body(d)
    )


def count_cancel_notices(provider: LoopbackProviderServer, channel: str) -> int:
    return sum(
        1
        for d in provider.deliveries()
        if d.get("channel") == channel and CANCEL_NOTICE_TEXT in delivery_body(d)
    )


def try_send_signed_inbound(
    state: dict[str, Any],
    *,
    port: int | None,
    channel: str,
    provider: LoopbackProviderServer,
    msg_id_prefix: str,
    body_text: str,
    subject: str = "M2 Receiver",
    peer: bool = False,
    retry_interval: float = 0.5,
) -> bool:
    """Retry signed inbound webhook until HTTP 200/202 is returned; stores accepted msg_id in state."""
    if port is None:
        return False
    now = time.monotonic()
    last = float(state.get("_inbound_try_t", 0.0))
    if now - last < retry_interval:
        return False
    attempt = int(state.get("_inbound_try_n", 0)) + 1
    state["_inbound_try_t"] = now
    state["_inbound_try_n"] = attempt
    msg_id = f"{msg_id_prefix}_{attempt}" if attempt > 1 else msg_id_prefix
    rc = send_signed_inbound(
        port,
        channel=channel,
        provider=provider,
        msg_id=msg_id,
        body_text=body_text,
        subject=subject,
        peer=peer,
    )
    if rc in (200, 202):
        state["last_accepted_msg_id"] = msg_id
        state["_inbound_try_t"] = 0.0
        state["_inbound_try_n"] = 0
        return True
    return False
