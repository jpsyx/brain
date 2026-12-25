---
id: BR-39
title: Fix the load-sensitive sync_engine agent-restart test
status: backlog
priority: medium
assignee: jpsyx
labels: [bug, tech-debt, test]
estimate: 3
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-08
updated: 2026-12-25
---

# BR-39: Fix the load-sensitive sync_engine agent-restart test

## Description

`never_blocks::quitting_and_reopening_starts_the_agent_at_once` in `tests/sync_engine.rs` failed once during a full `cargo test --release --workspace` run on 2026-12-08, while another agent was compiling on the same machine. It timed out after 30 s waiting for the stub agent to start, and the captured TUI showed the brain panel's agent as "Claude exited". The same test passed three times alone (about 3 s each) and twice with its whole 110-test binary (about 2 minutes each).

Find why the stub agent exits or fails to start under load instead of only being slow, and fix the cause. Per `docs/testing.md`, do not fix it by raising the timeout unless that is genuinely the only option.

## Acceptance criteria

- [ ] The cause of the exit under load is identified and stated in this task.
- [ ] The test passes repeatedly with its binary under artificial CPU load (for example, a parallel `cargo build` in another checkout).
- [ ] No timeout is raised to get there.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.

- `tests/sync_engine.rs` and `tests/sync_engine/`: The test lives in the `never_blocks` group; `support.rs` holds the 30 s `wait_until_or` liveness wait that fired.
- `src/agent/` and `src/tui/`: How the brain panel launches the agent frontend and reports "exited", which the stub agent hit.
- `docs/testing.md`: The rules against spin waits and against fixing flakes with longer timeouts.

### Log

- 2026-12-08 created after the failure while verifying the Pigeon M1 merge (`8f7aaac6`).
- 2026-12-25 probably the same cause as BR-45. While speeding up `sync_engine`, another of its tests timed out the same way, and a stub whose `--version` never answers reproduced that screen exactly. This test's own failure was not reproduced.
- 2026-12-25 with the BR-45 fix, the whole `sync_engine` binary passed 3 of 3 runs at load averages of 88 to 165. Kept open because this test's own failure was never reproduced, so its cause is likely but not proven.
