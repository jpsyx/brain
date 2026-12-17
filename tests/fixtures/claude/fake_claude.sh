#!/usr/bin/env python3
import sys

args = sys.argv[1:]
joined = " " + " ".join(args) + " "
if " --version " in joined:
    print("2.1.308 (Claude Code)")
elif " --help " in joined:
    print("--append-system-prompt --append-system-prompt-file --system-prompt-snapshot <on|off>")
else:
    for arg in args:
        sys.stdout.write(arg + "\0")
