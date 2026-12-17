#!/usr/bin/env python3
# Offline instruction introspection and argv capture; never starts an agent.
import sys

args = sys.argv[1:]
joined = " " + " ".join(args) + " "
if " mcp list --json " in joined:
    print("[]")
elif " debug prompt-input " in joined:
    print('[{"type":"message","role":"developer","content":[{"type":"input_text","text":"Harness fixture"}],"internal_chat_message_metadata_passthrough":{"content_item_kinds":["permissions.instructions"],"content_item_metadata":[{"provenance":{"type":"harness"}}]}}]')
else:
    for arg in args:
        sys.stdout.write(arg + "\0")
