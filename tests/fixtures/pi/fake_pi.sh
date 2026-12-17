#!/usr/bin/env python3
# A stand-in pi for Brain's tests: it answers the three read-only questions the
# compatibility probe asks and records a launch, so no test depends on the
# developer's own pi installation, configuration, or provider credentials.
import os
import sys

args = sys.argv[1:]
joined = " ".join(args)
cwd = os.getcwd()
log_path = os.environ.get("PI_TEST_LOG", "")

def append_log(data: bytes) -> None:
    if log_path:
        with open(log_path, "ab") as handle:
            handle.write(data)

if log_path:
    line = bytearray(cwd.encode("utf-8", "surrogateescape") + b"|")
    for index, argument in enumerate(args):
        if index >= 64:
            line.extend(b" [truncated]")
            break
        if index > 0:
            line.extend(b" ")
        line.extend(argument.encode("utf-8", "surrogateescape")[:20480])
    line.extend(b"\n")
    append_log(bytes(line))

if joined == "--version":
    print("0.85.1")
elif joined == "--help":
    print("--session-id --append-system-prompt --extension --skill --no-skills --no-approve")
elif joined == "--list-models":
    print("provider      model          context  max-out  thinking  images")
    print("fake          fake-model     1M       16.4K    yes       no")
elif "--session-id" in joined:
    stdin_bytes = sys.stdin.buffer.read()
    if log_path:
        out = bytearray(f"launch|{cwd}\n".encode("utf-8", "surrogateescape"))
        for index, argument in enumerate(args):
            if index >= 64:
                out.extend(b"arg|truncated\n")
                break
            out.extend(f"arg|{index}|".encode("utf-8"))
            out.extend(argument.encode("utf-8", "surrogateescape")[:20480])
            out.extend(b"\n")
        for name in (
            "BRAIN_ACTOR_ID",
            "BRAIN_AGENT_KIND",
            "BRAIN_CHANNEL",
            "BRAIN_ROOT",
            "BRAIN_WORKSPACE",
            "BRAIN_WORKSPACE_ID",
        ):
            if name in os.environ:
                out.extend(f"env|{name}\n".encode("utf-8"))
        out.extend(f"input|{stdin_bytes[:65536].hex()}\n".encode("utf-8"))
        append_log(bytes(out))
else:
    sys.stderr.write(f"unexpected fake pi invocation: {joined}\n")
    sys.exit(64)
