"""Local loopback SMS (Twilio) and email (Resend) provider simulator for M1."""
from __future__ import annotations

import hashlib
import http.server
import json
import threading
from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True)
class ProviderMetrics:
    total_deliveries: int
    sms_deliveries: int
    email_deliveries: int
    duplicate_deliveries_blocked: int
    unauthorized_requests: int


class _ProviderState:
    def __init__(self, api_key: str) -> None:
        self.api_key = api_key
        self.lock = threading.Lock()
        self.seen_idempotency_keys: set[str] = set()
        self.deliveries: list[dict[str, Any]] = []
        self.duplicate_deliveries_blocked = 0
        self.unauthorized_requests = 0

    def record(
        self,
        channel: str,
        idempotency_key: str,
        payload_bytes: bytes,
    ) -> tuple[int, dict[str, Any]]:
        with self.lock:
            if idempotency_key and idempotency_key in self.seen_idempotency_keys:
                self.duplicate_deliveries_blocked += 1
                return 409, {"error": "duplicate idempotency key"}
            if idempotency_key:
                self.seen_idempotency_keys.add(idempotency_key)
            seq = len(self.deliveries) + 1
            digest = hashlib.sha256(payload_bytes).hexdigest()[:16]
            self.deliveries.append(
                {
                    "seq": seq,
                    "channel": channel,
                    "idempotency_key": idempotency_key,
                    "payload_sha256": digest,
                }
            )
            if channel == "sms":
                return 201, {"sid": f"SM{seq:08d}", "status": "queued"}
            return 200, {"id": f"email_{seq:08d}"}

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
            )


def _make_handler(state: _ProviderState) -> type[http.server.BaseHTTPRequestHandler]:
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: object) -> None:
            return

        def do_POST(self) -> None:  # noqa: N802
            auth = self.headers.get("Authorization", "")
            if auth != f"Bearer {state.api_key}":
                with state.lock:
                    state.unauthorized_requests += 1
                self._send_json(401, {"error": "unauthorized"})
                return

            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length) if length > 0 else b""
            idem_key = self.headers.get("Idempotency-Key", "").strip()

            if self.path == "/emails":
                code, payload = state.record("email", idem_key, body)
                self._send_json(code, payload)
                return
            if self.path.startswith("/2010-04-01/Accounts/") and self.path.endswith(
                "/Messages.json"
            ):
                code, payload = state.record("sms", idem_key, body)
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

    def __init__(self, api_key: str = "test-only-m1-provider-key") -> None:
        self.api_key = api_key
        self._state = _ProviderState(api_key)
        self._server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), _make_handler(self._state)
        )
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)
        self._started = False

    @property
    def base_url(self) -> str:
        host, port = self._server.server_address[:2]
        return f"http://{host}:{port}"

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
