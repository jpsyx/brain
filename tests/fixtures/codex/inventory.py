#!/usr/bin/env python3
"""Deterministic local JSON-RPC fixture for `codex app-server` `hooks/list` tests."""

import json
import os
import sys
import time


def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def main():
    mode = os.environ.get("CODEX_INVENTORY_FIXTURE_MODE", "ok")
    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        msg = json.loads(line)
        method = msg.get("method")
        req_id = msg.get("id")
        if method == "initialize":
            if mode == "server_request":
                emit({"id": 99, "method": "workspace/unexpected", "params": {}})
                continue
            if mode == "hang":
                time.sleep(30)
                return
            emit({"method": "notifications/progress", "params": {"step": "boot"}})
            emit({"id": req_id, "result": {"userAgent": "codex-fixture/0.178.0"}})
        elif method == "initialized":
            continue
        elif method == "hooks/list":
            cwds = msg.get("params", {}).get("cwds", [])
            cwd = cwds[0] if cwds else ""
            emit({"method": "notifications/log", "params": {"msg": "scanning"}})
            emit(
                {
                    "id": req_id,
                    "result": {
                        "data": [
                            {
                                "cwd": cwd,
                                "hooks": [
                                    {
                                        "key": f"{cwd}/.codex/hooks.json:session_start:0:0",
                                        "eventName": "sessionStart",
                                        "handlerType": "command",
                                        "command": 'test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_start_hook.py"',
                                        "async": False,
                                        "matcher": None,
                                        "sourcePath": f"{cwd}/.codex/hooks.json",
                                        "source": "project",
                                        "enabled": True,
                                        "currentHash": "sha256:fixturehash1",
                                        "trustStatus": "untrusted",
                                    }
                                ],
                                "warnings": [],
                                "errors": [],
                            }
                        ]
                    },
                }
            )
            return


if __name__ == "__main__":
    main()
