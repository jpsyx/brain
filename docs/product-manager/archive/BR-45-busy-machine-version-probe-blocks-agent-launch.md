---
id: BR-45
title: A busy machine makes the version probe refuse to start an installed agent
status: done
priority: none
assignee: jpsyx
labels: [bug]
estimate: 3
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-24
updated: 2026-12-25
---

# BR-45: A busy machine makes the version probe refuse to start an installed agent

## Description

The frontend version and help probe has a 2-second budget. Under heavy load,
`pi --version` took 2.1 seconds, so Brain refused to start Main and said pi was
unavailable and should be installed, although it was installed and working.
Seen during the multi-TUI M2 closeout. The budget predates M2 and applies to
every frontend.

## Acceptance criteria

- [x] A slow but working frontend still starts on a loaded machine.
- [x] A probe timeout says it timed out and offers a retry, instead of telling
      the user to install a frontend that is already there.
- [x] A missing or incompatible frontend still fails in bounded time.

## Notes

### Pointers (as of 2026-12-24)

- `src/agent/command_probe/budget.rs`: `VERSION_HELP_TIMEOUT` and the total
  preparation cap. Read this first.
- `src/agent/`: each adapter turns a probe failure into its "is unavailable"
  message; the timeout case needs its own wording.
- `docs/integrations.md`: the launch and compatibility probe contract to update.

### Log

- 2026-12-24 created.
- 2026-12-25 also makes `sync_engine` tests fail now and then on a busy machine: the 2 s version check fails, the stub agent never starts, and the test times out after 30 s. To reproduce it, use a stub agent whose `--version` hangs. See BR-39.
- 2026-12-25 started on its own branch, `fix/busy-machine-version-probe`. Pablo chose it as the next work.
- 2026-12-25 built on `fix/busy-machine-version-probe` (v0.122.100, not merged yet). Every launch check gets 10 s instead of 2 or 5, and a timeout now says the agent is installed but slow and offers **Retry failed session**.
- 2026-12-25 checked with a stand-in agent that takes 3 s to answer: the old Brain says to install Claude, the new one accepts it. A hung agent fails after 10 s. The full gate passed (6,059 tests, M1 56/56, M2 88/88).
- 2026-12-25 done. Merged to `main` as `c02772f4` (v0.122.100).
