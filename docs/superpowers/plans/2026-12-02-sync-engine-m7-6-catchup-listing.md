# Sync Engine M7.6 Catch-up Listing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task, with the overrides in section 2 of [the sync engine plan](2026-11-18-sync-engine.md). Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close backlog items B9 to B12: after first contact nothing in discover holds downloads, polls or other Macs' changes behind a lagging stream, a catch-up's memory is bounded, and `brain sync repair` no longer lists a stream's log with a direct call.

**Architecture:** A lagging stream is handed from the discover cycle to an in-memory **catch-up** beside it (`discover/catch_up.rs`). The catch-up lists the stream's log in `Slot::Listing`, keeps at most `CATCH_UP_WINDOW` names in a bounded **window**, and later cycles apply its segments in **slices** of `CATCH_UP_SLICE`. Repair lists each stream's log through the same listing job and reads it through a `Coverage` collector. Genesis, catch-ups and repair share `Slot::Listing` in first-come **turns**. No ledger schema, wire format, remote layout or public type changes.

**Tech Stack:** Rust 2024, `crates/brain-sync` (engine crate), `MemoryRemote` test remote, `testing::Rng` for seeded property tests.

**Spec:** [M7.6 catch-up listing design](../specs/2026-12-02-sync-engine-m7-6-catchup-listing-design.md), approved by the owner with **Q1 yes** (a pass, and so `brain sync` and the runner's pass, waits for a catch-up, like a large download) and **Q2 yes** (after first contact large downloads may run during a catch-up; nothing is held).

**Order (spec, triage):** unit 1 is B12 with B9 (Tasks 1 to 4), unit 2 is B10 (Tasks 5 and 6), unit 3 is B11 (Tasks 7 to 11). Task 12 verifies the whole spec. Run them in this order; each task assumes the previous ones landed.

---

## 1. Rules for every task

Read these once. Each task refers back to them instead of repeating them.

| Rule | What it means here |
| --- | --- |
| Red/green TDD (AGENTS.md "iron law") | Write the task's failing test(s) first, run them, and see the stated failure before writing production code. For a brand new type the red is a compile error naming the missing item. Refactor tasks (1, 7) add no behavior and no test: the existing suites are their guard. |
| What is binding | As in section 1 of the sync engine plan: contracts, rules, tests and the code shown for types, signatures and the small pure collectors. Pump bodies are the implementer's, derived from the numbered rules. If a contract cannot be met as written, change the contract text in the same commit and say so in the commit message. |
| No elapsed time | No test asserts on wall-clock time. Every wait is `support::replica::wait_until` or a loop bounded by `LIVENESS` (30 s) or more. A red test that waits on a condition fails with `condition not met in 30s`; that is expected. |
| One cargo at a time | Never run two cargo commands (build, test, clippy, `cargo metadata`) at once in this worktree. |
| File budget | About 400 lines of production code per `.rs` file (inline `#[cfg(test)]` does not count). Tasks 1 and 7 split the four files that are at or past it before code is added. |
| Docs contract | Each task names its docs. `docs/sync-engine.md` is the engine document (design 8, rule 10); unit 3 also touches the `brain sync repair` row of the AGENTS.md docs table (`docs/features.md`, `docs/integrations.md`; `docs/architecture.md` and `docs/data-model.md` need no change, confirmed in Task 12). Contract text in [the sync engine plan](2026-11-18-sync-engine.md) sections 4, 5.7 and 5.8 changes in the commit that changes the behavior (spec 2.5). |
| Writing | No em dashes in code, comments or docs. Before each commit run `git diff --cached -U0 \| grep '^+' \| grep -c $'\xe2\x80\x94'` (the em dash's UTF-8 bytes) and expect `0`. |
| Version | Every commit bumps the patch `version` in the root `Cargo.toml` by one (0.112.48 at plan time, so Task 1 makes 0.112.49 if nothing else landed first), then runs `cargo metadata --format-version 1 > /dev/null` so `Cargo.lock` follows. `crates/brain-sync/Cargo.toml` keeps `0.0.0`. |
| Commits | One commit per task, subject `fix(sync): ...` or `refactor(sync): ...` (Task 12 is docs only: `docs(sync): ...`), body naming the backlog item and any contract change, ending with the line `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`. No push, merge or pull request. No session or chat links. |
| Gate per task | The task's focused tests, then `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`, one after another. |

Commit template (replace the subject and body):

```bash
git add <the task's files> Cargo.toml Cargo.lock
git commit -F - <<'EOF'
fix(sync): <subject>

<body: backlog item, what changed, contract text changed>

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>
EOF
```

## 2. File structure

| File | Task | Responsibility after this plan |
| --- | --- | --- |
| `crates/brain-sync/src/discover/mod.rs` | 1, 2, 3, 4 | `Discoverer` (cycle plus catch-ups), `Cycle`, `Found`; `start`, `pump`, `busy`, `catching_up`, `holds_downloads` |
| `crates/brain-sync/src/discover/stream.rs` (new) | 1, 3, 4 | `StreamWork`, `Phase`, `Then`, `Fetch`: one stream's work inside a cycle |
| `crates/brain-sync/src/discover/apply.rs` (new) | 1 | Reading a fetched segment and inserting it with its cursor; local file names |
| `crates/brain-sync/src/discover/catch_up.rs` (new, replaces `listing.rs`) | 3, 4, 6, 11 | `CatchUp`, the catch-up pump, the hand-over, `CATCH_UP_SLICE` |
| `crates/brain-sync/src/discover/cover.rs` | 5, 6 | `cover`, `walk`, `Window`, `Pick`, `CATCH_UP_WINDOW` (`Gap` removed in Task 6) |
| `crates/brain-sync/src/engine/mod.rs` | 1, 3, 4 | `Engine::step`: cycles a ready catch-up starts, remote work and settling with catch-ups |
| `crates/brain-sync/src/engine/open.rs` (new) | 1 | `Engine::open` |
| `crates/brain-sync/src/engine/drive.rs` | 4 | `discover()`: starts a cycle, unparks only for a requested one |
| `crates/brain-sync/src/testing/mod.rs` | 4, 6 | `Hooks::catch_up_slice`, `Hooks::catch_up_window` |
| `crates/brain-sync/src/transfer/mod.rs` (moved from `transfer.rs`) | 7, 8 | Slots, jobs, polls, stops, generation |
| `crates/brain-sync/src/transfer/retry.rs` (new) | 7 | Per-object retry delays |
| `crates/brain-sync/src/transfer/pace.rs` (new) | 7 | Poll intervals |
| `crates/brain-sync/src/transfer/turns.rs` (new) | 8 | First-come turns for a shared slot |
| `crates/brain-sync/src/repair/mod.rs` (moved from `repair.rs`) | 7, 10 | `Repair`, `Stage`, `RepairReport`, `pump` |
| `crates/brain-sync/src/repair/streams.rs` (new) | 7, 10 | Listing `heads/`; each stream's log check (the `Log` stage from Task 10) |
| `crates/brain-sync/src/repair/own_head.rs` (new) | 7 | This stream's head check |
| `crates/brain-sync/src/repair/objects.rs` (new) | 7 | The object check and re-uploads |
| `crates/brain-sync/src/repair/coverage.rs` (new) | 9, 10 | `Coverage`: covered ranges merged as names arrive |
| `crates/brain-sync/src/genesis/mod.rs` | 11 | The legacy listing takes its turn |
| `crates/brain-sync/tests/catch_up.rs` | 2, 3, 4, 6, 11 | Catch-up integration tests |
| `crates/brain-sync/tests/repair.rs` | 10 | Repair listing tests |
| `crates/brain-sync/tests/support/recording.rs` | 6 | Records listing prefixes too |

## 3. Deviations from the spec (all small, all recorded here so the reviewer can check them)

| # | Spec says | This plan does | Why |
| --- | --- | --- | --- |
| D1 | `docs/decisions.md`: "add one row" | One new section, "Discover holds nothing back after first contact", whose rows land with the commit that makes each true (Tasks 2, 3, 4, 6, 11) | Decisions are sections of `Choice \| Why` rows; each commit's docs stay true |
| D2 | `genesis_catch_up_and_repair_take_the_slot_in_turn`: labels show genesis, then the catch-up, then repair | Repair queues before the catch-up, and the test expects genesis, then repair, then the catch-up | With the catch-up queued first, the step's pump order (discover before repair) gives that order with or without turns, so the test could not fail first |
| D3 | `Transfers::queue/turn/leave` | Adds one rule: a waiter that did not ask during a whole step leaves at the next `begin_step`; `start` leaves the queue itself | Without it a waiter whose pump stops running (genesis when publish is not asked, repair waiting for a reconcile) would block the slot forever |
| D4 | (silent) | A catch-up that is not listing and whose stream is no longer under `heads/` is dropped at a cycle's start | Otherwise it never joins a cycle and the pass never settles; a listing one is kept until its job ends so the slot is always harvested |
| D5 | `a_long_log_is_listed_keeping_only_the_names_past_the_cursor`: "updated" to capacity 8 | Keeps its two 9,900 and 100 segment phases at the default window and adds a third phase with window 8 over 80 more segments | Keeps the 10,000-name streaming check while adding the window check |
| D6 | `a_catch_up_is_applied_in_slices`: "a catch-up of 10 segments" | 70 segments (`far_ahead`) with slice 2 | A catch-up exists only when a reader is more than 64 segments behind |
| D7 | Parked-blob rule has no test | Adds `a_catch_up_cycle_leaves_parked_blobs_parked` (Task 4) and `a_catch_up_whose_head_is_gone_is_dropped` (Task 3) | Iron law: no production rule without a failing test |
| D8 | `Found::ready` makes `Engine::step` set `want_discover` | No flag: a cycle starts whenever no cycle runs and a catch-up is ready (`Discoverer::has_ready()`), unless such a start found `heads/` failing and its retry delay has not passed; only a requested cycle (`want_discover`) unparks. Adds the test `a_ready_catch_up_waits_after_a_failed_heads_listing` | A remembered flag is lost when the cycle that would have used it fails, and the ready catch-up would then wait for a poll the failure backed off (up to 300 s); the delay keeps a failing `heads/` from being listed on every step |
| D10 | (silent) | A stream whose slice ends `Failed` or `Unreadable` drops its catch-up at the cycle's end (Task 4) | Its later segments no longer follow the durable cursor; the unconsumed head hands the stream over again from that cursor |
| D9 | Repair reads `(first, last)` with its own parser | `Coverage` uses `publish::segment::span`; repair's `segment_range` goes, and today's `gaps` becomes the test reference | One parser for segment names; names are always written by `layout::segment`. `span` is stricter than the old `segment_range`: it needs 16-character decimal `first` and `last`, a 16-character hash, the `.jsonl` suffix and 1 <= first <= last, so a malformed name is now reported as a gap rather than counted as coverage |

---

### Task 1: Split `discover/mod.rs` and `engine/mod.rs` along their seams

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** prepares B9 (spec 8: "files stay under the 400-line production budget"). No behavior change.

**Files:**
- Create: `crates/brain-sync/src/discover/stream.rs`, `crates/brain-sync/src/discover/apply.rs`, `crates/brain-sync/src/engine/open.rs`
- Modify: `crates/brain-sync/src/discover/mod.rs` (399 lines), `crates/brain-sync/src/discover/listing.rs` (imports only), `crates/brain-sync/src/engine/mod.rs` (401 lines)
- Docs: `docs/superpowers/plans/2026-11-18-sync-engine.md` section 4 (file map)

- [ ] **Step 1: Run the guard suite on the untouched tree**

Run: `cargo test -p brain-sync`
Expected: PASS. Record the count of passed tests; it must be the same after the move.

- [ ] **Step 2: Move one stream's work to `discover/stream.rs`**

Move verbatim from `discover/mod.rs`: `struct StreamWork` (lines 62-68), `enum Phase` and `impl Phase` (70-117), `struct Fetch` (119-124), and `impl StreamWork` (260-345). Make the types and their fields `pub(super)`, and each method `pub(super)` where `mod.rs` or `listing.rs` calls it. `listing.rs` imports `super::stream::{Phase, StreamWork}` instead of `super::{Phase, StreamWork}`.

- [ ] **Step 3: Move segment application to `discover/apply.rs`**

Move verbatim: `apply`, `insert_file`, `stream_of`, `head_file`, `segment_file` (lines 347-399), as `pub(super)` functions. `mod.rs` declares `mod apply; mod stream;` beside `mod cover; mod listing;` and keeps only the module documentation, `Discoverer`, `Cycle`, `Found` and `impl Discoverer`.

- [ ] **Step 4: Move `Engine::open` to `engine/open.rs`**

Move `impl Engine { pub fn open(...) }` (lines 103-174) into `engine/open.rs` as its own `impl Engine` block with the imports it needs; `engine/mod.rs` declares `mod open;`. Leave `ledger`, `remote_counts`, `hint`, `pending`, `shutdown`, `set_test_hooks`, `request_repair`, `on_applied`, `on_settled` and `step` in `mod.rs`.

- [ ] **Step 5: Run the guard suite again**

Run: `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`
Expected: PASS with the same count as Step 1; clippy clean. `wc -l` shows `discover/mod.rs` under 230 and `engine/mod.rs` under 340.

- [ ] **Step 6: Update the file map**

In section 4 of `docs/superpowers/plans/2026-11-18-sync-engine.md`, under `discover/`, add after the `mod.rs` line:

```text
      stream.rs            one stream's work in a cycle: head, segments (M7.6 split)
      apply.rs             a fetched segment inserted with its cursor (M7.6 split)
```

- [ ] **Step 7: Bump the version and commit**

Bump and run `cargo metadata --format-version 1 > /dev/null` (section 1). Commit with subject `refactor(sync): split the discover and engine modules along their seams`, body "Prepares M7.6 B9. Moves code without changing it: discover/stream.rs, discover/apply.rs, engine/open.rs."

**Risk:** low. A pure move can still drop or reorder a line; the unchanged test count and a diff review with `git diff --stat -M` (renames detected) catch it.

---

### Task 2: After first contact, no discover cycle holds a download (B12)

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B12, spec 2.2 and the owner's Q2 answer (nothing held after contact).

**Files:**
- Modify: `crates/brain-sync/src/discover/mod.rs` (`holds_downloads`, `#[derive(Default)]` on `Cycle`, a new `#[cfg(test)] mod tests`)
- Test: `crates/brain-sync/tests/catch_up.rs`
- Docs: `docs/sync-engine.md` (Materialize row, step 2), `docs/decisions.md` (new section), `docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8 ("A failed discover" paragraph)

- [ ] **Step 1: Write the failing unit test**

Add `#[derive(Default)]` to `struct Cycle` (needed by the test only), then append to `discover/mod.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::stream::{Phase, StreamWork};
    use super::*;

    /// A cycle about to fetch one stream's head.
    fn fetching_cycle() -> Cycle {
        Cycle {
            streams: vec![StreamWork {
                stream: StreamId(uuid::Uuid::from_u128(1)),
                seen: (0, 0),
                phase: Phase::Head,
            }],
            ..Cycle::default()
        }
    }

    #[test]
    fn holds_downloads_only_before_contact() {
        let idle = Discoverer::default();
        let cycling = Discoverer {
            cycle: Some(fetching_cycle()),
        };
        assert!(!idle.holds_downloads(false) && !idle.holds_downloads(true));
        assert!(
            cycling.holds_downloads(false),
            "before contact a cycle holds downloads"
        );
        assert!(
            !cycling.holds_downloads(true),
            "after contact no discover state does"
        );
    }
}
```

- [ ] **Step 2: Write the failing integration test**

Append to `crates/brain-sync/tests/catch_up.rs`:

```rust
#[test]
fn downloads_go_on_while_a_cycle_fetches_after_contact() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let _a = published(&remote, "hw-a", "x.md");
    let mut c = published(&remote, "hw-c", "c.md");
    let c_stream = c.engine.ledger().stream();

    // One cycle discovers x.md and c.md; nothing downloads them yet.
    let discover_only = Work {
        materialize: false,
        ..Work::all()
    };
    let mut work = discover_only;
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..discover_only
        };
        report.checked
    });
    assert_eq!(b.read("x.md"), None);

    // The next cycle waits on c's new segment while x.md and c.md install.
    c.write("d.md", "d.md\n", T0);
    c.sync();
    let held = format!("logs/{c_stream}/");
    remote.hold(&held);
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        b.read("x.md").is_some() && b.read("c.md").is_some()
    });
    assert_eq!(b.read("d.md"), None, "c's new segment is still held");
    assert_eq!(cursor(&b, c_stream), 1);

    remote.release(&held);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(b.tree(), c.tree());
}
```

- [ ] **Step 3: Run both and see them fail**

Run: `cargo test -p brain-sync --lib discover::tests`
Expected: FAIL, `after contact no discover state does`.
Run: `cargo test -p brain-sync --test catch_up downloads_go_on_while_a_cycle_fetches_after_contact`
Expected: FAIL, `condition not met in 30s` (today a cycle fetching c's held segment holds every download).

- [ ] **Step 4: Implement**

Replace the body and doc comment of `Discoverer::holds_downloads`:

```rust
    /// Downloads wait for discover only before first contact (`contacted`
    /// false), when nothing installs until the first cycle completes and a
    /// joining Mac must never download a superseded version (design 4.5).
    /// After it no discover state holds them (M7.6 B12).
    pub fn holds_downloads(&self, contacted: bool) -> bool {
        !contacted && self.cycle.is_some()
    }
```

Remove `Phase::fetching` if it has no other caller left (it still has one in `pump`: keep it then). Update the comment at `engine/mod.rs` before the call (`// Lazy fetch: ...`) to say "before first contact a running cycle may supersede a winner".

- [ ] **Step 5: Run the focused tests, then the gate**

Run: `cargo test -p brain-sync --lib discover::tests`, then `cargo test -p brain-sync --test catch_up`, then `cargo test -p brain-sync --test deferred` (guards `a_new_replica_downloads_only_current_winners`, the before-contact rule), then `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: all PASS, clippy clean.

- [ ] **Step 6: Docs**

`docs/sync-engine.md`, Materialize row, step 2: replace the text from "2. A blob that is not staged is fetched lazily:" up to and including "...a version the listed stream later supersedes." with:

> 2. A blob that is not staged is fetched lazily, only for a winner that must be written. Before first contact no download starts while a discover cycle runs, since the cycle may supersede the winner, so a joining replica never downloads a superseded version. After first contact nothing in discover holds a download (M7.6 B12; before, a cycle that fetched a head or a segment held every download for its whole length). Within one step discover still runs before resolve and materialize, so a segment inserted in that step is resolved before any download starts; a version a later segment supersedes may already be downloading or installed, which costs bandwidth and an extra install, never correctness: winners are decided by observation, and an edit made on top of the intermediate install is resolved newest-wins with the loser restorable, like an edit made between two polls.

Keep the rest of step 2 ("A small blob goes in a `start_get_objects` batch ...") unchanged.

`docs/superpowers/plans/2026-11-18-sync-engine.md`, 5.8, paragraph "**A failed discover (M5.2).**": replace the sentence "After first contact a cycle that only waits for a log listing does not hold downloads back." with "M7.6 B12: after first contact no discover state holds downloads back; before it, a running cycle does."

`docs/decisions.md`: append at the end of the file:

```markdown
## Discover holds nothing back after first contact

A Mac that fell behind used to hold its own work behind discover: a cycle that
fetched heads or segments held every blob download, and a stream's log
listing held its cycle open (M7.6, backlog B9 to B12).

| Choice | Why |
| --- | --- |
| After first contact no discover state holds a blob download; before it, every cycle does | Before contact nothing installs, and a joining Mac must never download a superseded version (design 4.5). After it, holding downloads made a long cycle stall every file for its whole length. Discover still runs before materialize in each step, so what a step inserts is resolved before anything downloads; a version a later segment supersedes can cost one extra download and install, never a wrong result, because winners are decided by observation. |

Consequence: after first contact files keep installing while discover works,
and a Mac back from a long absence may download a version that a later
segment of the same pass supersedes.
```

- [ ] **Step 7: Bump the version and commit**

Subject: `fix(sync): let downloads run while a discover cycle fetches after first contact`. Body: "M7.6 B12 (owner answer Q2: nothing held after contact). Contract 5.8 'A failed discover' sentence on downloads changed."

**Risk:** a version a later segment supersedes may be downloaded and installed first after contact (accepted, Q2). The real risk is regressing the before-contact rule; `a_new_replica_downloads_only_current_winners` and the unit truth table guard it.

---

### Task 3: A lagging stream is caught up beside the cycle (B9)

help-me-pick: implement L4 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Backlog:** B9, spec 2.1 (without slices; Task 4 adds them) and the owner's Q1 answer (a catch-up keeps the pass unsettled).

**Files:**
- Create: `crates/brain-sync/src/discover/catch_up.rs`
- Delete: `crates/brain-sync/src/discover/listing.rs` (`git rm`)
- Modify: `crates/brain-sync/src/discover/mod.rs`, `crates/brain-sync/src/discover/stream.rs`, `crates/brain-sync/src/engine/mod.rs`, `crates/brain-sync/src/engine/drive.rs` (the `heads/` retry key of rule 8)
- Test: `crates/brain-sync/src/discover/mod.rs` (unit), `crates/brain-sync/tests/catch_up.rs`
- Docs: `docs/sync-engine.md` (Discover row, Transfers slot table, "A failed discover", "Checked", "Settled"), `docs/decisions.md`, `docs/superpowers/plans/2026-11-18-sync-engine.md` (section 4, 5.7 row, 5.8 F1 paragraph)

**Contract (binding):**

```rust
// discover/catch_up.rs (replaces listing.rs)
pub(super) struct CatchUp { cursor: u64, last_seq: u64, state: CatchUpState }
enum CatchUpState {
    Queued,                    // waits for Slot::Listing or its retry delay
    Listing(JobId),            // start_list_names("logs/<stream>") running
    Ready(VecDeque<Fetch>),    // the segments that cover the gap, in sequence order
}
impl CatchUp {
    pub(super) const fn queued(cursor: u64, last_seq: u64) -> Self;
}
/// The listing's label in progress reports, and its key for retries (unchanged from M7.5).
pub(super) fn label(stream: StreamId) -> String { format!("the listing of logs/{stream}/") }

// discover/mod.rs
#[derive(Default)]
pub(crate) struct Discoverer { cycle: Option<Cycle>, catch_ups: BTreeMap<StreamId, CatchUp> }
#[derive(Default)]
struct Cycle { streams: Vec<StreamWork>, job: Option<(JobId, usize)> }   // `listing` is gone
#[derive(Default)]
pub(crate) struct Found {
    pub inserted: usize,
    pub completed: bool,
    /// After first contact a catch-up's listing failed and the catch-up was dropped.
    pub catch_up_error: Option<String>,
}
impl Discoverer {
    pub fn busy(&self) -> bool;          // a cycle runs (unchanged)
    pub fn catching_up(&self) -> bool;   // at least one catch-up exists
    pub fn has_ready(&self) -> bool;     // at least one catch-up is Ready (D8)
    pub fn holds_downloads(&self, contacted: bool) -> bool {
        !contacted && (self.cycle.is_some() || !self.catch_ups.is_empty())
    }
}

// discover/stream.rs
pub(super) enum Phase { Head, Deferred, Segments(VecDeque<Fetch>, Then), Done, Failed(String), Unreadable(String) }
pub(super) enum Then { Done, Head }   // Task 4 adds Deferred
```

**Rules (binding):**

1. **Hand-over.** `StreamWork::read_head` no longer returns a listing phase. When the head's list does not cover the gap, `fetched` reports a hand-over `(cursor, head.last_seq)` to `Discoverer::pump`, which sets the stream's phase: after first contact, when `!ctx.transfers.may_start(&label(stream), now)`, `Phase::Failed("<label> waits to be tried again after it failed")`; otherwise it inserts `CatchUp::queued(cursor, last_seq)` and sets `Phase::Deferred`. The head is not consumed, no pending row is written, no error is raised.
2. **A cycle's wait.** `Phase::open` is `Head | Segments(..)`. A stream keeps its cycle open while its phase is open, or, **before first contact only**, while it is `Deferred` and its catch-up still exists. After first contact a `Deferred` stream ends the cycle like a consumed one.
3. **Cycle end.** `Failed` adds to the failures, `Unreadable` writes its row, `Deferred` does nothing (head not seen, row untouched), `Done` stores the head's `(mod_time_ms, size)` and clears the row, exactly as today for the others. When the cycle fails and a catch-up failure was found in the same step, its text joins the failures so it is reported once.
4. **The catch-up pump** runs on every `pump` call, with or without a cycle, after the running fetch is harvested and before the next fetch starts:
   1. Poll the catch-up in `Listing(job)`. `Running`: keep. `Lost`: back to `Queued`. `Done`: read the names through `cover::Gap::new(cursor, last_seq)` (raise `ctx.hooks.listing_kept` as `listing.rs` does), then `transfers.succeeded([label])`; a cover becomes `Ready`; no cover writes the stream's `unreadable_revision` row at `<stream>` (detail "no segments cover sequences <cursor+1> to <last_seq>") and drops the catch-up. `Failed`, or names that cannot be read: the failure path.
   2. When no catch-up is `Listing`, start the first `Queued` one (map order) whose label `may_start` while `Slot::Listing` is free (`Transfers::start` with the label above and `start_list_names("logs/<stream>")`). A start that fails takes the failure path. A busy slot or a retry delay is a wait, never an error.
   3. **Failure path:** `transfers.failed([label], now)`. After first contact: drop the catch-up and set `found.catch_up_error` to `stream <id>: <why>` (first one wins). Before it: back to `Queued`, and return the reason so `pump` reports it as the step's error, once, after starting the next fetch and before the completion check (today's order), keeping the cycle.
5. **Before contact, adoption.** In the same `pump` call, a `Deferred` stream of the running cycle whose catch-up is `Ready` takes its whole list: `Phase::Segments(list, Then::Head)`, and the catch-up is removed. A `Deferred` stream whose catch-up is gone (dropped unreadable) is closed.
6. **A cycle's start** (`Discoverer::start`), for each other stream under `heads/`: if it has a catch-up, `Queued` or `Listing` skips the stream (no head fetch, cursor untouched), `Ready` joins with its whole list as `Phase::Segments(list, Then::Head)` and removes the catch-up, whatever its head says; otherwise today's rule (skip an unchanged head, else `Phase::Head`). Then a catch-up that is not `Listing` and whose stream is not under `heads/` is dropped (D4).
7. **`Then`.** When a `Segments` queue empties: `Then::Done` gives `Phase::Done`, `Then::Head` gives `Phase::Head`, so the head is fetched again with the new cursor and either feeds the rest or hands the stream over again.
8. **Engine** (`engine/mod.rs`, D8): a cycle starts when `(want_discover || discoverer.has_ready()) && !discoverer.busy()`, so a ready catch-up starts its cycle on the next step without waiting for a poll, even after a failed cycle. A cycle that only a ready catch-up would start also needs `transfers.may_start("heads/", now)`: when listing `heads/` fails at a cycle's start, the engine calls `transfers.failed(["heads/"], now)`, and a start that lists it calls `succeeded(["heads/"])`, so a failing `heads/` is retried after the usual delay, never on every step. Requested cycles ignore that delay, as today. `want_discover` is cleared when a cycle starts and restored on the error path as today (only when this step started a cycle that did not survive). `Ok(found)`: `report.discover_error = found.catch_up_error`. `remote_work` gains `|| self.discoverer.catching_up()`. `discover_done` (used by `settled` and the join's quiet test) becomes `!want_discover && !busy() && !catching_up()`.

- [ ] **Step 1: Rewrite the unit truth table (red: compile error)**

Replace `holds_downloads_only_before_contact` in `discover/mod.rs`:

```rust
    #[test]
    fn holds_downloads_only_before_contact() {
        let catching_up = Discoverer {
            catch_ups: BTreeMap::from([(
                StreamId(uuid::Uuid::from_u128(2)),
                CatchUp::queued(0, 70),
            )]),
            ..Discoverer::default()
        };
        let cycling = Discoverer {
            cycle: Some(fetching_cycle()),
            ..Discoverer::default()
        };
        let cases = [
            ("nothing", Discoverer::default(), false),
            ("a cycle", cycling, true),
            ("a catch-up", catching_up, true),
        ];
        for (what, discoverer, before) in cases {
            assert_eq!(discoverer.holds_downloads(false), before, "{what}, before contact");
            assert!(!discoverer.holds_downloads(true), "{what}, after contact");
        }
    }
```

Add `use super::catch_up::CatchUp;` and `use std::collections::BTreeMap;` to the test module.

- [ ] **Step 2: Write the failing integration tests**

In `crates/brain-sync/tests/catch_up.rs`, update the module doc to describe catch-ups beside the cycle, add `use brain_sync::layout;`, then add:

```rust
#[test]
fn after_contact_a_held_listing_lets_the_cycle_complete() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let mut c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();

    remote.hold("list:");
    let mut work = Work::all();
    let mut checked = false;
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(!report.settled, "the pass waits for the catch-up (Q1)");
        assert_eq!(report.discover_error, None);
        checked |= report.checked;
        checked && b.read("c.md").is_some()
    });

    // A change published now is discovered while the listing is still held.
    c.write("d.md", "d.md\n", T0);
    c.sync();
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(!report.settled, "the pass waits for the catch-up (Q1)");
        b.read("d.md").is_some()
    });
    assert_eq!(cursor(&b, a_stream), 0, "the listing is still held");

    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn a_catch_up_whose_head_is_gone_is_dropped() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    remote.hold("list:");
    let label = format!("the listing of logs/{a_stream}/");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        report.transfers.iter().any(|transfer| transfer.label == label)
    });

    remote.remove(&layout::head(&a_stream));
    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 0, "nothing lists the stream any more");
}

#[test]
fn a_ready_catch_up_waits_after_a_failed_heads_listing() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        unpaced_polls: true,
        ..Hooks::default()
    });
    remote.hold("list:");
    let label = format!("the listing of logs/{a_stream}/");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        report.transfers.iter().any(|transfer| transfer.label == label)
    });

    remote.fail_lists("heads", u32::MAX);
    remote.release("list:");
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    let mut errors = Vec::new();
    for _ in 0..50 {
        errors.extend(b.engine.step(&quiet).expect("a step").discover_error);
    }
    assert_eq!(
        errors.len(),
        1,
        "a ready catch-up lists heads/ again only after the delay: {errors:?}"
    );

    remote.fail_lists("heads", 0);
    b.clock.advance(1_000);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
}
```

Rename `after_contact_a_listing_slot_held_by_a_genesis_ends_the_stream_for_the_cycle` to `after_contact_a_listing_slot_held_by_a_genesis_is_a_wait` and replace its body after `let a_stream = ...;`:

```rust
    let mut discover = Vec::new();
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        discover.extend(report.discover_error);
        b.read("c.md").is_some()
    });
    assert!(discover.is_empty(), "waiting for the slot is no error: {discover:?}");
    assert_eq!(cursor(&b, a_stream), 0, "the catch-up waits for the slot");

    remote.release("legacy:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(
        errors.step.is_empty() && errors.discover.is_empty(),
        "{:?} {:?}",
        errors.step,
        errors.discover
    );
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.read("n69.md").as_deref(), Some("69\n"));
```

In `after_contact_a_listing_that_keeps_failing_ends_its_stream_and_others_go_on`, after `assert_eq!(cursor(&b, a_stream), 0);` (the first block) add:

```rust
    let report = b
        .engine
        .step(&Work {
            discover: false,
            ..Work::all()
        })
        .expect("a step");
    assert!(
        report.settled,
        "no catch-up survives a failure, so the pass settles"
    );
```

Leave the two before-contact tests and `after_contact_other_streams_install_while_a_listing_runs` unchanged: they must stay green.

- [ ] **Step 3: Run them and see them fail**

Run: `cargo test -p brain-sync --lib discover::tests`
Expected: FAIL to compile (`no field catch_ups`, `CatchUp` not found).
Run: `cargo test -p brain-sync --test catch_up`
Expected: `after_contact_a_held_listing_lets_the_cycle_complete` FAILS with `condition not met in 30s` (the held listing keeps the cycle open); `after_contact_a_listing_slot_held_by_a_genesis_is_a_wait` FAILS with `waiting for the slot is no error`; `a_catch_up_whose_head_is_gone_is_dropped` FAILS on `nothing lists the stream any more` (cursor 70); `a_ready_catch_up_waits_after_a_failed_heads_listing` FAILS on `errors.len()` (0 today: the listing runs inside the cycle and no new cycle starts). Write the engine rule 8 with and without the `heads/` delay in mind: without it the same test fails with about 49 errors.

- [ ] **Step 4: Implement**

Follow rules 1 to 8. Move `label`, the listing poll and the name reading from `listing.rs` into `catch_up.rs`, then `git rm crates/brain-sync/src/discover/listing.rs`. `Phase::segments(chosen)` becomes a helper that builds the `VecDeque<Fetch>`. Rewrite the module documentation of `discover/mod.rs` and `catch_up.rs` to describe the hand-over, the catch-up and the two regimes (before and after first contact). Keep `cover::Gap` for now (Task 6 replaces it).

- [ ] **Step 5: Run the focused tests, then the gate**

Run, one after another: `cargo test -p brain-sync --lib discover::`, `cargo test -p brain-sync --test catch_up`, `cargo test -p brain-sync --test discover_failure`, `cargo test -p brain-sync --test join`, `cargo test -p brain-sync`, `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: all PASS (both before-contact tests unchanged and green), clippy clean.

- [ ] **Step 6: Docs**

`docs/sync-engine.md`, Discover row: replace the text from "When the head's list does not reach back to the cursor" up to and including "...never wait on a listing that cannot run." with:

> When the head's list does not reach back to the cursor (a new reader, or one more than 64 publishes behind), the stream is handed to a **catch-up** that lives beside the cycle, not in it (M7.6 B9, `discover/catch_up.rs`): the head is not consumed and no row is written. The catch-up lists the stream's log by name with `start_list_names("logs/<stream>")`, a job in the listing slot (M7.5, final review I4; before, one direct `list` call held the step for the whole listing). No step waits for it. Its names are read back one at a time, and only those of segments that end past the cursor and start by the head's `last_seq` are kept, so memory grows with the gap, never with the stream's history. When the listing ends, the segments that cover the gap are kept in memory and the engine starts a cycle on the next step, without waiting for a poll: the stream joins it with its listed segments instead of its head, then its head is fetched again with the new cursor, and either feeds the rest or hands the stream over again. While a catch-up exists the pass does not settle. After first contact a handed-over stream does not keep its cycle open: the cycle completes, polls and requests start new cycles that discover the other streams' changes, and they skip a stream whose catch-up is still listing. Before first contact the cycle waits for every handed-over stream (C16) and applies its segments in the same cycle once the listing ends. A listing that fails, or whose names cannot be read, waits a failed transfer's retry delay (1 s, doubling to 60 s, on the engine's clock); a lost one runs again at once. Before first contact each failure is the step's error, once, and the catch-up waits to list again. After it the catch-up is dropped and the failure is the step's discover error, once (see "A failed discover"); the head stays unconsumed, so a later cycle hands the stream over again, and a stream whose listing still waits out its retry delay when its head is read stops for that cycle as a failed stream. Waiting for the listing slot is never an error.

In the same row, after "Such a stream does not keep the cycle from completing, so first contact never waits on it." add: "A catch-up whose listed segments do not cover the gap writes that row when its listing ends and is dropped; one whose stream is no longer under `heads/` is dropped when the next cycle starts."

Transfers slot table, Listing row: replace "discover's listing of a stream's log (M7.5)" with "a catch-up's listing of a stream's log (M7.5, M7.6 B9)".

"**Checked.**" paragraph: append "After first contact a cycle completes even while a stream it handed to a catch-up is still being listed (M7.6 B9)."

"**Settled.**" paragraph: replace "discover cycle or download is left" with "discover cycle, catch-up or download is left".

"A failed discover" (Runner section): replace "(listing `heads/`, a failed head or segment fetch, a stream's log listing that failed or cannot run)" with "(listing `heads/`, a failed head or segment fetch, a catch-up listing that failed or whose names could not be read, or a stream whose catch-up listing still waits out its retry delay when its head is read; waiting for the listing slot is never an error)", and replace "a failed log listing is reported so while the cycle itself waits for the listing to run again (M7.5 review F1)" with "a failed catch-up listing is reported so while the cycle itself waits for it to run again (M7.5 review F1, M7.6 B9)".

`docs/decisions.md`: in the section "One rclone daemon per workspace runner", row "A listing that grows with history is a job too ...", replace "after it, a listing that fails or cannot run stops only its own stream for the cycle, as a discover error, so downloads, polls and the other Macs' changes never wait on it." with "after it, the listing belongs to a catch-up beside the cycle (M7.6 B9, see \"Discover holds nothing back after first contact\"), so downloads, polls and the other Macs' changes never wait on it." In "Discover holds nothing back after first contact", add the row:

```markdown
| A stream whose head does not reach back to the cursor is handed to a catch-up beside the cycle | A cycle means "every changed stream was consumed", which first contact and `checked` rely on, so two cycles cannot share streams. With the listing out of the cycle, the cycle completes after first contact: polls end, new cycles discover the other Macs' changes, and the lagging stream joins a later cycle with its listed segments. Before first contact the cycle still waits for it (C16). A failure drops the catch-up and is reported once, so a listing that keeps failing never holds a pass open, and waiting for the slot is not an error. Nothing is persisted: a crash costs one listing, since the head stays unconsumed and the cursor is durable. |
```

`docs/superpowers/plans/2026-11-18-sync-engine.md`:
- Section 4: replace the `listing.rs` line with `      catch_up.rs          a lagging stream's catch-up beside the cycle (M7.6 B9; replaced listing.rs)`.
- 5.7, `start_list_names` row: replace "after first contact a failure, or a slot another listing holds, stops the stream for the cycle (5.8)" with "a failure waits the retry delay and, after first contact, drops the catch-up as a discover error (5.8)".
- 5.8: replace the whole "M7.5 review F1: ..." text (from "M7.5 review F1:" through "(review F2).") with:

> M7.6 B9 (replaces M7.5 review F1): a stream's log listing is a catch-up outside the cycle (`discover/catch_up.rs`). A head that does not list back to the cursor hands its stream over (`Phase::Deferred`): the head is not consumed and no row is written. After first contact the cycle completes without it; a listing failure, or names that cannot be read, is a `discover_error` once and drops the catch-up, and a held slot or a retry delay is a wait, not an error, except that a stream whose label still waits a retry delay when its head is read is failed for that cycle. Before contact the cycle waits for every handed-over stream and adopts its listed segments whole, mid-cycle; each failure is the step's error, once. A catch-up keeps the pass unsettled (`settled` and the join's quiet test require none), counts as remote work, and a ready one makes the engine start a cycle on the next step. `cover` refuses an overlap in the last segment too (M7.5 review F2).

- [ ] **Step 7: Bump the version and commit**

Subject: `fix(sync): catch a lagging stream up beside the discover cycle`. Body: "M7.6 B9 (owner answer Q1: a catch-up keeps the pass open). A held listing no longer keeps the cycle open after first contact; a held slot is a wait. Contract 5.7 start_list_names row and the 5.8 F1 paragraph replaced."

**Risk:** the highest of the plan. Watch three things: (a) first contact (C16) must still wait for every handed-over stream, guarded by the two unchanged before-contact tests; (b) a catch-up that can never end would keep every pass unsettled, so every exit is explicit (ready and applied, unreadable, failed after contact, stream gone); (c) the cycle-end branch must never mark a `Deferred` stream's head seen. Cursors still move only in a segment's insert transaction.

---

### Task 4: Apply a catch-up in slices, and keep parked blobs parked (B9)

help-me-pick: implement L4 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B9, spec 2.1 "Applying a ready catch-up" and "Parked blobs".

**Files:**
- Modify: `crates/brain-sync/src/discover/catch_up.rs` (`CATCH_UP_SLICE`), `crates/brain-sync/src/discover/mod.rs` (`start` takes `contacted`), `crates/brain-sync/src/discover/stream.rs` (`Then::Deferred`), `crates/brain-sync/src/engine/drive.rs`, `crates/brain-sync/src/engine/mod.rs`, `crates/brain-sync/src/testing/mod.rs`
- Test: `crates/brain-sync/tests/catch_up.rs`
- Docs: `docs/sync-engine.md` (Discover row, Materialize step 2), `docs/decisions.md`, `docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8

**Contract (binding):**

```rust
// discover/catch_up.rs
/// After first contact a cycle applies at most this many of a catch-up's
/// segments, taken from the front (M7.6 B9).
pub(crate) const CATCH_UP_SLICE: usize = 16;

// discover/stream.rs
pub(super) enum Then { Done, Deferred, Head }

// testing/mod.rs, in Hooks
/// Replaces `CATCH_UP_SLICE` (M7.6 B9).
pub catch_up_slice: Option<usize>,
```

**Rules (binding):**

1. `Discoverer::start(ctx, contacted)`: a `Ready` catch-up joins with `ctx.hooks.catch_up_slice.unwrap_or(CATCH_UP_SLICE)` segments from its front after first contact, all of them before it. When segments remain the catch-up stays `Ready` and the stream's phase is `Segments(slice, Then::Deferred)`; when none remain it is removed and the phase is `Segments(slice, Then::Head)`.
2. `Then::Deferred` gives `Phase::Deferred` when the queue empties: after first contact it ends the cycle like rule 2 of Task 3; the catch-up is still `Ready`, so the engine starts the next slice's cycle on the next step (Task 3 rule 8).
3. Before first contact there is no slice anywhere (Task 3 rule 5 stays whole).
4. `engine/drive.rs`: `discover(discoverer, materializer, start, unpark, contacted, ctx)`; it calls `materializer.unpark()` only when `unpark`. `Engine::step` passes `unpark = start && <want_discover was set>`: a cycle a poll or a request starts unparks, a cycle that only a ready catch-up started does not.
5. A stream whose slice ends `Failed` or `Unreadable` drops its catch-up when the cycle ends (D10): its remaining segments no longer follow the durable cursor, and its unconsumed head hands it over again from that cursor on a later cycle (test `a_failed_slice_lists_again_from_the_cursor`).

- [ ] **Step 1: Add the hook (no behavior)**

Add `catch_up_slice: Option<usize>` to `Hooks` as above, unused, so the tests compile.

- [ ] **Step 2: Write the failing tests**

Add `use brain_sync::ledger::PendingKind;`, `use support::runner::object_key;` and `upload` to the `support::replica` import of `tests/catch_up.rs`, then:

```rust
#[test]
fn a_catch_up_is_applied_in_slices() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let mut c = published(&remote, "hw-c", "c.md");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });

    let mut work = Work::all();
    let mut at_last_check = 0;
    let mut c_edited = false;
    let mut d_while_catching_up = false;
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        let now = cursor(&b, a_stream);
        if report.checked {
            assert!(
                now - at_last_check <= 2,
                "one cycle applied {} segments",
                now - at_last_check
            );
            at_last_check = now;
        }
        if now > 0 && !c_edited {
            c.write("d.md", "d.md\n", T0);
            c.sync();
            c_edited = true;
        }
        d_while_catching_up |= now < 70 && b.read("d.md").is_some();
        report.settled
    });
    assert!(d_while_catching_up, "a new change arrives between slices");
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), c.tree());
}

#[test]
fn a_catch_up_cycle_leaves_parked_blobs_parked() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let mut x = published(&remote, "hw-x", "w.md");
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    x.write("x.md", "x.md\n", T0);
    x.sync();
    let key = object_key("x.md\n");
    remote.remove(&key);

    // A requested cycle hands the far stream over, its listing held, and x.md parks.
    remote.hold("list:");
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        b.engine
            .pending()
            .expect("the pending rows")
            .iter()
            .any(|row| row.path == "x.md" && row.kind == PendingKind::MissingObject)
    });
    upload(&remote, &key, b"x.md\n");

    // Only cycles the catch-up starts run now: none retries x.md.
    remote.release("list:");
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    wait_until(|| b.engine.step(&quiet).expect("a step").settled);
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.read("x.md"), None, "a catch-up's cycles leave a parked blob parked");

    b.sync();
    assert_eq!(b.read("x.md").as_deref(), Some("x.md\n"), "a requested cycle retries it");
}

#[test]
fn a_runner_restarted_mid_catch_up_loses_nothing() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        cursor(&b, a_stream) >= 4
    });
    let before = cursor(&b, a_stream);
    assert!(before < 70, "the restart lands mid catch-up");

    remote.hold("list:");
    b.reopen(Box::new(remote.clone()));
    let label = format!("the listing of logs/{a_stream}/");
    let mut work = Work::all();
    wait_until(|| {
        let report = b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        assert!(cursor(&b, a_stream) >= before, "a cursor never goes back");
        report.transfers.iter().any(|transfer| transfer.label == label)
    });

    remote.release("list:");
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn a_failed_slice_lists_again_from_the_cursor() {
    let remote = MemoryRemote::new();
    let (recording, gets) = Recording::new(Box::new(remote.clone()));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    b.sync();
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        ..Hooks::default()
    });
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = Work {
            discover: false,
            ..Work::all()
        };
        cursor(&b, a_stream) >= 2
    });

    let logs = format!("logs/{a_stream}/");
    remote.fail_jobs(&logs, 1);
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty(), "{:?}", errors.step);
    assert_eq!(errors.discover.len(), 1, "{:?}", errors.discover);
    assert!(
        cursor(&b, a_stream) < 70,
        "a failed slice drops its catch-up, and the pass settles"
    );

    // The next requested cycle hands the stream over again from its cursor.
    let errors = settle(&mut b, LIVENESS, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, a_stream), 70);
    assert_eq!(
        gets.under(&logs),
        71,
        "every segment fetched once, and the failed one once more"
    );
}
```

- [ ] **Step 3: Run them and see them fail**

Run: `cargo test -p brain-sync --test catch_up a_catch_up_is_applied_in_slices`
Expected: FAIL, `one cycle applied 70 segments`.
Run: `cargo test -p brain-sync --test catch_up a_catch_up_cycle_leaves_parked_blobs_parked`
Expected: FAIL, `a catch-up's cycles leave a parked blob parked`.
Run: `cargo test -p brain-sync --test catch_up a_runner_restarted_mid_catch_up_loses_nothing`
Expected: PASS. It is a regression guard for the restart risk below, not a red test: without slices the cursor still moves one segment per step, so the restart already lands mid catch-up (slice review M4; its vacuous `before < 70` check was dropped).
Run: `cargo test -p brain-sync --test catch_up a_failed_slice_lists_again_from_the_cursor`
Expected: FAIL on `errors.discover.len()` (the catch-up applies whole before the failure is injected). After rules 1 to 4 and before rule 5 it fails on the get count instead (about 104: the stale slices fetch one segment each before stopping unreadable); that is the red rule 5 turns green.

- [ ] **Step 4: Implement** rules 1 to 5 (rule 5 last, after seeing the get-count failure).

- [ ] **Step 5: Run the focused tests, then the gate**

Run, one after another: `cargo test -p brain-sync --test catch_up`, `cargo test -p brain-sync --test deferred`, `cargo test -p brain-sync --test durability`, `cargo test -p brain-sync`, `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: all PASS (`a_held_log_listing_keeps_a_first_contact_open_but_never_holds_a_step` still sees 70 segment gets and contact: no slice before contact), clippy clean.

- [ ] **Step 6: Docs**

`docs/sync-engine.md`, Discover row: after "...then its head is fetched again with the new cursor, and either feeds the rest or hands the stream over again." insert: "After first contact a cycle applies at most `CATCH_UP_SLICE` (16) of a catch-up's segments, taken from the front; the engine starts the next slice's cycle on the next step, so a long catch-up never keeps one cycle running for hours, and the other streams' heads are read between slices. A slice that fails or cannot be read drops its catch-up: the head, still unconsumed, hands the stream over again from the durable cursor on the next cycle a poll or a request starts. Before first contact a catch-up's segments are applied whole."

Materialize row, step 2: replace "until the next discover cycle starts and tries it again" with "until the next discover cycle that a poll or a request starts tries it again (a cycle that only applies a catch-up's next slice does not, so a long catch-up does not `stat` parked blobs every few seconds; M7.6 B9)".

`docs/decisions.md`, section "Discover holds nothing back after first contact", add the row:

```markdown
| After first contact a cycle applies at most 16 of a catch-up's segments | A catch-up can hold tens of thousands of segments; a cycle fetching them all at 150 to 300 ms per get would run for hours and block new cycles again. Slices bound a cycle at 64 segments per head-fed stream plus 16 per lagging one, and the engine starts the next slice at once, so throughput is the same. A slice's cycle does not retry parked blobs; only a poll or a request does. |
```

`docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8: append to the M7.6 B9 paragraph: "A cycle applies at most `CATCH_UP_SLICE` (16) of a catch-up's segments after first contact (`Hooks::catch_up_slice` in tests); a cycle that only a ready catch-up started does not unpark parked blobs."

- [ ] **Step 7: Bump the version and commit**

Subject: `fix(sync): apply a catch-up in slices so new cycles keep starting`. Body: "M7.6 B9. Slices of CATCH_UP_SLICE (16) after first contact; slice cycles leave parked blobs parked. Contract 5.8 B9 paragraph extended."

**Risk:** a slice applied before first contact would leave a `Deferred` stream waiting for a cycle that never starts (deadlock of first contact); the unchanged before-contact test guards it. A restart mid catch-up must lose only the listing: guarded by the restart test.

---

### Task 5: A bounded window over a listing's names (B10, pure)

help-me-pick: implement L4 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B10, spec 2.3 (collect and choose). No wiring yet.

**Files:**
- Modify: `crates/brain-sync/src/discover/cover.rs`
- Test: `crates/brain-sync/src/discover/cover.rs` (unit tests)

**Code (binding):**

```rust
// discover/cover.rs
use std::collections::BinaryHeap;

/// How many segment names a catch-up keeps at most (M7.6 B10): about 8 MB
/// at about 160 bytes per kept name, whatever the gap or the history.
pub(crate) const CATCH_UP_WINDOW: usize = 50_000;

/// What a window picks.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pick {
    /// The segments to apply, in sequence order from `cursor + 1`.
    pub segments: Vec<(u64, u64, String)>,
    /// They reach `last_seq`: no name was dropped.
    pub reaches: bool,
}

/// The names a listing hands over that can cover `cursor + 1` to `last_seq`
/// (each that ends past the cursor and starts by `last_seq`), at most
/// `capacity` of them: the smallest by `(first, last, key)`, in whatever
/// order the listing hands them over.
pub(super) struct Window {
    cursor: u64,
    last_seq: u64,
    capacity: usize,
    kept: BinaryHeap<(u64, u64, String)>,
    dropped: bool,
}

impl Window {
    /// # Panics
    ///
    /// When `capacity` is below 2: a window must always apply a segment.
    pub fn new(cursor: u64, last_seq: u64, capacity: usize) -> Self {
        assert!(capacity >= 2, "a window keeps at least two names");
        Self { cursor, last_seq, capacity, kept: BinaryHeap::new(), dropped: false }
    }

    pub fn offer(&mut self, key: &str) {
        let Some((first, last)) = segment::span(key) else {
            return;
        };
        if last <= self.cursor || first > self.last_seq {
            return;
        }
        let name = (first, last, key.to_owned());
        if self.kept.len() < self.capacity {
            self.kept.push(name);
            return;
        }
        self.dropped = true;
        if self.kept.peek().is_some_and(|largest| name < *largest) {
            self.kept.pop();
            self.kept.push(name);
        }
    }

    /// How many names are kept.
    pub fn kept(&self) -> usize {
        self.kept.len()
    }

    /// No name dropped: exactly what [`cover`] picks. Some dropped: the kept
    /// names walked from `cursor + 1` by `cover`'s rules without having to
    /// reach `last_seq`, every one but the last. Every dropped name starts at
    /// or after the largest kept `first`, so no applied segment overlaps a
    /// name of the listing (spec 2.3). `None` refuses the stream.
    pub fn choose(self) -> Option<Pick> {
        if !self.dropped {
            return cover(self.kept.into_vec(), self.cursor, self.last_seq)
                .map(|segments| Pick { segments, reaches: true });
        }
        let (mut segments, _) = walk(self.kept.into_sorted_vec(), self.cursor, self.last_seq)?;
        segments.pop();
        Some(Pick { segments, reaches: false })
    }
}

/// `cover`'s walk over sorted segments: the segments that run without a gap
/// from `cursor + 1`, and the next sequence after them. `None` at a gap, an
/// overlap past the cursor, or a segment that starts by `last_seq` once it
/// is reached.
fn walk(
    sorted: Vec<(u64, u64, String)>,
    cursor: u64,
    last_seq: u64,
) -> Option<(Vec<(u64, u64, String)>, u64)> {
    let mut next = cursor + 1;
    let mut out = Vec::new();
    for (first, last, key) in sorted {
        if next > last_seq {
            if first > last_seq {
                break;
            }
            return None;
        }
        if last < next {
            if last > cursor {
                return None;
            }
            continue;
        }
        if first != next {
            return None;
        }
        next = last + 1;
        out.push((first, last, key));
    }
    Some((out, next))
}

pub(super) fn cover(
    mut segments: Vec<(u64, u64, String)>,
    cursor: u64,
    last_seq: u64,
) -> Option<Vec<(u64, u64, String)>> {
    segments.sort();
    let (out, next) = walk(segments, cursor, last_seq)?;
    (next > last_seq).then_some(out)
}
```

`cover` keeps its contract and its doc comment; only its loop moved into `walk`.

- [ ] **Step 1: Write the failing unit tests**

Append to the `tests` module of `cover.rs` (add `use crate::testing::Rng;`):

```rust
    #[test]
    fn a_window_that_drops_nothing_picks_what_cover_picks() {
        for (cursor, last_seq, keys) in cases() {
            let every = keys
                .iter()
                .map(|key| {
                    let (first, last) = segment::span(key).expect("a segment");
                    (first, last, key.clone())
                })
                .collect();
            let mut window = Window::new(cursor, last_seq, CATCH_UP_WINDOW);
            for key in &keys {
                window.offer(key);
            }
            assert_eq!(
                window.choose(),
                cover(every, cursor, last_seq).map(|segments| Pick { segments, reaches: true }),
                "cursor {cursor}, last {last_seq}: {keys:?}"
            );
        }
    }

    #[test]
    fn a_window_keeps_at_most_its_capacity() {
        let mut keys: Vec<String> = (1..=10_000).map(|seq| key(seq, seq, 0)).collect();
        Rng::new(7).shuffle(&mut keys);
        let mut window = Window::new(0, 10_000, 100);
        for key in &keys {
            window.offer(key);
            assert!(window.kept() <= 100);
        }
        let pick = window.choose().expect("a valid prefix");
        assert!(!pick.reaches);
        assert_eq!(pick.segments.len(), 99, "all kept but the last");
        assert_eq!(pick.segments[0].0, 1);
        assert_eq!(pick.segments[98].1, 99);
    }

    #[test]
    fn windows_never_apply_an_overlapping_segment() {
        for seed in 1..=300_u64 {
            let mut rng = Rng::new(seed);
            let mut spans = Vec::new();
            let mut next = 1;
            while next <= 120 {
                let last = next + rng.below(4);
                spans.push((next, last, 0_u8));
                next = last + 1;
            }
            let last_seq = next - 1;
            if rng.chance(1, 3) {
                // A second placement of sequences a segment already holds.
                let pick = usize::try_from(rng.below(spans.len() as u64)).expect("an index");
                let (first, last, _) = spans[pick];
                let start = first + rng.below(last - first + 1);
                spans.push((start, (start + rng.below(3)).min(last_seq), 1));
            }
            if rng.chance(1, 3) {
                // A missing segment: a gap.
                let at = usize::try_from(1 + rng.below(spans.len() as u64 - 1)).expect("an index");
                spans.remove(at);
            }
            let mut names: Vec<String> = spans.iter().map(|&(f, l, v)| key(f, l, v)).collect();
            rng.shuffle(&mut names);
            let capacity = usize::try_from(2 + rng.below(12)).expect("a capacity");
            let every: Vec<(u64, u64, String)> = names
                .iter()
                .map(|name| {
                    let (first, last) = segment::span(name).expect("a segment");
                    (first, last, name.clone())
                })
                .collect();
            let whole = cover(every.clone(), 0, last_seq);

            let mut cursor = 0;
            let mut applied: Vec<(u64, u64, String)> = Vec::new();
            let refused = loop {
                let mut window = Window::new(cursor, last_seq, capacity);
                for name in &names {
                    window.offer(name);
                }
                let Some(pick) = window.choose() else {
                    break true;
                };
                assert!(
                    pick.reaches || !pick.segments.is_empty(),
                    "seed {seed}: a window must progress"
                );
                for segment in pick.segments {
                    assert_eq!(segment.0, cursor + 1, "seed {seed}: applied in order");
                    cursor = segment.1;
                    applied.push(segment);
                }
                if pick.reaches {
                    break false;
                }
            };
            match whole {
                Some(segments) => {
                    assert!(!refused, "seed {seed}: a valid stream is applied");
                    assert_eq!(applied, segments, "seed {seed}");
                }
                None => assert!(refused, "seed {seed}: a defect refuses the stream"),
            }
            for (first, last, name) in &applied {
                for (f, l, other) in &every {
                    assert!(
                        other == name || l < first || f > last,
                        "seed {seed}: applied {name} overlaps {other}"
                    );
                }
            }
        }
    }
```

Lift the `cases` vector of `a_gap_picks_what_cover_picks_from_every_name` into a `fn cases() -> Vec<(u64, u64, Vec<String>)>` shared by both tests (keep the Gap test until Task 6).

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p brain-sync --lib discover::cover::`
Expected: FAIL to compile (`Window`, `Pick`, `CATCH_UP_WINDOW` not found).

- [ ] **Step 3: Implement** the code above (`walk` holds today's `cover` loop).

- [ ] **Step 4: Run the focused tests, then the gate**

Run: `cargo test -p brain-sync --lib discover::cover::`, then `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: PASS. Clippy may flag `Window` as unused until Task 6: mark only `Window`, `Pick` and `CATCH_UP_WINDOW` with `#[cfg_attr(not(test), allow(dead_code))]` and a comment "wired into catch-ups in M7.6 Task 6"; Task 6 removes it.

- [ ] **Step 5: Docs**

None in this task (no behavior yet); the doc text lands with the wiring in Task 6.

- [ ] **Step 6: Bump the version and commit**

Subject: `fix(sync): add a bounded window over a catch-up listing's names`. Body: "M7.6 B10, pure part: Window keeps the CATCH_UP_WINDOW smallest names and holds back the last segment of a window that dropped any. Wired in the next commit."

**Risk:** applying a segment that overlaps a dropped name would choose one of two placements silently (I3). The proof is in spec 2.3; the seeded property test checks it across 300 random streams with injected overlaps and gaps.

---

### Task 6: Catch-ups list through the window (B10)

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B10, spec 2.3 (wiring) and 2.5 (contract note).

**Files:**
- Modify: `crates/brain-sync/src/discover/catch_up.rs`, `crates/brain-sync/src/discover/cover.rs` (remove `Gap`), `crates/brain-sync/src/testing/mod.rs`, `crates/brain-sync/tests/support/recording.rs`
- Test: `crates/brain-sync/tests/catch_up.rs`, `crates/brain-sync/src/discover/cover.rs`
- Docs: `docs/sync-engine.md` (Discover row), `docs/decisions.md`, `docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8

**Rules (binding):**

1. `Hooks` gains `pub catch_up_window: Option<usize>` ("Replaces `CATCH_UP_WINDOW` (M7.6 B10)").
2. A finished catch-up listing reads its names through `Window::new(cursor, last_seq, ctx.hooks.catch_up_window.unwrap_or(CATCH_UP_WINDOW))`; `listing_kept` is raised to `window.kept()`; `Some(pick)` becomes `Ready(pick.segments)`; `None` is the unreadable path of Task 3. Nothing else changes: a used-up catch-up ends with `Then::Head`, so a window that did not reach `last_seq` makes the head read hand the stream over again from the new cursor.
3. Remove `Gap`, its test `a_gap_picks_what_cover_picks_from_every_name` (covered by `a_window_that_drops_nothing_picks_what_cover_picks`), and replace `a_gap_keeps_only_the_names_that_can_cover_it` with the test below. Remove the `dead_code` allowance of Task 5.

```rust
    #[test]
    fn a_window_keeps_only_the_names_that_can_cover_it() {
        let mut keys: Vec<String> = (1..=10_000).map(|seq| key(seq, seq, 0)).collect();
        keys.push("logs/s/notes.txt".to_owned());
        let mut window = Window::new(9_900, 10_000, CATCH_UP_WINDOW);
        for key in &keys {
            window.offer(key);
        }
        assert_eq!(window.kept(), 100);
        let pick = window.choose().expect("covered");
        assert!(pick.reaches);
        assert_eq!(pick.segments.len(), 100);
        assert_eq!(pick.segments[0].0, 9_901);
        assert_eq!(pick.segments[99].1, 10_000);
    }
```

**Note (Task 4 follow-up, slice review M3):** the drop of plan D10 at a cycle's end is keyed on the stream having joined with a catch-up's slice (`StreamWork::slice` is `Slice::Running`), not on the catch-up still being `Ready`, and a `Listing` catch-up is kept so its job is harvested (D4). Today nothing leaves a catch-up `Queued` or `Listing` while one of its slices runs, and a used-up window ends with `Then::Head`. If this task ever lets a window list again while a slice runs, decide there what a stopped slice does to that listing.

- [ ] **Step 1: Add the hook and the listing log (no behavior)**

Add `catch_up_window` to `Hooks`. In `tests/support/recording.rs`, add a third shared vector to `GetLog` for listed prefixes, a method `lists_under(&self, prefix: &str) -> usize` counting the listings started under `prefix`, and have `Recording::start_list_names` push its prefix before forwarding.

- [ ] **Step 2: Update the failing integration test**

In `a_long_log_is_listed_keeping_only_the_names_past_the_cursor`, build `b` through a recording remote:

```rust
    let (recording, gets) = Recording::new(Box::new(remote.clone()));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
```

keep the two existing phases unchanged, then append a third:

```rust
    // A window smaller than the gap lists again until the gap is covered (M7.6 B10).
    b.engine.set_test_hooks(Hooks {
        listing_kept: Some(Arc::clone(&kept)),
        catch_up_window: Some(8),
        ..Hooks::default()
    });
    kept.store(0, Ordering::Relaxed);
    let prefix = format!("logs/{}", log.stream);
    let listed = gets.lists_under(&prefix);
    log.publish(80, T0);
    let errors = settle(&mut b, LONG, |_| {});
    assert!(errors.step.is_empty() && errors.discover.is_empty());
    assert_eq!(cursor(&b, log.stream), 10_080);
    assert!(kept.load(Ordering::Relaxed) <= 8, "a window keeps at most 8 names");
    assert!(
        gets.lists_under(&prefix) - listed >= 2,
        "a window of 8 lists an 80-segment gap more than once"
    );
    assert_eq!(
        b.read(long_log::PATH).as_deref(),
        Some(long_log::content(10_080).as_str())
    );
```

- [ ] **Step 3: Run it and see it fail**

Run: `cargo test -p brain-sync --test catch_up a_long_log_is_listed_keeping_only_the_names_past_the_cursor`
Expected: FAIL, `a window keeps at most 8 names` (80 kept).

- [ ] **Step 4: Implement** rules 2 and 3.

- [ ] **Step 5: Run the focused tests, then the gate**

Run: `cargo test -p brain-sync --lib discover::`, then `cargo test -p brain-sync --test catch_up`, then `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: PASS, clippy clean.

- [ ] **Step 6: Docs**

`docs/sync-engine.md`, Discover row: replace "so memory grows with the gap, never with the stream's history" with "and at most `CATCH_UP_WINDOW` (50,000) of them, the smallest by sequence, so memory is bounded (about 8 MB) whatever the gap or the history (M7.6 B10; before, every name past the cursor was kept, about 100 MB per million segments). A window that had to drop names applies every kept segment but its last; the head read that follows hands the stream over again from the new cursor, so a gap of `G` segments takes about `G / 49,999` listings, each as long as a full listing of the log. A gap or an overlap far past the cursor no longer refuses the whole stream at once: the valid prefix before it is applied first, then the stream stops at the defect with the same row".

`docs/decisions.md`, section "Discover holds nothing back after first contact", add:

```markdown
| A catch-up keeps at most 50,000 names, and a window that dropped any holds back its last segment | Memory stays bounded whatever the gap. The kept names are the smallest by sequence, so every dropped name starts at or after the largest kept `first`; applying every kept segment but the last means no applied segment can overlap a dropped name, so two placements of one sequence are still never chosen silently (I3). Each window applies at least one segment, and the next listing continues from the new cursor. |
```

`docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8: append to the M7.6 B9 paragraph: "M7.6 B10: a catch-up keeps at most `CATCH_UP_WINDOW` (50,000) segment names whatever the gap (`Hooks::catch_up_window` in tests); a window that dropped names applies all but its last segment and lists again."

- [ ] **Step 7: Bump the version and commit**

Subject: `fix(sync): bound a catch-up's memory with a window of names`. Body: "M7.6 B10. Catch-ups read listings through Window (CATCH_UP_WINDOW 50,000); Gap removed. Contract 5.8 note added."

**Risk:** a window that applied nothing would relist forever; `Window::new` refuses a capacity below 2 and the property test asserts progress. Each extra window costs one full listing of the log, accepted by the spec (two listings for a year of heavy use).

---

### Task 7: Split `transfer.rs` and `repair.rs` along their seams

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** prepares B11. `transfer.rs` holds about 437 production lines and `repair.rs` about 375, before the turn queue and the `Log` stage are added. No behavior change.

**Files:**
- Move: `crates/brain-sync/src/transfer.rs` to `crates/brain-sync/src/transfer/mod.rs` (`git mv`)
- Create: `crates/brain-sync/src/transfer/retry.rs`, `crates/brain-sync/src/transfer/pace.rs`
- Move: `crates/brain-sync/src/repair.rs` to `crates/brain-sync/src/repair/mod.rs` (`git mv`)
- Create: `crates/brain-sync/src/repair/streams.rs`, `crates/brain-sync/src/repair/own_head.rs`, `crates/brain-sync/src/repair/objects.rs`
- Docs: `docs/sync-engine.md` (two code references), `docs/superpowers/plans/2026-11-18-sync-engine.md` section 4

- [ ] **Step 1: Run the guard suite on the untouched tree**

Run: `cargo test -p brain-sync`
Expected: PASS. Record the count.

- [ ] **Step 2: Split `transfer`**

`git mv crates/brain-sync/src/transfer.rs crates/brain-sync/src/transfer/mod.rs`. Move verbatim to `retry.rs`: `FIRST_RETRY_MS`, `MAX_RETRY_MS`, `struct Retry`, the methods `retry_at`, `may_start`, `failed`, `succeeded` (as their own `impl Transfers` block), `retry_delay_ms`, and the tests `a_retry_waits_one_second_then_doubles_to_a_minute` and `an_object_waits_after_each_failure_until_it_moves`. Move to `pace.rs`: the four interval constants, `impl Running { fn pace }`, `next_interval`, and the test `short_slots_cap_poll_interval_at_100_ms_while_large_slots_back_off_to_1_s`. Fields stay private to `transfer`; child modules see them.

- [ ] **Step 3: Split `repair`**

`git mv crates/brain-sync/src/repair.rs crates/brain-sync/src/repair/mod.rs`. Move verbatim: `streams`, `check_stream`, `segment_range`, `gaps` and their two tests to `streams.rs`; `HEAD_FILE`, `last_durable`, `own_head`, `fetched` to `own_head.rs`; `objects`, `wanted`, `check_objects`, `start_upload` (an `impl Repair` block) to `objects.rs`. `mod.rs` keeps the module documentation, `RepairReport`, `Wanted`, `Stage`, `Repair::new` and `pump`.

- [ ] **Step 4: Run the guard suite again**

Run: `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: PASS with the same count; clippy clean. `transfer/mod.rs` and `repair/mod.rs` are each under 370 production lines.

- [ ] **Step 5: Docs**

`docs/sync-engine.md`: "Code: `crates/brain-sync/src/transfer.rs`, used by every pump." becomes "Code: `crates/brain-sync/src/transfer/`, used by every pump."; "**Repair** (M5.2, `crates/brain-sync/src/repair.rs`)" becomes "**Repair** (M5.2, `crates/brain-sync/src/repair/`)".

Plan section 4: `transfer.rs            job slots (M2)` becomes `transfer/              job slots (M2): mod, retry, pace`; `repair.rs              remote consistency check (M5)` becomes `repair/                remote consistency check (M5): mod, streams, own_head, objects`.

- [ ] **Step 6: Bump the version and commit**

Subject: `refactor(sync): split the transfer and repair modules along their seams`. Body: "Prepares M7.6 B11. Moves code without changing it."

**Risk:** low; same as Task 1.

---

### Task 8: First-come turns for the listing slot (B11, pure)

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B11, spec 2.4 "The listing slot's turn order" (API only; Tasks 10 and 11 use it).

**Files:**
- Create: `crates/brain-sync/src/transfer/turns.rs`
- Modify: `crates/brain-sync/src/transfer/mod.rs` (`turns` field, `begin_step`, `start`)
- Test: `crates/brain-sync/src/transfer/turns.rs`

**Code (binding):**

```rust
// transfer/turns.rs
//! First-come turns for a slot several pumps share (M7.6 B11): today
//! `Slot::Listing`, used by a genesis, catch-ups and repair.

use std::collections::BTreeMap;

use super::{Slot, Transfers};

#[derive(Debug, Default)]
pub(super) struct Turns {
    /// Each slot's waiters in arrival order, and whether each asked during
    /// the current step.
    waiting: BTreeMap<Slot, Vec<(String, bool)>>,
}

impl Turns {
    /// A new step: a waiter that did not ask during the last one leaves, so
    /// a pump that stopped running never holds the queue.
    pub(super) fn begin_step(&mut self) {
        for waiters in self.waiting.values_mut() {
            waiters.retain(|(_, asked)| *asked);
            for (_, asked) in waiters.iter_mut() {
                *asked = false;
            }
        }
    }

    pub(super) fn leave(&mut self, slot: Slot, label: &str) {
        if let Some(waiters) = self.waiting.get_mut(&slot) {
            waiters.retain(|(waiting, _)| waiting != label);
        }
    }
}

impl Transfers {
    /// Waits for a turn at `slot` under `label`. Asking again keeps the
    /// place; ask on every step the slot is still wanted.
    pub fn queue(&mut self, slot: Slot, label: &str) {
        let waiters = self.turns.waiting.entry(slot).or_default();
        match waiters.iter_mut().find(|(waiting, _)| waiting == label) {
            Some((_, asked)) => *asked = true,
            None => waiters.push((label.to_owned(), true)),
        }
    }

    /// True when `slot` is free and `label` is the first waiter whose retry
    /// delay has passed: a waiter in its delay does not block those behind it.
    pub fn turn(&self, slot: Slot, label: &str, now_ms: i64) -> bool {
        self.free(slot)
            && self
                .turns
                .waiting
                .get(&slot)
                .and_then(|waiters| {
                    waiters
                        .iter()
                        .find(|(waiting, _)| self.may_start(waiting, now_ms))
                })
                .is_some_and(|(first, _)| first == label)
    }

    /// Leaves the queue, for a waiter that no longer wants the slot.
    pub fn leave(&mut self, slot: Slot, label: &str) {
        self.turns.leave(slot, label);
    }
}
```

In `transfer/mod.rs`: `Transfers` gains `turns: Turns` (initialized `Turns::default()`), `begin_step` calls `self.turns.begin_step()`, and `start` calls `self.turns.leave(slot, &label)` once a job started (before `label` moves into `Running`).

- [ ] **Step 1: Write the failing unit tests**

```rust
#[cfg(test)]
mod tests {
    use crate::testing::MemoryRemote;
    use crate::transfer::{Poll, Slot, Transfers};

    #[test]
    fn listing_slot_turns_are_first_come() {
        let remote = MemoryRemote::new();
        remote.hold("list:");
        let mut transfers = Transfers::new(1024);
        transfers.set_unpaced(true);
        for label in ["genesis", "catch-up", "repair", "genesis"] {
            transfers.queue(Slot::Listing, label);
        }
        assert!(transfers.turn(Slot::Listing, "genesis", 0), "asking again keeps a place");
        assert!(!transfers.turn(Slot::Listing, "catch-up", 0));

        transfers.failed(["genesis"], 0);
        assert!(transfers.turn(Slot::Listing, "catch-up", 500), "a waiter in its delay does not block");
        assert!(!transfers.turn(Slot::Listing, "genesis", 500));
        assert!(transfers.turn(Slot::Listing, "genesis", 1_000), "first again once its delay passed");

        transfers.leave(Slot::Listing, "genesis");
        assert!(transfers.turn(Slot::Listing, "catch-up", 1_000));
        let job = transfers
            .start(&remote, Slot::Listing, "catch-up".to_owned(), None, |remote| {
                remote.start_list_names("logs/s")
            })
            .expect("start")
            .expect("a free slot");
        assert!(!transfers.turn(Slot::Listing, "repair", 1_000), "a busy slot is nobody's turn");
        remote.release("list:");
        assert!(matches!(transfers.poll(&remote, job), Poll::Done));
        assert!(transfers.turn(Slot::Listing, "repair", 1_000), "starting left the queue");
    }

    #[test]
    fn a_waiter_that_stops_asking_leaves_the_queue() {
        let mut transfers = Transfers::new(1024);
        transfers.queue(Slot::Listing, "genesis");
        transfers.queue(Slot::Listing, "repair");
        transfers.begin_step();
        transfers.queue(Slot::Listing, "repair");
        assert!(
            transfers.turn(Slot::Listing, "genesis", 0),
            "a waiter keeps its place through the step after it asked"
        );
        transfers.begin_step();
        assert!(
            transfers.turn(Slot::Listing, "repair", 0),
            "a waiter that did not ask for a whole step left"
        );
    }
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p brain-sync --lib transfer::turns::`
Expected: FAIL to compile (no `queue`, `turn`, `leave`).

- [ ] **Step 3: Implement** the code above.

- [ ] **Step 4: Run the focused tests, then the gate**

Run: `cargo test -p brain-sync --lib transfer::`, then `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: PASS. Until Task 10 nothing outside tests calls `queue`/`turn`/`leave`; if clippy reports them dead, allow it on those three methods with `#[cfg_attr(not(test), allow(dead_code))]` and the comment "used from M7.6 Task 10"; Task 10 removes it.

- [ ] **Step 5: Docs**

`docs/superpowers/plans/2026-11-18-sync-engine.md` section 4: `transfer/              job slots (M2): mod, retry, pace` gains `, turns (M7.6 B11)`. The behavior docs land with Task 11.

- [ ] **Step 6: Bump the version and commit**

Subject: `fix(sync): add first-come turns for a shared transfer slot`. Body: "M7.6 B11, pure part: Transfers::queue, turn, leave; a waiter that stops asking leaves at the next step; starting a job leaves the queue."

**Risk:** a waiter that never leaves would block the slot for everyone; the expiry rule and the leave-on-start guard it, and Task 11 shows the order end to end.

---

### Task 9: Repair reads a stream's log through `Coverage` (B11, pure)

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B11, spec 2.4 (`Coverage`).

**Files:**
- Create: `crates/brain-sync/src/repair/coverage.rs`
- Modify: `crates/brain-sync/src/repair/mod.rs` (`mod coverage;`)
- Test: `crates/brain-sync/src/repair/coverage.rs`

**Code (binding):**

```rust
// repair/coverage.rs
//! The sequences a stream's segments cover, merged into disjoint ranges as a
//! listing hands its names over (M7.6 B11): one entry per covered fragment,
//! never the whole listing.

use std::collections::BTreeMap;

use crate::publish::segment;

pub(super) struct Coverage {
    bound: u64,
    /// Disjoint covered ranges within `1..=bound`, `first -> last`.
    covered: BTreeMap<u64, u64>,
}

impl Coverage {
    pub const fn new(bound: u64) -> Self {
        Self { bound, covered: BTreeMap::new() }
    }

    /// Adds a segment name's `(first, last)`, clipped to `1..=bound`. Other
    /// names are ignored.
    pub fn offer(&mut self, key: &str) {
        let Some((first, last)) = segment::span(key) else {
            return;
        };
        let (mut first, mut last) = (first.max(1), last.min(self.bound));
        if first > last {
            return;
        }
        while let Some((&start, &end)) = self.covered.range(..=last.saturating_add(1)).next_back() {
            if end.saturating_add(1) < first {
                break;
            }
            self.covered.remove(&start);
            first = first.min(start);
            last = last.max(end);
        }
        self.covered.insert(first, last);
    }

    /// How many disjoint ranges are held.
    pub fn fragments(&self) -> usize {
        self.covered.len()
    }

    /// The sequences from 1 to `bound` that nothing covers, as ranges.
    pub fn gaps(&self) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut next = 1;
        for (&start, &end) in &self.covered {
            if start > next {
                out.push((next, start - 1));
            }
            next = end + 1;
        }
        if next <= self.bound {
            out.push((next, self.bound));
        }
        out
    }
}
```

- [ ] **Step 1: Write the failing unit test**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair::streams::gaps;
    use crate::testing::Rng;

    fn key(first: u64, last: u64) -> String {
        format!("logs/s/{first:016}-{last:016}.{:016x}.jsonl", first * 31 + last)
    }

    #[test]
    fn coverage_equals_gaps_in_any_order() {
        for seed in 1..=500_u64 {
            let mut rng = Rng::new(seed);
            let bound = rng.below(60);
            let ranges: Vec<(u64, u64)> = (0..rng.below(12))
                .map(|_| {
                    let first = 1 + rng.below(70);
                    (first, first + rng.below(8))
                })
                .collect();
            let expected = gaps(ranges.clone(), bound);
            let mut keys: Vec<String> = ranges.iter().map(|&(f, l)| key(f, l)).collect();

            keys.sort();
            let mut sorted = Coverage::new(bound);
            for key in &keys {
                sorted.offer(key);
                assert!(
                    sorted.fragments() <= expected.len() + 1,
                    "seed {seed}: sorted input holds at most gaps plus one ranges"
                );
            }
            assert_eq!(sorted.gaps(), expected, "seed {seed}: {ranges:?} to {bound}");

            rng.shuffle(&mut keys);
            let mut shuffled = Coverage::new(bound);
            for key in &keys {
                shuffled.offer(key);
            }
            assert_eq!(shuffled.gaps(), expected, "seed {seed}, shuffled");
        }
    }
}
```

`gaps` must be `pub(super)` in `repair/streams.rs` for this test (it is called from `check_stream` until Task 10).

- [ ] **Step 2: Run it and see it fail**

Run: `cargo test -p brain-sync --lib repair::coverage::`
Expected: FAIL to compile (`Coverage` not found).

- [ ] **Step 3: Implement** the code above.

- [ ] **Step 4: Run the focused test, then the gate**

Run: `cargo test -p brain-sync --lib repair::`, then `cargo test -p brain-sync`, then `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: PASS. If clippy reports `Coverage` unused outside tests, allow it as in Task 5 with the comment "used from M7.6 Task 10".

- [ ] **Step 5: Docs**

Plan section 4: `repair/ ... objects` gains `, coverage (M7.6 B11)`. Behavior docs land with Task 10.

- [ ] **Step 6: Bump the version and commit**

Subject: `fix(sync): add a coverage collector for repair's log check`. Body: "M7.6 B11, pure part: Coverage merges segment spans into disjoint ranges; same gaps as the direct listing."

**Risk:** a wrong merge would report a gap that does not exist or hide one; the seeded test compares against today's `gaps` in sorted and shuffled order and bounds memory for sorted input.

---

### Task 10: Repair lists each stream's log with a listing job (B11)

help-me-pick: implement L4 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B11, spec 2.4 "Repair's streams stage".

**Files:**
- Modify: `crates/brain-sync/src/repair/mod.rs` (`Stage::Log`, module documentation), `crates/brain-sync/src/repair/streams.rs`, `crates/brain-sync/src/repair/coverage.rs` (tests take `gaps` as their own reference)
- Test: `crates/brain-sync/tests/repair.rs`
- Docs: `docs/sync-engine.md` (Repair, Transfers retries), `docs/features.md`, `docs/integrations.md`, `docs/decisions.md`, `docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8 repair comment

**Contract (binding):**

```rust
// repair/mod.rs
enum Stage {
    Heads,
    /// The streams whose logs are still to be checked, each with its bound.
    Streams(VecDeque<(StreamId, u64)>),
    /// One stream's log, listed by a job in the listing slot (M7.6 B11).
    Log { stream: StreamId, bound: u64, job: Option<JobId>, rest: VecDeque<(StreamId, u64)> },
    OwnHead, Fetching(JobId), Rewrite, Rewriting, Listing, Objects,
}
```

**Rules (binding):**

1. `Streams`: pops the next stream into `Log { job: None, .. }` and handles it in the same pump call (no direct call); an empty queue goes to `OwnHead` as today.
2. `Log` with no job: label `the repair listing of logs/<stream>/`. `ctx.transfers.queue(Slot::Listing, &label)`; when `turn(Slot::Listing, &label, now)`, start `start_list_names("logs/<stream>")` in `Slot::Listing` with that label. Not its turn, or a busy slot: return, no error.
3. `Log` with a job: `Running` returns; `Lost` clears the job; `Done` reads every name through `Coverage::new(bound)` with `listed_names`, then `report.streams += 1`, pushes each gap as `stream <id>: sequences <first> to <last>` (today's text), `transfers.succeeded([label])`, and moves to `Streams(rest)`.
4. `Failed`, a start that fails, or names that cannot be read: `transfers.failed([label], now)`, clear the job, and return the error (context naming the label) as the step's error, once per failure. The listing runs again after the retry delay; a repair never gives up.
5. `check_stream` and `segment_range` go (`Coverage` uses `segment::span`), and with them `a_segment_key_names_its_range`. `gaps` and `gaps_name_every_uncovered_sequence_up_to_the_bound` move into `repair/coverage.rs`'s test module as the reference implementation.
6. The other stages are unchanged: `heads/`, the own head's `stat` and one `objects/<aa>` listing per prefix stay direct calls; at most one direct call per step. Remove any `dead_code` allowance added in Tasks 8 and 9.

- [ ] **Step 1: Write the failing integration tests**

In `crates/brain-sync/tests/repair.rs`, change the imports to `use brain_sync::{Engine, StreamId, Work};` and `use support::replica::{LIVENESS, wait_until};` (keep `use brain_sync::testing::MemoryRemote;` and `use support::runner::{Space, object_key};`), then:

```rust
/// A reader that has read three segments of a writer, then lost the
/// writer's second one from the remote.
fn a_gap(remote: &MemoryRemote) -> (Space, Space, Engine, StreamId) {
    let writer = Space::new();
    let mut a = writer.engine(remote);
    for name in ["a", "b", "c"] {
        writer.write(&format!("{name}.md"), &format!("{name}\n"));
        settle(&mut a);
    }
    let stream = a.ledger().stream();
    let reader = Space::new();
    let mut b = reader.engine(remote);
    settle(&mut b);
    let mut segments: Vec<String> = remote
        .keys()
        .into_iter()
        .filter(|key| key.starts_with(&format!("logs/{stream}/")))
        .collect();
    segments.sort();
    remote.remove(&segments[1]);
    (writer, reader, b, stream)
}

#[test]
fn a_held_repair_listing_never_holds_a_step() {
    let remote = MemoryRemote::new();
    let (_writer, reader, mut b, stream) = a_gap(&remote);
    remote.hold("list:");
    b.request_repair();
    let label = format!("the repair listing of logs/{stream}/");
    wait_until(|| {
        let report = b.step(&Work::all()).expect("a step");
        assert!(report.repaired.is_none(), "the report waits for the listing");
        report.transfers.iter().any(|transfer| transfer.label == label)
    });

    reader.write("x.md", "x\n");
    wait_until(|| {
        let report = b.step(&Work::all()).expect("a step");
        assert!(report.repaired.is_none(), "the report waits for the listing");
        remote.object(&object_key("x\n")).is_some()
    });

    remote.release("list:");
    let report = settle(&mut b).repaired.expect("a repair report");
    assert_eq!(report.gaps, vec![format!("stream {stream}: sequences 2 to 2")]);
}

#[test]
fn a_failed_repair_listing_is_reported_and_tried_again() {
    let remote = MemoryRemote::new();
    let (_writer, _reader, mut b, stream) = a_gap(&remote);
    remote.fail_jobs("list:", 1);
    b.request_repair();
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    let mut errors = Vec::new();
    let mut repaired = None;
    wait_until(|| {
        match b.step(&quiet) {
            Ok(report) => repaired = report.repaired.or(repaired.take()),
            Err(error) => errors.push(format!("{error:#}")),
        }
        repaired.is_some()
    });
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains(&format!("logs/{stream}/")), "{errors:?}");
    assert_eq!(
        repaired.expect("a report").gaps,
        vec![format!("stream {stream}: sequences 2 to 2")]
    );
}
```

(`Space::engine` uses `SystemClock`, so the retry after the failure comes about 1 s later; `wait_until` waits on the report, not on time.)

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p brain-sync --test repair`
Expected: `a_held_repair_listing_never_holds_a_step` FAILS with `the report waits for the listing` (the direct `list` is not held); `a_failed_repair_listing_is_reported_and_tried_again` FAILS on `errors.len()` (0, since the direct call does not fail). The three existing tests pass.

- [ ] **Step 3: Implement** rules 1 to 6. Update the module documentation of `repair/mod.rs`: step 1 lists each log through a job in the listing slot, read through `Coverage`; "at most one direct remote call" per pump.

- [ ] **Step 4: Run the focused tests, then the gate**

Run, one after another: `cargo test -p brain-sync --lib repair::`, `cargo test -p brain-sync --test repair`, `cargo test --test sync_engine commands::repair` (Brain's binary tests; they skip without `rclone`), `cargo test -p brain-sync`, `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: all PASS. `commands::repair_reuploads_an_object_that_went_missing` is a known load flake (progress file backlog); if it fails, rerun it alone up to three times and record the result.

- [ ] **Step 5: Docs**

`docs/sync-engine.md`, Repair: "It runs on the steps after the pass's reconcile capture, one direct remote call per step, and" becomes "It runs on the steps after the pass's reconcile capture, with at most one direct remote call per step, and". Streams row becomes:

> Lists `heads/` with one direct call, then each stream's `logs/<stream>` with a listing job in the listing slot (`the repair listing of logs/<stream>/`, M7.6 B11; before, a direct call that timed out on a long history), taking its turn; no step waits for it. Each name's `(first, last)`, clipped to 1 to the bound, is merged into disjoint covered ranges (`repair/coverage.rs`), one entry per fragment, and it reports the sequences from 1 to the last this Mac knows (the cursor for another stream, the newest durable segment for its own) that no segment covers. A listing that fails, or whose names cannot be read, is the step's error once and runs again after the retry delay; a repair never gives up.

Transfers, "**Retries.**": after "a stream's log listing that fails is the step's error before first contact and a discover error after it (see Discover)" add "; a repair listing that fails is the step's error, once per failure (see Repair)".

`docs/features.md`, `brain sync repair` row: "A full pass, then a remote consistency check. It uploads again any object this Mac still holds and the remote lacks." becomes "A full pass, then a remote consistency check. Each stream's log is checked by a background listing that shows as a transfer, so a long history never times out. It uploads again any object this Mac still holds and the remote lacks."

`docs/integrations.md`: in "**Transfers are jobs; listings are calls.**" append "A stream's log grows with history, so it is listed by a job instead, by a catch-up and by repair." In "**Brain drives the daemon, and commands never do.**" replace "checks the remote with one direct call per step: each stream's `logs/`, this Mac's head, and one `objects/<aa>` listing per prefix." with "checks the remote: each stream's `logs/` through a background listing job that shows as a transfer and has no timeout on a long history, then this Mac's head and one `objects/<aa>` listing per prefix, with at most one direct call per step." Search both files for any other sentence calling repair "one direct call" and fix it the same way.

`docs/decisions.md`, row "A listing that grows with history is a job too ...": after "...in bounded memory instead of stalling, or never catching up at all." add "Repair lists each stream's log the same way (M7.6 B11) and keeps only the covered ranges."

`docs/superpowers/plans/2026-11-18-sync-engine.md` 5.8: replace the `// repair.rs (M5.2): ...` comment (two lines before `pub struct RepairReport`) with:

```rust
// repair/ (M5.2, M7.6 B11): streams' segments cover 1..=known seq, own head rewritten when missing or
// behind own_segments, each current file blob's object listed per prefix; missing ones this Mac
// holds are uploaded again, others reported. Each stream's log is listed by a job in Slot::Listing
// and read through Coverage; at most one direct remote call per step remains true for heads/, the
// own head and object prefixes.
```

- [ ] **Step 6: Bump the version and commit**

Subject: `fix(sync): list a stream's log for repair in a background job`. Body: "M7.6 B11. Repair's Log stage uses start_list_names in Slot::Listing with first-come turns and reads names through Coverage; a failure is the step's error once and retries. Contract 5.8 repair comment replaced."

**Risk:** a repair that never reports would keep its pass open; a failure always clears the job and retries, and the turn queue guarantees the slot comes round. Brain's binary repair tests guard the command end to end.

---

### Task 11: Genesis and catch-ups take the listing slot in turn (B11)

help-me-pick: implement L4 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B11, spec 2.4 (turn order for every user) and 2.5 (contract rows).

**Files:**
- Modify: `crates/brain-sync/src/genesis/mod.rs` (`Genesis::list`), `crates/brain-sync/src/discover/catch_up.rs`, `crates/brain-sync/src/discover/mod.rs` (drops leave the queue)
- Test: `crates/brain-sync/tests/catch_up.rs`
- Docs: `docs/sync-engine.md` (Transfers), `docs/decisions.md`, `docs/superpowers/plans/2026-11-18-sync-engine.md` 5.7 and 5.8

**Rules (binding):**

1. `Genesis::list`: instead of `if transfers.may_start(LISTING, now_ms)`, call `transfers.queue(Slot::Listing, LISTING)` and start only when `transfers.turn(Slot::Listing, LISTING, now_ms)`. Its failures stay "never an error".
2. Catch-up pump: every `Queued` catch-up calls `queue(Slot::Listing, &label(stream))` on each pump; the one whose `turn` is true starts. A busy slot, another waiter's turn, or a retry delay is a wait.
3. Every place that drops a catch-up (failure after contact, unreadable, stream gone, adoption, used up) calls `transfers.leave(Slot::Listing, &label(stream))`.
4. Before first contact only a catch-up can want the slot (genesis lists only after capture ran, repair only after contact), so C16's wait is never behind another user.

- [ ] **Step 1: Write the failing integration test**

In `crates/brain-sync/tests/catch_up.rs`:

```rust
#[test]
fn genesis_catch_up_and_repair_take_the_slot_in_turn() {
    let remote = MemoryRemote::new();
    let mut b = first_mac(Box::new(remote.clone()));
    mirrored_notes(&b, &remote, 2);
    remote.hold("legacy:");
    wait_until(|| {
        let report = b.engine.step(&Work::all()).expect("a step");
        contacted(&b)
            && report
                .transfers
                .iter()
                .any(|transfer| transfer.label == "the legacy tree's listing")
    });

    // Repair asks first: one step lists heads/, the next queues its first log.
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    b.engine.request_repair();
    for _ in 0..3 {
        b.engine.step(&quiet).expect("a step");
    }
    // A catch-up asks after it: two completed cycles make sure one started
    // after the far stream's head existed.
    let a = far_ahead(&remote, "hw-x");
    let a_stream = a.engine.ledger().stream();
    let mut checked = 0;
    wait_until(|| {
        checked += usize::from(b.engine.step(&Work::all()).expect("a step").checked);
        checked >= 2
    });
    assert_eq!(cursor(&b, a_stream), 0, "the catch-up waits for the slot");

    remote.release("legacy:");
    let mut order: Vec<&str> = Vec::new();
    wait_until(|| {
        let report = b.engine.step(&quiet).expect("a step");
        for transfer in &report.transfers {
            let who = if transfer.label == "the legacy tree's listing" {
                "genesis"
            } else if transfer.label.starts_with("the repair listing of logs/") {
                "repair"
            } else if transfer.label.starts_with("the listing of logs/") {
                "catch-up"
            } else {
                continue;
            };
            if order.last() != Some(&who) {
                order.push(who);
            }
        }
        order.len() >= 3
    });
    assert_eq!(order[..3], ["genesis", "repair", "catch-up"], "{order:?}");
}
```

(See D2: repair arrives first on purpose, so the pump order alone, discover before repair, would let the catch-up jump the queue.)

- [ ] **Step 2: Run it and see it fail**

Run: `cargo test -p brain-sync --test catch_up genesis_catch_up_and_repair_take_the_slot_in_turn`
Expected: FAIL, `["genesis", "catch-up", "repair"]` (the catch-up takes the free slot before repair's pump runs).

- [ ] **Step 3: Implement** rules 1 to 3.

- [ ] **Step 4: Run the focused tests, then the gate**

Run, one after another: `cargo test -p brain-sync --test catch_up`, `cargo test -p brain-sync --test genesis`, `cargo test -p brain-sync --test genesis_checks`, `cargo test -p brain-sync --test repair`, `cargo test -p brain-sync`, `cargo clippy -p brain-sync --all-targets -- -D warnings`.
Expected: all PASS, clippy clean.

- [ ] **Step 5: Docs**

`docs/sync-engine.md`, Transfers slot table, Listing row becomes: "A genesis's listing of the legacy tree (M6.2), a catch-up's listing of a stream's log (M7.5, M7.6 B9) and repair's listing of each stream's log (M7.6 B11), one at a time in first-come turns, apart from the control slot so fetches go on meanwhile". After the paragraph "A multi-gigabyte transfer therefore never delays a note ..." add:

> **Listing turns** (M7.6 B11). The listing slot has three users, so they take it in first-come turns (`Transfers::queue`, `turn`, `leave`, `transfer/turns.rs`). A waiter asks on every step it wants the slot and keeps its place while it asks; one whose retry delay has not passed is skipped, not waited for; one that did not ask during a whole step leaves the queue; starting a job leaves it. The step's pump order (publish, discover, repair) would otherwise let a chain of catch-up windows take the slot each time it frees and starve a repair. Before first contact only a catch-up can want the slot.

`docs/decisions.md`, section "Discover holds nothing back after first contact", add:

```markdown
| Genesis, catch-ups and repair take the listing slot in first-come turns | The step's pump order would let a chain of catch-up windows take the slot each time it frees and starve a repair. A second slot would run two listings of one bucket at once for a rare command. A waiter in its retry delay does not block those behind it, and one that stops asking leaves the queue after a step, so a pump that stopped running never blocks the slot. |
```

`docs/superpowers/plans/2026-11-18-sync-engine.md`:
- 5.7, `start_list_names` row, last sentence becomes: "The engine runs it in `Slot::Listing`, whose turn is first come (5.8); discover and repair use it; a failure waits the retry delay (5.8)."
- 5.8, after the paragraph "From M2, transfers run in six slots: ..." add: "`Slot::Listing` (M6.2, M7.5, M7.6 B11) is shared by a genesis's legacy listing, discover catch-ups and repair, in first-come turns (`Transfers::queue`, `turn`, `leave`): a waiter in its retry delay does not block those behind it, a waiter that did not ask during a whole step leaves the queue, and starting a job leaves it."

- [ ] **Step 6: Bump the version and commit**

Subject: `fix(sync): let genesis, catch-ups and repair take the listing slot in turn`. Body: "M7.6 B11. Genesis and catch-ups wait their turn like repair; dropped catch-ups leave the queue. Contract 5.7 start_list_names row and 5.8 Slot::Listing users updated."

**Risk:** genesis must keep its "a listing failure is never an error" rule, and before first contact a catch-up must never wait behind anyone (C16); the genesis suites and the before-contact catch-up tests guard both.

---

### Task 12: Verify the whole spec and record it

help-me-pick: implement L4 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Backlog:** closes B9 to B12; spec section 4 "Gate per unit ... once at the end".

**Files:**
- Modify: `docs/superpowers/plans/2026-11-18-sync-engine-progress.md`, `docs/superpowers/specs/2026-12-02-sync-engine-m7-6-catchup-listing-design.md` (status line and section 7)

- [ ] **Step 1: Full suite**

Run: `cargo test --release --workspace --no-fail-fast`
Expected: PASS. Known load flakes (progress file backlog: `join::join_with_different_task_fields_keeps_both`, `never_blocks::opening_the_tui_starts_a_genesis_while_its_agent_stays_usable`, `commands::repair_reuploads_an_object_that_went_missing`, `recovery::killing_the_process_at_random_times_loses_nothing`, `migration::genesis_of_a_legacy_synced_mac_uploads_nothing`): rerun each failure alone three times and record the results. Any other failure is a defect: stop and fix it through the task that introduced it.

- [ ] **Step 2: Lint**

Run: `cargo clippy --release --workspace --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 3: Simulation soak**

Run: `cargo test -p brain-sync --release --test simulation soak -- --ignored`
Expected: PASS, seeds 1 to 5,000.

- [ ] **Step 4: Scale harness**

Run: `cargo test -p brain-sync --release --test scale -- --ignored --nocapture --test-threads 1`
Expected: every test that runs passes, 10 of 10 as at M7.5 (a 4 GB test skips when 8 GB are not free; record it). The real-B2 harness is not required (spec 4: head-fed publishing and polling are unchanged).

- [ ] **Step 5: Confirm the untouched docs**

Run: `grep -n -i 'listing\|catch.up\|direct call' docs/architecture.md docs/data-model.md`
Expected: nothing about the engine's catch-up or repair listing (only legacy sync lines). If something names the old behavior, fix it in this commit.

Run: `grep -rn 'listing\.rs\|src/repair\.rs\|src/transfer\.rs' docs/sync-engine.md docs/superpowers/plans/2026-11-18-sync-engine.md`
Expected: no output.

- [ ] **Step 6: Record the result**

Progress file, section "## M7.6 Pre-cut-over fixes": add one table row per backlog item with its commits and one line, for example `| B12 | <sha> | downloads run while a cycle fetches after first contact |`, `| B9 | <shas> | catch-up beside the cycle, slices of 16 |`, `| B10 | <shas> | window of 50,000 names |`, `| B11 | <shas> | repair log listing job, first-come listing turns |`, then one "Catch-up gate:" line with Steps 1 to 4's results. In "## Backlog", append to the "DONE (M7.5): I4 ..." line: "; DONE (M7.6 B9 to B12, catch-up spec): the four remaining items above".

Spec: change "**Status:** Draft for the owner's approval." to "**Status:** Approved by the owner on 2026-12-02 (Q1 yes, Q2 yes); implemented in M7.6." and add a column "Answer" with "Yes" to both rows of section 7.

- [ ] **Step 7: Bump the version and commit**

Subject: `docs(sync): record the M7.6 catch-up verification`. Body: "Closes backlog B9 to B12. Full suite, clippy, simulation soak and scale harness results in the progress file."

**Risk:** load flakes in the full suite hide a real failure; each failure is rerun alone and only listed flakes are accepted.

---

## Final review

help-me-pick: bug-hunting-and-code-review L4 (hours=3 cause=known material=unfamiliar stakes=high verified=no)

After Task 12, review every commit of this plan from its base (`git log 60b25e49..HEAD`) against the spec, with the master plan's milestone review template (section 2.4: product defects only, one fix round, repeated only after a Critical finding). Focus: C16 first contact, cursors and head-seen marks, a catch-up that could live forever (settling), I3 with windows, slot starvation, and the never-blocks rule (no step waits on a listing). Findings return through the task that owns the code; rerun Task 12's Steps 1 to 4 after the fix round.

## Spec coverage

| Spec item | Task |
| --- | --- |
| 2.1 new state, `busy`, `catching_up`, hand-over, `Phase::Deferred`, `Phase::open` by regime, catch-up pump, a ready catch-up starts a cycle (D8), failures, settling, `remote_work` | 3 |
| 2.1 applying a ready catch-up: slices, `Then::{Done, Deferred, Head}`, whole before contact | 3 (whole, `Then::Head`), 4 (slices, `Then::Deferred`) |
| 2.1 parked blobs | 4 |
| 2.2 `holds_downloads` after contact | 2 (cycle), 3 (catch-ups) |
| 2.3 window: collect, choose, hold back the last | 5, 6 |
| 2.4 repair `Log` stage and `Coverage` | 9, 10 |
| 2.4 listing slot turn order | 8, 10 (repair), 11 (genesis, catch-ups) |
| 2.5 contract text: 5.8 F1, B10 note, repair comment, 5.7 row, `Slot::Listing` users | 2, 3, 4, 6, 10, 11 |
| 3 invariants | guarded by the before-contact tests (C16), the property tests (I3, bounded memory), the restart test (durability) |
| 4 tests, unit 1 | 2, 3, 4 |
| 4 tests, unit 2 | 5, 6 |
| 4 tests, unit 3 | 8, 9, 10, 11 |
| 4 gate, soak, scale | 12 |
| 5 docs impact | each task's Docs step; 12 confirms architecture and data model |
| 7 Q1, Q2 | 3 (Q1: settling), 2 (Q2: nothing held) |
