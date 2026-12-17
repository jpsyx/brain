#!/usr/bin/env python3
# Offline resolved-config output and argv capture; never starts an agent.
import os
import sys

args = sys.argv[1:]
joined = " " + " ".join(args) + " "
if " debug config --pure " in joined:
    content = os.environ.get("OPENCODE_CONFIG_CONTENT", "")
    print(content if content else "{}")
else:
    for arg in args:
        sys.stdout.write(arg + "\0")
