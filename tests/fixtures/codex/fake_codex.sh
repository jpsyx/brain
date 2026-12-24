#!/bin/sh
# Offline instruction introspection, bounded app-server hooks/list, and argv capture; never starts an agent.
case " $* " in
  *" --version "*) printf '%s\n' 'codex-cli 0.178.0' ;;
  *" mcp list --json "*) printf '%s\n' '[]' ;;
  *" debug prompt-input "*)
    printf '%s\n' '[{"type":"message","role":"developer","content":[{"type":"input_text","text":"Harness fixture"}],"internal_chat_message_metadata_passthrough":{"content_item_kinds":["permissions.instructions"],"content_item_metadata":[{"provenance":{"type":"harness"}}]}}]'
    ;;
  *" app-server "*)
    trusted="untrusted"
    case " $* " in
      *"hooks.state="*) trusted="trusted" ;;
    esac
    exec python3 -B -c '
import json, os, sys
trust_status = sys.argv[1]
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        sys.stdout.write(json.dumps({"id": req_id, "result": {"serverInfo": {"name": "fake-codex"}}}) + "\n")
        sys.stdout.flush()
    elif method == "hooks/list":
        cwds = msg.get("params", {}).get("cwds", [])
        cwd = cwds[0] if cwds else os.getcwd()
        src = os.path.join(cwd, ".codex", "hooks.json")
        events = [
            ("k-start", "sessionStart", "test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/agent_session_start_hook.py\"", "h-start"),
            ("k-stop", "stop", "test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/agent_session_stop_hook.py\"", "h-stop"),
            ("k-ups", "userPromptSubmit", "test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/receiver_observation_bridge.py\"", "h-ups"),
            ("k-ptu", "postToolUse", "test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/receiver_observation_bridge.py\"", "h-ptu"),
        ]
        hooks = [{
            "key": k,
            "eventName": ev,
            "handlerType": "command",
            "command": cmd,
            "async": False,
            "matcher": None,
            "sourcePath": src,
            "source": "project",
            "enabled": True,
            "currentHash": h,
            "trustStatus": trust_status,
        } for k, ev, cmd, h in events]
        sys.stdout.write(json.dumps({"id": req_id, "result": {"data": [{"cwd": cwd, "hooks": hooks, "warnings": [], "errors": []}]}}) + "\n")
        sys.stdout.flush()
' "$trusted"
    ;;
  *) printf '%s\0' "$@" ;;
esac
