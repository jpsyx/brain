"""Disposable loopback npm registry for M1 cold/warm startup controls."""
from __future__ import annotations

import http.server
import json
import threading
import time
import urllib.parse
from dataclasses import dataclass

_PLUGIN_MARKERS = ("@opencode-ai/plugin", "@opencode-ai%2fplugin", "@opencode-ai%2Fplugin")


@dataclass(frozen=True)
class RegistryMetrics:
    """Content-free counters and paths observed by the disposable registry."""

    total_requests: int
    plugin_package_requests: int
    requested_paths: tuple[str, ...]
    elapsed_seconds: float


class LoopbackNpmRegistry:
    """Loopback HTTP server simulating fast-404 or hanging npm package fetches."""

    def __init__(self, *, mode: str = "fast_404", hang_seconds: float = 30.0) -> None:
        if mode not in ("fast_404", "hang"):
            raise ValueError(f"unsupported registry mode: {mode!r}")
        self.mode = mode
        self.hang_seconds = hang_seconds
        self._start = time.monotonic()
        self._lock = threading.Lock()
        self._stop_event = threading.Event()
        self._paths: list[str] = []
        self._plugin_requests = 0

        outer = self

        class _Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self) -> None:
                self._handle()

            def do_HEAD(self) -> None:
                self._handle(head_only=True)

            def _handle(self, *, head_only: bool = False) -> None:
                raw_path = urllib.parse.urlparse(self.path).path
                outer._record(raw_path)
                if outer.mode == "hang":
                    outer._stop_event.wait(timeout=outer.hang_seconds)
                    try:
                        self.send_response(504)
                        self.send_header("Content-Length", "0")
                        self.send_header("Connection", "close")
                        self.end_headers()
                    except OSError:
                        pass
                    return
                body = json.dumps({"error": "Not found"}).encode("utf-8")
                self.send_response(404)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                if not head_only:
                    self.wfile.write(body)

            def log_message(self, _format: str, *_args: object) -> None:
                return

        self._server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
        self._server.daemon_threads = True
        self.port = int(self._server.server_address[1])
        self.base_url = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)

    def _record(self, path: str) -> None:
        lower = path.lower()
        is_plugin = any(marker.lower() in lower for marker in _PLUGIN_MARKERS)
        with self._lock:
            self._paths.append(path)
            if is_plugin:
                self._plugin_requests += 1

    def start(self) -> LoopbackNpmRegistry:
        self._thread.start()
        return self

    def stop(self) -> None:
        self._stop_event.set()
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(timeout=2.0)

    def metrics(self) -> RegistryMetrics:
        with self._lock:
            return RegistryMetrics(
                total_requests=len(self._paths),
                plugin_package_requests=self._plugin_requests,
                requested_paths=tuple(self._paths),
                elapsed_seconds=time.monotonic() - self._start,
            )

    def __enter__(self) -> LoopbackNpmRegistry:
        return self.start()

    def __exit__(self, *_exc: object) -> None:
        self.stop()
