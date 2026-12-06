---
id: BR-31
title: Retire the legacy sync engine (sync engine M8 Part B)
status: backlog
priority: medium
assignee: jpsyx
labels: [sync, tech-debt]
estimate: 8
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-06
updated: 2026-12-06
---

# BR-31: Retire the legacy sync engine (sync engine M8 Part B)

## Description

Both Macs moved to the new sync engine on 2026-12-06 (M8 Part A). The old
`rclone bisync` engine still ships in Brain as the rollback path. Once the
owner says the clean period is over, delete it and everything that existed
only to serve it, then add the command that deletes the legacy files from the
B2 buckets.

Do not start until the owner says the clean period is over: several days of
normal use on both Macs with no unexplained conflicts, no paths under
"Not syncing", and a clean `brain sync repair -w <workspace>` (runbook
section 8).

Three units, per the M8 plan:

- **M8.2:** list what only served the legacy engine, in the progress file, before deleting anything.
- **M8.3:** delete the legacy engine. That covers the bisync transport, the workspace sync lock, the receiver sync gate, legacy branches in the TUI and skills, `Protocol::Legacy`, and the tests and guards that pin legacy shapes. No behaviour of a new-engine workspace may change.
- **M8.4:** add `brain sync retire-legacy-remote -w <workspace> [--yes]`. It deletes the legacy files from the bucket and keeps `brain-sync-v2/` and `.config/`. It refuses unless a repair passed within 24 hours, and it states that afterwards no Mac can roll back to the legacy engine.

## Acceptance criteria

- [ ] The owner has confirmed that the clean period is over.
- [ ] `cargo test --release --workspace` and `cargo clippy --release --workspace --all-targets -- -D warnings` pass.
- [ ] `grep -rn "bisync" src/` finds nothing.
- [ ] Milestone review done, with one fix round.
- [ ] Progress file entry completed.
- [ ] Merge and push only on the owner's explicit request. Running `retire-legacy-remote` against the real buckets is the owner's own action.

## Notes

### Pointers (as of 2026-12-06)

- `docs/superpowers/plans/2026-11-18-sync-engine-m8-cutover.md`, Part B: the unit-by-unit plan, the expected keep/delete lists, the tests and the gate. Start here.
- `docs/superpowers/plans/2026-11-18-sync-engine-progress.md`: read its "Status and what is next" section and the M8 Part A entry first. The Backlog lists open items that touch the legacy paths.
- `src/sync/` (everything except `v2/`): the legacy engine. Keep `config`, `remote`, `identity/`, `setup/`, `csv_merge/` and parts of `counters`/`skill_outputs`/`conflicts` that v2 still uses, as the plan's "Kept" table says.
- `src/startup_migration/sync_engine.rs`: keep `down` while legacy files remain in the bucket. It only becomes removable after `retire-legacy-remote` has run.
- `tests/sync_never_blocks.rs`: the guard whose allow-list empties and whose scan tightens in M8.3.
- `docs/sync-engine-cutover.md` section 8 and `docs/sync-engine.md`: update both alongside the removal (docs contract in AGENTS.md).
- Work in a new worktree: `wt new refactor/retire-legacy-sync`.

### Log

- 2026-12-06 created after M8 Part A (cut-over) finished on both Macs.
