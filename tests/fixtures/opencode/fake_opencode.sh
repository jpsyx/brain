#!/usr/bin/env python3
import os
import sys

args = sys.argv[1:]
joined = " ".join(args)
cwd = os.getcwd()
log_path = os.environ.get("OPENCODE_TEST_LOG", "")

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
        line.extend(argument.encode("utf-8", "surrogateescape")[:4096])
    line.extend(b"\n")
    append_log(bytes(line))

if joined == "--version":
    print("1.18.14")
elif joined == "--help":
    print("--agent --prompt --session")
elif joined == "session list --help":
    print("--format json")
elif joined == "debug config --help":
    print("--pure")
elif joined in ("debug config --pure", "debug config"):
    print("{}")
elif joined == "session list --format json":
    print(
        f'[{{"id":"session-1","directory":"{cwd}","unknown":true}},'
        f'{{"id":"session-1","directory":"{cwd}"}},'
        f'{{"id":"child","directory":"{cwd}","parentID":"session-1"}},'
        f'{{"id":"wrong-root","directory":"{cwd}/other"}}]'
    )
elif "--agent brain" in joined:
    stdin_bytes = sys.stdin.buffer.read()
    if log_path:
        out = bytearray(f"launch|{cwd}\n".encode("utf-8", "surrogateescape"))
        for index, argument in enumerate(args):
            if index >= 64:
                out.extend(b"arg|truncated\n")
                break
            out.extend(f"arg|{index}|".encode("utf-8"))
            out.extend(argument.encode("utf-8", "surrogateescape")[:4096])
            out.extend(b"\n")
        for name in (
            "BRAIN_ACTOR_ID",
            "BRAIN_AGENT_KIND",
            "BRAIN_CHANNEL",
            "BRAIN_ROOT",
            "BRAIN_WORKSPACE",
            "BRAIN_WORKSPACE_ID",
            "OPENCODE_CONFIG_CONTENT",
        ):
            if name in os.environ:
                out.extend(f"env|{name}\n".encode("utf-8"))
        out.extend(f"input|{stdin_bytes[:65536].hex()}\n".encode("utf-8"))
        append_log(bytes(out))
else:
    sys.stderr.write(f"unexpected fake OpenCode invocation: {joined}\n")
    sys.exit(64)
