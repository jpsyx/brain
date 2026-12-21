"""Local loopback SMS (Twilio) and email (Resend) provider simulator for M1."""
from __future__ import annotations

import base64
import hashlib
import hmac
import http.server
import json
import threading
import urllib.parse
import uuid
from dataclasses import dataclass
from typing import Any


def sign_twilio_webhook(auth_token: str, public_url: str, fields: dict[str, str]) -> str:
    """Compute Twilio `X-Twilio-Signature` matching `src/server/security.rs`."""
    message = public_url + "".join(f"{k}{fields[k]}" for k in sorted(fields))
    digest = hmac.new(auth_token.encode("utf-8"), message.encode("utf-8"), hashlib.sha1).digest()
    return base64.b64encode(digest).decode("ascii")


def sign_resend_webhook(signing_secret: str, webhook_id: str, timestamp: str, raw_body: bytes) -> str:
    """Compute Resend/Svix `svix-signature` matching `src/server/security.rs`."""
    secret_b64 = signing_secret[6:] if signing_secret.startswith("whsec_") else signing_secret
    key = base64.b64decode(secret_b64)
    payload = f"{webhook_id}.{timestamp}.".encode("utf-8") + raw_body
    digest = hmac.new(key, payload, hashlib.sha256).digest()
    return f"v1,{base64.b64encode(digest).decode('ascii')}"


@dataclass(frozen=True)
class ProviderMetrics:
    total_deliveries: int
    sms_deliveries: int
    email_deliveries: int
    duplicate_deliveries_blocked: int
    unauthorized_requests: int
    inbound_email_fetches: int = 0


class _ProviderState:
    def __init__(
        self,
        api_key: str,
        *,
        twilio_account_sid: str,
        twilio_auth_token: str,
        resend_full_access_key: str,
    ) -> None:
        self.api_key = api_key
        self.twilio_account_sid = twilio_account_sid
        self.twilio_auth_token = twilio_auth_token
        self.resend_full_access_key = resend_full_access_key
        self.lock = threading.Lock()
        self.seen_idempotency_keys: set[str] = set()
        self.deliveries: list[dict[str, Any]] = []
        self.inbound_emails: dict[str, dict[str, Any]] = {}
        self.duplicate_deliveries_blocked = 0
        self.unauthorized_requests = 0
        self.inbound_email_fetches = 0
        self.failed_attempts = 0
        self.dropped_after_accept = 0
        self._hold_gates: list[tuple[threading.Event, str | None]] = []
        self._hold_arrived = threading.Event()
        self._fail_next_statuses: list[tuple[int, str | None]] = []
        self._drop_next_after_accept: list[str | None] = []

    def register_inbound_email(self, email_id: str, payload: dict[str, Any]) -> None:
        with self.lock:
            self.inbound_emails[email_id] = dict(payload)

    def get_inbound_email(self, email_id: str) -> dict[str, Any] | None:
        with self.lock:
            self.inbound_email_fetches += 1
            item = self.inbound_emails.get(email_id)
            return dict(item) if item is not None else None

    def check_twilio_auth(self, auth_header: str) -> bool:
        expected_basic = base64.b64encode(
            f"{self.twilio_account_sid}:{self.twilio_auth_token}".encode("utf-8")
        ).decode("ascii")
        if auth_header == f"Basic {expected_basic}":
            return True
        if auth_header == f"Bearer {self.api_key}":
            return True
        return False

    def hold_next_delivery(self, gate: threading.Event, *, match_substring: str | None = None) -> None:
        with self.lock:
            self._hold_arrived.clear()
            self._hold_gates.append((gate, match_substring))

    def delivery_held_seen(self) -> bool:
        return self._hold_arrived.is_set()

    def fail_next_deliveries(self, count: int, status: int = 500, *, match_substring: str | None = None) -> None:
        with self.lock:
            self._fail_next_statuses.extend([(status, match_substring)] * max(0, count))

    def drop_next_after_accept(self, count: int = 1, *, match_substring: str | None = None) -> None:
        with self.lock:
            self._drop_next_after_accept.extend([match_substring] * max(0, count))

    def pop_hold_gate(self, body_text: str = "") -> threading.Event | None:
        with self.lock:
            for idx, (gate, needle) in enumerate(self._hold_gates):
                if needle is None or needle in body_text:
                    self._hold_gates.pop(idx)
                    self._hold_arrived.set()
                    return gate
            return None

    def pop_failure_status(self, body_text: str = "") -> int | None:
        with self.lock:
            for idx, (status, needle) in enumerate(self._fail_next_statuses):
                if needle is None or needle in body_text:
                    self._fail_next_statuses.pop(idx)
                    self.failed_attempts += 1
                    return status
            return None

    def consume_drop_after_accept(self, body_text: str = "") -> bool:
        with self.lock:
            for idx, needle in enumerate(self._drop_next_after_accept):
                if needle is None or needle in body_text:
                    self._drop_next_after_accept.pop(idx)
                    self.dropped_after_accept += 1
                    return True
            return False

    def record(
        self,
        channel: str,
        idempotency_key: str,
        payload_bytes: bytes,
        *,
        meta: dict[str, Any] | None = None,
    ) -> tuple[int, dict[str, Any]]:
        with self.lock:
            if idempotency_key and idempotency_key in self.seen_idempotency_keys:
                self.duplicate_deliveries_blocked += 1
                return 409, {"error": "duplicate idempotency key"}
            if idempotency_key:
                self.seen_idempotency_keys.add(idempotency_key)
            seq = len(self.deliveries) + 1
            digest = hashlib.sha256(payload_bytes).hexdigest()[:16]
            entry: dict[str, Any] = {
                "seq": seq,
                "channel": channel,
                "idempotency_key": idempotency_key,
                "payload_sha256": digest,
            }
            if meta:
                entry.update(meta)
            self.deliveries.append(entry)
            if channel == "sms":
                return 201, {"sid": f"SM{seq:032x}", "status": "queued"}
            return 200, {"id": str(uuid.uuid4())}

    def deliveries_snapshot(self) -> list[dict[str, Any]]:
        with self.lock:
            return [dict(item) for item in self.deliveries]

    def metrics(self) -> ProviderMetrics:
        with self.lock:
            sms = sum(1 for item in self.deliveries if item["channel"] == "sms")
            email = sum(1 for item in self.deliveries if item["channel"] == "email")
            return ProviderMetrics(
                total_deliveries=len(self.deliveries),
                sms_deliveries=sms,
                email_deliveries=email,
                duplicate_deliveries_blocked=self.duplicate_deliveries_blocked,
                unauthorized_requests=self.unauthorized_requests,
                inbound_email_fetches=self.inbound_email_fetches,
            )


def _make_handler(state: _ProviderState) -> type[http.server.BaseHTTPRequestHandler]:
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: object) -> None:
            return

        def do_GET(self) -> None:  # noqa: N802
            auth = self.headers.get("Authorization", "")
            if auth not in (
                f"Bearer {state.resend_full_access_key}",
                f"Bearer {state.api_key}",
            ):
                with state.lock:
                    state.unauthorized_requests += 1
                self._send_json(401, {"error": "unauthorized"})
                return
            if self.path.startswith("/emails/receiving/"):
                rest = self.path[len("/emails/receiving/") :]
                if rest.endswith("/attachments"):
                    self._send_json(200, {"data": []})
                    return
                email_id = rest.strip("/")
                payload = state.get_inbound_email(email_id)
                if payload is None:
                    self._send_json(404, {"error": "not found"})
                    return
                self._send_json(200, payload)
                return
            self._send_json(404, {"error": "unknown provider route"})

        def do_POST(self) -> None:  # noqa: N802
            auth = self.headers.get("Authorization", "")
            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length) if length > 0 else b""
            idem_key = self.headers.get("Idempotency-Key", "").strip()

            if self.path == "/emails":
                if auth != f"Bearer {state.api_key}":
                    with state.lock:
                        state.unauthorized_requests += 1
                    self._send_json(401, {"error": "unauthorized"})
                    return
                meta: dict[str, Any] = {}
                try:
                    parsed = json.loads(body.decode("utf-8"))
                    if isinstance(parsed, dict):
                        meta = {
                            "from": parsed.get("from", ""),
                            "to": parsed.get("to", []),
                            "subject": parsed.get("subject", ""),
                            "text": parsed.get("text", ""),
                        }
                except (UnicodeDecodeError, json.JSONDecodeError):
                    pass
                email_text = str(meta.get("text") or "")
                fail_status = state.pop_failure_status(email_text)
                if fail_status is not None:
                    self._send_json(fail_status, {"error": "simulated provider outage"})
                    return
                gate = state.pop_hold_gate(email_text)
                if gate is not None:
                    gate.wait(timeout=30.0)
                code, payload = state.record("email", idem_key, body, meta=meta)
                if state.consume_drop_after_accept(email_text):
                    self.close_connection = True
                    return
                self._send_json(code, payload)
                return

            if self.path.startswith("/2010-04-01/Accounts/") and self.path.endswith(
                "/Messages.json"
            ):
                if not state.check_twilio_auth(auth):
                    with state.lock:
                        state.unauthorized_requests += 1
                    self._send_json(401, {"error": "unauthorized"})
                    return
                meta = {}
                ctype = self.headers.get("Content-Type", "")
                if "application/x-www-form-urlencoded" in ctype:
                    qs = urllib.parse.parse_qs(body.decode("utf-8", errors="replace"))
                    meta = {
                        "to": (qs.get("To") or [""])[0],
                        "from": (qs.get("From") or [""])[0],
                        "body": (qs.get("Body") or [""])[0],
                    }
                else:
                    try:
                        parsed = json.loads(body.decode("utf-8"))
                        if isinstance(parsed, dict):
                            meta = {
                                "to": parsed.get("To", ""),
                                "from": parsed.get("From", ""),
                                "body": parsed.get("Body", ""),
                            }
                    except (UnicodeDecodeError, json.JSONDecodeError):
                        pass
                sms_text = str(meta.get("body") or "")
                fail_status = state.pop_failure_status(sms_text)
                if fail_status is not None:
                    self._send_json(fail_status, {"error": "simulated provider outage"})
                    return
                gate = state.pop_hold_gate(sms_text)
                if gate is not None:
                    gate.wait(timeout=30.0)
                code, payload = state.record("sms", idem_key, body, meta=meta)
                if state.consume_drop_after_accept(sms_text):
                    self.close_connection = True
                    return
                self._send_json(code, payload)
                return

            self._send_json(404, {"error": "unknown provider route"})

        def _send_json(self, code: int, payload: dict[str, Any]) -> None:
            raw = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

    return Handler


class LoopbackProviderServer:
    """Hermetic loopback HTTP server simulating Resend email and Twilio SMS delivery."""

    def __init__(
        self,
        api_key: str = "test-only-m1-provider-key",
        *,
        twilio_account_sid: str = "AC_M1_TEST_ACCOUNT",
        twilio_auth_token: str = "test-only-m1-twilio-token",
        resend_full_access_key: str = "test-only-m1-resend-full-key",
    ) -> None:
        self.api_key = api_key
        self.twilio_account_sid = twilio_account_sid
        self.twilio_auth_token = twilio_auth_token
        self.resend_full_access_key = resend_full_access_key
        self._state = _ProviderState(
            api_key,
            twilio_account_sid=twilio_account_sid,
            twilio_auth_token=twilio_auth_token,
            resend_full_access_key=resend_full_access_key,
        )
        self._server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), _make_handler(self._state)
        )
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)
        self._started = False

    @property
    def base_url(self) -> str:
        host, port = self._server.server_address[:2]
        return f"http://{host}:{port}"

    def register_inbound_email(self, email_id: str, payload: dict[str, Any]) -> None:
        self._state.register_inbound_email(email_id, payload)

    def deliveries(self) -> list[dict[str, Any]]:
        return self._state.deliveries_snapshot()

    def hold_next_delivery(self, gate: threading.Event, *, match_substring: str | None = None) -> None:
        self._state.hold_next_delivery(gate, match_substring=match_substring)

    def delivery_held_seen(self) -> bool:
        return self._state.delivery_held_seen()

    def fail_next_deliveries(
        self, count: int, status: int = 500, *, match_substring: str | None = None
    ) -> None:
        self._state.fail_next_deliveries(count, status=status, match_substring=match_substring)

    def drop_next_after_accept(
        self, count: int = 1, *, match_substring: str | None = None
    ) -> None:
        self._state.drop_next_after_accept(count, match_substring=match_substring)

    def fault_counts(self) -> tuple[int, int]:
        with self._state.lock:
            return (self._state.failed_attempts, self._state.dropped_after_accept)

    def start(self) -> None:
        if not self._started:
            self._thread.start()
            self._started = True

    def close(self) -> None:
        if self._started:
            self._server.shutdown()
            self._thread.join(timeout=2.0)
            self._started = False
        self._server.server_close()

    def metrics(self) -> ProviderMetrics:
        return self._state.metrics()

    def __enter__(self) -> LoopbackProviderServer:
        self.start()
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()
