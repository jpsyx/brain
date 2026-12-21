#!/usr/bin/env python3
"""Fixture-only loopback `curl` shim for M1 receiver E2E verification (D22).

Parses `curl --config -` stdin produced by Brain's production provider client
(`src/server/provider.rs`) and maps ONLY the three documented Twilio/Resend
loopback test endpoints to `M1_PROVIDER_BASE_URL`. Never logs raw config or
credentials and never forwards external traffic.
"""
from __future__ import annotations

import base64
import http.client
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

_TWILIO_SMS_RE = re.compile(
    r"^https://api\.twilio\.com(/2010-04-01/Accounts/[A-Za-z0-9_.-]+/Messages\.json)$"
)
_RESEND_SEND_RE = re.compile(r"^https://api\.resend\.com(/emails)$")
_RESEND_RECV_RE = re.compile(
    r"^https://api\.resend\.com(/emails/receiving/[A-Za-z0-9_.-]+(?:/attachments)?)$"
)


def _unescape_curl_value(raw: str) -> str:
    out: list[str] = []
    idx = 0
    length = len(raw)
    while idx < length:
        ch = raw[idx]
        if ch == "\\" and idx + 1 < length:
            nxt = raw[idx + 1]
            if nxt == "n":
                out.append("\n")
            elif nxt == "r":
                out.append("\r")
            elif nxt == "t":
                out.append("\t")
            elif nxt == '"':
                out.append('"')
            elif nxt == "\\":
                out.append("\\")
            else:
                out.append(nxt)
            idx += 2
            continue
        out.append(ch)
        idx += 1
    return "".join(out)


def parse_curl_config(text: str) -> dict[str, object]:
    """Parse curl `--config -` lines emitted by `CurlRequest`."""
    flags: set[str] = set()
    options: dict[str, list[str]] = {}
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            flags.add(line)
            continue
        key, val = line.split("=", 1)
        key = key.strip()
        val = val.strip()
        if len(val) >= 2 and val[0] == '"' and val[-1] == '"':
            val = _unescape_curl_value(val[1:-1])
        options.setdefault(key, []).append(val)
    return {"flags": flags, "options": options}


def map_provider_url(url: str, method: str, base_url: str) -> str | None:
    """Map an allowlisted Twilio/Resend URL to the loopback simulator, else None."""
    if not (base_url.startswith("http://127.0.0.1:") or base_url.startswith("http://localhost:")):
        return None
    base = base_url.rstrip("/")
    upper = method.upper()
    m = _TWILIO_SMS_RE.match(url)
    if m and upper == "POST":
        return f"{base}{m.group(1)}"
    m = _RESEND_SEND_RE.match(url)
    if m and upper == "POST":
        return f"{base}{m.group(1)}"
    m = _RESEND_RECV_RE.match(url)
    if m and upper == "GET":
        return f"{base}{m.group(1)}"
    return None


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if "--config" not in args and not any(a.startswith("--config=") for a in args):
        sys.stderr.write("curl_shim: only --config - is supported\n")
        return 22
    base_url = os.environ.get("M1_PROVIDER_BASE_URL", "").strip()
    if not base_url:
        sys.stderr.write("curl_shim: M1_PROVIDER_BASE_URL is not set\n")
        return 22

    parsed = parse_curl_config(sys.stdin.read())
    flags: set[str] = parsed["flags"]  # type: ignore[assignment]
    options: dict[str, list[str]] = parsed["options"]  # type: ignore[assignment]

    urls = options.get("url", [])
    if not urls:
        sys.stderr.write("curl_shim: missing url\n")
        return 22
    method = (options.get("request") or ["GET"])[-1].upper()
    target_url = map_provider_url(urls[-1], method, base_url)
    if target_url is None:
        sys.stderr.write("curl_shim: blocked unexpected provider request\n")
        return 22

    headers: dict[str, str] = {}
    for hdr in options.get("header", []):
        if ":" in hdr:
            name, value = hdr.split(":", 1)
            headers[name.strip()] = value.strip()

    users = options.get("user", [])
    if users:
        encoded = base64.b64encode(users[-1].encode("utf-8")).decode("ascii")
        headers["Authorization"] = f"Basic {encoded}"

    body_bytes: bytes | None = None
    urlenc = options.get("data-urlencode", [])
    raw_data = options.get("data", [])
    if urlenc:
        pairs: list[tuple[str, str]] = []
        for item in urlenc:
            if "=" in item:
                k, v = item.split("=", 1)
                pairs.append((k, v))
            else:
                pairs.append((item, ""))
        body_bytes = urllib.parse.urlencode(pairs).encode("utf-8")
        headers.setdefault("Content-Type", "application/x-www-form-urlencoded")
    elif raw_data:
        body_bytes = "&".join(raw_data).encode("utf-8")

    timeout = 10.0
    if options.get("max-time"):
        try:
            timeout = max(1.0, min(30.0, float(options["max-time"][-1])))
        except ValueError:
            timeout = 10.0

    req = urllib.request.Request(target_url, data=body_bytes, headers=headers, method=method)
    status_code = 0
    resp_body = b""
    def _emit_zero_status() -> None:
        write_outs = options.get("write-out", [])
        if write_outs:
            sys.stdout.buffer.write(
                write_outs[-1].replace("%{http_code}", "000").encode("utf-8")
            )
            sys.stdout.buffer.flush()

    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            status_code = int(resp.status)
            resp_body = resp.read()
    except urllib.error.HTTPError as err:
        status_code = int(err.code)
        resp_body = err.read()
        err.close()
    except (http.client.HTTPException, ConnectionResetError, BrokenPipeError):
        sys.stderr.write("curl_shim: provider dropped connection after request\n")
        _emit_zero_status()
        return 52
    except TimeoutError:
        sys.stderr.write("curl_shim: provider request timed out\n")
        _emit_zero_status()
        return 28
    except urllib.error.URLError as err:
        if isinstance(
            err.reason,
            (http.client.HTTPException, ConnectionResetError, BrokenPipeError),
        ):
            sys.stderr.write("curl_shim: provider dropped connection after request\n")
            _emit_zero_status()
            return 52
        if isinstance(err.reason, TimeoutError):
            sys.stderr.write("curl_shim: provider request timed out\n")
            _emit_zero_status()
            return 28
        sys.stderr.write("curl_shim: loopback provider connection failed\n")
        _emit_zero_status()
        return 7
    except OSError:
        sys.stderr.write("curl_shim: loopback provider connection failed\n")
        _emit_zero_status()
        return 7

    if "fail" in flags and status_code >= 400:
        sys.stderr.write(f"curl_shim: HTTP {status_code}\n")
        return 22

    sys.stdout.buffer.write(resp_body)
    write_outs = options.get("write-out", [])
    if write_outs:
        rendered = write_outs[-1].replace("%{http_code}", f"{status_code:03d}")
        sys.stdout.buffer.write(rendered.encode("utf-8"))
    sys.stdout.buffer.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
