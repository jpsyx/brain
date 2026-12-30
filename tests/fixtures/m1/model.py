"""Deterministic loopback model server for M1 frontend fixtures.

Serves Anthropic Messages, OpenAI Responses, and OpenAI Chat Completions
streams on 127.0.0.1 with test-only credentials and exact nonce matching.
"""
from __future__ import annotations

import http.client
import http.server
import json
import threading
import time
import urllib.parse
from dataclasses import dataclass
from typing import Any, Sequence

if __package__:
    from .model_frames import (
        ToolCallSpec,
        TurnSpec,
        build_json_response,
        build_sse_events,
        has_tool_result,
        protocol_for_path,
    )
else:
    from model_frames import (
        ToolCallSpec,
        TurnSpec,
        build_json_response,
        build_sse_events,
        has_tool_result,
        protocol_for_path,
    )

__all__ = ["LoopbackModelServer", "ModelMetrics", "ToolCallSpec", "TurnSpec"]


@dataclass(frozen=True)
class ModelMetrics:
    """Content-free counters, timing, and booleans for a fixture run."""

    matched_requests: int
    rejected_requests: int
    unauthorized_requests: int
    duplicate_requests: int
    tool_frames_sent: int
    text_frames_sent: int
    elapsed_seconds: float
    all_turns_matched: bool
    auxiliary_rejected_requests: int = 0

    @property
    def non_auxiliary_rejected_requests(self) -> int:
        """Rejected requests excluding known frontend background auxiliary prompts."""
        return max(0, self.rejected_requests - self.auxiliary_rejected_requests)


class LoopbackModelServer:
    """Loopback HTTP server that answers only authorized, nonce-matched turns."""

    def __init__(
        self,
        turns: Sequence[TurnSpec],
        *,
        api_key: str = "test-only-m1-key",
        model_id: str = "m1-test-model",
    ) -> None:
        self._turns = list(turns)
        self.api_key = api_key
        self.model_id = model_id
        self._start = time.monotonic()
        self._lock = threading.Lock()
        self._consumed_nonces: set[str] = set()
        self._matched_order: list[str] = []
        self._matched_payloads: list[str] = []
        self._tool_emitted_nonces: set[str] = set()
        self._matched = 0
        self._rejected = 0
        self._auxiliary_rejected = 0
        self._unauthorized = 0
        self._duplicate = 0
        self._tool_frames = 0
        self._text_frames = 0
        self._held_gates: dict[str, tuple[threading.Event, bool]] = {}
        self._held_seen: set[str] = set()

        outer = self

        class _Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self) -> None:
                path = urllib.parse.urlparse(self.path).path.rstrip("/")
                if not outer._authorized(self.headers):
                    outer._record_unauthorized()
                    self._send_json(401, {"error": {"message": "unauthorized"}})
                    return
                if path in ("/v1/models", "/models"):
                    self._send_json(
                        200,
                        {
                            "object": "list",
                            "data": [{"id": outer.model_id, "object": "model"}],
                        },
                    )
                    return
                self._send_json(404, {"error": {"message": "not found"}})

            def do_POST(self) -> None:
                path = urllib.parse.urlparse(self.path).path.rstrip("/")
                raw_body = self._read_body()
                if not outer._authorized(self.headers):
                    outer._record_unauthorized()
                    self._send_json(401, {"error": {"message": "unauthorized"}})
                    return
                try:
                    payload = json.loads(raw_body.decode("utf-8")) if raw_body else {}
                except (UnicodeDecodeError, json.JSONDecodeError):
                    outer._record_rejected()
                    self._send_json(400, {"error": {"message": "invalid json"}})
                    return

                protocol = protocol_for_path(path)
                if protocol is None:
                    outer._record_rejected()
                    self._send_json(404, {"error": {"message": "unsupported endpoint"}})
                    return

                held = outer._consume_hold_gate(payload)
                if held is not None:
                    gate, abort_held = held
                    gate.wait(timeout=30.0)
                    if abort_held:
                        try:
                            self._send_json(503, {"error": {"message": "interrupted"}})
                        except OSError:
                            pass
                        return

                decision, turn, emit_tool = outer._match_turn(payload)
                if decision == "rejected":
                    self._send_json(400, {"error": {"message": "unmatched turn"}})
                    return
                if decision == "duplicate":
                    self._send_json(409, {"error": {"message": "turn already answered"}})
                    return

                assert turn is not None
                stream = bool(payload.get("stream", False))
                model_name = str(payload.get("model") or outer.model_id)
                if stream:
                    events = build_sse_events(protocol, model_name, turn, emit_tool)
                    self._send_sse(events)
                else:
                    body = build_json_response(protocol, model_name, turn, emit_tool)
                    self._send_json(200, body)

            def _read_body(self) -> bytes:
                transfer_encoding = (self.headers.get("Transfer-Encoding") or "").lower()
                if "chunked" in transfer_encoding:
                    chunks: list[bytes] = []
                    while True:
                        size_line = self.rfile.readline()
                        if not size_line:
                            break
                        size_token = size_line.split(b";", 1)[0].strip()
                        if not size_token:
                            continue
                        chunk_size = int(size_token, 16)
                        if chunk_size == 0:
                            # Consume trailing headers/CRLF.
                            while True:
                                trailer = self.rfile.readline()
                                if not trailer or trailer in (b"\r\n", b"\n"):
                                    break
                            break
                        chunks.append(self.rfile.read(chunk_size))
                        self.rfile.readline()
                    return b"".join(chunks)
                length = int(self.headers.get("Content-Length", "0"))
                return self.rfile.read(length) if length > 0 else b""

            def _send_json(self, status: int, body: dict[str, Any]) -> None:
                encoded = json.dumps(body).encode("utf-8")
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(encoded)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(encoded)

            def _send_sse(self, events: Sequence[str]) -> None:
                encoded = "".join(events).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream; charset=utf-8")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Content-Length", str(len(encoded)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(encoded)
                self.wfile.flush()

            def log_message(self, _format: str, *_args: object) -> None:
                return

        self._server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
        self._server.daemon_threads = True
        self.port = int(self._server.server_address[1])
        self.base_url = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)

    def start(self) -> LoopbackModelServer:
        self._thread.start()
        return self

    def stop(self) -> None:
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(timeout=2.0)

    def add_turn(self, turn: TurnSpec) -> None:
        """Register an additional expected turn without restarting the server."""
        with self._lock:
            self._turns.append(turn)

    def hold_first_request(
        self,
        nonce: str,
        gate: threading.Event,
        *,
        abort_held: bool = True,
    ) -> None:
        """Block the first request matching `nonce` on `gate` until released."""
        with self._lock:
            self._held_seen.discard(nonce)
            self._held_gates[nonce] = (gate, abort_held)

    def held_request_seen(self, nonce: str) -> bool:
        """Return whether the held first request for `nonce` has arrived."""
        with self._lock:
            return nonce in self._held_seen

    def _consume_hold_gate(
        self, payload: dict[str, Any]
    ) -> tuple[threading.Event, bool] | None:
        if _is_auxiliary_request(payload):
            return None
        serialized = json.dumps(payload, sort_keys=True)
        with self._lock:
            for nonce in list(self._held_gates.keys()):
                if nonce in serialized:
                    self._held_seen.add(nonce)
                    return self._held_gates.pop(nonce)
        return None

    def matched_nonce_order(self) -> list[str]:
        """Return matched turn nonces in exact arrival/commit order."""
        with self._lock:
            return list(self._matched_order)

    def request_for(self, nonce: str) -> str:
        """The request that was answered for `nonce`, or nothing."""
        with self._lock:
            found = dict(zip(self._matched_order, self._matched_payloads))
            return found.get(nonce, "")

    def every_matched_turn_carried(self, *texts: str) -> bool:
        """Whether there were matched turns and each request held all of `texts`."""
        with self._lock:
            return bool(self._matched_payloads) and all(
                text in payload for payload in self._matched_payloads for text in texts
            )

    def metrics(self) -> ModelMetrics:
        with self._lock:
            all_matched = all(t.nonce in self._consumed_nonces for t in self._turns)
            return ModelMetrics(
                matched_requests=self._matched,
                rejected_requests=self._rejected,
                unauthorized_requests=self._unauthorized,
                duplicate_requests=self._duplicate,
                tool_frames_sent=self._tool_frames,
                text_frames_sent=self._text_frames,
                elapsed_seconds=time.monotonic() - self._start,
                all_turns_matched=all_matched,
                auxiliary_rejected_requests=self._auxiliary_rejected,
            )

    def _authorized(self, headers: http.client.HTTPMessage) -> bool:
        x_api_key = headers.get("x-api-key")
        if x_api_key == self.api_key:
            return True
        auth = headers.get("Authorization", "")
        return auth == f"Bearer {self.api_key}"

    def _record_unauthorized(self) -> None:
        with self._lock:
            self._unauthorized += 1

    def _record_rejected(self) -> None:
        with self._lock:
            self._rejected += 1

    def _match_turn(self, payload: dict[str, Any]) -> tuple[str, TurnSpec | None, bool]:
        if _is_auxiliary_request(payload):
            with self._lock:
                self._rejected += 1
                self._auxiliary_rejected += 1
            return "rejected", None, False
        serialized = json.dumps(payload, sort_keys=True)
        with self._lock:
            matched_consumed = False
            for turn in self._turns:
                if turn.nonce not in serialized:
                    continue
                if turn.nonce in self._consumed_nonces:
                    matched_consumed = True
                    continue
                if turn.tool_call is not None and not has_tool_result(
                    payload, turn.tool_call.call_id
                ):
                    if turn.nonce in self._tool_emitted_nonces:
                        self._duplicate += 1
                        return "duplicate", None, False
                    self._tool_emitted_nonces.add(turn.nonce)
                    self._tool_frames += 1
                    return "matched", turn, True
                self._consumed_nonces.add(turn.nonce)
                self._matched_order.append(turn.nonce)
                self._matched_payloads.append(serialized)
                self._matched += 1
                self._text_frames += 1
                return "matched", turn, False
            if matched_consumed:
                self._duplicate += 1
                return "duplicate", None, False
            self._rejected += 1
            return "rejected", None, False

    def __enter__(self) -> LoopbackModelServer:
        return self.start()

    def __exit__(self, *_exc: object) -> None:
        self.stop()


def _is_auxiliary_request(payload: dict[str, Any]) -> bool:
    """Reject background helper prompts (e.g. title/session-summary generation) as unrelated."""
    markers = ("you are a title generator", "generate a brief title")
    any_role_markers = (
        "<tools-used-before-summary>",
        "generate a concise, single-line task title",
    )
    for field in ("input", "messages"):
        items = payload.get(field)
        if not isinstance(items, list):
            continue
        for item in items:
            if not isinstance(item, dict):
                continue
            content = str(item.get("content", "")).lower()
            if any(m in content for m in any_role_markers):
                return True
            if item.get("role") not in ("system", "developer"):
                continue
            if any(m in content for m in markers):
                return True
    instructions = str(payload.get("instructions", "")).lower()
    return any(m in instructions for m in markers)
