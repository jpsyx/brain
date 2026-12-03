# Sync engine M7.6: catching up outside the discover cycle

**Status:** Draft for the owner's approval.
**Date:** 2026-12-02
**Backlog items:** B9, B10, B11, B12 (the leftovers of final review I4 after M7.5).
**Builds on:** [Sync engine design](2026-11-18-sync-engine-design.md) (4.5, 4.12, C5, C16),
[plan](../plans/2026-11-18-sync-engine.md) section 5 (5.6, 5.7, 5.8), and
[docs/sync-engine.md](../../sync-engine.md) (Discover, Materialize, Transfers, Repair).
**Order (from the triage):** unit 1 is B12 with B9, unit 2 is B10, unit 3 is B11.

## 1. Problem

M7.5 moved the listing of a stream's log (`logs/<stream>/`) into a background
job in `Slot::Listing`, read back as a stream. Four defects remain. Line
numbers are as of `f90a10e7`.

| ID | Defect | Where |
| --- | --- | --- |
| B12 | Blob downloads wait while a discover cycle fetches heads or segments. After first contact only a cycle that waits for nothing but a log listing releases them (M7.5 review F1). A cycle applying many segments therefore holds every download for its whole length. | `engine/mod.rs:352` calls `Discoverer::holds_downloads` (`discover/mod.rs:136`) |
| B9 | A healthy listing keeps its cycle open (`Cycle::listing`, `discover/mod.rs:219`). While it runs no new cycle starts (`step` starts one only when `!discoverer.busy()`, `engine/mod.rs:308`), so other Macs' new changes are not discovered, and the runner's poll stays "polling" (`runner/serve.rs:222`). Only a failure ends the stream for the cycle. | `discover/{listing.rs,mod.rs}`, `engine/mod.rs` |
| B10 | `cover::Gap` keeps every segment name past the cursor (`cover.rs:48`). A Mac that joins, or returns after a long absence, holds about 100 MB per million segments, and then fetches them all in one cycle. `docs/sync-engine.md` (Discover row) promises "memory grows with the gap"; there is no bound. | `discover/cover.rs`, `Phase::Segments` |
| B11 | `brain sync repair` lists `logs/<stream>` with the direct `Remote::list` (`repair.rs:175`), which reads the whole reply on the runner thread under the 30 s call timeout. On a long history it blocks the step and then fails, every time. | `crates/brain-sync/src/repair.rs` |

What M7.5 already settled and this spec keeps: before first contact the cycle
waits for every stream, a listing included (C16); a listing that fails waits
the failed-transfer retry delay; a stream's log is never listed by a direct
call during discover.

## 2. Design

### 2.1 Unit 1 (B12 with B9): the catch-up lives outside the cycle

**New state.** `Discoverer` gains a set of **catch-ups**, one per lagging
stream, beside the at-most-one cycle:

```rust
// discover/catch_up.rs (replaces listing.rs; mod.rs is at the 400-line limit)
pub(crate) struct Discoverer { cycle: Option<Cycle>, catch_ups: BTreeMap<StreamId, CatchUp> }
struct CatchUp { cursor: u64, last_seq: u64, state: CatchUpState }
enum CatchUpState {
    Queued,                    // waits for Slot::Listing or its retry delay
    Listing(JobId),            // start_list_names("logs/<stream>") running
    Ready(VecDeque<Fetch>),    // the segments that cover the gap, in sequence order
}
impl Discoverer {
    pub fn busy(&self) -> bool;          // a cycle runs (unchanged meaning)
    pub fn catching_up(&self) -> bool;   // at least one catch-up exists
    pub fn holds_downloads(&self, contacted: bool) -> bool;   // see 2.2
}
```

All of it is in memory. Nothing is added to the ledger (2.5 explains why that
is safe).

**Handing a stream over.** Today `read_head` returns `Phase::Listing` when the
head's 64 segments do not reach back to the cursor. Instead the stream gets a
`CatchUp { cursor, last_seq, Queued }` and its phase becomes a new
`Phase::Deferred`: the head is not consumed, no pending row is written, and no
error is raised. One exception keeps today's failure rule: after first
contact, when the listing's label still waits out a retry delay after a
failure (`!transfers.may_start(label)`), the stream is `Phase::Failed` for the
cycle with "waits to be tried again", as M7.5 does, so a listing that keeps
failing still backs off the poll.

**When a cycle completes.** `Phase::open` becomes:
`Head | Segments(_)`, plus `Deferred` **only before first contact**. So:

- After first contact a deferred stream ends the cycle like a consumed one,
  except that its head is not recorded as seen. The cycle completes
  (`StepReport::checked`), the runner's poll ends, and the next poll or
  request starts a new cycle while the listing still runs. This is B9.
- Before first contact the cycle stays open until every deferred stream is
  caught up or unreadable, as today (C16).

**The catch-up pump.** `Discoverer::pump` runs on every step where the store
check is ready, whether or not a cycle runs. It first advances the cycle as
today, then the catch-ups:

1. Polls the running listing. `Done`: reads the names through the collector
   (`Gap` in unit 1, `Window` from unit 2) and becomes `Ready(chosen)`; a set
   that does not cover the gap writes the stream's `unreadable_revision` row at
   `<stream>` and drops the catch-up, as `Phase::Unreadable` does at a cycle's
   end today. `Failed`, or names that cannot be read: see "Failures". `Lost`:
   back to `Queued`.
2. Starts the next `Queued` listing when `Slot::Listing` is free and its label
   may start (unit 3 replaces "free" with the slot's turn order, 2.4).
3. Reports in `Found` (crate-internal) `ready: true` when a catch-up became
   `Ready`; `Engine::step` then sets `want_discover`, so the next step starts a
   cycle that applies it without waiting for a poll.

**Applying a ready catch-up.** Segments are still fetched in
`Slot::ControlDown` and inserted by a cycle, one transaction per segment, so
insertion order, cursors and crash points are unchanged.

- **At a cycle's start**, a stream with a `Ready` catch-up joins the cycle in
  `Phase::Segments` with at most `CATCH_UP_SLICE` (16) of its segments, taken
  from the front, whatever its head says. It is skipped while its catch-up is
  `Queued` or `Listing`: no head fetch, no change to its cursor.
- `Phase::Segments` carries what follows the queue: `Then::Done` (a head-fed
  queue, as today), `Then::Deferred` (the catch-up still holds segments), or
  `Then::Head` (the catch-up is used up and dropped: the head is fetched again
  with the new cursor, and its list or a new catch-up covers what remains).
- **Before first contact** there is no slice: a deferred stream adopts its
  `Ready` list whole, mid-cycle, then `Then::Head`. The cycle is the only work
  that matters then, and it must consume every stream before contact.

Why slices: after unit 2 a ready list can hold tens of thousands of segments.
Fetched in one cycle at B2's 150 to 300 ms per get, that cycle would run for
hours, and a running cycle blocks new ones: B9 again, one phase later. With
slices, a cycle that carries catch-up segments is bounded by the 64 segments a
head lists per normal stream plus 16 per lagging stream, and other streams'
heads are read between slices. `want_discover` starts the next slice at once,
so throughput is about the same, plus one `heads/` listing per slice.

**Failures.** A listing that fails, or whose names cannot be read, calls
`transfers.failed(label)` as today. After first contact the catch-up is
dropped and the reason is reported once, as `StepReport::discover_error` on
the step it happens in (crate-internal `Found::catch_up_error`; the engine maps
it). The runner treats it exactly as today's failed cycle: the poll backs off
and the pass's discover requests wait for a later completed cycle. The head
stays unconsumed, so a later cycle hands the stream over again once the delay
has passed. Before first contact the catch-up stays `Queued`, the failure is
the step's error once (today's rule), and the cycle keeps waiting. Waiting for
the slot, or for a retry delay, is never an error in either regime; this
replaces M7.5 review F1's "a slot another listing holds stops the stream".

**Settling.** `report.settled` and the join's quiet test both require
`!discoverer.catching_up()` (`discover_done` gains it), and `remote_work`
includes `catching_up()` so the store check and the pumps keep running.
A catch-up is requested work, like a large download: the pass that asked for
a discover, and so `brain sync` in a terminal, still waits for it (open
question Q1). A catch-up never waits out a failure delay while it exists
after contact, because a failure drops it, so a listing that keeps failing
cannot hold a pass open forever. The runner's idle exit already requires
`in_flight == 0`, and a running listing is in flight.

**Parked blobs.** `Materializer::unpark` runs only when a cycle starts from a
poll or a request (`start` with `work.discover` or a runner poll), not for a
slice cycle the catch-up started, so a long catch-up does not re-`stat` every
parked blob every few seconds.

### 2.2 Unit 1 (B12): downloads after first contact

`holds_downloads(contacted)` becomes:

```rust
!contacted && (self.cycle.is_some() || !self.catch_ups.is_empty())
```

Exactly what remains:

| Regime | What holds a blob download |
| --- | --- |
| Before first contact | Any cycle or catch-up, as today. Nothing installs until contact, and a joining Mac never downloads a superseded version (design 4.5). |
| After first contact | No discover state. A download still waits only for: its slot (one small batch and one large blob at a time), its retry delay after a failure, being parked (until the next poll or request cycle), the step budget of 1,000 looked-at plans, and, for the install that follows, a live lease or the delete guard. |

Within one step discover runs before resolve and materialize, so a segment
inserted in that step is resolved before any download starts. What a later
segment supersedes may already be downloading or installed. That costs
bandwidth and an extra install, never correctness: registers decide winners
by observation, and an edit made on top of an intermediate install is
resolved by newest-wins with the loser restorable, exactly like an edit made
between two polls today. For a Mac returning from a long absence this can
download versions the rest of its catch-up supersedes (open question Q2).

### 2.3 Unit 2 (B10): a bounded window

`cover::Gap` becomes `cover::Window` with a fixed capacity
`CATCH_UP_WINDOW = 50_000` names (about 8 MB at about 160 bytes per kept
name; the runner measured 16 MiB RSS in M7.1, budget 150 MB). Test hooks may
set a smaller value.

**Collect.** Of the names a listing hands over, consider those of a segment
that ends past the cursor and starts by `last_seq` (today's filter). Keep the
`CATCH_UP_WINDOW` smallest by `(first, last, key)` in a max-heap: an offered
name either fills the heap or replaces its largest entry when smaller. The
listing's order does not matter (a crypt remote need not list in sequence
order).

**Choose.**

- **No name was dropped:** exactly `cover(kept, cursor, last_seq)`, as today.
- **A name was dropped:** sort the kept names and walk them from `cursor + 1`
  with `cover`'s rules, but without requiring `last_seq` to be reached: a gap,
  an overlap, or a second segment once `last_seq` is reached refuses the
  stream (unreadable, as today). If the walk passes, apply every kept segment
  **except the last**. The catch-up then ends with `Then::Head`, and the next
  head read starts another listing from the new cursor when the head's list
  still does not reach.

**Why the last one is held back.** Let `m` be the largest `first` kept. Every
dropped name has `first >= m`. A dropped name `D` that overlapped an applied
segment `S_i` (not the last) would have `D.first <= S_i.last <
S_(i+1).first <= m`, a contradiction. So no applied segment overlaps any name
in the listing, and the I3 rule (two placements of one sequence are never
chosen silently) holds exactly. With `CATCH_UP_WINDOW >= 2` each window
applies at least one segment, so a catch-up always progresses.

**What changes for the reader.** Memory is bounded by the window whatever the
gap or the history (contract change in 2.5). A gap of `G` segments takes
`ceil(G / (CATCH_UP_WINDOW - 1))` listings, each as long as a full listing of
the stream's log: two for a year of heavy use (about 110,000 publishes), about
twenty for the 1M-segment case. A defect far past the cursor (a gap, an
overlap) used to refuse the whole stream at once; now the valid prefix before
it is applied first and the stream then stops at the defect with the same
`unreadable_revision` row. Applying a contiguous, verified prefix is what a
head-fed cycle does anyway, and registers do not depend on delivery order.

### 2.4 Unit 3 (B11): repair through the listing job, and the slot's turn order

**Repair's streams stage** becomes asynchronous like its own-head stage:

```text
Stage::Streams(queue) -> Stage::Log { stream, bound, job: Option<JobId>, coverage }
```

- `Log` starts `start_list_names("logs/<stream>")` in `Slot::Listing` with the
  label `the repair listing of logs/<stream>/` when the slot's turn comes, then
  polls it on later steps. No step waits for it, and the stage makes no direct
  call for the log.
- `Done`: `listed_names` feeds each name to a **`Coverage`** collector: each
  segment's `(first, last)`, clipped to `1..=bound`, is merged into a
  `BTreeMap<u64, u64>` of disjoint covered ranges. The gaps are its complement
  in `1..=bound`, the same answer as today's `gaps()`. Memory is one entry per
  disjoint fragment: with rclone's per-directory listing, which is sorted,
  that is the number of gaps plus one; in any order it is at most half the
  segments at 16 bytes each, against today's whole `Vec<RemoteEntry>`.
- `Failed`, or unreadable names: the step's error once (as a failed direct
  `list` is today), the listing waits the failed-transfer retry delay, then
  runs again. A repair never gives up, as today.
- The rest of repair is unchanged: `heads/` (one entry per stream), the own
  head's `stat`, and one direct `list` per `objects/<aa>` prefix stay direct
  calls, each bounded by what it lists rather than by history length. At most
  one direct call per step still holds.

**The listing slot's turn order.** `Slot::Listing` now has three users: a
genesis's legacy listing (publish pump), catch-ups (discover pump) and repair
(after discover). The step's pump order would let a chain of catch-up windows
take the slot every time it frees and starve a repair. `Transfers` gains a
first-come queue for this slot:

```rust
fn queue(&mut self, slot: Slot, label: &str);     // idempotent
fn turn(&self, slot: Slot, label: &str, now_ms: i64) -> bool;
   // slot free, and label is the first queued label that may start (retry delay passed)
fn leave(&mut self, slot: Slot, label: &str);     // on start, and when the waiter is dropped
```

The queue outlives steps (unlike `want`, which `begin_step` clears). A
waiter in its retry delay does not block those behind it. Before first
contact only a catch-up can want the slot (genesis lists only once capture has
run, repair only after contact), so C16's wait is never behind another user.
The genesis listing keeps its "never an error" rule.

### 2.5 Durability and contracts

- **No ledger schema change, no wire format change, no remote layout
  change.** Catch-ups, windows, slices and the slot queue are in memory. A
  cursor still moves only in a segment's insert transaction, and a lagging
  stream's head is not marked seen until a cycle has fetched and read it with
  the cursor at its `last_seq`. A runner that dies mid catch-up loses only the
  listing: the next runner reads the unconsumed head and lists again from the
  durable cursor.
- **Remote trait (5.6): no change.** `start_list_names` and `listed_names`
  gain a caller (repair).
- **Contract text changes, made in the same commits:**

| Where | Today | After |
| --- | --- | --- |
| 5.8, "M7.5 review F1" paragraph | After contact a listing that fails, waits out its delay, or finds the slot held stops the stream for the cycle with a `discover_error`; a cycle that only waits for a listing does not hold downloads | A stream's log listing is a catch-up outside the cycle. After contact the cycle completes without it; a listing failure is a `discover_error` once, and a held slot or a retry delay is a wait, not an error, except that a stream whose label still waits a retry delay when its head is read is failed for that cycle. Before contact the cycle waits, as before. After contact no discover state holds downloads. A catch-up keeps the pass unsettled. |
| 5.8, new note (B10) | (none; `docs/sync-engine.md` says "memory grows with the gap") | A catch-up keeps at most `CATCH_UP_WINDOW` (50,000) segment names whatever the gap; a window that dropped names applies all but its last segment and lists again. A cycle applies at most `CATCH_UP_SLICE` (16) of a catch-up's segments after first contact. |
| 5.8, `repair.rs (M5.2)` comment | "One direct remote call per step"; streams listed directly | Each stream's log is listed by a job in `Slot::Listing` and read through `Coverage`; at most one direct call per step remains true for `heads/`, the own head and object prefixes. |
| 5.7, `start_list_names` row | "after first contact a failure, or a slot another listing holds, stops the stream for the cycle (5.8)" | "the engine runs it in `Slot::Listing`, whose turn is first come (5.8); discover and repair use it; a failure waits the retry delay (5.8)" |
| 5.8, `Slot::Listing` users | genesis, discover | genesis, discover catch-ups, repair, in turn order |

`StepReport`, `RepairReport`, `Status` and every public type are unchanged.

## 3. Invariants

| Invariant | How this design keeps it |
| --- | --- |
| Nothing waits for sync (4.12, D10, D11) | No step waits on a listing; the catch-up and repair listings are jobs. The UI and commands are untouched. Cycles stay bounded in length (slices), so polls and other Macs' changes are never held behind a catch-up. |
| C16 first contact | Before contact the cycle stays open for every deferred stream, adopts ready lists whole, and every download is held, exactly as today. `contacted` is still written only when a cycle completes with every stream consumed or unreadable. |
| Lazy fetch, design 4.5 | A joining Mac (before contact) still never downloads a superseded version. After contact superseded downloads are possible and accepted (2.2). |
| I3, no silent second placement | `cover` unchanged for a window that dropped nothing; for one that did, the last kept segment is never applied, which preserves the overlap check exactly (2.3). |
| Durability | No new durable state; cursors and head-seen marks keep their meaning; crash points `AfterSegmentInsert` and the rest are unchanged. |
| Bounded memory | Catch-up: at most 50,000 names. Repair: one range per covered fragment. |
| Idle poll is one call | Unchanged: no catch-up exists when no stream lags. |
| Never-blocks guard | No new lock; nothing outside the engine changes. |

## 4. Tests

Every test waits for a condition with a liveness timeout of at least 30 s
(`support::replica::LIVENESS`, `wait_until`), never on elapsed time.
`MemoryRemote::hold("list:")`, `hold("legacy:")` and holds on a segment's get
key keep jobs running on demand, as `tests/catch_up.rs` does. Red first, per
unit.

**Unit 1 (B12, B9)**, mostly in `crates/brain-sync/tests/catch_up.rs`:

| Test | Checks |
| --- | --- |
| `after_contact_a_held_listing_lets_the_cycle_complete` | With `list:` held after contact, a step reports `checked`, and a change Mac C publishes afterwards is discovered and installed while the listing is still held. `settled` stays false until the listing is released and the stream caught up; the trees then match. |
| `after_contact_a_listing_slot_held_by_a_genesis_is_a_wait` | Rewrites `after_contact_a_listing_slot_held_by_a_genesis_ends_the_stream_for_the_cycle`: no `discover_error` while `legacy:` is held; after release the stream catches up. |
| `after_contact_a_listing_that_keeps_failing_ends_its_stream_and_others_go_on` | Kept: one `discover_error` per failure, head not consumed, other streams install. Adds: a pass started meanwhile settles (no catch-up survives a failure). |
| `a_catch_up_is_applied_in_slices` | Hook slice 2, a catch-up of 10 segments: each completed cycle advances the lagging cursor by at most 2, and Mac C's new change is discovered before the lagging stream finishes. |
| `a_runner_restarted_mid_catch_up_loses_nothing` | Drop the engine while `list:` is held, reopen, release: converges, cursor never goes back. |
| `downloads_go_on_while_a_cycle_fetches_after_contact` | Hold one segment's get key; a winner discovered earlier downloads and installs meanwhile. |
| Before contact (`a_held_log_listing_keeps_a_first_contact_open_but_never_holds_a_step`, `before_first_contact_a_failed_listing_is_reported_and_tried_again`) | Unchanged and green: the cycle waits, nothing installs, a failure is the step's error. |
| `discover::tests::holds_downloads_only_before_contact` (unit) | Truth table over contacted, cycle, catch-up. |

**Unit 2 (B10)**, in `discover/cover.rs` and `tests/catch_up.rs`:

| Test | Checks |
| --- | --- |
| `a_window_that_drops_nothing_picks_what_cover_picks` | Extends `a_gap_picks_what_cover_picks_from_every_name` to `Window`. |
| `a_window_keeps_at_most_its_capacity` | 10,000 names, capacity 100: kept never exceeds 100, chosen is 99 contiguous segments from the cursor. |
| `windows_never_apply_an_overlapping_segment` (seeded property test, `testing::Rng`) | Random valid streams with injected overlaps and gaps, names shuffled. Iterating windows (apply, move the cursor, offer every name again) applies exactly what full `cover` applies when it succeeds; otherwise applies a valid prefix, never a segment that overlaps any name, and refuses at the first defect. |
| `a_long_log_is_listed_keeping_only_the_names_past_the_cursor` | Updated: with hook capacity 8 and 70+ segments, `listing_kept` stays at or below 8, the reader converges, and at least two listings ran (`Recording`). |

**Unit 3 (B11)**, in `repair.rs`, `transfer.rs` and `tests/repair.rs`:

| Test | Checks |
| --- | --- |
| `coverage_equals_gaps_in_any_order` (seeded) | `Coverage` and today's `gaps()` agree for random range sets and permutations; for sorted input the fragment count is at most gaps plus one. |
| `a_held_repair_listing_never_holds_a_step` | `list:` held: steps return, a publish requested meanwhile completes, `repaired` is `None`; after release the report names the same gaps as before the change. |
| `a_failed_repair_listing_is_reported_and_tried_again` | One step error per failure; the report arrives after recovery. |
| `listing_slot_turns_are_first_come` (unit) | Queue order, a waiter in retry delay is skipped, `leave` on drop. |
| `genesis_catch_up_and_repair_take_the_slot_in_turn` | Holds `legacy:` then `list:`; released in turn, the transfer labels show genesis, then the catch-up, then repair. |
| `tests/sync_engine` `commands::repair_*` | Existing binary tests stay green. |

Gate per unit: `cargo test -p brain-sync`, then the milestone gate commands of
plan 2.7 once at the end. The real-B2 harness is not required (no change to
head-fed publishing or polling); the scale harness and the simulation soak
run once at the end. No unit review is required by plan 2.4 (no ledger
schema, wire format or file replacement change); the M7.6 review covers it.

## 5. Docs impact

The AGENTS.md docs-contract row for "`brain sync` itself (... `repair` ...)"
applies to unit 3, and the engine document (design 8, rule 10) to all units.

| File | Change |
| --- | --- |
| `docs/sync-engine.md` | Discover row: catch-ups, `Phase::Deferred`, slices, the window, failures (replaces the M7.5 F1 text and "memory grows with the gap"). Materialize row, step 2: the hold rule of 2.2. Transfers: `Slot::Listing` users and turn order; the failure paragraph. "A failed discover": a held slot is a wait. Repair table, Streams row: job and `Coverage`. |
| `docs/decisions.md` | Amend the row "A listing that grows with history is a job too" (line 7161); add one row: why the catch-up lives outside the cycle and is applied in slices, why downloads are not held after contact, and why a window holds back its last segment. |
| `docs/features.md`, `docs/integrations.md` | `brain sync repair`: its log check runs in the background and shows as a transfer; no timeout on long histories. Check each sentence that calls repair "one direct call". |
| `docs/architecture.md`, `docs/data-model.md` | No change expected (no module seam outside `discover/` and `repair.rs`, no schema); confirm. |
| Plan file | 5.7 and 5.8 as in 2.5; progress file M7.6 rows; Backlog: close B9 to B12. |

## 6. Alternatives rejected

| Alternative | Why not |
| --- | --- |
| Keep the listing in the cycle but let new cycles start beside it | Two cycles would share streams, cursors and the control slot; the cycle's "all streams consumed" meaning, which C16 and `checked` rely on, would be lost. |
| Let the catch-up fetch its own segments outside any cycle | A second fetcher in `ControlDown` with its own insertion and head-seen rules; slices reuse the cycle's fetch, insert and crash-point code unchanged. |
| Persist catch-up state in the ledger | A schema step for state that a re-listing rebuilds; a crash costs one listing. |
| Window by sequence numbers instead of by name count | A segment can span many sequences, so a sequence window neither bounds memory nor guarantees progress without extra rules. |
| Keep only `(first, last)` per name and rebuild keys | Keys carry a content hash that cannot be rebuilt; it saves memory only by a constant factor, which the window already caps. |
| Filter the listing by name prefix in rclone | Filtering is client side within one directory, so it saves no listing time, and the collector already drops names as they stream. |
| Keep holding large downloads while any cycle runs | Recreates B12 for exactly the files that take longest; asked as Q2 in case the owner prefers it during a catch-up only. |
| Give repair its own listing slot | Two concurrent listings of the same bucket for a rare command; the turn order is simpler and fair. |

## 7. Open questions for the owner

| ID | Question | Options | Recommendation |
| --- | --- | --- | --- |
| Q1 | Should a pass, and so `brain sync` typed in a terminal, wait for a catch-up to finish? | Yes, like a large download (this spec) / No: settle and let only discover requests wait | Yes. The catch-up is the remote change the user asked to pull; polls, downloads and other Macs' changes no longer wait on it either way. |
| Q2 | After first contact, may large downloads (over 8 MB) run while a catch-up of the same stream is still being applied? | Yes, nothing held (this spec) / Hold large downloads during a catch-up only | Yes. A catch-up only happens after more than 64 missed publishes; re-downloading a superseded large file then is rare, and holding would delay exactly the slow files. |

## 8. Self-review

Checked against the design and plan section 5:

- Design 4.5 "Discover: one call when idle", lazy fetch, first contact; 4.12 rule and enforcement; 7 budgets (idle poll, Mac A to Mac B under 15 s); D10, D11; C5, C16, C11 (unknown lines still advance the cursor in the insert transaction).
- 5.4: no table or key added or changed; `cursors.head_mtime_ms/head_size` keep the "consumed" meaning.
- 5.5: heads list 64 segments; placement and overlap rules (I3, M7.5 F2) preserved, with the proof in 2.3.
- 5.6, 5.7: no trait change; the `start_list_names` row is amended, not contradicted.
- 5.8: `StepReport` fields unchanged; `checked`, `discover_error` and `settled` meanings stated for the new cases; the F1 paragraph and repair note replaced explicitly; `run_until_settled` still bails on `discover_error`.
- 5.10: runner behavior around `checked`, `discover_error`, idle exit and request completion re-read in `runner/serve.rs` and `runner/failure.rs`; no runner change is needed.
- Contradiction found and resolved while writing: unit 1 alone ("listing outside the cycle") would still hold new cycles during a large ready list, so slices are part of unit 1.
- Contradiction found and resolved: a failed catch-up kept alive after contact would block `settled` forever; failures drop it.
- Tests: none asserts elapsed time; every wait uses `LIVENESS` (at least 30 s).
- No em dashes; files stay under the 400-line production budget (`listing.rs` becomes `catch_up.rs`, `mod.rs` shrinks).
