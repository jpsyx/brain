# Pigeon M1a: Brain Commands Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the `brain` CLI the four non-interactive capabilities Pigeon's tools wrap: one due-date grammar for `tasks add`, `tasks set` and `tasks defer`, `brain project list`, `brain stats`, and `brain search`, each with themed human output and an exact `--json` contract.

**Architecture:** Each capability is a pure core with unit tests written first (`tasks::due_phrase`; `project::{scan, list}`; `stats::{snapshot, files}`; `search::{bucket, matcher, walk, report}`), a thin shell under `src/command/`, clap arguments under `src/cli/`, one integration test through the compiled binary, and the docs the AGENTS.md contract names. The four phases are independent: they share only insert-only edits to the top-level `Cmd`, the bootstrap policy and dispatch, plus one module (`project::scan`) that whichever of Phase 2 or Phase 3 lands first creates.

**Tech Stack:** Rust 2024 (MSRV 1.85), clap 4 derive, chrono 0.4, serde and serde_json, walkdir 2, csv 1, tempfile (dev). No new dependency.

**Spec:** [Pigeon agent design, milestone 1](../specs/2026-12-06-pigeon-agent-design.md): sections 6.1.1 to 6.1.4, the matching rows of sections 8 and 9, and phases 1 to 4 of section 10. The TypeScript half (phases 5 to 11) has its own plan and depends only on the JSON shapes in section 3 below.

---

## 1. Rules for every task

Read these once. Each task repeats the commands it needs.

| Rule | What it means here |
| --- | --- |
| Red/green TDD (AGENTS.md "iron law") | Write the task's failing test first, run it, and see the stated failure before writing production code. For a new item the red is a compile error naming it. Integration tests (Tasks 6, 11, 18, 25) pin behavior already built, so they pass on first run; each has a step that breaks one expected value, watches the test fail, and restores it. |
| One cargo at a time | Never run two cargo commands (build, test, clippy, metadata) at once in this worktree. |
| Gate per task | The task's focused tests, then `cargo fmt`, then `cargo clippy --release --all-targets -- -D warnings`, one after another. The full suite runs in Task 27. |
| Formatting | Code in this plan is complete but not always wrapped the way rustfmt wraps it. Run `cargo fmt` before every commit and stage what it changes. |
| File budget | About 400 lines of production code per `.rs` file (inline `#[cfg(test)]` does not count). `src/tasks/add.rs` ends near 395 after Task 3; no other touched file comes close. |
| Pure/impure split | Every decision is a pure function with unit tests (`resolve_due_phrase`, `record_from_json`, `list`, `task_counts`, `assemble`, `Query::matches`, `file_hits`, `build`, `resolve_query`, every `render_*`). Shells only load, call, and print. |
| Output channels | JSON goes to stdout with `println!`; human output is themed with `Theme` semantic tokens and goes to stderr with `eprint!`, exactly like `brain project show`. Tests use `Theme::dark(false)`. |
| Writing | No em dashes in code, comments, strings, or docs. Before each commit run `git diff --cached -U0 \| grep '^+' \| grep -c $'\xe2\x80\x94'` and expect `0`. Examples use fictional, generic data only. |
| Version | Every commit bumps `version` in the root `Cargo.toml` (see section 2), then runs `cargo metadata --format-version 1 > /dev/null` so `Cargo.lock` follows. Check with `grep -A1 '^name = "brain"$' Cargo.lock`. |
| Commits | One commit per task, conventional subject, a body saying what changed, ending with the line `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`. No push, no pull request, no session or chat links. |
| Phase independence | Phases 1 to 4 can land in any order. Task 8 and Task 13 create the same `src/project/scan.rs`; whichever runs second is skipped by its own first step. Edits to `src/cli/mod.rs`, `src/workspace/bootstrap_policy.rs`, `src/command/dispatch.rs`, `src/command/mod.rs`, `src/lib.rs`, and the docs are insertions next to a fixed anchor, so their order does not matter. |

Commit template (each task gives the exact subject, body, and version):

```bash
git add <the task's files> Cargo.toml Cargo.lock
git commit -F - <<'EOF'
<type>(<scope>): <subject>

<body>

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

## 2. Versions

The crate is at `0.112.78` at plan time. Before 1.0, a commit that adds a user-visible feature bumps the minor version and resets the patch; every other commit (internal code not yet reachable from the CLI, tests, docs) bumps the patch. The numbers assume the phases land in order 1, 2, 3, 4, which skips Task 13. If the order differs, apply the same rule to whatever `Cargo.toml` holds when the task commits.

| Task | Commit | Kind | Version |
| --- | --- | --- | --- |
| 1 | `refactor(tasks)` | internal | 0.112.79 |
| 2 | `feat(tasks)` | internal, not yet reachable | 0.112.80 |
| 3 | `fix(tasks)` | user-visible: `add` reads phrases | 0.113.0 |
| 4 | `feat(tasks)` | user-visible: `set` reads phrases | 0.114.0 |
| 5 | `feat(tasks)` | user-visible: `defer` reads phrases | 0.115.0 |
| 6 | `test(tasks)` | test | 0.115.1 |
| 7 | `docs(tasks)` | docs | 0.115.2 |
| 8 | `feat(project)` | internal | 0.115.3 |
| 9 | `feat(project)` | internal | 0.115.4 |
| 10 | `feat(project)` | user-visible: `brain project list` | 0.116.0 |
| 11 | `test(project)` | test | 0.116.1 |
| 12 | `docs(project)` | docs | 0.116.2 |
| 13 | `feat(project)` | skipped when Task 8 landed | none |
| 14 | `feat(stats)` | internal | 0.116.3 |
| 15 | `feat(stats)` | internal | 0.116.4 |
| 16 | `feat(stats)` | internal | 0.116.5 |
| 17 | `feat(stats)` | user-visible: `brain stats` | 0.117.0 |
| 18 | `test(stats)` | test | 0.117.1 |
| 19 | `docs(stats)` | docs | 0.117.2 |
| 20 | `feat(search)` | internal | 0.117.3 |
| 21 | `feat(search)` | internal | 0.117.4 |
| 22 | `feat(search)` | internal | 0.117.5 |
| 23 | `feat(search)` | internal | 0.117.6 |
| 24 | `feat(search)` | user-visible: `brain search` | 0.118.0 |
| 25 | `test(search)` | test | 0.118.1 |
| 26 | `docs(search)` | docs | 0.118.2 |
| 27 | none | verification only | unchanged |

## 3. Contracts the TypeScript plan depends on

These shapes are fixed. Field names and placements must match exactly; each is pinned by a unit test that compares the serialized string.

| Command | Shape | Pinned by |
| --- | --- | --- |
| `brain tasks add ... --json` | `{"created":[{"id":"T1","name":"...","kind":"task","due":"YYYY-MM-DD"}]}`. `due` is the stored date, or JSON `null` when the row has none. `id`, `name`, `kind` are unchanged and keep their order. | `command::tasks::tests::add_output_is_stable_text_or_json` (Task 3) |
| `brain tasks set <id> ... --json` | `{"task_id":"T4","task_name":"...","kind":"task","changed":[{"field":"due_date","from":"...","to":"..."}],"due":"YYYY-MM-DD"}`. `due` is a new top-level field holding the row's due date after the edit, or `null` when empty. Existing fields are unchanged. | `command::tasks::set::tests::json_keeps_its_fields_and_adds_the_resolved_due_last` (Task 4) |
| `brain project list --json` | `{"total":N,"open":N,"by_status":{"<status>":N},"projects":[{"slug","title","status","priority","due","archived"}]}` | `project::list::tests::the_json_shape_is_the_contract` (Task 9) |
| `brain stats --json` | `{"workspace","date","tasks":{"open","due_today","overdue","mit","waiting","backlog","types"},"habits":{"due_today","done_today"},"projects":{"open","by_status"},"notes":{"projects","areas","resources","archive","capture"},"inbox":{"capture_items","scratch_lines"}}` | `stats::snapshot::tests::the_json_shape_is_the_contract` (Task 16) |
| `brain search <terms> --json` | `{"query","total","truncated","hits":[{"path","line","text","bucket"}]}`; a path-only hit has `"line":null,"text":null` | `search::report::tests::the_json_shape_is_the_contract` (Task 23) |

`by_status` keys are sorted (a `BTreeMap`). `bucket` is one of `projects`, `areas`, `resources`, `capture`, `scratch`, `archive`. `tasks.types` is sorted and never contains `mit`.

## 4. Deviations from the spec and the brief

| # | Spec or brief says | This plan does | Why |
| --- | --- | --- | --- |
| D1 | "Reuse the existing reader used by `brain project show`" (`project::model::load`) | `project list` and `stats` read records with `reindex::projects::parse_project_meta`, the lookup rebuild's tolerant reader, through `project::scan` | `model::load` fails on a record missing any field, and real workspaces hold hand-written records with only `name` and `title` (see `tests/sync_engine/fresh_join.rs`). The tolerant reader lists every project `projects-lookup.csv` lists. Files that are not JSON are named on stderr. |
| D2 | Section 8 lists `docs/features.md` and `docs/data-model.md` for the due-date grammar, and only `docs/features.md` for `project list` | Both also update `docs/architecture.md` (new modules) and `docs/testing.md` (new test files) | AGENTS.md's docs table requires the module list in `architecture.md` and the test layout in `testing.md`. |
| D3 | Section 8: "The tools-first and logic-in-brain choices" go in `docs/decisions.md` | This plan records only the Rust-side choices (one per phase). The tools-first entry belongs to the Pigeon plan's docs phase (spec phase 11) | It describes Pigeon, which this plan does not touch. |
| D4 | Search order: "by bucket (active before `archive/`)" | Bucket order is `projects`, `areas`, `resources`, `capture`, `scratch`, `archive` | The spec fixes only that `archive/` is last; this is the walk order the spec lists, with the root `scratch.md` among the active places. |
| D5 | Search: "every term must appear on the same line, or all in the file's relative path" | A path-only hit is reported only when no line of that file matches | A file with matching lines would otherwise be reported twice. |
| D6 | Stats: "Every number comes from a function that already exists for a view" | Each count runs the views' own pieces (`View::selector`, `selector::matches`, `view_filter`, and the default hide-done, hide-deferred visibility), so `open` leaves out tasks deferred to a later start date | `build_view` itself needs a clap-derived `TaskViewOptions`; composing its predicates gives the same answer as `brain tasks <view> --no-tui` without constructing clap state. `project show`'s "open" (not done, not backlog) includes deferred rows; the docs say which rule `stats` uses. |
| D7 | One integration test "per command" using `tests/support/workspace_cli_support.rs` | Each new test file starts with `#![allow(dead_code)]` before `include!("support/workspace_cli_support.rs")` | The support file is written for `tests/workspace_cli.rs`, which uses every helper; a test crate that uses a few of them would otherwise fail `clippy -D warnings` on dead code. |
| D8 | `brain search` and `brain stats` are read-only | Both use `BootstrapPolicy::ReadyWorkspace`, like `brain project` and `brain tasks` | `ReadOnlyWorkspace` is reserved for literal status probes with their own guards (`tests/status_read_only.rs`). The commands themselves take no lock and contact no remote; bootstrap behaves as for any ordinary command. |

## 5. File structure

| File | Task | Responsibility after this plan |
| --- | --- | --- |
| `src/tasks/due_phrase.rs` (new) | 1, 2 | The one due-date grammar: `resolve_due_phrase`, `resolve_weekday_phrase`, `DUE_PHRASES` |
| `src/tasks/mod.rs` | 1 | Declares `due_phrase` |
| `src/tasks/selector.rs` | 1 | View selector; weekday tokens go through `due_phrase::resolve_weekday_phrase` |
| `src/tasks/add.rs` | 3 | `tasks add` core: resolves `--due`, refuses what it cannot read, `CreatedRow.due` |
| `src/tasks/add/tests.rs` | 3 | Due-phrase and regression tests for `add` |
| `src/command/tasks.rs` | 3 | `format_add_result` test pins `created[].due` |
| `src/tasks/cli.rs` | 3, 4, 5 | Help text for `add --due`, `set --due`, and the defer target |
| `src/tasks/set/plan.rs` | 4 | `plan` resolves `--due` through the grammar; `SetPlan.due` |
| `src/tasks/set/tests.rs` | 4 | Phrase and `due` tests; the rejected phrase becomes `someday` |
| `src/command/tasks/set.rs` | 4 | `SetReport.due` and its JSON test |
| `src/tasks/mutate/defer.rs` | 5 | `When::parse(raw, today)`: `+Nd`, else the shared grammar |
| `src/tasks/mutate/tests/defer.rs` | 5 | Target-parsing tests |
| `src/command/tasks/mutate/mod.rs` | 5 | `run_defer` parses with the session's date |
| `tests/due_phrase_cli.rs` (new) | 6 | `add`, `set`, `defer` through the binary |
| `src/project/scan.rs` (new) | 8 or 13 | Tolerant read of every project record: `ProjectRecord`, `ProjectScan`, `StatusCounts`, `record_from_json`, `scan` |
| `src/project/list.rs` (new) | 9 | Pure `--status` validation, filtering, counting: `ProjectList`, `parse_statuses`, `list` |
| `src/project/mod.rs` | 8 or 13, 9 | Declares `scan` and `list` |
| `src/cli/project.rs` | 10 | `ProjectAction::List`, `ProjectListArgs` |
| `src/command/project.rs` | 10 | `run_list` (no lock), `render_list`, `render_unreadable` |
| `tests/project_list_cli.rs` (new) | 11 | `brain project list` through the binary |
| `src/stats/mod.rs` (new) | 14, 15, 16 | Re-exports and `collect`, the thin loader |
| `src/stats/snapshot.rs` (new) | 14, 16 | Pure counts and assembly: `TaskCounts`, `HabitCounts`, `Snapshot`, `Sources`, `task_counts`, `habit_counts`, `assemble` |
| `src/stats/files.rs` (new) | 15 | Bounded walks: `NoteCounts`, `InboxCounts`, `note_counts`, `inbox_counts`, `WALK_LIMIT` |
| `src/cli/stats.rs` (new) | 17 | `StatsArgs` |
| `src/command/stats.rs` (new) | 17 | Shell and themed summary |
| `tests/stats_cli.rs` (new) | 18 | `brain stats` through the binary |
| `src/search/mod.rs` (new) | 20 to 23 | Re-exports and `run` |
| `src/search/bucket.rs` (new) | 20 | `Bucket`, `Bucket::selected` |
| `src/search/matcher.rs` (new) | 21 | `Query`, `Hit`, `file_hits`, `excerpt` |
| `src/search/walk.rs` (new) | 22 | `collect_hits`, `is_text_file`, `MAX_FILE_BYTES` |
| `src/search/report.rs` (new) | 23 | `Report`, `build`, `DEFAULT_LIMIT` |
| `src/cli/search.rs` (new) | 24 | `NotesSearchArgs` |
| `src/command/search.rs` (new) | 24 | Shell, the no-terms prompt decision, themed rows |
| `tests/search_cli.rs` (new) | 25 | `brain search` through the binary |
| `src/cli/mod.rs` | 17, 24 | `Cmd::Stats`, `Cmd::Search` |
| `src/workspace/bootstrap_policy.rs` | 17, 24 | `Invocation::Stats`, `Invocation::Search` (ready workspace) |
| `src/command/dispatch.rs` | 17, 24 | Routes for both |
| `src/command/mod.rs` | 17, 24 | Declares `stats`, `search` |
| `src/lib.rs` | 14, 20 | Declares `stats`, `search` |
| `docs/features.md` | 7, 12, 19, 26 | Rows and sections for each capability |
| `docs/architecture.md` | 7, 8 or 13, 12, 19, 26 | `tasks/`, `project/`, `stats/`, `search/` module text |
| `docs/data-model.md` | 7 | Task due dates |
| `docs/glossary.md` | 26 | Search command versus search view |
| `docs/decisions.md` | 7, 12, 19, 26 | One decision section per phase |
| `docs/testing.md` | 7, 12, 19, 26 | One test-layout row per phase |

---

## Phase 1: one due-date grammar for add, set, and defer

Spec 6.1.1. Today `tasks set --due` accepts four spellings, `tasks add --due` stores any string (so `--due tomorrow` writes the word `tomorrow` into `due_date`, which every view reads as no date), `tasks defer` has its own `+Nd`/date parser, and the selector has weekday names. This phase moves the selector's weekday arithmetic into a new pure module, grows it into the one grammar, and wires it into all three commands.

### Task 1: Extract the weekday arithmetic into `tasks::due_phrase`

**Files:**
- Create: `src/tasks/due_phrase.rs`
- Modify: `src/tasks/mod.rs:17` (module list)
- Modify: `src/tasks/selector.rs:4`, `src/tasks/selector.rs:41-56`, `src/tasks/selector.rs:68-79`
- Test: `src/tasks/due_phrase.rs` (inline `mod tests`), existing `src/tasks/selector.rs` tests

- [ ] **Step 1: Write the failing test**

Create `src/tasks/due_phrase.rs` with only the module doc and the tests:

```rust
//! The one grammar for a due date a person types.
//!
//! `tasks add --due`, `tasks set --due`, every `tasks defer` target except
//! `+Nd`, and the view selector's weekday tokens all read dates here, so one
//! phrase names one day everywhere.

#[cfg(test)]
mod tests {
    use super::resolve_weekday_phrase;
    use chrono::NaiveDate;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[test]
    fn a_weekday_is_the_next_such_day_with_today_included() {
        // 2026-06-23 is a Tuesday.
        let tuesday = d(2026, 6, 23);
        assert_eq!(resolve_weekday_phrase("friday", tuesday), Some(d(2026, 6, 26)));
        assert_eq!(resolve_weekday_phrase("thurs", tuesday), Some(d(2026, 6, 25)));
        assert_eq!(resolve_weekday_phrase("tue", tuesday), Some(tuesday));
    }

    #[test]
    fn next_weekday_skips_today_and_nothing_else() {
        let tuesday = d(2026, 6, 23);
        assert_eq!(resolve_weekday_phrase("next tuesday", tuesday), Some(d(2026, 6, 30)));
        assert_eq!(resolve_weekday_phrase("next friday", tuesday), Some(d(2026, 6, 26)));
        assert_eq!(resolve_weekday_phrase("next  mon", tuesday), Some(d(2026, 6, 29)));
    }

    #[test]
    fn anything_else_is_not_a_weekday_phrase() {
        let tuesday = d(2026, 6, 23);
        for phrase in ["someday", "next", "next week", "fridays", ""] {
            assert_eq!(resolve_weekday_phrase(phrase, tuesday), None, "{phrase:?}");
        }
    }
}
```

In `src/tasks/mod.rs`, add the module directly below `pub mod doctor;`:

```rust
pub mod doctor;
pub mod due_phrase;
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test --release tasks::due_phrase::`
Expected: FAIL to compile with `error[E0432]: unresolved import `super::resolve_weekday_phrase``.

- [ ] **Step 3: Write the minimal implementation**

In `src/tasks/due_phrase.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// A weekday by its full name or a common abbreviation, lower-case.
fn parse_weekday(day: &str) -> Option<Weekday> {
    match day {
        "monday" | "mon" => Some(Weekday::Mon),
        "tuesday" | "tue" | "tues" => Some(Weekday::Tue),
        "wednesday" | "wed" => Some(Weekday::Wed),
        "thursday" | "thu" | "thur" | "thurs" => Some(Weekday::Thu),
        "friday" | "fri" => Some(Weekday::Fri),
        "saturday" | "sat" => Some(Weekday::Sat),
        "sunday" | "sun" => Some(Weekday::Sun),
        _ => None,
    }
}

/// The next `weekday` from `today`; today itself counts unless `skip_today`.
fn next_weekday(today: NaiveDate, weekday: Weekday, skip_today: bool) -> Option<NaiveDate> {
    let today_idx = i64::from(today.weekday().num_days_from_monday());
    let target_idx = i64::from(weekday.num_days_from_monday());
    let mut diff = target_idx - today_idx;
    if diff < 0 {
        diff += 7;
    }
    if skip_today && diff == 0 {
        diff = 7;
    }
    today.checked_add_signed(Duration::days(diff))
}

/// `friday`, `fri`, or `next friday`, already trimmed and lower-cased. A bare
/// weekday includes today; `next <weekday>` excludes it.
#[must_use]
pub fn resolve_weekday_phrase(phrase: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (skip_today, day) = phrase
        .strip_prefix("next ")
        .map_or((false, phrase), |rest| (true, rest.trim()));
    next_weekday(today, parse_weekday(day)?, skip_today)
}
```

This is the code from `src/tasks/selector.rs:41-56` and `:68-79`, moved; the only change is the checked addition, which returns `None` instead of panicking past the calendar's end.

- [ ] **Step 4: Run the test to verify it passes**

Run: `cargo test --release tasks::due_phrase::`
Expected: PASS, 3 tests.

- [ ] **Step 5: Make the selector use the shared function**

In `src/tasks/selector.rs`, change the chrono import (line 4) from:

```rust
use chrono::{Datelike, Duration, NaiveDate, Weekday};
```

to:

```rust
use chrono::{Datelike, Duration, NaiveDate};
```

Replace lines 41-56 (from `let (next_only, day_str) = lower` through the closing `}` of `if let Some(weekday) = parse_weekday(day_str) { ... }`) with:

```rust
    if let Some(date) = crate::tasks::due_phrase::resolve_weekday_phrase(&lower, today) {
        return Ok(Selector::OnDate(date));
    }
```

Delete the private `fn parse_weekday` (lines 68-79) entirely.

- [ ] **Step 6: Run the selector and grammar tests**

Run: `cargo test --release tasks::selector::`
Expected: PASS, 7 tests (unchanged behavior: `weekday_lands_on_the_nearest_future_occurrence_excluding_today` and `next_weekday_skips_today_when_same_weekday` still pass).

Run: `cargo test --release tasks::due_phrase::`
Expected: PASS, 3 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 7: Commit**

In `Cargo.toml` line 8 set `version = "0.112.79"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/tasks/due_phrase.rs src/tasks/mod.rs src/tasks/selector.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
refactor(tasks): move the selector's weekday arithmetic into due_phrase

The view selector's weekday rule (a bare weekday includes today, next
<weekday> excludes it) now lives in tasks::due_phrase so tasks add, set, and
defer can share it. Selector behavior is unchanged; its tests are the guard.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 2: `resolve_due_phrase`, the shared grammar

**Files:**
- Modify: `src/tasks/due_phrase.rs`
- Test: `src/tasks/due_phrase.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

In `src/tasks/due_phrase.rs`, change the first line of `mod tests` from `use super::resolve_weekday_phrase;` to:

```rust
    use super::{DUE_PHRASES, resolve_due_phrase, resolve_weekday_phrase};
```

and add these tests inside `mod tests`:

```rust
    #[test]
    fn every_documented_form_resolves_against_today() {
        // 2026-08-07 is a Friday.
        let friday = d(2026, 8, 7);
        for (phrase, expected) in [
            ("2026-08-20", d(2026, 8, 20)),
            ("today", friday),
            ("TODAY", friday),
            ("tomorrow", d(2026, 8, 8)),
            ("friday", friday),
            ("fri", friday),
            ("Monday", d(2026, 8, 10)),
            ("next friday", d(2026, 8, 14)),
            ("next mon", d(2026, 8, 10)),
            ("in 1 day", d(2026, 8, 8)),
            ("in 3 days", d(2026, 8, 10)),
            ("in 2 weeks", d(2026, 8, 21)),
            ("  In 1 Week  ", d(2026, 8, 14)),
        ] {
            assert_eq!(
                resolve_due_phrase(phrase, friday).expect(phrase),
                Some(expected),
                "{phrase:?}"
            );
        }
    }

    #[test]
    fn an_empty_phrase_means_no_date() {
        let friday = d(2026, 8, 7);
        for phrase in ["", "   "] {
            assert_eq!(resolve_due_phrase(phrase, friday).expect("empty is valid"), None);
        }
    }

    #[test]
    fn anything_else_is_refused_with_every_accepted_form() {
        let friday = d(2026, 8, 7);
        for phrase in [
            "someday",
            "+3d",
            "in days",
            "in -1 days",
            "in 3 months",
            "2026-13-01",
            "next",
            "next week",
        ] {
            let error = resolve_due_phrase(phrase, friday).expect_err(phrase).to_string();
            assert!(error.contains(&format!("'{phrase}'")), "{error}");
            assert!(error.contains(DUE_PHRASES), "{error}");
        }
    }

    #[test]
    fn a_count_past_the_calendar_is_refused_rather_than_a_panic() {
        assert!(resolve_due_phrase("in 99999999999 weeks", d(2026, 8, 7)).is_err());
    }
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release tasks::due_phrase::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::DUE_PHRASES`, `super::resolve_due_phrase``.

- [ ] **Step 3: Write the minimal implementation**

Replace everything above `#[cfg(test)]` in `src/tasks/due_phrase.rs` with:

```rust
//! The one grammar for a due date a person types.
//!
//! `tasks add --due`, `tasks set --due`, every `tasks defer` target except
//! `+Nd`, and the view selector's weekday tokens all read dates here, so one
//! phrase names one day everywhere. `+Nd` is deliberately not part of it: in
//! `defer` it counts from the task's current due date, and a shared spelling
//! that counted from today elsewhere would mean two different days.

use anyhow::{Result, anyhow};
use chrono::{Datelike, Days, Duration, NaiveDate, Weekday};

/// Every accepted spelling, quoted by each refusal so a caller can correct
/// itself in one try.
pub const DUE_PHRASES: &str = "YYYY-MM-DD, today, tomorrow, a weekday (friday or fri), \
     next <weekday>, in N days, or in N weeks";

/// Resolve what a person typed for a due date against `today`.
///
/// Empty (or blank) means no date: `None`. An ISO date is itself; `today` and
/// `tomorrow` are today and today plus one; a weekday is the next such day
/// with today included; `next <weekday>` excludes today; `in N days` and
/// `in N weeks` add to today. Case and surrounding spaces do not matter.
/// Anything else is an error that lists [`DUE_PHRASES`].
pub fn resolve_due_phrase(raw: &str, today: NaiveDate) -> Result<Option<NaiveDate>> {
    let phrase = raw.trim().to_ascii_lowercase();
    if phrase.is_empty() {
        return Ok(None);
    }
    let resolved = match phrase.as_str() {
        "today" => Some(today),
        "tomorrow" => today.checked_add_days(Days::new(1)),
        _ => NaiveDate::parse_from_str(&phrase, "%Y-%m-%d")
            .ok()
            .or_else(|| resolve_weekday_phrase(&phrase, today))
            .or_else(|| resolve_in_phrase(&phrase, today)),
    };
    resolved.map(Some).ok_or_else(|| {
        anyhow!(
            "invalid due date '{}'; expected {DUE_PHRASES}, or empty for none",
            raw.trim()
        )
    })
}

/// `in N day(s)` or `in N week(s)`, already lower-cased.
fn resolve_in_phrase(phrase: &str, today: NaiveDate) -> Option<NaiveDate> {
    let mut words = phrase.split_whitespace();
    if words.next()? != "in" {
        return None;
    }
    let count: u64 = words.next()?.parse().ok()?;
    let days_per_unit = match words.next()? {
        "day" | "days" => 1,
        "week" | "weeks" => 7,
        _ => return None,
    };
    if words.next().is_some() {
        return None;
    }
    today.checked_add_days(Days::new(count.checked_mul(days_per_unit)?))
}

/// A weekday by its full name or a common abbreviation, lower-case.
fn parse_weekday(day: &str) -> Option<Weekday> {
    match day {
        "monday" | "mon" => Some(Weekday::Mon),
        "tuesday" | "tue" | "tues" => Some(Weekday::Tue),
        "wednesday" | "wed" => Some(Weekday::Wed),
        "thursday" | "thu" | "thur" | "thurs" => Some(Weekday::Thu),
        "friday" | "fri" => Some(Weekday::Fri),
        "saturday" | "sat" => Some(Weekday::Sat),
        "sunday" | "sun" => Some(Weekday::Sun),
        _ => None,
    }
}

/// The next `weekday` from `today`; today itself counts unless `skip_today`.
fn next_weekday(today: NaiveDate, weekday: Weekday, skip_today: bool) -> Option<NaiveDate> {
    let today_idx = i64::from(today.weekday().num_days_from_monday());
    let target_idx = i64::from(weekday.num_days_from_monday());
    let mut diff = target_idx - today_idx;
    if diff < 0 {
        diff += 7;
    }
    if skip_today && diff == 0 {
        diff = 7;
    }
    today.checked_add_signed(Duration::days(diff))
}

/// `friday`, `fri`, or `next friday`, already trimmed and lower-cased. A bare
/// weekday includes today; `next <weekday>` excludes it.
#[must_use]
pub fn resolve_weekday_phrase(phrase: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (skip_today, day) = phrase
        .strip_prefix("next ")
        .map_or((false, phrase), |rest| (true, rest.trim()));
    next_weekday(today, parse_weekday(day)?, skip_today)
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release tasks::due_phrase::`
Expected: PASS, 7 tests.

Run: `cargo test --release tasks::selector::`
Expected: PASS, 7 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.112.80"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/tasks/due_phrase.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(tasks): add resolve_due_phrase, the one due-date grammar

YYYY-MM-DD, today, tomorrow, a weekday (today included), next <weekday>
(today excluded), and in N days or weeks, resolved against an injected
today. Anything else is refused with every accepted form. Not yet wired:
add, set, and defer adopt it in the next commits.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 3: `tasks add` stores the date a phrase names

**Files:**
- Modify: `src/tasks/add.rs:87-92` (`CreatedRow`), `:134-230` (`create_in_root_for_actor_with_today`), `:288-316` (`common_row`)
- Modify: `src/tasks/cli.rs:156-157` (`AddArgs::due` help)
- Modify: `src/command/tasks.rs:320-340` (test)
- Test: `src/tasks/add/tests.rs`, `src/command/tasks.rs`

- [ ] **Step 1: Write the failing tests**

Append to `src/tasks/add/tests.rs`:

```rust
fn member() -> ActorContext {
    serde_json::from_str(
        r#"{"user_id":"test-user","display_name":"Test User","channel":"interactive"}"#,
    )
    .unwrap()
}

/// 2026-08-07 is a Friday.
fn friday() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 8, 7).unwrap()
}

fn chore(name: &str, due: Option<&str>) -> CreateRequest {
    CreateRequest {
        name: name.to_owned(),
        task_type: Some("chores".to_owned()),
        priority: "p2".to_owned(),
        due: due.map(str::to_owned),
        ..CreateRequest::default()
    }
}

#[test]
fn a_due_phrase_is_stored_as_the_date_it_names() {
    // Regression: `--due tomorrow` used to store the word `tomorrow`, which
    // every view reads as no date at all.
    let root = tempdir().unwrap();
    std::fs::create_dir(root.path().join("tasks")).unwrap();
    for (phrase, expected) in [
        ("tomorrow", "2026-08-08"),
        ("next monday", "2026-08-10"),
        ("in 2 weeks", "2026-08-21"),
    ] {
        let request = chore(&format!("Book the car service ({phrase})"), Some(phrase));
        let result =
            create_in_root_for_actor_with_today(root.path(), &member(), &request, friday())
                .unwrap();
        assert_eq!(result.created[0].due.as_deref(), Some(expected), "{phrase}");
        let csv = read_csv(&root.path().join("tasks/tasks.csv")).unwrap();
        assert_eq!(field(csv.rows.last().unwrap(), "due_date"), expected, "{phrase}");
    }
}

#[test]
fn a_task_without_a_due_date_reports_none() {
    let root = tempdir().unwrap();
    std::fs::create_dir(root.path().join("tasks")).unwrap();
    let request = chore("Call the plumber", None);
    let result =
        create_in_root_for_actor_with_today(root.path(), &member(), &request, friday()).unwrap();
    assert_eq!(result.created[0].due, None);
    let csv = read_csv(&root.path().join("tasks/tasks.csv")).unwrap();
    assert_eq!(field(&csv.rows[0], "due_date"), "");
}

#[test]
fn an_unreadable_due_date_is_refused_before_anything_is_written() {
    let root = tempdir().unwrap();
    let request = chore("Renew the passport", Some("someday"));
    let error = create_in_root_for_actor_with_today(root.path(), &member(), &request, friday())
        .unwrap_err()
        .to_string();
    assert!(error.contains("'someday'") && error.contains("YYYY-MM-DD"), "{error}");
    assert!(!root.path().join("tasks").exists());
}
```

In `src/command/tasks.rs`, replace the body of `add_output_is_stable_text_or_json` (inside `mod tests`, around line 326) with:

```rust
    #[test]
    fn add_output_is_stable_text_or_json() {
        let result = CreateResult {
            created: vec![
                CreatedRow {
                    id: "T1".to_owned(),
                    name: "Reply".to_owned(),
                    kind: "task".to_owned(),
                    due: Some("2026-08-08".to_owned()),
                },
                CreatedRow {
                    id: "H2".to_owned(),
                    name: "Walk".to_owned(),
                    kind: "habit".to_owned(),
                    due: None,
                },
            ],
        };
        assert_eq!(format_add_result(&result, false).unwrap(), "T1\nH2");
        assert_eq!(
            format_add_result(&result, true).unwrap(),
            r#"{"created":[{"id":"T1","name":"Reply","kind":"task","due":"2026-08-08"},{"id":"H2","name":"Walk","kind":"habit","due":null}]}"#
        );
    }
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release tasks::add::`
Expected: FAIL to compile with `error[E0609]: no field `due` on type `CreatedRow`` (and `E0560` for the struct literal in `src/command/tasks.rs`).

- [ ] **Step 3: Write the minimal implementation**

In `src/tasks/add.rs`, give `CreatedRow` the field, last so the existing JSON fields keep their order:

```rust
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CreatedRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// The stored due date (`YYYY-MM-DD`), or `None` (JSON `null`) when the
    /// row has none.
    pub due: Option<String>,
}
```

In `create_in_root_for_actor_with_today`, resolve the phrase right after `validate(request)?;` so a refusal happens before the tasks directory is created, and pass it to `common_row`:

```rust
    validate(request)?;
    let due = request
        .due
        .as_deref()
        .map(|raw| crate::tasks::due_phrase::resolve_due_phrase(raw, today))
        .transpose()?
        .flatten()
        .map(|date| date.to_string());
    let tasks_dir = root.join("tasks");
    std::fs::create_dir_all(&tasks_dir)
        .with_context(|| format!("create task directory {}", tasks_dir.display()))?;
    let assigned_to = assignment(root, actor, request.assigned_to.as_deref())?;
    let common = common_row(request, &assigned_to, due.as_deref(), today);
```

In the habit branch, move `due` into the returned row:

```rust
        return Ok(CreateResult {
            created: vec![CreatedRow {
                id,
                name: request.name.clone(),
                kind: "habit".to_owned(),
                due,
            }],
        });
```

In the task loop, clone it per row:

```rust
        created.push(CreatedRow {
            id: id.clone(),
            name,
            kind: "task".to_owned(),
            due: due.clone(),
        });
```

Change `common_row` to take the resolved date and write it:

```rust
fn common_row(
    request: &CreateRequest,
    assigned_to: &str,
    due: Option<&str>,
    today: NaiveDate,
) -> Row {
    let today = today.to_string();
    let mut row = Row::new();
    row.insert("task_uuid".to_owned(), TaskUuid::new().to_string());
    row.insert("task_name".to_owned(), request.name.clone());
    row.insert("status".to_owned(), "not_started".to_owned());
    row.insert("priority".to_owned(), request.priority.clone());
    row.insert("due_date".to_owned(), due.unwrap_or_default().to_owned());
```

(The rest of `common_row` is unchanged.)

In `src/tasks/cli.rs`, document the flag on `AddArgs` (replace the bare `due` field at lines 156-157):

```rust
    /// Due date: YYYY-MM-DD, today, tomorrow, a weekday (friday), next
    /// <weekday>, in N days, or in N weeks. Stored as YYYY-MM-DD.
    #[arg(long)]
    pub due: Option<String>,
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release tasks::add::`
Expected: PASS, 9 tests (6 existing, 3 new).

Run: `cargo test --release command::tasks::tests::`
Expected: PASS, including `add_output_is_stable_text_or_json`.

Run: `cargo test --release tasks::agenda::`
Expected: PASS (the agenda tests call `create_in_root_and_sync` with ISO dates).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.113.0"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/tasks/add.rs src/tasks/add/tests.rs src/tasks/cli.rs src/command/tasks.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
fix(tasks): store the date a tasks add --due phrase names

tasks add --due stored whatever it was given, so --due tomorrow wrote the
word tomorrow into due_date and every view read the row as undated. It now
resolves the phrase through the shared grammar, stores YYYY-MM-DD, refuses
an unreadable phrase before writing anything, and reports each created
row's resolved due (or null) in --json.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 4: `tasks set --due` reads the grammar and `--json` reports `due`

**Files:**
- Modify: `src/tasks/set/plan.rs:58-65` (`SetPlan`), `:133-136`, `:160-186` (end of `plan`, `normalize_due`)
- Modify: `src/command/tasks/set.rs:94-127` (`SetReport`), append a test module
- Modify: `src/tasks/cli.rs:211-213` (`SetArgs::due` help)
- Test: `src/tasks/set/tests.rs`, `src/command/tasks/set.rs`

- [ ] **Step 1: Write the failing tests**

In `src/tasks/set/tests.rs`, in `rejects_an_empty_edit_and_invalid_field_values_without_writing`, change the due case from `"next tuesday"` (which the grammar now accepts) to a phrase it refuses:

```rust
        Edit {
            due: Some("someday".to_owned()),
            ..Edit::default()
        },
```

Append to `src/tasks/set/tests.rs`:

```rust
#[test]
fn accepts_every_due_phrase_and_reports_the_rows_due_after_the_edit() {
    // today() is Friday 2026-08-07; T4 starts due 2026-08-10.
    let root = one_task();
    let due = |phrase: &str| Edit {
        due: Some(phrase.to_owned()),
        ..Edit::default()
    };

    let moved = set_in_root_with_today(root.path(), "T4", &due("next friday"), today()).unwrap();
    assert_eq!(moved.due.as_deref(), Some("2026-08-14"));
    assert_eq!(field(&task_row(root.path()), "due_date"), "2026-08-14");

    let later = set_in_root_with_today(root.path(), "T4", &due("in 2 weeks"), today()).unwrap();
    assert_eq!(later.due.as_deref(), Some("2026-08-21"));

    let renamed = set_in_root_with_today(
        root.path(),
        "T4",
        &Edit {
            name: Some("Fix the rounding bug".to_owned()),
            ..Edit::default()
        },
        today(),
    )
    .unwrap();
    assert_eq!(
        renamed.due.as_deref(),
        Some("2026-08-21"),
        "an edit that leaves the date alone still reports it"
    );

    let cleared = set_in_root_with_today(root.path(), "T4", &due(""), today()).unwrap();
    assert_eq!(cleared.due, None);
}
```

Append to `src/command/tasks/set.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::SetReport;
    use crate::tasks::set::{FieldChange, SetPlan};

    fn moved_to(due: Option<&str>) -> SetPlan {
        SetPlan {
            task_id: "T4".to_owned(),
            task_name: "Book the car service".to_owned(),
            is_habit: false,
            changes: vec![FieldChange {
                column: "due_date".to_owned(),
                before: "2026-08-10".to_owned(),
                after: due.unwrap_or_default().to_owned(),
            }],
            due: due.map(str::to_owned),
        }
    }

    #[test]
    fn json_keeps_its_fields_and_adds_the_resolved_due_last() {
        assert_eq!(
            serde_json::to_string(&SetReport::from(&moved_to(Some("2026-08-14")))).unwrap(),
            r#"{"task_id":"T4","task_name":"Book the car service","kind":"task","changed":[{"field":"due_date","from":"2026-08-10","to":"2026-08-14"}],"due":"2026-08-14"}"#
        );
        assert_eq!(
            serde_json::to_string(&SetReport::from(&moved_to(None))).unwrap(),
            r#"{"task_id":"T4","task_name":"Book the car service","kind":"task","changed":[{"field":"due_date","from":"2026-08-10","to":""}],"due":null}"#
        );
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release tasks::set::`
Expected: FAIL to compile with `error[E0609]: no field `due` on type `SetPlan``.

- [ ] **Step 3: Write the minimal implementation**

In `src/tasks/set/plan.rs`, add the field to `SetPlan` (last, after `changes`):

```rust
/// The planned outcome of one `set`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetPlan {
    pub task_id: String,
    pub task_name: String,
    pub is_habit: bool,
    pub changes: Vec<FieldChange>,
    /// The row's due date after the edit (`YYYY-MM-DD`), or `None` when it
    /// has none. Reported whether or not this edit moved it.
    pub due: Option<String>,
}
```

Replace the `--due` block inside `plan` (currently lines 133-136):

```rust
    if let Some(due) = &edit.due {
        let resolved = crate::tasks::due_phrase::resolve_due_phrase(due, today)?
            .map_or_else(String::new, |date| date.to_string());
        set("due_date", Some(&resolved))?;
    }
```

Replace the final `Ok(SetPlan { ... })` of `plan` with:

```rust
    let due_after = changes
        .iter()
        .find(|change| change.column == "due_date")
        .map_or_else(|| field(row, "due_date"), |change| change.after.clone());
    Ok(SetPlan {
        task_id,
        task_name: field(row, "task_name"),
        is_habit,
        changes,
        due: crate::tasks::complete::parse_date(&due_after).map(|date| date.to_string()),
    })
}
```

Delete the private `fn normalize_due` (lines 168-186) and its doc comment; `resolve_due_phrase` replaces it.

`crate::tasks::complete::parse_date` (`src/tasks/complete/complete_ops.rs:327`, re-exported by `src/tasks/complete/mod.rs:277`) reads `YYYY-MM-DD` and returns `None` for anything else, so a legacy non-date in the row reports `null` rather than breaking the `YYYY-MM-DD` contract.

In `src/command/tasks/set.rs`, add the field to `SetReport` and fill it:

```rust
/// JSON shape for `--json`: the row touched, one entry per changed column,
/// and the row's due date after the edit.
#[derive(serde::Serialize)]
struct SetReport<'a> {
    task_id: &'a str,
    task_name: &'a str,
    kind: &'static str,
    changed: Vec<SetReportChange<'a>>,
    /// `YYYY-MM-DD`, or `null` when the row has no due date.
    due: Option<&'a str>,
}
```

and in `impl<'a> From<&'a crate::tasks::set::SetPlan> for SetReport<'a>`, after the `changed: ...collect(),` field:

```rust
            due: plan.due.as_deref(),
```

In `src/tasks/cli.rs`, update the `SetArgs::due` help (lines 211-213):

```rust
    /// New due date: YYYY-MM-DD, today, tomorrow, a weekday (friday), next
    /// <weekday>, in N days, in N weeks, or empty to clear it.
    #[arg(long)]
    pub due: Option<String>,
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release tasks::set::`
Expected: PASS, 10 tests: 9 in `tasks::set::tests` (8 existing, 1 new) and 1 in `command::tasks::set::tests`, which the filter also matches.

Run: `cargo test --release tasks::agenda::`
Expected: PASS (agenda tests call `set_in_root_and_sync`).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.114.0"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/tasks/set/plan.rs src/tasks/set/tests.rs src/command/tasks/set.rs src/tasks/cli.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(tasks): read tasks set --due through the shared grammar

tasks set --due now takes every due-date phrase (weekdays, next <weekday>,
in N days or weeks) instead of four spellings, and --json gains a top-level
due holding the row's date after the edit, or null. Existing JSON fields are
unchanged.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 5: `tasks defer` keeps `+Nd` and hands every other target to the grammar

**Files:**
- Modify: `src/tasks/mutate/defer.rs:14`, `:22-49` (`When`)
- Modify: `src/command/tasks/mutate/mod.rs:48-61` (`run_defer`)
- Modify: `src/tasks/cli.rs:371-373` (`DeferArgs::when` help)
- Test: `src/tasks/mutate/tests/defer.rs:212-220`

- [ ] **Step 1: Write the failing tests**

In `src/tasks/mutate/tests/defer.rs`, replace `a_relative_push_is_parsed_from_the_cli_spelling` (lines 212-220) with:

```rust
#[test]
fn a_relative_push_is_parsed_from_the_cli_spelling() {
    assert_eq!(When::parse("+7d", today()).expect("parse"), When::Days(7));
    assert_eq!(
        When::parse("2026-09-15", today()).expect("parse"),
        When::On(NaiveDate::from_ymd_opt(2026, 9, 15).expect("date"))
    );
}

#[test]
fn every_other_target_is_a_due_date_phrase_from_today() {
    // today() is Monday 2026-08-24.
    let on = |y, m, d| When::On(NaiveDate::from_ymd_opt(y, m, d).expect("date"));
    assert_eq!(When::parse("tomorrow", today()).expect("parse"), on(2026, 8, 25));
    assert_eq!(When::parse("friday", today()).expect("parse"), on(2026, 8, 28));
    assert_eq!(When::parse("next monday", today()).expect("parse"), on(2026, 8, 31));
    assert_eq!(When::parse("in 2 weeks", today()).expect("parse"), on(2026, 9, 7));
}

#[test]
fn an_unknown_target_names_both_spellings() {
    for raw in ["someday", "+xd", ""] {
        let error = When::parse(raw, today()).expect_err(raw).to_string();
        assert!(error.contains("+Nd") && error.contains("next <weekday>"), "{error}");
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release tasks::mutate::tests::defer::`
Expected: FAIL to compile with `error[E0061]: this function takes 1 argument but 2 arguments were supplied` for `When::parse`.

- [ ] **Step 3: Write the minimal implementation**

In `src/tasks/mutate/defer.rs`, add the grammar import next to the existing `use` lines:

```rust
use crate::tasks::due_phrase::{DUE_PHRASES, resolve_due_phrase};
```

Replace the `When` type's doc and `impl When` (lines 22-49) with:

```rust
/// Where to push the task to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum When {
    /// `+Nd`: N days past the row's own due date (or today, if it has none).
    Days(u32),
    /// A date resolved from a due-date phrase.
    On(NaiveDate),
}

impl When {
    /// Parse the CLI spelling. `+Nd` is defer's own and counts from the row's
    /// due date; every other target is a due-date phrase resolved against
    /// `today` by the shared grammar, which never guesses.
    pub(crate) fn parse(raw: &str, today: NaiveDate) -> Result<Self> {
        let raw = raw.trim();
        if let Some(days) = raw.strip_prefix('+').and_then(|rest| {
            rest.strip_suffix('d')
                .filter(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
        }) {
            return days
                .parse()
                .map(Self::Days)
                .map_err(|error| anyhow!("'{raw}' is not a day count: {error}"));
        }
        resolve_due_phrase(raw, today)
            .ok()
            .flatten()
            .map(Self::On)
            .ok_or_else(|| anyhow!("unknown defer target '{raw}'; expected +Nd or {DUE_PHRASES}"))
    }
}
```

`bail` is still used by `defer_in_root`, so the `anyhow` import (line 14) is unchanged.

In `src/command/tasks/mutate/mod.rs`, parse with the session's date so the lock and the target share one clock read:

```rust
pub(super) fn run_defer(context: &CommandContext, args: &DeferArgs) -> Result<()> {
    let session = open(context)?;
    let when = defer::When::parse(&args.when, session.today)?;
    let (result, _) = defer::defer_in_root(
        context.workspace.root(),
        &session.targets,
        &args.id,
        when,
        args.no_count,
        session.today,
    )?;
    eprint!("{}", report::deferred(&result, Theme::active()));
    Ok(())
}
```

In `src/tasks/cli.rs`, update the `DeferArgs::when` help (lines 371-373):

```rust
    /// `+Nd` to push N days past its current due date, or a due-date phrase:
    /// YYYY-MM-DD, today, tomorrow, a weekday, next <weekday>, in N days, or
    /// in N weeks.
    pub when: String,
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release tasks::mutate::tests::defer::`
Expected: PASS, 11 tests (8 unchanged, plus the 3 that replace the old parsing test).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.115.0"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/tasks/mutate/defer.rs src/tasks/mutate/tests/defer.rs src/command/tasks/mutate/mod.rs src/tasks/cli.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(tasks): let tasks defer take any due-date phrase

+Nd keeps its meaning (N days past the task's current due date). Every
other target now goes through the shared grammar, so defer accepts
weekdays, next <weekday>, and in N days or weeks, and refuses anything else
with both spellings listed.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 6: Integration test: add, set, and defer through the binary

**Files:**
- Create: `tests/due_phrase_cli.rs`

- [ ] **Step 1: Write the test**

Create `tests/due_phrase_cli.rs`:

```rust
//! `tasks add`, `tasks set`, and `tasks defer` read one due-date grammar
//! through the compiled binary and store the day a phrase names.
#![allow(dead_code)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` whose task commands can run: a stand-in
/// renderer satisfies the `markdown-to-pdf` gate the task routes cross.
#[cfg(unix)]
fn task_ready_workspace(fixture: &Fixture) -> PathBuf {
    let root = fixture.home.path().join("scratch");
    assert_success(&fixture.run(&[
        "workspace",
        "create",
        "--name",
        "scratch",
        "--root",
        path_arg(&root),
    ]));
    fixture.make_ready("scratch");
    let renderer = fixture.current_dir.path().join("markdown-to-pdf");
    fake_markdown_to_pdf(&renderer);
    let mut registry = fixture.registry();
    registry
        .workspaces
        .get_mut(&name("scratch"))
        .expect("the scratch record")
        .env
        .insert(
            "markdown_to_pdf_path".to_owned(),
            serde_json::json!(renderer),
        );
    RegistryStore::from_path(fixture.registry_path())
        .replace(&registry)
        .expect("save the renderer path");
    root
}

fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

fn stdout_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).expect("one JSON object on stdout")
}

/// The stored `due_date` of one task row, read the way any CSV reader would.
fn due_of(root: &Path, id: &str) -> String {
    let mut reader = csv::Reader::from_path(root.join("tasks/tasks.csv")).expect("tasks.csv");
    let header = reader.headers().expect("a header").clone();
    let id_at = header.iter().position(|c| c == "task_id").expect("task_id");
    let due_at = header.iter().position(|c| c == "due_date").expect("due_date");
    reader
        .records()
        .map(|record| record.expect("a row"))
        .find(|record| &record[id_at] == id)
        .map(|record| record[due_at].to_owned())
        .expect("the row")
}

#[cfg(unix)]
#[test]
fn add_set_and_defer_store_the_day_a_phrase_names() {
    let fixture = Fixture::new();
    let root = task_ready_workspace(&fixture);
    let start = today();

    let added = fixture.run(&[
        "tasks", "add", "--name", "Book the car service", "--type", "chores", "--priority",
        "p2", "--due", "tomorrow", "--json", "-w", "scratch",
    ]);
    assert_success(&added);
    let added_json = stdout_json(&added);
    let created = &added_json["created"][0];
    let id = created["id"].as_str().expect("an id").to_owned();
    let added_due = created["due"].as_str().expect("a resolved due").to_owned();
    assert_eq!(due_of(&root, &id), added_due, "the CSV holds the date, never the word");

    let set = fixture.run(&[
        "tasks", "set", &id, "--due", "in 2 weeks", "--json", "-w", "scratch",
    ]);
    assert_success(&set);
    let set_due = stdout_json(&set)["due"].as_str().expect("a resolved due").to_owned();
    assert_eq!(due_of(&root, &id), set_due);

    assert_success(&fixture.run(&["tasks", "defer", &id, "in 3 days", "-w", "scratch"]));
    let deferred_due = due_of(&root, &id);

    if today() != start {
        // Midnight passed mid-test: each phrase resolved against its own day.
        return;
    }
    assert_eq!(added_due, (start + chrono::Days::new(1)).to_string());
    assert_eq!(set_due, (start + chrono::Days::new(14)).to_string());
    assert_eq!(deferred_due, (start + chrono::Days::new(3)).to_string());
}

#[cfg(unix)]
#[test]
fn an_unreadable_due_date_is_refused_and_nothing_is_added() {
    let fixture = Fixture::new();
    let root = task_ready_workspace(&fixture);

    let refused = fixture.run(&[
        "tasks", "add", "--name", "Renew the passport", "--type", "chores", "--priority",
        "p2", "--due", "someday", "-w", "scratch",
    ]);

    assert_failure_contains(&refused, &["'someday'", "YYYY-MM-DD", "next <weekday>"]);
    let tasks = std::fs::read_to_string(root.join("tasks/tasks.csv")).unwrap_or_default();
    assert!(!tasks.contains("Renew the passport"), "{tasks}");
}
```

Helpers used from `tests/support/workspace_cli_support.rs`: `Fixture::{new, run, registry, registry_path, make_ready}` (lines 16-74), `assert_success` (line 79), `assert_failure_contains` (line 89), `path_arg` (line 104), `fake_markdown_to_pdf` (line 109), `name` (line 75). The renderer setup mirrors `tests/workspace_cli_sections/list_and_remove.rs:79-94`.

- [ ] **Step 2: Run the test**

Run: `cargo test --release --test due_phrase_cli`
Expected: PASS, 2 tests.

- [ ] **Step 3: Watch it fail once, then restore**

Temporarily change `(start + chrono::Days::new(1))` to `(start + chrono::Days::new(2))` and rerun `cargo test --release --test due_phrase_cli`.
Expected: FAIL in `add_set_and_defer_store_the_day_a_phrase_names` with an `assert_eq!` mismatch on the dates. Restore `Days::new(1)` and rerun; expected: PASS.

- [ ] **Step 4: Lint**

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.115.1"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add tests/due_phrase_cli.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
test(tasks): pin the due-date grammar through the compiled binary

tasks add --due tomorrow stores a date and reports it in --json, tasks set
--due "in 2 weeks" and tasks defer "in 3 days" land on the days they name,
and an unreadable phrase is refused with the accepted forms and adds
nothing.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 7: Document the due-date grammar

**Files:**
- Modify: `docs/features.md` (rows at lines 442, 443, 446; a new section before the `brain config` heading at line 527)
- Modify: `docs/data-model.md` (new section before `## Agenda document` at line 1251)
- Modify: `docs/architecture.md` (the `tasks/` module paragraph)
- Modify: `docs/decisions.md` (append)
- Modify: `docs/testing.md` (row after `tests/verbose_cli.rs` at line 1635)

- [ ] **Step 1: Update `docs/features.md`**

Make five in-row replacements. Each old text occurs exactly once in the file.

In the `brain tasks add` row (line 442), replace:

```markdown
Use `--json` for automation; plain output prints each created ID.
```

with:

```markdown
`--due` takes any [due-date phrase](#due-date-phrases) and stores the resolved `YYYY-MM-DD`; a phrase Brain cannot read is refused before anything is written. Use `--json` for automation (each created row carries its resolved `due`, or `null`); plain output prints each created ID.
```

In the `brain tasks set` row (line 443), replace:

```markdown
`--due` takes `YYYY-MM-DD`, `today`, `tomorrow`, or empty to clear.
```

with:

```markdown
`--due` takes any [due-date phrase](#due-date-phrases), or empty to clear.
```

and in the same row replace:

```markdown
Reports each `before → after`; `--json` for automation, and a no-op edit writes nothing.
```

with:

```markdown
Reports each `before → after`; `--json` for automation (it adds a top-level `due`, the row's date after the edit or `null`), and a no-op edit writes nothing.
```

In the `brain tasks defer` row (line 446), replace the command cell:

```markdown
| `brain tasks defer <id> <+Nd\|YYYY-MM-DD> [--no-count]` |
```

with:

```markdown
| `brain tasks defer <id> <+Nd\|phrase> [--no-count]` |
```

and in the same row replace:

```markdown
defers for free, as does `--no-count`. Later chunks
```

with:

```markdown
defers for free, as does `--no-count`. `+Nd` counts from the task's current due date (or today when it has none); any other target is a [due-date phrase](#due-date-phrases). Later chunks
```

Insert this section immediately before the `brain config` heading (line 527):

```markdown
### Due-date phrases

`brain tasks add --due`, `brain tasks set --due`, and `brain tasks defer` read
one grammar, resolved against today's local date:

| Phrase | Means |
| --- | --- |
| `YYYY-MM-DD` | That date |
| `today`, `tomorrow` | Today, and today plus one day |
| a weekday (`friday`, `fri`) | The next such day, today included |
| `next <weekday>` | The next such day, today excluded |
| `in N days`, `in N weeks` | Today plus N days or weeks (`in 1 day` and `in 1 week` work too) |
| empty | No due date on `add`; clears the date on `set` |

Case and surrounding spaces do not matter. Anything else is refused with the
list above, so a word such as `someday` never lands in `due_date`; the CSV
always stores the resolved `YYYY-MM-DD`. `defer` also takes `+Nd`, which counts
N days from the task's current due date (or today when it has none). `+Nd` is
not part of the shared grammar, so it never means two things. The tasks view
selector (`brain tasks friday`) reads weekday names with the same rule.
```

- [ ] **Step 2: Update `docs/data-model.md`**

Insert immediately before the `## Agenda document` heading (line 1251):

```markdown
## Task due dates (`tasks/due_phrase.rs`)

`due_date` in `tasks.csv` and `habits.csv` holds an ISO `YYYY-MM-DD` date or
nothing. Every writer resolves what a person typed before it writes:
`tasks add --due`, `tasks set --due`, and every `tasks defer` target except
`+Nd` go through `resolve_due_phrase(raw, today) -> Result<Option<NaiveDate>>`,
which returns the date, `None` for an empty phrase, or an error that lists the
accepted forms (`DUE_PHRASES`). The readers (`task::load`'s `parse_date_field`,
`complete::parse_date`) treat any other value as no date at all, which is why a
stored word such as `tomorrow` used to drop a task out of every dated view.

The weekday arithmetic is one function, `resolve_weekday_phrase`: a bare
weekday is the next such day with today included, and `next <weekday>`
excludes today. The view selector reads weekday tokens through it, so
`brain tasks friday` and `brain tasks add --due friday` name the same day.

`tasks add --json` gives each created row a `due` (`YYYY-MM-DD` or `null`);
`tasks set --json` adds a top-level `due`, the row's date after the edit or
`null`.
```

- [ ] **Step 3: Update `docs/architecture.md`**

In the `tasks/` module paragraph (under `## Modules`), replace:

```markdown
`selector` (date parsing),
```

with:

```markdown
`selector` (the view selector's date tokens), `due_phrase` (the one due-date
grammar `tasks add`, `set`, and `defer` share with the selector's weekday
names),
```

- [ ] **Step 4: Update `docs/decisions.md`**

Append at the end of the file:

```markdown
## One due-date grammar, and `+Nd` stays defer's own

`tasks add --due` stored whatever it was given, `tasks set --due` took four
spellings, `tasks defer` took two, and the view selector took weekday names. A
small model writing `--due tomorrow` put the word `tomorrow` in `due_date`,
which every view reads as no date.

| Choice | Why |
| --- | --- |
| One pure `resolve_due_phrase` owns every spelling, and `add` refuses what it cannot read | Code decides dates, never the model and never a guess. A refusal that lists the accepted forms turns a bad call into one corrected retry instead of a row no view shows. |
| The forms are ISO dates, `today`, `tomorrow`, weekday names, `next <weekday>`, and `in N days` or `in N weeks` | They cover the phrases recorded requests use, and each has exactly one reading. Phrases such as "next week" or "end of month" have more than one, so they are refused rather than guessed. |
| A bare weekday includes today; `next <weekday>` excludes it | It is the selector's existing rule, and keeping it means `brain tasks friday` and `--due friday` agree. |
| `+Nd` is not part of the shared grammar | In `defer` it counts from the task's current due date. Shared, it would count from today somewhere else, and one spelling would mean two days. |
| The JSON of `add` and `set` echoes the resolved `due` | A caller can show the weekday a phrase landed on, so a wrong date is visible in the answer rather than discovered later. |
```

- [ ] **Step 5: Update `docs/testing.md`**

Insert this row immediately after the `tests/verbose_cli.rs` row of the Test layout table (line 1635):

```markdown
| `tests/due_phrase_cli.rs` + `tasks::due_phrase`, `tasks::add`, `tasks::set`, and `tasks::mutate::tests::defer` tests | One due-date grammar: every accepted form against a fixed Friday, refusal that lists the accepted forms, the selector's weekday rule shared rather than copied, `add` storing the resolved date (the `--due tomorrow` regression) and refusing an unreadable phrase before any write, `set` and `defer` resolving phrases while `+Nd` keeps counting from the row's due date, and the `due` fields of `add --json` and `set --json`. Through the compiled binary, `add`, `set`, and `defer` store the day a phrase names. |
```

- [ ] **Step 6: Check the docs contract tests**

Run: `cargo test --release --test workspace_docs`
Expected: PASS (no pinned sentence was edited).

- [ ] **Step 7: Commit**

In `Cargo.toml` line 8 set `version = "0.115.2"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add docs/features.md docs/data-model.md docs/architecture.md docs/decisions.md docs/testing.md Cargo.toml Cargo.lock
git commit -F - <<'EOF'
docs(tasks): document the one due-date grammar

Features gains the phrase table and the add, set, and defer rows say what
they accept and report; the data model, architecture, decisions, and test
layout record the shared resolver, the selector sharing it, and why +Nd
stays defer's own.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

---

## Phase 2: `brain project list`

Spec 6.1.3. A tolerant scan of every project record (shared with `brain stats`), a pure filter and count, a read-only command that takes no lock, a themed table for people, and the JSON contract for Pigeon's `projects_list`.

### Task 8: `project::scan`, every project record at once

**Files:**
- Create: `src/project/scan.rs`
- Modify: `src/project/mod.rs:13` (module list)
- Modify: `docs/architecture.md` (the `project/` module paragraph)
- Test: `src/project/scan.rs` (inline `mod tests`)

- [ ] **Step 1: Skip this task if Phase 3 already created the module**

Run: `test -f src/project/scan.rs && echo present || echo absent`
If it prints `present`, Task 13 already landed this exact module. Run `cargo test --release project::scan::` (expected: PASS, 5 tests) and go straight to Task 9 without a commit. If it prints `absent`, continue.

- [ ] **Step 2: Write the failing tests**

Create `src/project/scan.rs` with only the module doc and the tests:

```rust
//! Every project record at once, for listings and counts.
//!
//! Records are read the way the lookup rebuild reads them
//! (`reindex::projects`): a record missing a field still lists, with that
//! field empty and a missing `due` reading `none`, because a hand-written
//! `.METADATA.json` is still a project. A file that is not JSON is reported
//! back instead of failing the scan.

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ProjectRecord, ProjectScan, StatusCounts, record_from_json, scan};

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    fn record(slug: &str, status: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: format!("Title of {slug}"),
            status: status.to_owned(),
            priority: "p2".to_owned(),
            due: "none".to_owned(),
            archived: false,
        }
    }

    #[test]
    fn a_record_keeps_its_fields_and_a_missing_due_reads_none() {
        let found = record_from_json(
            "home__launch-newsletter",
            r#"{"name":"home__launch-newsletter","title":" Launch the newsletter ","status":"in-progress","priority":"p1","tasks":[]}"#,
            false,
        )
        .expect("valid JSON");
        assert_eq!(
            found,
            ProjectRecord {
                slug: "home__launch-newsletter".to_owned(),
                title: "Launch the newsletter".to_owned(),
                status: "in-progress".to_owned(),
                priority: "p1".to_owned(),
                due: "none".to_owned(),
                archived: false,
            }
        );
    }

    #[test]
    fn text_that_is_not_json_is_no_record() {
        assert_eq!(record_from_json("home__broken", "{", false), None);
    }

    #[test]
    fn open_is_every_status_but_done_and_the_tally_is_per_status() {
        let counts = StatusCounts::of(&[
            record("home__a", "in-progress"),
            record("home__b", "done"),
            record("home__c", "in-progress"),
        ]);
        assert_eq!(counts.open, 2);
        assert_eq!(
            counts.by_status.into_iter().collect::<Vec<_>>(),
            vec![("done".to_owned(), 1), ("in-progress".to_owned(), 2)]
        );
    }

    #[test]
    fn a_scan_lists_active_projects_by_slug_and_archived_ones_only_when_asked() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let meta = |title: &str, status: &str| {
            format!(r#"{{"title":"{title}","status":"{status}","priority":"p2","due":"none"}}"#)
        };
        write(root, "projects/home__paint-the-shed/.METADATA.json", &meta("Paint the shed", "done"));
        write(root, "projects/home__fix-the-gate/.METADATA.json", &meta("Fix the garden gate", "not-started"));
        write(root, "archive/projects/home__old-blog/.METADATA.json", &meta("Retire the old blog", "done"));
        write(root, "projects/home__broken/.METADATA.json", "{");
        write(root, "projects/.drafts/.METADATA.json", &meta("Hidden draft", "done"));
        write(root, "projects/home__no-record/README.md", "# Not a project yet\n");
        write(root, "projects/projects-lookup.csv", "name,namespace,title,status,priority,due,directory\n");
        let slugs = |found: &ProjectScan| {
            found.records.iter().map(|record| record.slug.clone()).collect::<Vec<_>>()
        };

        let active = scan(root, false).expect("scan");
        assert_eq!(slugs(&active), ["home__fix-the-gate", "home__paint-the-shed"]);
        assert_eq!(active.unreadable, ["projects/home__broken/.METADATA.json"]);

        let all = scan(root, true).expect("scan with the archive");
        assert_eq!(
            slugs(&all),
            ["home__fix-the-gate", "home__paint-the-shed", "home__old-blog"]
        );
        assert!(all.records[2].archived);
    }

    #[test]
    fn a_workspace_without_projects_scans_empty() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(scan(temp.path(), true).expect("scan"), ProjectScan::default());
    }
}
```

In `src/project/mod.rs`, add the module directly below `pub(crate) mod model;`:

```rust
pub(crate) mod model;
pub mod scan;
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cargo test --release project::scan::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::ProjectRecord`, `super::ProjectScan`, `super::StatusCounts`, `super::record_from_json`, `super::scan``.

- [ ] **Step 4: Write the minimal implementation**

In `src/project/scan.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

/// One project as a listing shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectRecord {
    /// The folder name, `<namespace>__<outcome>`.
    pub slug: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    /// `YYYY-MM-DD`, or `none`.
    pub due: String,
    /// Whether it lives under `archive/projects/`.
    pub archived: bool,
}

/// What one scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectScan {
    /// Active projects first, then archived ones, each group by slug.
    pub records: Vec<ProjectRecord>,
    /// Root-relative paths of `.METADATA.json` files that are not JSON.
    pub unreadable: Vec<String>,
}

/// "Open" is any status other than `done`; the tally is per stored status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StatusCounts {
    pub open: usize,
    pub by_status: BTreeMap<String, usize>,
}

impl StatusCounts {
    #[must_use]
    pub fn of(records: &[ProjectRecord]) -> Self {
        let mut counts = Self::default();
        for record in records {
            if record.status != "done" {
                counts.open += 1;
            }
            *counts.by_status.entry(record.status.clone()).or_insert(0) += 1;
        }
        counts
    }
}

/// One record from its folder name and metadata text; `None` when the text
/// is not JSON.
#[must_use]
pub fn record_from_json(slug: &str, json: &str, archived: bool) -> Option<ProjectRecord> {
    let meta = crate::reindex::projects::parse_project_meta(json)?;
    let due = meta.due.trim();
    Some(ProjectRecord {
        slug: slug.to_owned(),
        title: meta.title.trim().to_owned(),
        status: meta.status.trim().to_owned(),
        priority: meta.priority.trim().to_owned(),
        due: if due.is_empty() {
            super::model::NO_DUE.to_owned()
        } else {
            due.to_owned()
        },
        archived,
    })
}

/// Every project under `projects/`, plus `archive/projects/` when
/// `include_archived` is set. Dotted names and folders without a
/// `.METADATA.json` are not projects and are skipped.
pub fn scan(root: &Path, include_archived: bool) -> Result<ProjectScan> {
    let mut found = ProjectScan::default();
    let places: &[(&str, bool)] = if include_archived {
        &[("projects", false), ("archive/projects", true)]
    } else {
        &[("projects", false)]
    };
    for &(relative, archived) in places {
        let directory = root.join(relative);
        if !directory.is_dir() {
            continue;
        }
        let entries = std::fs::read_dir(&directory)
            .with_context(|| format!("read {}", directory.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("read {}", directory.display()))?;
            let Some(slug) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if slug.starts_with('.') || !entry.path().is_dir() {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(super::model::metadata_path(&entry.path()))
            else {
                continue;
            };
            if let Some(record) = record_from_json(&slug, &text, archived) {
                found.records.push(record);
                continue;
            }
            found
                .unreadable
                .push(format!("{relative}/{slug}/.METADATA.json"));
        }
    }
    found.records.sort_by(|left, right| {
        left.archived
            .cmp(&right.archived)
            .then_with(|| left.slug.cmp(&right.slug))
    });
    found.unreadable.sort();
    Ok(found)
}
```

Existing items used: `reindex::projects::parse_project_meta` (`src/reindex/projects.rs:37`, every field defaults), `project::model::NO_DUE` (`src/project/model.rs:28`), `project::model::metadata_path` (`src/project/model.rs:140`).

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test --release project::scan::`
Expected: PASS, 5 tests.

- [ ] **Step 6: Record the module in `docs/architecture.md`**

In the `project/` module paragraph (under `## Modules`), replace:

```markdown
The PARA project record: `model` (the `.METADATA.json` schema, its validators,
and the README template) and the mutations over it (`create`, `set`, `archive`,
`show`).
```

with:

```markdown
The PARA project record: `model` (the `.METADATA.json` schema, its validators,
and the README template), the mutations over it (`create`, `set`, `archive`,
`show`), and `scan` (every record under `projects/` and, when asked,
`archive/projects/`, read tolerantly through
`reindex::projects::parse_project_meta`, with `StatusCounts`, the open and
by-status tally).
```

- [ ] **Step 7: Lint**

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 8: Commit**

In `Cargo.toml` line 8 set `version = "0.115.3"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/project/scan.rs src/project/mod.rs docs/architecture.md Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(project): scan every project record the way the lookup reads it

project::scan reads projects/ (and archive/projects/ when asked) with the
lookup rebuild's tolerant parser, so a hand-written record missing a field
still lists, and reports files that are not JSON instead of failing.
StatusCounts is the open and by-status tally project list and stats share.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 9: `project::list`, the pure filter and counts

**Files:**
- Create: `src/project/list.rs`
- Modify: `src/project/mod.rs` (module list)
- Test: `src/project/list.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/project/list.rs` with only the module doc and the tests:

```rust
//! `brain project list`: which projects to show and how to count them.

#[cfg(test)]
mod tests {
    use super::{list, parse_statuses};
    use crate::project::scan::ProjectRecord;

    fn record(slug: &str, title: &str, status: &str, priority: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: title.to_owned(),
            status: status.to_owned(),
            priority: priority.to_owned(),
            due: "none".to_owned(),
            archived: false,
        }
    }

    fn records() -> Vec<ProjectRecord> {
        vec![
            record("home__fix-the-gate", "Fix the garden gate", "not-started", "p3"),
            record("home__launch-newsletter", "Launch the newsletter", "in-progress", "p1"),
            record("home__paint-the-shed", "Paint the shed", "done", "p2"),
        ]
    }

    #[test]
    fn with_no_status_every_project_lists_and_counts() {
        let listed = list(records(), &[]);
        assert_eq!((listed.total, listed.open, listed.projects.len()), (3, 2, 3));
        assert_eq!(listed.by_status.get("done"), Some(&1));
    }

    #[test]
    fn statuses_narrow_the_list_and_the_counts_describe_what_is_listed() {
        let listed = list(records(), &["done".to_owned(), "not-started".to_owned()]);
        assert_eq!(
            listed
                .projects
                .iter()
                .map(|project| project.slug.as_str())
                .collect::<Vec<_>>(),
            ["home__fix-the-gate", "home__paint-the-shed"]
        );
        assert_eq!((listed.total, listed.open), (2, 1));
        assert_eq!(listed.by_status.len(), 2);
    }

    #[test]
    fn the_json_shape_is_the_contract() {
        let listed = list(
            vec![record("home__fix-the-gate", "Fix the garden gate", "not-started", "p3")],
            &[],
        );
        assert_eq!(
            serde_json::to_string(&listed).expect("serialize"),
            r#"{"total":1,"open":1,"by_status":{"not-started":1},"projects":[{"slug":"home__fix-the-gate","title":"Fix the garden gate","status":"not-started","priority":"p3","due":"none","archived":false}]}"#
        );
    }

    #[test]
    fn statuses_are_validated_and_repeats_dropped() {
        assert_eq!(
            parse_statuses(&["done".to_owned(), " done ".to_owned(), "blocked".to_owned()])
                .expect("valid statuses"),
            ["done", "blocked"]
        );
        let error = parse_statuses(&["paused".to_owned()])
            .expect_err("an unknown status")
            .to_string();
        assert!(
            error.contains("not-started, in-progress, blocked, extracting-ips, done"),
            "{error}"
        );
    }
}
```

In `src/project/mod.rs`, add the module directly above `pub(crate) mod model;`:

```rust
pub mod list;
pub(crate) mod model;
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release project::list::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::list`, `super::parse_statuses``.

- [ ] **Step 3: Write the minimal implementation**

In `src/project/list.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::scan::{ProjectRecord, StatusCounts};

/// What `brain project list` prints. The counts describe exactly `projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectList {
    pub total: usize,
    /// Listed projects whose status is not `done`.
    pub open: usize,
    pub by_status: BTreeMap<String, usize>,
    pub projects: Vec<ProjectRecord>,
}

/// Validate each `--status`, keeping the order given and dropping repeats.
pub fn parse_statuses(raw: &[String]) -> Result<Vec<String>> {
    let mut statuses = Vec::new();
    for value in raw {
        let status = super::model::validate_status(value)?;
        if !statuses.contains(&status) {
            statuses.push(status);
        }
    }
    Ok(statuses)
}

/// Keep the records whose status is one of `statuses` (every record when it
/// is empty) and count what is kept.
#[must_use]
pub fn list(records: Vec<ProjectRecord>, statuses: &[String]) -> ProjectList {
    let projects: Vec<ProjectRecord> = records
        .into_iter()
        .filter(|record| statuses.is_empty() || statuses.contains(&record.status))
        .collect();
    let counts = StatusCounts::of(&projects);
    ProjectList {
        total: projects.len(),
        open: counts.open,
        by_status: counts.by_status,
        projects,
    }
}
```

`model::validate_status` (`src/project/model.rs:79`) trims and errors with `status must be one of not-started, in-progress, blocked, extracting-ips, done`.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release project::list::`
Expected: PASS, 4 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.115.4"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/project/list.rs src/project/mod.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(project): add the pure filter and counts behind project list

project::list validates --status values against the project statuses,
keeps the matching records, and counts exactly what it keeps, serialized
as {total, open, by_status, projects}. Not yet reachable from the CLI.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 10: `brain project list` on the command line

**Files:**
- Modify: `src/cli/project.rs:11-29` (`ProjectAction`), append `ProjectListArgs`
- Modify: `src/command/project.rs:7-77` (`run`), add `run_list`, `render_list`, `render_unreadable`, extend `mod tests`
- Test: `src/command/project.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

In `src/command/project.rs`, change the first line of `mod tests` from `use super::{render_changes, render_created, render_report};` to:

```rust
    use super::{render_changes, render_created, render_list, render_report, render_unreadable};
    use crate::project::scan::ProjectRecord;
```

and add inside `mod tests`:

```rust
    fn project(slug: &str, title: &str, status: &str, priority: &str, due: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: title.to_owned(),
            status: status.to_owned(),
            priority: priority.to_owned(),
            due: due.to_owned(),
            archived: false,
        }
    }

    #[test]
    fn project_list_parses_repeated_statuses_archived_and_json() {
        let cli = crate::cli::try_parse_from([
            "brain", "project", "list", "--status", "done", "--status", "blocked", "--archived",
            "--json",
        ])
        .expect("parse");
        let Some(crate::cli::Cmd::Project(args)) = &cli.command else {
            panic!("expected brain project");
        };
        let crate::cli::ProjectAction::List(list) = &args.action else {
            panic!("expected project list");
        };
        assert_eq!(list.statuses, ["done", "blocked"]);
        assert!(list.archived && list.json);
    }

    #[test]
    fn a_project_list_is_a_table_headed_by_its_counts() {
        let mut shed = project("home__paint-the-shed", "Paint the shed", "done", "p2", "none");
        shed.archived = true;
        let listed = crate::project::list::list(
            vec![
                project(
                    "home__launch-newsletter",
                    "Launch the newsletter",
                    "in-progress",
                    "p1",
                    "2026-12-20",
                ),
                shed,
            ],
            &[],
        );
        let out = render_list(&listed, plain());
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "Projects: 2 total, 1 open  (done 1, in-progress 1)");
        assert_eq!(
            lines[1],
            "  home__launch-newsletter  in-progress  p1  due 2026-12-20  Launch the newsletter"
        );
        assert!(lines[2].ends_with("Paint the shed  (archived)"), "{out}");
        assert_eq!(lines[1].find("in-progress"), lines[2].find("done"), "{out}");
        assert_eq!(lines[1].find("p1"), lines[2].find("p2"), "{out}");
    }

    #[test]
    fn an_empty_project_list_says_so() {
        let listed = crate::project::list::list(Vec::new(), &[]);
        assert_eq!(render_list(&listed, plain()), "No projects match.\n");
    }

    #[test]
    fn an_unreadable_record_is_named_as_skipped() {
        assert_eq!(
            render_unreadable(&["projects/home__broken/.METADATA.json".to_owned()], plain()),
            "skipped: projects/home__broken/.METADATA.json  (not valid JSON)\n"
        );
        assert_eq!(render_unreadable(&[], plain()), "");
    }
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release command::project::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::render_list`, `super::render_unreadable`` and `error[E0599]: no variant named `List` found for enum `ProjectAction``.

- [ ] **Step 3: Add the arguments**

In `src/cli/project.rs`, add a variant at the end of `ProjectAction` (after `Show(ProjectShowArgs),`):

```rust
    /// List every project with its status, priority, and due date, headed by
    /// a count by status. "Open" is any status other than done. Read-only.
    List(ProjectListArgs),
```

and append:

```rust
#[derive(Args, Debug)]
pub struct ProjectListArgs {
    /// Only projects with this status; repeat it for several (not-started,
    /// in-progress, blocked, extracting-ips, done).
    #[arg(long = "status", value_name = "STATUS")]
    pub statuses: Vec<String>,

    /// Include projects under archive/projects/.
    #[arg(long)]
    pub archived: bool,

    /// Emit one JSON object instead of a themed table.
    #[arg(long)]
    pub json: bool,
}
```

`src/cli/mod.rs` already re-exports `project::*`, so `crate::cli::ProjectListArgs` resolves.

- [ ] **Step 4: Write the shell and the renderers**

In `src/command/project.rs`, change the `crate::cli` import to:

```rust
use crate::cli::{ProjectAction, ProjectArgs, ProjectListArgs};
```

and add below it:

```rust
use crate::project::list::ProjectList;
```

At the top of `run`, before the task-store lock is taken, return early for the read-only listing:

```rust
pub fn run(args: &ProjectArgs, context: &CommandContext) -> Result<()> {
    if let ProjectAction::List(list) = &args.action {
        return run_list(list, context);
    }
    let root = context.workspace.root();
    let owner = crate::tasks::store_lock::TaskStoreOwner::acquire(&context.workspace)?;
```

and add a final arm to the `match &args.action` in `run`:

```rust
        ProjectAction::List(_) => {
            unreachable!("project list returns before the task-store lock is taken")
        }
```

Add these functions below `reindex_projects`:

```rust
/// `brain project list`. It writes nothing, so it takes no lock.
fn run_list(args: &ProjectListArgs, context: &CommandContext) -> Result<()> {
    let statuses = project::list::parse_statuses(&args.statuses)?;
    let found = project::scan::scan(context.workspace.root(), args.archived)?;
    let theme = Theme::active();
    eprint!("{}", render_unreadable(&found.unreadable, theme));
    let listed = project::list::list(found.records, &statuses);
    if args.json {
        println!("{}", serde_json::to_string(&listed)?);
    } else {
        eprint!("{}", render_list(&listed, theme));
    }
    Ok(())
}

fn render_unreadable(paths: &[String], theme: Theme) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    for path in paths {
        let _ = writeln!(
            out,
            "{} {}  {}",
            theme.warning("skipped:"),
            theme.value(path),
            theme.muted("(not valid JSON)")
        );
    }
    out
}

fn shown_status(status: &str) -> &str {
    if status.is_empty() { "(none)" } else { status }
}

fn column_width(values: impl Iterator<Item = &str>) -> usize {
    values.map(|value| value.chars().count()).max().unwrap_or(0)
}

fn render_list(listed: &ProjectList, theme: Theme) -> String {
    use std::fmt::Write as _;

    if listed.projects.is_empty() {
        return format!("{}\n", theme.muted("No projects match."));
    }
    let tally = listed
        .by_status
        .iter()
        .map(|(status, count)| format!("{} {count}", shown_status(status)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!(
        "{}  {}\n",
        theme.heading(&format!(
            "Projects: {} total, {} open",
            listed.total, listed.open
        )),
        theme.muted(&format!("({tally})"))
    );
    let slug_width = column_width(listed.projects.iter().map(|project| project.slug.as_str()));
    let status_width =
        column_width(listed.projects.iter().map(|project| shown_status(&project.status)));
    let priority_width =
        column_width(listed.projects.iter().map(|project| project.priority.as_str()));
    for project in &listed.projects {
        let archived = if project.archived {
            format!("  {}", theme.muted("(archived)"))
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  {}  {}  {}  {}  {}{archived}",
            theme.accent(&format!("{:<slug_width$}", project.slug)),
            theme.muted(&format!("{:<status_width$}", shown_status(&project.status))),
            theme.value(&format!("{:<priority_width$}", project.priority)),
            theme.muted(&format!("due {:<10}", project.due)),
            theme.value(&project.title)
        );
    }
    out
}
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test --release command::project::`
Expected: PASS, 10 tests (6 existing, 4 new).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 6: Try the help**

Run: `cargo build --release` then `./target/release/brain project list --help`
Expected: the help lists `--status <STATUS>`, `--archived`, and `--json`.

- [ ] **Step 7: Commit**

In `Cargo.toml` line 8 set `version = "0.116.0"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/cli/project.rs src/command/project.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(project): add brain project list

Lists projects/ (and archive/projects/ with --archived) with status,
priority, and due date, headed by a count by status. --status narrows the
list and the counts describe what is listed. Read-only, so it takes no
lock; a record that is not JSON is named on stderr. --json prints
{total, open, by_status, projects}.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 11: Integration test: `brain project list` through the binary

**Files:**
- Create: `tests/project_list_cli.rs`

- [ ] **Step 1: Write the test**

Create `tests/project_list_cli.rs`:

```rust
//! `brain project list` through the compiled binary, over projects made with
//! `brain project`.
#![allow(dead_code)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` with three active projects and one
/// archived one.
fn projects_workspace(fixture: &Fixture) {
    let root = fixture.home.path().join("scratch");
    assert_success(&fixture.run(&[
        "workspace",
        "create",
        "--name",
        "scratch",
        "--root",
        path_arg(&root),
    ]));
    fixture.make_ready("scratch");
    for mut args in [
        vec![
            "project", "new", "home__launch-newsletter", "--title", "Launch the newsletter",
            "--priority", "p1", "--status", "in-progress", "--due", "2026-12-20",
        ],
        vec!["project", "new", "home__fix-the-gate", "--title", "Fix the garden gate", "--priority", "p3"],
        vec![
            "project", "new", "home__paint-the-shed", "--title", "Paint the shed", "--priority",
            "p2", "--status", "done",
        ],
        vec![
            "project", "new", "home__old-blog", "--title", "Retire the old blog", "--priority",
            "p4", "--status", "done",
        ],
        vec!["project", "archive", "home__old-blog"],
    ] {
        args.extend(["-w", "scratch"]);
        assert_success(&fixture.run(&args));
    }
}

fn list_json(fixture: &Fixture, extra: &[&str]) -> serde_json::Value {
    let mut args = vec!["project", "list", "--json", "-w", "scratch"];
    args.extend_from_slice(extra);
    let output = fixture.run(&args);
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("one JSON object on stdout")
}

fn listed(slug: &str, title: &str, status: &str, priority: &str, due: &str, archived: bool) -> serde_json::Value {
    serde_json::json!({
        "slug": slug, "title": title, "status": status,
        "priority": priority, "due": due, "archived": archived,
    })
}

#[test]
fn active_projects_list_by_slug_with_their_counts() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    assert_eq!(
        list_json(&fixture, &[]),
        serde_json::json!({
            "total": 3,
            "open": 2,
            "by_status": {"done": 1, "in-progress": 1, "not-started": 1},
            "projects": [
                listed("home__fix-the-gate", "Fix the garden gate", "not-started", "p3", "none", false),
                listed("home__launch-newsletter", "Launch the newsletter", "in-progress", "p1", "2026-12-20", false),
                listed("home__paint-the-shed", "Paint the shed", "done", "p2", "none", false),
            ],
        })
    );
}

#[test]
fn archived_projects_join_only_when_asked_and_status_narrows() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    let all = list_json(&fixture, &["--archived"]);
    assert_eq!(all["total"], 4);
    assert_eq!(
        all["projects"][3],
        listed("home__old-blog", "Retire the old blog", "done", "p4", "none", true)
    );

    let done = list_json(&fixture, &["--archived", "--status", "done"]);
    assert_eq!((done["total"].as_u64(), done["open"].as_u64()), (Some(2), Some(0)));
}

#[test]
fn an_unknown_status_is_refused_with_the_valid_ones() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    let refused = fixture.run(&["project", "list", "--status", "paused", "-w", "scratch"]);

    assert_failure_contains(&refused, &["status must be one of", "extracting-ips"]);
}

#[test]
fn people_get_a_table_headed_by_the_counts_on_stderr() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    let output = fixture.run(&["project", "list", "-w", "scratch"]);

    assert_success(&output);
    assert!(output.stdout.is_empty(), "the table is not machine output");
    let table = String::from_utf8_lossy(&output.stderr);
    assert!(table.contains("Projects: 3 total, 2 open"), "{table}");
    assert!(table.contains("home__launch-newsletter") && table.contains("due 2026-12-20"), "{table}");
}
```

Helpers used from `tests/support/workspace_cli_support.rs`: `Fixture::{new, run, make_ready}`, `assert_success`, `assert_failure_contains`, `path_arg`.

- [ ] **Step 2: Run the test**

Run: `cargo test --release --test project_list_cli`
Expected: PASS, 4 tests.

- [ ] **Step 3: Watch it fail once, then restore**

Temporarily change `assert_eq!(all["total"], 4);` to `assert_eq!(all["total"], 5);` and rerun `cargo test --release --test project_list_cli`.
Expected: FAIL in `archived_projects_join_only_when_asked_and_status_narrows`. Restore `4` and rerun; expected: PASS.

- [ ] **Step 4: Lint**

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.116.1"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add tests/project_list_cli.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
test(project): pin brain project list through the compiled binary

Active projects list by slug with their counts, archived ones join only
with --archived, --status narrows and the counts follow, an unknown status
is refused with the valid ones, and people get the table on stderr.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 12: Document `brain project list`

**Files:**
- Modify: `docs/features.md` (row after `brain project show` at line 467; new section before the `brain config` heading)
- Modify: `docs/architecture.md` (the `project/` module paragraph)
- Modify: `docs/decisions.md` (append)
- Modify: `docs/testing.md` (row after `tests/verbose_cli.rs`)

- [ ] **Step 1: Update `docs/features.md`**

Insert this row immediately after the `brain project show <slug> [--json]` row of the Subcommands table:

```markdown
| `brain project list [--status <status>]... [--archived] [--json]` | List every project under `projects/` (and `archive/projects/` with `--archived`) with its status, priority, and due date, headed by a count by status. "Open" is any status other than `done`; `--status` narrows the list and the counts describe exactly what is listed. Read-only: it takes no lock. See [`brain project list`](#brain-project-list). |
```

Insert this section immediately before the `brain config` heading:

````markdown
### `brain project list`

Lists the selected workspace's projects straight from their records:

- **Where:** every `projects/<slug>/.METADATA.json`, plus
  `archive/projects/<slug>/.METADATA.json` with `--archived`. Active projects
  come first, each group ordered by slug.
- **Reading:** a record is read the way the lookup rebuild reads it, so a
  hand-written record missing a field still lists (a missing `due` reads
  `none`). A file that is not JSON is named on stderr as `skipped:` and left
  out.
- **Counting:** "open" is any status other than `done`. `--status`
  (repeatable) keeps only those statuses, and every count describes exactly the
  projects listed.
- **Output:** a themed table on stderr headed by the counts, or with `--json`
  one object on stdout (one entry of `projects` shown):

```json
{"total": 3, "open": 2, "by_status": {"done": 1, "in-progress": 1, "not-started": 1},
 "projects": [{"slug": "home__fix-the-gate", "title": "Fix the garden gate",
               "status": "not-started", "priority": "p3", "due": "none", "archived": false}]}
```
````

- [ ] **Step 2: Update `docs/architecture.md`**

In the `project/` module paragraph, replace:

```markdown
with `StatusCounts`, the open and
by-status tally).
```

with:

```markdown
with `StatusCounts`, the open and
by-status tally), and `list` (the pure `--status` validation, filter, and
counts behind `brain project list`, whose shell is `command::project`; the
listing returns before the task-store lock the mutations take).
```

- [ ] **Step 3: Update `docs/decisions.md`**

Append at the end of the file:

```markdown
## `brain project list` reads records the way the lookup does

| Choice | Why |
| --- | --- |
| Records are read with the lookup rebuild's tolerant parser, not the strict `project::model::load` that `show` and `set` use | A hand-written `.METADATA.json` missing `due` or `status` is still a project, and `projects-lookup.csv` already lists it. A listing that dropped it would disagree with the lookup. Only a file that is not JSON is skipped, and it is named on stderr. |
| With `--status`, the counts describe the listed projects | `total` always equals the number of rows, so a caller never reconciles two different sets. |
| It takes no lock | It writes nothing. `show` holding the task-store lock comes from sharing a dispatcher with the mutations, not from a need. |
```

- [ ] **Step 4: Update `docs/testing.md`**

Insert this row immediately after the `tests/verbose_cli.rs` row of the Test layout table:

```markdown
| `tests/project_list_cli.rs` + `project::{scan,list}` and `command::project` tests | The tolerant record read (a missing `due` reads `none`, a file that is not JSON is reported, dotted names and folders without a record are skipped), active-before-archived order, `--status` validation and narrowing with counts that describe the listed rows, the exact JSON contract, the aligned table, and through the compiled binary the active, archived, filtered, refused, and human forms. |
```

- [ ] **Step 5: Check the docs contract tests**

Run: `cargo test --release --test workspace_docs`
Expected: PASS.

- [ ] **Step 6: Commit**

In `Cargo.toml` line 8 set `version = "0.116.2"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add docs/features.md docs/architecture.md docs/decisions.md docs/testing.md Cargo.toml Cargo.lock
git commit -F - <<'EOF'
docs(project): document brain project list

Features gains the command row and its section with the JSON shape; the
architecture, decisions, and test layout record the list module, the
tolerant read shared with the lookup, and why the listing takes no lock.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

---

## Phase 3: `brain stats`

Spec 6.1.4. One cheap, read-only snapshot for an agent's context and a status line. Task and habit counts run the views' own predicates; note and in-basket counts are bounded walks; the assembly is pure; the loader is thin; nothing takes a lock or contacts a remote.

### Task 13: `project::scan`, shared with Phase 2 (skipped when Task 8 landed)

`brain stats` counts projects through the same scan `brain project list` uses. This task is Task 8 repeated so Phase 3 does not depend on Phase 2; whichever runs second skips itself in Step 1.

**Files:**
- Create: `src/project/scan.rs`
- Modify: `src/project/mod.rs:13` (module list)
- Modify: `docs/architecture.md` (the `project/` module paragraph)
- Test: `src/project/scan.rs` (inline `mod tests`)

- [ ] **Step 1: Skip this task if Phase 2 already created the module**

Run: `test -f src/project/scan.rs && echo present || echo absent`
If it prints `present`, Task 8 already landed this exact module. Run `cargo test --release project::scan::` (expected: PASS, 5 tests) and go straight to Task 14 without a commit or a version bump. In the order of section 2 this is the case. If it prints `absent`, continue.

- [ ] **Step 2: Write the failing tests**

Create `src/project/scan.rs` with only the module doc and the tests:

```rust
//! Every project record at once, for listings and counts.
//!
//! Records are read the way the lookup rebuild reads them
//! (`reindex::projects`): a record missing a field still lists, with that
//! field empty and a missing `due` reading `none`, because a hand-written
//! `.METADATA.json` is still a project. A file that is not JSON is reported
//! back instead of failing the scan.

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ProjectRecord, ProjectScan, StatusCounts, record_from_json, scan};

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    fn record(slug: &str, status: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: format!("Title of {slug}"),
            status: status.to_owned(),
            priority: "p2".to_owned(),
            due: "none".to_owned(),
            archived: false,
        }
    }

    #[test]
    fn a_record_keeps_its_fields_and_a_missing_due_reads_none() {
        let found = record_from_json(
            "home__launch-newsletter",
            r#"{"name":"home__launch-newsletter","title":" Launch the newsletter ","status":"in-progress","priority":"p1","tasks":[]}"#,
            false,
        )
        .expect("valid JSON");
        assert_eq!(
            found,
            ProjectRecord {
                slug: "home__launch-newsletter".to_owned(),
                title: "Launch the newsletter".to_owned(),
                status: "in-progress".to_owned(),
                priority: "p1".to_owned(),
                due: "none".to_owned(),
                archived: false,
            }
        );
    }

    #[test]
    fn text_that_is_not_json_is_no_record() {
        assert_eq!(record_from_json("home__broken", "{", false), None);
    }

    #[test]
    fn open_is_every_status_but_done_and_the_tally_is_per_status() {
        let counts = StatusCounts::of(&[
            record("home__a", "in-progress"),
            record("home__b", "done"),
            record("home__c", "in-progress"),
        ]);
        assert_eq!(counts.open, 2);
        assert_eq!(
            counts.by_status.into_iter().collect::<Vec<_>>(),
            vec![("done".to_owned(), 1), ("in-progress".to_owned(), 2)]
        );
    }

    #[test]
    fn a_scan_lists_active_projects_by_slug_and_archived_ones_only_when_asked() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let meta = |title: &str, status: &str| {
            format!(r#"{{"title":"{title}","status":"{status}","priority":"p2","due":"none"}}"#)
        };
        write(root, "projects/home__paint-the-shed/.METADATA.json", &meta("Paint the shed", "done"));
        write(root, "projects/home__fix-the-gate/.METADATA.json", &meta("Fix the garden gate", "not-started"));
        write(root, "archive/projects/home__old-blog/.METADATA.json", &meta("Retire the old blog", "done"));
        write(root, "projects/home__broken/.METADATA.json", "{");
        write(root, "projects/.drafts/.METADATA.json", &meta("Hidden draft", "done"));
        write(root, "projects/home__no-record/README.md", "# Not a project yet\n");
        write(root, "projects/projects-lookup.csv", "name,namespace,title,status,priority,due,directory\n");
        let slugs = |found: &ProjectScan| {
            found.records.iter().map(|record| record.slug.clone()).collect::<Vec<_>>()
        };

        let active = scan(root, false).expect("scan");
        assert_eq!(slugs(&active), ["home__fix-the-gate", "home__paint-the-shed"]);
        assert_eq!(active.unreadable, ["projects/home__broken/.METADATA.json"]);

        let all = scan(root, true).expect("scan with the archive");
        assert_eq!(
            slugs(&all),
            ["home__fix-the-gate", "home__paint-the-shed", "home__old-blog"]
        );
        assert!(all.records[2].archived);
    }

    #[test]
    fn a_workspace_without_projects_scans_empty() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(scan(temp.path(), true).expect("scan"), ProjectScan::default());
    }
}
```

In `src/project/mod.rs`, add the module directly below `pub(crate) mod model;`:

```rust
pub(crate) mod model;
pub mod scan;
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cargo test --release project::scan::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::ProjectRecord`, `super::ProjectScan`, `super::StatusCounts`, `super::record_from_json`, `super::scan``.

- [ ] **Step 4: Write the minimal implementation**

In `src/project/scan.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

/// One project as a listing shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectRecord {
    /// The folder name, `<namespace>__<outcome>`.
    pub slug: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    /// `YYYY-MM-DD`, or `none`.
    pub due: String,
    /// Whether it lives under `archive/projects/`.
    pub archived: bool,
}

/// What one scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectScan {
    /// Active projects first, then archived ones, each group by slug.
    pub records: Vec<ProjectRecord>,
    /// Root-relative paths of `.METADATA.json` files that are not JSON.
    pub unreadable: Vec<String>,
}

/// "Open" is any status other than `done`; the tally is per stored status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StatusCounts {
    pub open: usize,
    pub by_status: BTreeMap<String, usize>,
}

impl StatusCounts {
    #[must_use]
    pub fn of(records: &[ProjectRecord]) -> Self {
        let mut counts = Self::default();
        for record in records {
            if record.status != "done" {
                counts.open += 1;
            }
            *counts.by_status.entry(record.status.clone()).or_insert(0) += 1;
        }
        counts
    }
}

/// One record from its folder name and metadata text; `None` when the text
/// is not JSON.
#[must_use]
pub fn record_from_json(slug: &str, json: &str, archived: bool) -> Option<ProjectRecord> {
    let meta = crate::reindex::projects::parse_project_meta(json)?;
    let due = meta.due.trim();
    Some(ProjectRecord {
        slug: slug.to_owned(),
        title: meta.title.trim().to_owned(),
        status: meta.status.trim().to_owned(),
        priority: meta.priority.trim().to_owned(),
        due: if due.is_empty() {
            super::model::NO_DUE.to_owned()
        } else {
            due.to_owned()
        },
        archived,
    })
}

/// Every project under `projects/`, plus `archive/projects/` when
/// `include_archived` is set. Dotted names and folders without a
/// `.METADATA.json` are not projects and are skipped.
pub fn scan(root: &Path, include_archived: bool) -> Result<ProjectScan> {
    let mut found = ProjectScan::default();
    let places: &[(&str, bool)] = if include_archived {
        &[("projects", false), ("archive/projects", true)]
    } else {
        &[("projects", false)]
    };
    for &(relative, archived) in places {
        let directory = root.join(relative);
        if !directory.is_dir() {
            continue;
        }
        let entries = std::fs::read_dir(&directory)
            .with_context(|| format!("read {}", directory.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("read {}", directory.display()))?;
            let Some(slug) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if slug.starts_with('.') || !entry.path().is_dir() {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(super::model::metadata_path(&entry.path()))
            else {
                continue;
            };
            if let Some(record) = record_from_json(&slug, &text, archived) {
                found.records.push(record);
                continue;
            }
            found
                .unreadable
                .push(format!("{relative}/{slug}/.METADATA.json"));
        }
    }
    found.records.sort_by(|left, right| {
        left.archived
            .cmp(&right.archived)
            .then_with(|| left.slug.cmp(&right.slug))
    });
    found.unreadable.sort();
    Ok(found)
}
```

Existing items used: `reindex::projects::parse_project_meta` (`src/reindex/projects.rs:37`, every field defaults), `project::model::NO_DUE` (`src/project/model.rs:28`), `project::model::metadata_path` (`src/project/model.rs:140`).

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test --release project::scan::`
Expected: PASS, 5 tests.

- [ ] **Step 6: Record the module in `docs/architecture.md`**

In the `project/` module paragraph (under `## Modules`), replace:

```markdown
The PARA project record: `model` (the `.METADATA.json` schema, its validators,
and the README template) and the mutations over it (`create`, `set`, `archive`,
`show`).
```

with:

```markdown
The PARA project record: `model` (the `.METADATA.json` schema, its validators,
and the README template), the mutations over it (`create`, `set`, `archive`,
`show`), and `scan` (every record under `projects/` and, when asked,
`archive/projects/`, read tolerantly through
`reindex::projects::parse_project_meta`, with `StatusCounts`, the open and
by-status tally).
```

- [ ] **Step 7: Lint**

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 8: Commit**

In `Cargo.toml` line 8 bump the patch of the version it holds (this task only runs when Phase 3 lands before Phase 2, so section 2 has no fixed number for it; for example `0.115.2` becomes `0.115.3`), then run `cargo metadata --format-version 1 > /dev/null`. Shift the later Phase 3 numbers by one patch accordingly.

```bash
git add src/project/scan.rs src/project/mod.rs docs/architecture.md Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(project): scan every project record the way the lookup reads it

project::scan reads projects/ (and archive/projects/ when asked) with the
lookup rebuild's tolerant parser, so a hand-written record missing a field
still lists, and reports files that are not JSON instead of failing.
StatusCounts is the open and by-status tally project list and stats share.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 14: Task and habit counts that follow the views

**Files:**
- Create: `src/stats/mod.rs`, `src/stats/snapshot.rs`
- Modify: `src/lib.rs` (module list)
- Test: `src/stats/snapshot.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/stats/mod.rs`:

```rust
//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do. Nothing here
//! takes a lock or contacts a remote.

mod snapshot;
```

Create `src/stats/snapshot.rs` with only the module doc and the tests:

```rust
//! The pure half of `brain stats`: counts over already-loaded rows, and the
//! snapshot they assemble into.
//!
//! Every task and habit count runs the views' own pieces: the view's
//! selector, `view_filter`, and the default visibility that hides done rows
//! and rows deferred to a later start date. A count therefore equals what
//! `brain tasks <view> --no-tui` lists.

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{HabitCounts, TaskCounts, habit_counts, task_counts};
    use crate::tasks::task::{Task, test_task};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    /// Sunday 2026-12-06.
    fn today() -> NaiveDate {
        d(2026, 12, 6)
    }

    fn task(id: &str, status: &str, types: &[&str], due: Option<NaiveDate>) -> Task {
        let mut task = test_task(id, status);
        task.types = types.iter().map(|kind| (*kind).to_owned()).collect();
        task.due_date = due;
        task
    }

    #[test]
    fn task_counts_follow_the_views() {
        let mut deferred = task("T6", "not_started", &["work"], Some(today()));
        deferred.start_date = Some(d(2026, 12, 10));
        let tasks = [
            task("T1", "not_started", &["finance"], Some(today())),
            task("T2", "in_progress", &["personal", "mit"], Some(d(2026, 12, 5))),
            task("T3", "waiting", &["work"], None),
            task("T4", "backlog", &["personal"], None),
            task("T5", "done", &["errands"], Some(today())),
            deferred,
        ];

        assert_eq!(
            task_counts(&tasks, today()),
            TaskCounts {
                open: 3,
                due_today: 1,
                overdue: 1,
                mit: 1,
                waiting: 1,
                backlog: 1,
                types: vec![
                    "errands".to_owned(),
                    "finance".to_owned(),
                    "personal".to_owned(),
                    "work".to_owned(),
                ],
            }
        );
    }

    #[test]
    fn habit_counts_follow_the_habits_view_and_todays_completions() {
        let mut due = test_task("H1", "not_started");
        due.due_date = Some(today());
        let mut done = test_task("H2", "done");
        done.due_date = Some(today());
        done.completed_date = Some(today());
        let mut later = test_task("H3", "not_started");
        later.due_date = Some(d(2026, 12, 8));

        assert_eq!(
            habit_counts(&[due, done, later], today()),
            HabitCounts {
                due_today: 1,
                done_today: 1,
            }
        );
    }

    #[test]
    fn an_empty_workspace_counts_zero() {
        assert_eq!(task_counts(&[], today()), TaskCounts::default());
        assert_eq!(habit_counts(&[], today()), HabitCounts::default());
    }
}
```

In `src/lib.rs`, add the module directly below `pub mod state;`:

```rust
pub mod state;
pub mod stats;
```

What each row proves: T1 is open and due today; T2 is open, overdue, and MIT (and `mit` is not a type); T3 is open and waiting; T4 is only backlog; T5 is done, so it counts nowhere but still contributes its category; T6 is deferred to a later start date, so the views hide it.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release stats::snapshot::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::HabitCounts`, `super::TaskCounts`, `super::habit_counts`, `super::task_counts``.

- [ ] **Step 3: Write the minimal implementation**

In `src/stats/snapshot.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::Serialize;

use crate::tasks::selector;
use crate::tasks::task::Task;
use crate::tasks::view::{View, view_filter};

/// Task counts, each what a view lists with no filter flags.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TaskCounts {
    /// What the `all` view shows, minus the backlog.
    pub open: usize,
    /// What the `today` view shows that is due today.
    pub due_today: usize,
    /// What the `past_due` view shows.
    pub overdue: usize,
    /// What the `mit` view shows.
    pub mit: usize,
    /// Open tasks whose status is `waiting`.
    pub waiting: usize,
    /// What the `backlog` view shows.
    pub backlog: usize,
    /// Every category on any row, sorted, without `mit`.
    pub types: Vec<String>,
}

/// Habit counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct HabitCounts {
    /// What the `habits` view shows.
    pub due_today: usize,
    /// Habits completed today.
    pub done_today: usize,
}

/// Whether `view` lists `task` when no filter flag is passed: its selector,
/// its `view_filter`, and the default hide-done, hide-deferred visibility
/// (`src/tasks/view/build.rs`, `keeps_visibility`).
fn shown_in(view: View, task: &Task, today: NaiveDate) -> bool {
    selector::matches(&view.selector(today), task, today)
        && view_filter(view, task, today)
        && !task.is_done()
        && !task.is_deferred(today)
}

fn count(rows: &[Task], keep: impl Fn(&Task) -> bool) -> usize {
    rows.iter().filter(|row| keep(row)).count()
}

#[must_use]
pub fn task_counts(tasks: &[Task], today: NaiveDate) -> TaskCounts {
    let types: BTreeSet<&str> = tasks
        .iter()
        .flat_map(|task| task.types.iter())
        .map(String::as_str)
        .filter(|kind| *kind != "mit")
        .collect();
    TaskCounts {
        open: count(tasks, |task| shown_in(View::All, task, today) && !task.is_backlog()),
        due_today: count(tasks, |task| {
            shown_in(View::Today, task, today) && task.due_date == Some(today)
        }),
        overdue: count(tasks, |task| shown_in(View::PastDue, task, today)),
        mit: count(tasks, |task| shown_in(View::Mit, task, today)),
        waiting: count(tasks, |task| {
            shown_in(View::All, task, today) && task.status.eq_ignore_ascii_case("waiting")
        }),
        backlog: count(tasks, |task| shown_in(View::Backlog, task, today)),
        types: types.into_iter().map(str::to_owned).collect(),
    }
}

#[must_use]
pub fn habit_counts(habits: &[Task], today: NaiveDate) -> HabitCounts {
    HabitCounts {
        due_today: count(habits, |habit| shown_in(View::Habits, habit, today)),
        done_today: count(habits, |habit| habit.is_completed_today(today)),
    }
}
```

Existing items used: `selector::matches` (`src/tasks/selector.rs:82`), `View::selector` (`src/tasks/view/mod.rs:94`), `view_filter` (`src/tasks/view/mod.rs:113`), `Task::{is_done, is_deferred, is_backlog, is_completed_today}` (`src/tasks/task/mod.rs`).

Replace `src/stats/mod.rs` with:

```rust
//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do. Nothing here
//! takes a lock or contacts a remote.

mod snapshot;

pub use snapshot::{HabitCounts, TaskCounts, habit_counts, task_counts};
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release stats::snapshot::`
Expected: PASS, 3 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.116.3"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/stats/mod.rs src/stats/snapshot.rs src/lib.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(stats): count tasks and habits the way the views do

stats::task_counts and habit_counts run each view's selector, view_filter,
and default visibility, so open, due today, overdue, mit, waiting, backlog,
and the habit counts equal what the matching view lists. tasks.types is the
sorted set of categories in use, without mit. Not yet reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 15: Bounded note and in-basket counts

**Files:**
- Create: `src/stats/files.rs`
- Modify: `src/stats/mod.rs`
- Test: `src/stats/files.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/stats/files.rs` with only the module doc and the tests:

```rust
//! Bounded file counts for `brain stats`: notes per bucket and the in-basket.
//!
//! Each walk skips dotted names with the rule the picker uses
//! (`entry::hidden_below`) and visits at most `WALK_LIMIT` entries, so a huge
//! tree costs a bounded amount of time; a count past the limit is a floor.

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        InboxCounts, NoteCounts, count_notes_under, inbox_counts, is_note_file, note_counts,
        scratch_lines,
    };

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    #[test]
    fn notes_are_markdown_and_text_files_outside_dotted_names() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        for relative in [
            "projects/home__launch-newsletter/README.md",
            "projects/home__launch-newsletter/.METADATA.json",
            "projects/projects-lookup.csv",
            "areas/home/car-maintenance.md",
            "areas/home/receipts.TXT",
            "areas/home/photo.jpg",
            "areas/.obsidian/workspace.md",
            "resources/cars/notes.md",
            "capture/idea.md",
        ] {
            write(root, relative, "x\n");
        }

        assert_eq!(
            note_counts(root),
            NoteCounts {
                projects: 1,
                areas: 2,
                resources: 1,
                archive: 0,
                capture: 1,
            }
        );
    }

    #[test]
    fn a_walk_stops_at_its_limit() {
        let temp = tempfile::tempdir().expect("tempdir");
        for index in 0..5 {
            write(temp.path(), &format!("areas/note-{index}.md"), "x\n");
        }
        let areas = temp.path().join("areas");

        assert_eq!(count_notes_under(&areas, 100), 5);
        // The walk visits `areas/` itself first, so a limit of 3 reaches two files.
        assert_eq!(count_notes_under(&areas, 3), 2);
    }

    #[test]
    fn the_in_basket_counts_capture_entries_and_scratch_lines() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        write(root, "capture/idea.md", "x\n");
        write(root, "capture/photos/garage.jpg", "x\n");
        write(root, "capture/.DS_Store", "x\n");
        write(root, "scratch.md", "# Scratch\n\nCall the garage\n   \n");

        assert_eq!(
            inbox_counts(root),
            InboxCounts {
                capture_items: 2,
                scratch_lines: 2,
            }
        );
    }

    #[test]
    fn a_workspace_without_those_places_counts_zero() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(note_counts(temp.path()), NoteCounts::default());
        assert_eq!(inbox_counts(temp.path()), InboxCounts::default());
    }

    #[test]
    fn note_files_and_blank_lines_are_recognized() {
        assert!(is_note_file(Path::new("a.md")) && is_note_file(Path::new("b.TXT")));
        assert!(!is_note_file(Path::new("c.csv")) && !is_note_file(Path::new("README")));
        assert_eq!(scratch_lines("one\n\n  \ntwo"), 2);
    }
}
```

In `src/stats/mod.rs`, add `mod files;` directly above `mod snapshot;`.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release stats::files::`
Expected: FAIL to compile with `error[E0432]: unresolved imports` naming `super::InboxCounts`, `super::NoteCounts`, and the five functions.

- [ ] **Step 3: Write the minimal implementation**

In `src/stats/files.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::io::Read as _;
use std::path::Path;

use serde::Serialize;
use walkdir::WalkDir;

/// The most entries one walk visits.
pub const WALK_LIMIT: usize = 50_000;
/// The most bytes of `scratch.md` read for its line count.
const SCRATCH_READ_LIMIT: u64 = 1024 * 1024;

/// Markdown and text files per bucket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct NoteCounts {
    pub projects: usize,
    pub areas: usize,
    pub resources: usize,
    pub archive: usize,
    pub capture: usize,
}

/// What is waiting to be filed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct InboxCounts {
    /// Entries directly in `capture/`.
    pub capture_items: usize,
    /// Non-blank lines in the root `scratch.md`.
    pub scratch_lines: usize,
}

/// A note is a Markdown or plain-text file.
#[must_use]
pub fn is_note_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("txt")
        })
}

#[must_use]
pub fn scratch_lines(text: &str) -> usize {
    text.lines().filter(|line| !line.trim().is_empty()).count()
}

#[must_use]
pub fn note_counts(root: &Path) -> NoteCounts {
    let count = |bucket: &str| count_notes_under(&root.join(bucket), WALK_LIMIT);
    NoteCounts {
        projects: count("projects"),
        areas: count("areas"),
        resources: count("resources"),
        archive: count("archive"),
        capture: count("capture"),
    }
}

#[must_use]
pub fn inbox_counts(root: &Path) -> InboxCounts {
    let capture_items = std::fs::read_dir(root.join("capture")).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .take(WALK_LIMIT)
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .count()
    });
    InboxCounts {
        capture_items,
        scratch_lines: scratch_lines(&read_scratch(&root.join("scratch.md"))),
    }
}

fn count_notes_under(directory: &Path, limit: usize) -> usize {
    WalkDir::new(directory)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !crate::entry::hidden_below(directory, entry.path()))
        .take(limit)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && is_note_file(entry.path()))
        .count()
}

fn read_scratch(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(SCRATCH_READ_LIMIT).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
```

`crate::entry::hidden_below` (`src/entry.rs:159`) is the picker's dotted-name rule: any component below the walk root starting with `.`. A missing directory yields one walk error, which `filter_map(Result::ok)` drops, so it counts zero.

Replace `src/stats/mod.rs` with:

```rust
//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do and `files`
//! holds the bounded walks. Nothing here takes a lock or contacts a remote.

mod files;
mod snapshot;

pub use files::{
    InboxCounts, NoteCounts, WALK_LIMIT, inbox_counts, is_note_file, note_counts, scratch_lines,
};
pub use snapshot::{HabitCounts, TaskCounts, habit_counts, task_counts};
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release stats::files::`
Expected: PASS, 5 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.116.4"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/stats/files.rs src/stats/mod.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(stats): add bounded note and in-basket counts

Markdown and text files per bucket, entries directly in capture/, and
non-blank lines in the root scratch.md. Every walk skips dotted names with
the picker's rule and stops after 50,000 entries; scratch.md is read up to
1 MiB. Not yet reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 16: Assemble the snapshot and load it from a workspace

**Files:**
- Modify: `src/stats/snapshot.rs`, `src/stats/mod.rs`
- Test: `src/stats/snapshot.rs`, `src/stats/mod.rs` (inline `mod tests`)
- Requires: `src/project/scan.rs` (Task 8 or Task 13)

- [ ] **Step 1: Write the failing tests**

In `src/stats/snapshot.rs`, change the `use super::...` line of `mod tests` to:

```rust
    use super::{HabitCounts, Sources, TaskCounts, assemble, habit_counts, task_counts};
    use crate::project::scan::ProjectRecord;
    use crate::stats::{InboxCounts, NoteCounts};
```

and add inside `mod tests`:

```rust
    #[test]
    fn the_json_shape_is_the_contract() {
        let project = |status: &str| ProjectRecord {
            slug: format!("home__{status}"),
            title: "A project".to_owned(),
            status: status.to_owned(),
            priority: "p2".to_owned(),
            due: "none".to_owned(),
            archived: false,
        };
        let tasks = [task("T1", "not_started", &["finance"], Some(today()))];
        let projects = [project("in-progress"), project("not-started"), project("done")];

        let snapshot = assemble(&Sources {
            workspace: "scratch",
            today: today(),
            tasks: &tasks,
            habits: &[],
            projects: &projects,
            notes: NoteCounts {
                projects: 3,
                areas: 2,
                resources: 2,
                archive: 0,
                capture: 0,
            },
            inbox: InboxCounts {
                capture_items: 0,
                scratch_lines: 2,
            },
        });

        assert_eq!(
            serde_json::to_string(&snapshot).expect("serialize"),
            concat!(
                r#"{"workspace":"scratch","date":"2026-12-06","#,
                r#""tasks":{"open":1,"due_today":1,"overdue":0,"mit":0,"waiting":0,"backlog":0,"types":["finance"]},"#,
                r#""habits":{"due_today":0,"done_today":0},"#,
                r#""projects":{"open":2,"by_status":{"done":1,"in-progress":1,"not-started":1}},"#,
                r#""notes":{"projects":3,"areas":2,"resources":2,"archive":0,"capture":0},"#,
                r#""inbox":{"capture_items":0,"scratch_lines":2}}"#
            )
        );
    }
```

Append to `src/stats/mod.rs`:

```rust
#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{TaskCounts, collect};

    const TASKS: &str = "task_id,task_name,task_type,status,priority,due_date,hard_deadline,\
                         start_date,assigned_to,see_also,notes,project,energy_level,context,\
                         estimated_duration,blocked_by,defer_count,created_date,completed_date,\
                         last_touched,linear_issue\n\
                         T1,Renew the car insurance,finance,not_started,p1,2026-12-06,false,,\
                         test-user,,,,,,,,0,2026-12-01,,2026-12-01,\n";

    fn sunday() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 6).expect("valid date")
    }

    #[test]
    fn collect_reads_a_workspace_and_writes_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        std::fs::create_dir_all(root.join("tasks")).expect("tasks directory");
        std::fs::write(root.join("tasks/tasks.csv"), TASKS).expect("tasks.csv");
        std::fs::create_dir_all(root.join("projects/home__fix-the-gate")).expect("project");
        std::fs::write(
            root.join("projects/home__fix-the-gate/.METADATA.json"),
            r#"{"title":"Fix the garden gate","status":"not-started","priority":"p3","due":"none"}"#,
        )
        .expect("metadata");
        std::fs::write(
            root.join("projects/home__fix-the-gate/README.md"),
            "# Fix the garden gate\n",
        )
        .expect("readme");
        std::fs::write(root.join("scratch.md"), "Call the garage\n").expect("scratch");

        let snapshot = collect(root, "scratch", sunday()).expect("collect");

        assert_eq!((snapshot.tasks.open, snapshot.tasks.due_today), (1, 1));
        assert_eq!(snapshot.tasks.types, ["finance"]);
        assert_eq!(snapshot.projects.open, 1);
        assert_eq!(snapshot.notes.projects, 1);
        assert_eq!(snapshot.inbox.scratch_lines, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("tasks/tasks.csv")).expect("tasks.csv"),
            TASKS
        );
        assert!(
            !root.join("tasks/habits.csv").exists() && !root.join("capture").exists(),
            "stats writes nothing"
        );
    }

    #[test]
    fn an_empty_root_is_all_zeros() {
        let temp = tempfile::tempdir().expect("tempdir");
        let snapshot = collect(temp.path(), "scratch", sunday()).expect("collect");
        assert_eq!(snapshot.tasks, TaskCounts::default());
        assert_eq!(snapshot.projects.open, 0);
        assert_eq!(snapshot.date, "2026-12-06");
    }
}
```

The CSV's columns are the ones `TaskRow` requires (`src/tasks/task/load.rs:16-50`); `task_uuid` is optional and left out.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release stats::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::Sources`, `super::assemble`` and `unresolved import `super::collect``.

- [ ] **Step 3: Write the minimal implementation**

In `src/stats/snapshot.rs`, add to the imports:

```rust
use super::files::{InboxCounts, NoteCounts};
use crate::project::scan::{ProjectRecord, StatusCounts};
```

and add below `habit_counts`:

```rust
/// The whole `brain stats` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub workspace: String,
    /// Today's local date, `YYYY-MM-DD`.
    pub date: String,
    pub tasks: TaskCounts,
    pub habits: HabitCounts,
    /// Active projects only.
    pub projects: StatusCounts,
    pub notes: NoteCounts,
    pub inbox: InboxCounts,
}

/// Everything the snapshot is assembled from, already loaded.
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    pub workspace: &'a str,
    pub today: NaiveDate,
    pub tasks: &'a [Task],
    pub habits: &'a [Task],
    pub projects: &'a [ProjectRecord],
    pub notes: NoteCounts,
    pub inbox: InboxCounts,
}

#[must_use]
pub fn assemble(sources: &Sources<'_>) -> Snapshot {
    Snapshot {
        workspace: sources.workspace.to_owned(),
        date: sources.today.to_string(),
        tasks: task_counts(sources.tasks, sources.today),
        habits: habit_counts(sources.habits, sources.today),
        projects: StatusCounts::of(sources.projects),
        notes: sources.notes,
        inbox: sources.inbox,
    }
}
```

Replace `src/stats/mod.rs` above its `#[cfg(test)]` with:

```rust
//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do and assembles
//! the answer, `files` holds the bounded walks, and [`collect`] is the thin
//! loader between them. Nothing here takes a lock or contacts a remote.

mod files;
mod snapshot;

pub use files::{
    InboxCounts, NoteCounts, WALK_LIMIT, inbox_counts, is_note_file, note_counts, scratch_lines,
};
pub use snapshot::{
    HabitCounts, Snapshot, Sources, TaskCounts, assemble, habit_counts, task_counts,
};

use std::path::Path;

use anyhow::Result;
use chrono::NaiveDate;

/// Load what the snapshot needs from `root` and assemble it. Reads only.
pub fn collect(root: &Path, workspace: &str, today: NaiveDate) -> Result<Snapshot> {
    let tasks_path = root.join("tasks/tasks.csv");
    let tasks = if tasks_path.exists() {
        crate::tasks::task::load_tasks(&tasks_path)?
    } else {
        Vec::new()
    };
    let habits = crate::tasks::task::load_habits(&root.join("tasks/habits.csv"))?;
    let projects = crate::project::scan::scan(root, false)?;
    Ok(assemble(&Sources {
        workspace,
        today,
        tasks: &tasks,
        habits: &habits,
        projects: &projects.records,
        notes: note_counts(root),
        inbox: inbox_counts(root),
    }))
}
```

Existing loaders: `load_tasks` (`src/tasks/task/load.rs:182`, errors on a missing file, hence the check) and `load_habits` (`:199`, a missing file is an empty list), both re-exported by `src/tasks/task/mod.rs:15`.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release stats::`
Expected: PASS, 11 tests (4 in `snapshot`, 5 in `files`, 2 in `mod`).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.116.5"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/stats/snapshot.rs src/stats/mod.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(stats): assemble the workspace snapshot and load it read-only

assemble turns already-loaded tasks, habits, project records, and file
counts into the Snapshot whose JSON is the stats contract; collect is the
thin loader (task CSVs, project::scan, the bounded walks) and writes
nothing. Not yet reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 17: `brain stats` on the command line

**Files:**
- Create: `src/cli/stats.rs`, `src/command/stats.rs`
- Modify: `src/cli/mod.rs` (module list, re-exports, `Cmd`)
- Modify: `src/workspace/bootstrap_policy.rs` (`Invocation`, both policy matches, `invocation_for`)
- Modify: `src/command/dispatch.rs` (route and the exhaustive list)
- Modify: `src/command/mod.rs` (module list)
- Test: `src/command/stats.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/command/stats.rs` with only the module doc and the tests:

```rust
//! `brain stats`: one read-only snapshot of the selected workspace.
//!
//! It reads the task and habit CSVs, the project records, and bounded file
//! counts through `crate::stats`. It takes no lock (neither the sync lock nor
//! the task-store lock) and contacts no remote, so it is cheap enough to run
//! before every agent turn.

#[cfg(test)]
mod tests {
    use super::render;
    use crate::project::scan::StatusCounts;
    use crate::stats::{HabitCounts, InboxCounts, NoteCounts, Snapshot, TaskCounts};
    use crate::theme::Theme;
    use crate::workspace::{BootstrapPolicy, Invocation, bootstrap_policy, invocation_for};

    fn snapshot() -> Snapshot {
        Snapshot {
            workspace: "scratch".to_owned(),
            date: "2026-12-06".to_owned(),
            tasks: TaskCounts {
                open: 3,
                due_today: 1,
                overdue: 1,
                mit: 1,
                waiting: 0,
                backlog: 0,
                types: vec!["chores".to_owned(), "finance".to_owned(), "personal".to_owned()],
            },
            habits: HabitCounts {
                due_today: 1,
                done_today: 0,
            },
            projects: StatusCounts {
                open: 2,
                by_status: [("in-progress".to_owned(), 1), ("not-started".to_owned(), 1)]
                    .into_iter()
                    .collect(),
            },
            notes: NoteCounts {
                projects: 2,
                areas: 0,
                resources: 0,
                archive: 0,
                capture: 1,
            },
            inbox: InboxCounts {
                capture_items: 1,
                scratch_lines: 2,
            },
        }
    }

    #[test]
    fn the_summary_is_one_heading_and_six_rows() {
        assert_eq!(
            render(&snapshot(), Theme::dark(false)),
            concat!(
                "scratch on 2026-12-06\n",
                "  tasks     3 open, 1 due today, 1 overdue, 1 mit, 0 waiting, 0 backlog\n",
                "  types     chores, finance, personal\n",
                "  habits    1 due today, 0 done today\n",
                "  projects  2 open (in-progress 1, not-started 1)\n",
                "  notes     projects 2, areas 0, resources 0, archive 0, capture 1\n",
                "  inbox     1 capture item(s), 2 scratch line(s)\n",
            )
        );
    }

    #[test]
    fn an_empty_workspace_reads_none_yet_and_zero_open() {
        let mut empty = snapshot();
        empty.tasks = TaskCounts::default();
        empty.projects = StatusCounts::default();
        let out = render(&empty, Theme::dark(false));
        assert!(out.contains("  types     (none yet)\n"), "{out}");
        assert!(out.contains("  projects  0 open\n"), "{out}");
    }

    #[test]
    fn stats_is_a_top_level_command_on_a_ready_workspace() {
        let cli = crate::cli::try_parse_from(["brain", "stats", "--json"]).expect("parse");
        let Some(crate::cli::Cmd::Stats(args)) = &cli.command else {
            panic!("expected brain stats");
        };
        assert!(args.json);
        assert_eq!(invocation_for(&cli), Invocation::Stats);
        assert_eq!(bootstrap_policy(Invocation::Stats), BootstrapPolicy::ReadyWorkspace);
    }
}
```

In `src/command/mod.rs`, add the module directly below `pub mod share;`:

```rust
pub mod share;
pub mod stats;
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release command::stats::`
Expected: FAIL to compile with `error[E0432]: unresolved import `super::render``, `no variant named `Stats` found for enum `Cmd``, and `no variant named `Stats` found for enum `Invocation``.

- [ ] **Step 3: Add the arguments and the top-level command**

Create `src/cli/stats.rs`:

```rust
//! `brain stats`: the CLI surface for the workspace snapshot.

use clap::Args;

#[derive(Args, Debug)]
pub struct StatsArgs {
    /// Emit one JSON object instead of a themed summary.
    #[arg(long)]
    pub json: bool,
}
```

In `src/cli/mod.rs`:

- add `mod stats;` directly below `mod share;`;
- add `pub use stats::StatsArgs;` directly below `pub use share::ShareArgs;`;
- in `enum Cmd`, add directly below `Project(ProjectArgs),`:

```rust

    /// One cheap, read-only snapshot of the selected workspace: task, habit,
    /// project, note, and in-basket counts, plus the task categories in use.
    /// Takes no lock and contacts no remote.
    Stats(StatsArgs),
```

- [ ] **Step 4: Classify it as an ordinary ready-workspace command**

In `src/workspace/bootstrap_policy.rs`:

- in `enum Invocation`, add `Stats,` on the line directly below `Project,`;
- in `registry_only_prompt_order`, add `| Invocation::Stats` on the line directly below `| Invocation::Project` (this match returns `None` for it);
- in `bootstrap_policy`, add `| Invocation::Stats` on the line directly below `| Invocation::Project` (this arm is `BootstrapPolicy::ReadyWorkspace`);
- in `invocation_for`, add directly below `Some(Cmd::Project(_)) => Invocation::Project,`:

```rust
        Some(Cmd::Stats(_)) => Invocation::Stats,
```

- [ ] **Step 5: Write the shell and route it**

In `src/command/stats.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use anyhow::Result;
use chrono::Local;

use crate::cli::StatsArgs;
use crate::stats::Snapshot;
use crate::theme::Theme;
use crate::workspace::CommandContext;

pub fn run(args: &StatsArgs, context: &CommandContext) -> Result<()> {
    let snapshot = crate::stats::collect(
        context.workspace.root(),
        context.workspace.name().as_str(),
        Local::now().date_naive(),
    )?;
    if args.json {
        println!("{}", serde_json::to_string(&snapshot)?);
    } else {
        eprint!("{}", render(&snapshot, Theme::active()));
    }
    Ok(())
}

fn render(snapshot: &Snapshot, theme: Theme) -> String {
    use std::fmt::Write as _;

    let tasks = &snapshot.tasks;
    let notes = &snapshot.notes;
    let types = if tasks.types.is_empty() {
        "(none yet)".to_owned()
    } else {
        tasks.types.join(", ")
    };
    let tally = snapshot
        .projects
        .by_status
        .iter()
        .map(|(status, count)| format!("{status} {count}"))
        .collect::<Vec<_>>();
    let projects = if tally.is_empty() {
        format!("{} open", snapshot.projects.open)
    } else {
        format!("{} open ({})", snapshot.projects.open, tally.join(", "))
    };
    let rows = [
        (
            "tasks",
            format!(
                "{} open, {} due today, {} overdue, {} mit, {} waiting, {} backlog",
                tasks.open, tasks.due_today, tasks.overdue, tasks.mit, tasks.waiting, tasks.backlog
            ),
        ),
        ("types", types),
        (
            "habits",
            format!(
                "{} due today, {} done today",
                snapshot.habits.due_today, snapshot.habits.done_today
            ),
        ),
        ("projects", projects),
        (
            "notes",
            format!(
                "projects {}, areas {}, resources {}, archive {}, capture {}",
                notes.projects, notes.areas, notes.resources, notes.archive, notes.capture
            ),
        ),
        (
            "inbox",
            format!(
                "{} capture item(s), {} scratch line(s)",
                snapshot.inbox.capture_items, snapshot.inbox.scratch_lines
            ),
        ),
    ];
    let mut out = format!(
        "{}\n",
        theme.heading(&format!("{} on {}", snapshot.workspace, snapshot.date))
    );
    for (label, body) in rows {
        let _ = writeln!(out, "  {}  {}", theme.muted(&format!("{label:<8}")), theme.value(&body));
    }
    out
}
```

`WorkspaceContext::name` and `WorkspaceName::as_str` are at `src/workspace/context.rs:57` and `src/workspace/name.rs:57`.

In `src/command/dispatch.rs`, add directly below the `if let Some(Cmd::Project(args)) = &cli.command { ... }` block:

```rust
    if let Some(Cmd::Stats(args)) = &cli.command {
        crate::logging::log("dispatch stats");
        return super::stats::run(args, context);
    }
```

and in the final `match cli.command`'s `unreachable!("short-lived command dispatched above")` arm, add `| Cmd::Stats(_)` on the line directly below `| Cmd::Project(_)`.

- [ ] **Step 6: Run the tests to verify they pass**

Run: `cargo test --release command::stats::`
Expected: PASS, 3 tests.

Run: `cargo test --release --test workspace_readiness every_invocation_has_an_explicit_bootstrap_policy`
Expected: PASS (unchanged).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 7: Try the help**

Run: `cargo build --release` then `./target/release/brain stats --help`
Expected: the help shows the description and `--json`.

- [ ] **Step 8: Commit**

In `Cargo.toml` line 8 set `version = "0.117.0"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/cli/stats.rs src/cli/mod.rs src/command/stats.rs src/command/mod.rs src/command/dispatch.rs src/workspace/bootstrap_policy.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(stats): add brain stats

One cheap, read-only snapshot of the selected workspace: task counts that
equal what each view lists, the task categories in use, habit, project,
note, and in-basket counts. A themed summary for people, one JSON object
with --json. It takes no lock and contacts no remote.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 18: Integration test: `brain stats` through the binary

**Files:**
- Create: `tests/stats_cli.rs`

- [ ] **Step 1: Write the test**

Create `tests/stats_cli.rs`:

```rust
//! `brain stats` through the compiled binary, over a workspace built only
//! with `brain` commands plus a few invented notes.
#![allow(dead_code)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` whose task commands can run: a stand-in
/// renderer satisfies the `markdown-to-pdf` gate the task routes cross.
#[cfg(unix)]
fn task_ready_workspace(fixture: &Fixture) -> PathBuf {
    let root = fixture.home.path().join("scratch");
    assert_success(&fixture.run(&[
        "workspace",
        "create",
        "--name",
        "scratch",
        "--root",
        path_arg(&root),
    ]));
    fixture.make_ready("scratch");
    let renderer = fixture.current_dir.path().join("markdown-to-pdf");
    fake_markdown_to_pdf(&renderer);
    let mut registry = fixture.registry();
    registry
        .workspaces
        .get_mut(&name("scratch"))
        .expect("the scratch record")
        .env
        .insert(
            "markdown_to_pdf_path".to_owned(),
            serde_json::json!(renderer),
        );
    RegistryStore::from_path(fixture.registry_path())
        .replace(&registry)
        .expect("save the renderer path");
    root
}

#[cfg(unix)]
#[test]
fn stats_reports_tasks_habits_projects_notes_and_the_in_basket() {
    let fixture = Fixture::new();
    let root = task_ready_workspace(&fixture);
    let start = chrono::Local::now().date_naive();
    let yesterday = (start - chrono::Days::new(1)).to_string();
    let brain = |args: &[&str]| {
        let mut all = args.to_vec();
        all.extend(["-w", "scratch"]);
        let output = fixture.run(&all);
        assert_success(&output);
        output
    };

    brain(&[
        "tasks", "add", "--name", "Renew the car insurance", "--type", "finance", "--priority",
        "p1", "--due", "today",
    ]);
    brain(&[
        "tasks", "add", "--name", "Plan the garden", "--type", "personal|mit", "--priority", "p2",
        "--due", &yesterday,
    ]);
    brain(&["tasks", "add", "--name", "Call the plumber", "--type", "chores", "--priority", "p3"]);
    brain(&[
        "tasks", "add", "--name", "Water the plants", "--priority", "p2", "--habit", "--interval",
        "1", "--unit", "days", "--due", "today",
    ]);
    brain(&[
        "project", "new", "home__launch-newsletter", "--title", "Launch the newsletter",
        "--priority", "p1", "--status", "in-progress",
    ]);
    brain(&["project", "new", "home__fix-the-gate", "--title", "Fix the garden gate", "--priority", "p3"]);
    std::fs::write(root.join("scratch.md"), "# Scratch\n\nCall the garage\n").expect("scratch.md");
    std::fs::create_dir_all(root.join("capture")).expect("capture/");
    std::fs::write(root.join("capture/receipt.txt"), "Garage receipt\n").expect("capture note");

    let json = brain(&["stats", "--json"]);
    let human = brain(&["stats"]);

    if chrono::Local::now().date_naive() != start {
        // Midnight passed mid-test: every count below is relative to one day.
        return;
    }
    let stats: serde_json::Value =
        serde_json::from_slice(&json.stdout).expect("one JSON object on stdout");
    assert_eq!(
        stats,
        serde_json::json!({
            "workspace": "scratch",
            "date": start.to_string(),
            "tasks": {
                "open": 3, "due_today": 1, "overdue": 1, "mit": 1, "waiting": 0, "backlog": 0,
                "types": ["chores", "finance", "personal"],
            },
            "habits": {"due_today": 1, "done_today": 0},
            "projects": {"open": 2, "by_status": {"in-progress": 1, "not-started": 1}},
            "notes": {"projects": 2, "areas": 0, "resources": 0, "archive": 0, "capture": 1},
            "inbox": {"capture_items": 1, "scratch_lines": 2},
        })
    );
    assert!(human.stdout.is_empty(), "the summary is not machine output");
    let summary = String::from_utf8_lossy(&human.stderr);
    assert!(summary.contains("scratch on ") && summary.contains("3 open"), "{summary}");
}
```

Helpers used from `tests/support/workspace_cli_support.rs`: `Fixture::{new, run, registry, registry_path, make_ready}`, `assert_success`, `path_arg`, `fake_markdown_to_pdf`, `name`. The renderer setup mirrors `tests/workspace_cli_sections/list_and_remove.rs:79-94`. The two project READMEs are the only notes under `projects/`; `projects-lookup.csv` is not a note.

- [ ] **Step 2: Run the test**

Run: `cargo test --release --test stats_cli`
Expected: PASS, 1 test.

- [ ] **Step 3: Watch it fail once, then restore**

Temporarily change `"scratch_lines": 2` to `"scratch_lines": 3` in the expected JSON and rerun `cargo test --release --test stats_cli`.
Expected: FAIL with an `assert_eq!` mismatch on the snapshot. Restore `2` and rerun; expected: PASS.

- [ ] **Step 4: Lint**

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.117.1"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add tests/stats_cli.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
test(stats): pin brain stats through the compiled binary

A workspace built with tasks add, a habit, project new, and two invented
notes yields the exact snapshot in --json, and people get the summary on
stderr.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 19: Document `brain stats`

**Files:**
- Modify: `docs/features.md` (row after `brain clean` at line 468; new section before the `brain config` heading)
- Modify: `docs/architecture.md` (new `stats/` section before the `contacts/` and `clean.rs` heading at line 1687)
- Modify: `docs/decisions.md` (append)
- Modify: `docs/testing.md` (row after `tests/verbose_cli.rs`)

- [ ] **Step 1: Update `docs/features.md`**

Insert this row immediately after the `brain clean [--dry-run]` row of the Subcommands table:

```markdown
| `brain stats [--json]` | One cheap, read-only snapshot of the selected workspace: task, habit, project, note, and in-basket counts, plus the task categories in use. Every task count equals what the matching view lists, and file counts are bounded. It takes no lock and contacts no remote. See [`brain stats`](#brain-stats). |
```

Insert this section immediately before the `brain config` heading:

````markdown
### `brain stats`

One read-only snapshot of the selected workspace, cheap enough to run before
every agent turn and small enough for a status line. It takes no lock (neither
the sync lock nor the task-store lock), contacts no remote, and writes nothing.

| Field | Meaning |
| --- | --- |
| `tasks.open` | What the `all` view lists, minus the backlog: not done, not parked, and not deferred to a later start date |
| `tasks.due_today` | What the `today` view lists that is due today (the rest of that view is past due) |
| `tasks.overdue` | What the `past_due` view lists |
| `tasks.mit` | What the `mit` view lists |
| `tasks.waiting` | Open tasks whose status is `waiting` |
| `tasks.backlog` | What the `backlog` view lists |
| `tasks.types` | Every category on any row of `tasks.csv`, sorted, without `mit`. A caller offers these instead of hardcoding any |
| `habits.due_today`, `habits.done_today` | What the `habits` view lists, and the habits completed today |
| `projects.open`, `projects.by_status` | Active projects (not archived); open is any status other than `done` |
| `notes.<bucket>` | Markdown and text files under `projects/`, `areas/`, `resources/`, `archive/`, and `capture/`, skipping dotted names. Each walk stops after 50,000 entries, so a count past that is a floor |
| `inbox.capture_items`, `inbox.scratch_lines` | Entries directly in `capture/`, and non-blank lines in the root `scratch.md` |

The themed summary goes to stderr; `--json` prints one object on stdout:

```json
{"workspace": "scratch", "date": "2026-12-06",
 "tasks": {"open": 6, "due_today": 1, "overdue": 1, "mit": 1, "waiting": 0, "backlog": 0,
           "types": ["finance", "personal", "work"]},
 "habits": {"due_today": 1, "done_today": 0},
 "projects": {"open": 2, "by_status": {"in-progress": 1, "not-started": 1, "done": 1}},
 "notes": {"projects": 3, "areas": 2, "resources": 2, "archive": 0, "capture": 0},
 "inbox": {"capture_items": 0, "scratch_lines": 2}}
```
````

- [ ] **Step 2: Update `docs/architecture.md`**

Insert this section immediately before the `contacts/` and `clean.rs` heading (line 1687):

```markdown
### `stats/`
The read-only workspace snapshot behind `brain stats`. `snapshot` holds the
pure counts and the assembly: `task_counts` and `habit_counts` count with the
views' own pieces (`View::selector`, `selector::matches`, `view::view_filter`,
and the default hide-done, hide-deferred visibility), so a count always equals
what the matching view lists, and `assemble` turns already-loaded tasks,
habits, project records, and file counts into the serializable `Snapshot`.
`files` holds the bounded walks: notes per bucket under `entry::hidden_below`'s
dotted-name rule, capped at `WALK_LIMIT` entries, and the in-basket counts.
`collect` in `mod.rs` is the thin loader (`tasks::task::{load_tasks,
load_habits}`, `project::scan::scan`, and the two walks). It takes no lock and
contacts no remote. The CLI is `cli/stats.rs`; the shell and the themed summary
are `command::stats`.
```

- [ ] **Step 3: Update `docs/decisions.md`**

Append at the end of the file:

```markdown
## `brain stats` counts what the views show

| Choice | Why |
| --- | --- |
| Each task and habit count runs the views' own selector, filter, and default visibility | A count that disagreed with the list a person or agent opens next would be a false fact in every request's context. |
| `tasks.types` lists every category on any row, without `mit` | It is how a caller offers valid categories without hardcoding any; `mit` is a flag, not a category. |
| Note counts are bounded walks | The snapshot runs before every agent turn, so its cost must not grow without limit with the workspace. A count past the limit is a floor, which is enough for context. |
| No lock, no remote | It writes nothing, and waiting on a sync or a mutation would make a cheap read slow at exactly the wrong moment. |
```

- [ ] **Step 4: Update `docs/testing.md`**

Insert this row immediately after the `tests/verbose_cli.rs` row of the Test layout table:

```markdown
| `tests/stats_cli.rs` + `stats::` and `command::stats` tests | Each task and habit count against the views' own selector, filter, and default visibility; bounded note and in-basket walks that skip dotted names and stop at their limit; the exact JSON contract; a load that writes nothing; the themed summary; and through the compiled binary a workspace built with `brain` commands plus invented notes. |
```

- [ ] **Step 5: Check the docs contract tests**

Run: `cargo test --release --test workspace_docs`
Expected: PASS.

- [ ] **Step 6: Commit**

In `Cargo.toml` line 8 set `version = "0.117.2"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add docs/features.md docs/architecture.md docs/decisions.md docs/testing.md Cargo.toml Cargo.lock
git commit -F - <<'EOF'
docs(stats): document brain stats

Features gains the command row and a section defining every field and the
JSON shape; the architecture, decisions, and test layout record the stats
module, why counts reuse the views' predicates, and why it takes no lock.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

---

## Phase 4: `brain search`

Spec 6.1.2. Find notes by content and by path without the TUI. A pure core under `src/search/` (`bucket` for the places, `matcher` for the line and path predicates, `walk` for the bounded traversal, `report` for ordering and truncation), a thin command, an interactive prompt when a person gives no terms, and the JSON contract for Pigeon's `notes_search`. Defaults: `--limit` 50, every bucket, files up to 1 MiB, excerpts up to 200 characters.

### Task 20: `search::Bucket`, the places a search covers

**Files:**
- Create: `src/search/mod.rs`, `src/search/bucket.rs`
- Modify: `src/lib.rs` (module list)
- Test: `src/search/bucket.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/search/mod.rs`:

```rust
//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers. The command shell is
//! `command::search`.

mod bucket;
```

Create `src/search/bucket.rs` with only the module doc and the tests:

```rust
//! The places `brain search` covers.

#[cfg(test)]
mod tests {
    use super::Bucket;

    #[test]
    fn result_order_puts_archive_last() {
        let mut buckets = [
            Bucket::Archive,
            Bucket::Scratch,
            Bucket::Projects,
            Bucket::Capture,
            Bucket::Resources,
            Bucket::Areas,
        ];
        buckets.sort_unstable();
        assert_eq!(buckets, Bucket::ALL);
        assert_eq!(Bucket::ALL[5], Bucket::Archive);
    }

    #[test]
    fn labels_are_the_names_in_json_and_on_the_command_line() {
        for bucket in Bucket::ALL {
            assert_eq!(
                serde_json::to_value(bucket).expect("serialize"),
                serde_json::Value::from(bucket.label())
            );
            assert_eq!(
                <Bucket as clap::ValueEnum>::from_str(bucket.label(), false),
                Ok(bucket)
            );
        }
        assert_eq!(Bucket::Scratch.relative_path(), "scratch.md");
        assert_eq!(Bucket::Areas.relative_path(), "areas");
    }

    #[test]
    fn selected_defaults_to_every_place_and_orders_named_ones() {
        assert_eq!(Bucket::selected(&[]), Bucket::ALL);
        assert_eq!(
            Bucket::selected(&[Bucket::Archive, Bucket::Areas, Bucket::Archive]),
            [Bucket::Areas, Bucket::Archive]
        );
    }
}
```

In `src/lib.rs`, add the module directly below `pub mod response_policy;`:

```rust
pub mod response_policy;
pub mod search;
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release search::bucket::`
Expected: FAIL to compile with `error[E0432]: unresolved import `super::Bucket``.

- [ ] **Step 3: Write the minimal implementation**

In `src/search/bucket.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use serde::Serialize;

/// One place a search covers. Declaration order is the result order: the
/// active places first, `archive/` last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Bucket {
    Projects,
    Areas,
    Resources,
    Capture,
    Scratch,
    Archive,
}

impl Bucket {
    /// Every place, in result order.
    pub const ALL: [Self; 6] = [
        Self::Projects,
        Self::Areas,
        Self::Resources,
        Self::Capture,
        Self::Scratch,
        Self::Archive,
    ];

    /// The name `--in` takes and the JSON `bucket` field carries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Projects => "projects",
            Self::Areas => "areas",
            Self::Resources => "resources",
            Self::Capture => "capture",
            Self::Scratch => "scratch",
            Self::Archive => "archive",
        }
    }

    /// Where the place lives under the workspace root: a directory, or for
    /// `Scratch` the single file `scratch.md`.
    #[must_use]
    pub const fn relative_path(self) -> &'static str {
        match self {
            Self::Scratch => "scratch.md",
            other => other.label(),
        }
    }

    /// The places a search covers: every one when none was named, else the
    /// named ones in result order without repeats.
    #[must_use]
    pub fn selected(requested: &[Self]) -> Vec<Self> {
        if requested.is_empty() {
            return Self::ALL.to_vec();
        }
        let mut places = requested.to_vec();
        places.sort_unstable();
        places.dedup();
        places
    }
}
```

Replace `src/search/mod.rs` with:

```rust
//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers. The command shell is
//! `command::search`.

mod bucket;

pub use bucket::Bucket;
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release search::bucket::`
Expected: PASS, 3 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.117.3"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/search/mod.rs src/search/bucket.rs src/lib.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(search): name the places brain search covers

search::Bucket lists projects, areas, resources, capture, the root
scratch.md, and archive, in that result order, with one label for --in and
the JSON bucket field. Not yet reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 21: `search::matcher`, what a query matches

**Files:**
- Create: `src/search/matcher.rs`
- Modify: `src/search/mod.rs`
- Test: `src/search/matcher.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/search/matcher.rs` with only the module doc and the tests:

```rust
//! The pure half of `brain search`: what a query is, which lines and paths
//! it matches, and the hits one file yields.

#[cfg(test)]
mod tests {
    use super::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
    use crate::search::Bucket;

    fn query(raw: &[&str]) -> Query {
        let raw: Vec<String> = raw.iter().map(|word| (*word).to_owned()).collect();
        Query::parse(&raw).expect("at least one word")
    }

    #[test]
    fn every_word_must_be_on_one_line_in_any_case() {
        let oil_change = query(&["oil", "change"]);
        assert!(oil_change.matches("| 2026-09-14 | Oil change | 80 |"));
        assert!(oil_change.matches("CHANGE the OIL"));
        assert!(!oil_change.matches("Oil filter"));
    }

    #[test]
    fn arguments_split_into_words_and_blank_input_is_no_query() {
        assert_eq!(query(&["  oil change ", "intervals"]).text(), "oil change intervals");
        assert_eq!(Query::parse(&[]), None);
        assert_eq!(Query::parse(&["   ".to_owned()]), None);
    }

    #[test]
    fn a_file_yields_its_matching_lines_numbered_from_one() {
        let hits = file_hits(
            &query(&["oil", "change"]),
            Bucket::Areas,
            "areas/home/car-maintenance.md",
            "# Car maintenance\n\n  | 2026-09-14 | Oil change | 80 |  \nOil only\n",
        );
        assert_eq!(
            hits,
            [Hit {
                path: "areas/home/car-maintenance.md".to_owned(),
                line: Some(3),
                text: Some("| 2026-09-14 | Oil change | 80 |".to_owned()),
                bucket: Bucket::Areas,
            }]
        );
    }

    #[test]
    fn a_path_match_is_reported_only_when_no_line_matches() {
        let oil_change = query(&["oil", "change"]);
        let path = "resources/cars/oil-change-intervals/notes.md";
        assert_eq!(
            file_hits(&oil_change, Bucket::Resources, path, "Every 10,000 km.\n"),
            [Hit {
                path: path.to_owned(),
                line: None,
                text: None,
                bucket: Bucket::Resources,
            }]
        );
        let both = file_hits(&oil_change, Bucket::Resources, path, "Oil change every year\n");
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].line, Some(1));
    }

    #[test]
    fn a_long_line_is_cut_to_the_excerpt_limit() {
        let long = "oil change ".repeat(40);
        let cut = excerpt(&long);
        assert!(cut.ends_with("..."), "{cut}");
        assert_eq!(cut.chars().count(), MAX_TEXT_CHARS + 3);
        assert_eq!(excerpt("  short line  "), "short line");
    }
}
```

In `src/search/mod.rs`, add `mod matcher;` directly below `mod bucket;`.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release search::matcher::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::Hit`, `super::MAX_TEXT_CHARS`, `super::Query`, `super::excerpt`, `super::file_hits``.

- [ ] **Step 3: Write the minimal implementation**

In `src/search/matcher.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use serde::Serialize;

use super::bucket::Bucket;

/// The longest excerpt a hit carries; a longer line is cut and ends in `...`.
pub const MAX_TEXT_CHARS: usize = 200;

/// The words searched for. Every word must appear, case-insensitively, on one
/// line, or all of them in a file's workspace-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    text: String,
    terms: Vec<String>,
}

impl Query {
    /// Split every argument on whitespace; `None` when no word is left.
    #[must_use]
    pub fn parse(raw: &[String]) -> Option<Self> {
        let words: Vec<&str> = raw.iter().flat_map(|part| part.split_whitespace()).collect();
        if words.is_empty() {
            return None;
        }
        let text = words.join(" ");
        let terms = words.into_iter().map(str::to_lowercase).collect();
        Some(Self { text, terms })
    }

    /// The words as typed, joined by single spaces.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether every word appears in `haystack`, ignoring case.
    #[must_use]
    pub fn matches(&self, haystack: &str) -> bool {
        let haystack = haystack.to_lowercase();
        self.terms.iter().all(|term| haystack.contains(term.as_str()))
    }
}

/// One search result. `line` and `text` are `None` for a path-only match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    /// 1-based.
    pub line: Option<usize>,
    pub text: Option<String>,
    pub bucket: Bucket,
}

/// Every matching line of one file, or one path-only hit when no line
/// matches but the path does.
#[must_use]
pub fn file_hits(query: &Query, bucket: Bucket, path: &str, contents: &str) -> Vec<Hit> {
    let mut hits: Vec<Hit> = contents
        .lines()
        .enumerate()
        .filter(|(_, line)| query.matches(line))
        .map(|(index, line)| Hit {
            path: path.to_owned(),
            line: Some(index + 1),
            text: Some(excerpt(line)),
            bucket,
        })
        .collect();
    if hits.is_empty() && query.matches(path) {
        hits.push(Hit {
            path: path.to_owned(),
            line: None,
            text: None,
            bucket,
        });
    }
    hits
}

/// A line trimmed, and cut to `MAX_TEXT_CHARS` characters with `...` when
/// longer.
#[must_use]
pub fn excerpt(line: &str) -> String {
    let line = line.trim();
    if line.chars().count() <= MAX_TEXT_CHARS {
        return line.to_owned();
    }
    let cut: String = line.chars().take(MAX_TEXT_CHARS).collect();
    format!("{cut}...")
}
```

Replace `src/search/mod.rs` with:

```rust
//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers and `matcher` decides what a
//! query matches. The command shell is `command::search`.

mod bucket;
mod matcher;

pub use bucket::Bucket;
pub use matcher::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release search::matcher::`
Expected: PASS, 5 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.117.4"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/search/matcher.rs src/search/mod.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(search): match every word on one line, or all of them in the path

search::Query splits its arguments into words and matches them
case-insensitively; file_hits yields every matching line with a trimmed,
capped excerpt, and one path-only hit only when no line matches. Not yet
reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 22: `search::walk`, the bounded traversal

**Files:**
- Create: `src/search/walk.rs`
- Modify: `src/search/mod.rs`
- Test: `src/search/walk.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/search/walk.rs` with only the module doc and the tests:

```rust
//! Which files `brain search` reads: the buckets and the root `scratch.md`,
//! skipping dotted names (the rule `entry::hidden_below` keeps for the
//! picker) and anything that is not a small text file.

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{MAX_FILE_BYTES, collect_hits, is_text_file};
    use crate::search::{Bucket, Query};

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    fn oil_change() -> Query {
        Query::parse(&["oil".to_owned(), "change".to_owned()]).expect("two words")
    }

    fn notes() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        write(root, "areas/home/car-maintenance.md", "# Car maintenance\n\n| 2026-09-14 | Oil change |\n");
        write(root, "resources/cars/oil-change-intervals/notes.md", "Every 10,000 km.\n");
        write(root, "archive/2025/old-car.md", "Oil change at the old garage\n");
        write(root, "scratch.md", "Oil change reminder\n");
        write(root, "areas/.drafts/oil-change.md", "oil change\n");
        write(root, "areas/home/.oil-change.md", "oil change\n");
        write(root, "areas/home/oil-change.pdf", "oil change\n");
        let large = format!("{}\noil change\n", "x".repeat(usize::try_from(MAX_FILE_BYTES).expect("fits")));
        write(root, "capture/large.txt", &large);
        temp
    }

    fn paths(root: &Path, buckets: &[Bucket]) -> Vec<String> {
        let mut found: Vec<String> = collect_hits(root, buckets, &oil_change())
            .into_iter()
            .map(|hit| hit.path)
            .collect();
        found.sort();
        found
    }

    #[test]
    fn every_bucket_is_read_and_dotted_binary_and_large_files_are_skipped() {
        let temp = notes();
        assert_eq!(
            paths(temp.path(), &Bucket::ALL),
            [
                "archive/2025/old-car.md",
                "areas/home/car-maintenance.md",
                "resources/cars/oil-change-intervals/notes.md",
                "scratch.md",
            ]
        );
    }

    #[test]
    fn named_buckets_limit_the_walk() {
        let temp = notes();
        assert_eq!(paths(temp.path(), &[Bucket::Archive]), ["archive/2025/old-car.md"]);
        assert_eq!(paths(temp.path(), &[Bucket::Scratch]), ["scratch.md"]);
    }

    #[test]
    fn a_workspace_without_the_buckets_finds_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert!(collect_hits(temp.path(), &Bucket::ALL, &oil_change()).is_empty());
    }

    #[test]
    fn text_files_are_markdown_text_and_csv_in_any_case() {
        for name in ["a.md", "b.TXT", "c.csv"] {
            assert!(is_text_file(Path::new(name)), "{name}");
        }
        for name in ["d.pdf", "README", ".METADATA.json"] {
            assert!(!is_text_file(Path::new(name)), "{name}");
        }
    }
}
```

In `src/search/mod.rs`, add `mod walk;` directly below `mod matcher;`.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release search::walk::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::MAX_FILE_BYTES`, `super::collect_hits`, `super::is_text_file``.

- [ ] **Step 3: Write the minimal implementation**

In `src/search/walk.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::bucket::Bucket;
use super::matcher::{Hit, Query, file_hits};

/// Files larger than this are skipped rather than read.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

const TEXT_EXTENSIONS: [&str; 3] = ["md", "txt", "csv"];

/// Whether `path` names a text file a search reads.
#[must_use]
pub fn is_text_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            TEXT_EXTENSIONS
                .iter()
                .any(|text| extension.eq_ignore_ascii_case(text))
        })
}

/// Every hit in `buckets` under `root`. An unreadable entry, a file larger
/// than `MAX_FILE_BYTES`, and a file that is not UTF-8 are skipped, so one bad
/// file never fails a search.
#[must_use]
pub fn collect_hits(root: &Path, buckets: &[Bucket], query: &Query) -> Vec<Hit> {
    let mut hits = Vec::new();
    for &bucket in buckets {
        for path in bucket_files(root, bucket) {
            if let Some(contents) = read_small_text(&path) {
                hits.extend(file_hits(query, bucket, &relative(root, &path), &contents));
            }
        }
    }
    hits
}

fn bucket_files(root: &Path, bucket: Bucket) -> Vec<PathBuf> {
    let place = root.join(bucket.relative_path());
    if bucket == Bucket::Scratch {
        return if place.is_file() { vec![place] } else { Vec::new() };
    }
    WalkDir::new(&place)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !crate::entry::hidden_below(&place, entry.path()))
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && is_text_file(entry.path()))
        .map(walkdir::DirEntry::into_path)
        .collect()
}

fn read_small_text(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Workspace-relative, `/`-separated.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
```

`crate::entry::hidden_below` is at `src/entry.rs:159`; `relative` is the same rule as the private helper in `src/reindex/walk.rs:113`. A missing bucket directory yields one walk error, which `filter_map(Result::ok)` drops.

Replace `src/search/mod.rs` with:

```rust
//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers, `matcher` decides what a query
//! matches, and `walk` decides which files are read. The command shell is
//! `command::search`.

mod bucket;
mod matcher;
mod walk;

pub use bucket::Bucket;
pub use matcher::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
pub use walk::{MAX_FILE_BYTES, collect_hits, is_text_file};
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release search::walk::`
Expected: PASS, 4 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.117.5"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/search/walk.rs src/search/mod.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(search): walk the buckets for small text files

search::collect_hits reads .md, .txt, and .csv files up to 1 MiB under the
selected buckets and the root scratch.md, skips dotted names with the
picker's rule, and skips unreadable or non-UTF-8 files instead of failing.
Not yet reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 23: `search::report`, ordering and truncation

**Files:**
- Create: `src/search/report.rs`
- Modify: `src/search/mod.rs`
- Test: `src/search/report.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/search/report.rs` with only the module doc and the tests:

```rust
//! The order, count, and truncation of a search's hits.

#[cfg(test)]
mod tests {
    use super::build;
    use crate::search::{Bucket, Hit, Query};

    fn oil_change() -> Query {
        Query::parse(&["oil change".to_owned()]).expect("two words")
    }

    fn hit(bucket: Bucket, path: &str, line: Option<usize>) -> Hit {
        Hit {
            path: path.to_owned(),
            line,
            text: line.map(|_| "Oil change".to_owned()),
            bucket,
        }
    }

    #[test]
    fn hits_order_by_bucket_then_path_then_line_with_archive_last() {
        let report = build(
            &oil_change(),
            vec![
                hit(Bucket::Archive, "archive/a.md", Some(1)),
                hit(Bucket::Areas, "areas/b.md", Some(9)),
                hit(Bucket::Areas, "areas/b.md", Some(2)),
                hit(Bucket::Projects, "projects/z.md", Some(1)),
                hit(Bucket::Areas, "areas/a.md", None),
            ],
            50,
        );
        let order: Vec<(&str, Option<usize>)> = report
            .hits
            .iter()
            .map(|hit| (hit.path.as_str(), hit.line))
            .collect();
        assert_eq!(
            order,
            [
                ("projects/z.md", Some(1)),
                ("areas/a.md", None),
                ("areas/b.md", Some(2)),
                ("areas/b.md", Some(9)),
                ("archive/a.md", Some(1)),
            ]
        );
        assert!(!report.truncated);
    }

    #[test]
    fn the_limit_truncates_and_says_so_but_total_counts_everything() {
        let hits = (1..=3).map(|line| hit(Bucket::Areas, "areas/a.md", Some(line))).collect();
        let report = build(&oil_change(), hits, 2);
        assert_eq!((report.total, report.hits.len(), report.truncated), (3, 2, true));
    }

    #[test]
    fn the_json_shape_is_the_contract() {
        let report = build(
            &oil_change(),
            vec![
                Hit {
                    path: "resources/cars/oil-change-intervals/notes.md".to_owned(),
                    line: None,
                    text: None,
                    bucket: Bucket::Resources,
                },
                Hit {
                    path: "areas/home/car-maintenance.md".to_owned(),
                    line: Some(7),
                    text: Some("| 2026-09-14 | Oil change |".to_owned()),
                    bucket: Bucket::Areas,
                },
            ],
            50,
        );
        assert_eq!(
            serde_json::to_string(&report).expect("serialize"),
            concat!(
                r#"{"query":"oil change","total":2,"truncated":false,"hits":["#,
                r#"{"path":"areas/home/car-maintenance.md","line":7,"text":"| 2026-09-14 | Oil change |","bucket":"areas"},"#,
                r#"{"path":"resources/cars/oil-change-intervals/notes.md","line":null,"text":null,"bucket":"resources"}]}"#
            )
        );
    }
}
```

In `src/search/mod.rs`, add `mod report;` directly below `mod matcher;`.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release search::report::`
Expected: FAIL to compile with `error[E0432]: unresolved import `super::build``.

- [ ] **Step 3: Write the minimal implementation**

In `src/search/report.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use serde::Serialize;

use super::matcher::{Hit, Query};

/// How many hits `brain search` prints when `--limit` is not given.
pub const DEFAULT_LIMIT: usize = 50;

/// What `brain search` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The words searched for, joined by single spaces.
    pub query: String,
    /// Every hit found, printed or not.
    pub total: usize,
    /// Whether the limit left hits out.
    pub truncated: bool,
    pub hits: Vec<Hit>,
}

/// Order `hits` by bucket (active before `archive/`), then path, then line
/// (a path-only hit first), and keep the first `limit`.
#[must_use]
pub fn build(query: &Query, mut hits: Vec<Hit>, limit: usize) -> Report {
    hits.sort_by(|left, right| {
        left.bucket
            .cmp(&right.bucket)
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
    });
    let total = hits.len();
    hits.truncate(limit);
    Report {
        query: query.text().to_owned(),
        total,
        truncated: total > limit,
        hits,
    }
}
```

Replace `src/search/mod.rs` with:

```rust
//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers, `matcher` decides what a query
//! matches, `walk` decides which files are read, and `report` orders,
//! counts, and truncates. [`run`] is the glue; the command shell is
//! `command::search`.

mod bucket;
mod matcher;
mod report;
mod walk;

pub use bucket::Bucket;
pub use matcher::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
pub use report::{DEFAULT_LIMIT, Report, build};
pub use walk::{MAX_FILE_BYTES, collect_hits, is_text_file};

use std::path::Path;

/// Search the selected buckets of `root` (every bucket when `buckets` is
/// empty) and return the ordered report, keeping at most `limit` hits.
#[must_use]
pub fn run(root: &Path, query: &Query, buckets: &[Bucket], limit: usize) -> Report {
    build(query, collect_hits(root, &Bucket::selected(buckets), query), limit)
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --release search::report::`
Expected: PASS, 3 tests.

Run: `cargo test --release search::`
Expected: PASS, 15 tests (3 bucket, 5 matcher, 4 walk, 3 report).

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.117.6"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/search/report.rs src/search/mod.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(search): order, count, and truncate search hits

search::build orders hits by bucket (archive last), then path, then line,
keeps the first --limit, and reports the total and whether any were left
out; its JSON is the brain search contract. search::run is the glue. Not
yet reachable.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 24: `brain search` on the command line

**Files:**
- Create: `src/cli/search.rs`, `src/command/search.rs`
- Modify: `src/cli/mod.rs` (module list, re-exports, `Cmd`)
- Modify: `src/workspace/bootstrap_policy.rs` (`Invocation`, both policy matches, `invocation_for`)
- Modify: `src/command/dispatch.rs` (route and the exhaustive list)
- Modify: `src/command/mod.rs` (module list)
- Test: `src/command/search.rs` (inline `mod tests`)

- [ ] **Step 1: Write the failing tests**

Create `src/command/search.rs` with only the module doc and the tests:

```rust
//! `brain search`: find notes by content and by path, without the TUI.
//!
//! The walk, the matching, and the order are `crate::search`. This shell
//! resolves the terms (asking a person on a terminal when none were given),
//! runs the search, and prints grouped, themed rows or the JSON report.

#[cfg(test)]
mod tests {
    use super::{render, resolve_query};
    use crate::search::{Bucket, Hit, Report};
    use crate::theme::Theme;
    use crate::workspace::{BootstrapPolicy, Invocation, bootstrap_policy, invocation_for};

    fn report(total: usize, hits: Vec<Hit>) -> Report {
        Report {
            query: "oil change".to_owned(),
            total,
            truncated: total > hits.len(),
            hits,
        }
    }

    fn line_hit() -> Hit {
        Hit {
            path: "areas/home/car-maintenance.md".to_owned(),
            line: Some(4),
            text: Some("| 2026-09-14 | Oil change |".to_owned()),
            bucket: Bucket::Areas,
        }
    }

    fn path_hit() -> Hit {
        Hit {
            path: "resources/cars/oil-change-intervals/notes.md".to_owned(),
            line: None,
            text: None,
            bucket: Bucket::Resources,
        }
    }

    #[test]
    fn search_parses_terms_buckets_limit_and_json() {
        let cli = crate::cli::try_parse_from([
            "brain", "search", "oil", "change", "--in", "areas", "--in", "archive", "--limit", "5",
            "--json",
        ])
        .expect("parse");
        let Some(crate::cli::Cmd::Search(args)) = &cli.command else {
            panic!("expected brain search");
        };
        assert_eq!(args.terms, ["oil", "change"]);
        assert_eq!(args.buckets, [Bucket::Areas, Bucket::Archive]);
        assert_eq!(args.limit, 5);
        assert!(args.json);
        assert_eq!(invocation_for(&cli), Invocation::Search);
        assert_eq!(bootstrap_policy(Invocation::Search), BootstrapPolicy::ReadyWorkspace);
    }

    #[test]
    fn the_limit_defaults_to_fifty_and_refuses_zero() {
        let cli = crate::cli::try_parse_from(["brain", "search", "oil"]).expect("parse");
        let Some(crate::cli::Cmd::Search(args)) = &cli.command else {
            panic!("expected brain search");
        };
        assert_eq!(args.limit, crate::search::DEFAULT_LIMIT);
        assert_eq!(crate::search::DEFAULT_LIMIT, 50);
        assert!(crate::cli::try_parse_from(["brain", "search", "oil", "--limit", "0"]).is_err());
    }

    #[test]
    fn no_terms_still_parses_so_the_command_can_ask() {
        let cli = crate::cli::try_parse_from(["brain", "search"]).expect("parse");
        let Some(crate::cli::Cmd::Search(args)) = &cli.command else {
            panic!("expected brain search");
        };
        assert!(args.terms.is_empty());
    }

    #[test]
    fn given_terms_are_used_without_asking() {
        let query = resolve_query(&["oil".to_owned(), "change".to_owned()], true, || {
            panic!("must not ask")
        })
        .expect("a query");
        assert_eq!(query.text(), "oil change");
    }

    #[test]
    fn a_terminal_with_no_terms_asks_for_them() {
        let query = resolve_query(&[], true, || Ok(Some("oil change\n".to_owned()))).expect("a query");
        assert_eq!(query.text(), "oil change");
    }

    #[test]
    fn no_terms_off_a_terminal_or_a_blank_answer_errors_with_the_usage() {
        let off_terminal = resolve_query(&[], false, || panic!("must not ask"))
            .expect_err("no terms")
            .to_string();
        assert!(off_terminal.contains("brain search <terms...>"), "{off_terminal}");
        assert!(resolve_query(&[], true, || Ok(Some("   \n".to_owned()))).is_err());
        assert!(resolve_query(&[], true, || Ok(None)).is_err());
    }

    #[test]
    fn hits_print_grouped_by_bucket_with_path_line_and_text() {
        assert_eq!(
            render(&report(2, vec![line_hit(), path_hit()]), Theme::dark(false)),
            concat!(
                "2 hit(s) for \"oil change\"\n",
                "areas\n",
                "  areas/home/car-maintenance.md:4  | 2026-09-14 | Oil change |\n",
                "resources\n",
                "  resources/cars/oil-change-intervals/notes.md  (path match)\n",
            )
        );
    }

    #[test]
    fn a_truncated_report_says_how_many_were_left_out() {
        let out = render(&report(3, vec![line_hit()]), Theme::dark(false));
        assert!(out.starts_with("3 hit(s) for \"oil change\"\n"), "{out}");
        assert!(out.contains("showing 1 of 3"), "{out}");
    }

    #[test]
    fn no_hits_says_so() {
        assert_eq!(
            render(&report(0, Vec::new()), Theme::dark(false)),
            "No notes match \"oil change\".\n"
        );
    }
}
```

In `src/command/mod.rs`, add the module directly below `pub mod reindex;`:

```rust
pub mod reindex;
pub mod search;
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --release command::search::`
Expected: FAIL to compile with `error[E0432]: unresolved imports `super::render`, `super::resolve_query``, `no variant named `Search` found for enum `Cmd``, and `no variant named `Search` found for enum `Invocation``.

- [ ] **Step 3: Add the arguments and the top-level command**

Create `src/cli/search.rs`:

```rust
//! `brain search`: the CLI surface for finding notes by content and path.

use clap::Args;

#[derive(Args, Debug)]
pub struct NotesSearchArgs {
    /// Words to find. Every word must appear on one line of a note, or all of
    /// them in its path. Omit them at a terminal to be asked.
    pub terms: Vec<String>,

    /// Emit one JSON object instead of grouped, themed rows.
    #[arg(long)]
    pub json: bool,

    /// Print at most this many hits; the total is still reported.
    #[arg(
        long,
        default_value_t = crate::search::DEFAULT_LIMIT,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..)
    )]
    pub limit: usize,

    /// Only search this place; repeat it for several. Default: all of them.
    #[arg(long = "in", value_enum, value_name = "BUCKET")]
    pub buckets: Vec<crate::search::Bucket>,
}
```

`RangedU64ValueParser::<T>::new().range(..)` is clap 4's ranged integer parser for any `T: TryFrom<u64>` (`clap_builder` `src/builder/value_parser.rs:1514`).

In `src/cli/mod.rs`:

- add `mod search;` directly below `mod project;`;
- add `pub use search::NotesSearchArgs;` directly below `pub use project::*;`;
- in `enum Cmd`, add directly below `Project(ProjectArgs),`:

```rust

    /// Find notes by content and by path, without the TUI. Every word must
    /// appear on one line of a note, or all of them in its path. Not the
    /// brain search view, which fuzzy-matches names inside the TUI.
    Search(NotesSearchArgs),
```

The struct is named `NotesSearchArgs` so it cannot be confused with the tasks parser's `tasks::cli::SearchArgs` (`brain tasks search`).

- [ ] **Step 4: Classify it as an ordinary ready-workspace command**

In `src/workspace/bootstrap_policy.rs`:

- in `enum Invocation`, add `Search,` on the line directly below `Project,`;
- in `registry_only_prompt_order`, add `| Invocation::Search` on the line directly below `| Invocation::Project` (this match returns `None` for it);
- in `bootstrap_policy`, add `| Invocation::Search` on the line directly below `| Invocation::Project` (this arm is `BootstrapPolicy::ReadyWorkspace`);
- in `invocation_for`, add directly below `Some(Cmd::Project(_)) => Invocation::Project,`:

```rust
        Some(Cmd::Search(_)) => Invocation::Search,
```

- [ ] **Step 5: Write the shell and route it**

In `src/command/search.rs`, insert between the module doc and `#[cfg(test)]`:

```rust
use std::io::IsTerminal as _;

use anyhow::{Result, bail};

use crate::cli::NotesSearchArgs;
use crate::search::{Query, Report};
use crate::theme::Theme;
use crate::workspace::CommandContext;

const USAGE: &str = "brain search needs at least one term: \
                     brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...";

pub fn run(args: &NotesSearchArgs, context: &CommandContext) -> Result<()> {
    let theme = Theme::active();
    let query = resolve_query(&args.terms, std::io::stdin().is_terminal(), || {
        crate::command::prompt_tty_line(&theme.prompt("search for: "))
    })?;
    let report = crate::search::run(context.workspace.root(), &query, &args.buckets, args.limit);
    if args.json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        eprint!("{}", render(&report, theme));
    }
    Ok(())
}

/// The terms given, or on a terminal the ones a person types when asked.
/// Off a terminal, or with a blank answer, it is the usage error.
fn resolve_query(
    given: &[String],
    interactive: bool,
    ask: impl FnOnce() -> Result<Option<String>>,
) -> Result<Query> {
    if let Some(query) = Query::parse(given) {
        return Ok(query);
    }
    if interactive
        && let Some(answer) = ask()?
        && let Some(query) = Query::parse(&[answer])
    {
        return Ok(query);
    }
    bail!("{USAGE}")
}

fn render(report: &Report, theme: Theme) -> String {
    use std::fmt::Write as _;

    if report.total == 0 {
        return format!(
            "{}\n",
            theme.muted(&format!("No notes match \"{}\".", report.query))
        );
    }
    let mut out = format!(
        "{}\n",
        theme.heading(&format!("{} hit(s) for \"{}\"", report.total, report.query))
    );
    let mut current = None;
    for hit in &report.hits {
        if current != Some(hit.bucket) {
            current = Some(hit.bucket);
            let _ = writeln!(out, "{}", theme.info(hit.bucket.label()));
        }
        if let (Some(line), Some(text)) = (hit.line, &hit.text) {
            let _ = writeln!(
                out,
                "  {}  {}",
                theme.accent(&format!("{}:{line}", hit.path)),
                theme.value(text)
            );
        } else {
            let _ = writeln!(
                out,
                "  {}  {}",
                theme.accent(&hit.path),
                theme.muted("(path match)")
            );
        }
    }
    if report.truncated {
        let _ = writeln!(
            out,
            "{}",
            theme.muted(&format!(
                "showing {} of {}; add a word, narrow with --in, or raise --limit",
                report.hits.len(),
                report.total
            ))
        );
    }
    out
}
```

`crate::command::prompt_tty_line` (`src/command/configuration.rs:301`, re-exported by `src/command/mod.rs:18`) is the interactive helper `brain tasks set` uses for its field picker; it returns `Ok(None)` when `/dev/tty` cannot be opened. The terminal check uses stdin, as bootstrap does (`src/workspace/bootstrap.rs`), so a test or agent with a closed stdin is never asked.

In `src/command/dispatch.rs`, add directly below the `if let Some(Cmd::Project(args)) = &cli.command { ... }` block:

```rust
    if let Some(Cmd::Search(args)) = &cli.command {
        crate::logging::log("dispatch search");
        return super::search::run(args, context);
    }
```

and in the final `match cli.command`'s `unreachable!("short-lived command dispatched above")` arm, add `| Cmd::Search(_)` on the line directly below `| Cmd::Project(_)`.

- [ ] **Step 6: Run the tests to verify they pass**

Run: `cargo test --release command::search::`
Expected: PASS, 9 tests.

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 7: Try the help**

Run: `cargo build --release` then `./target/release/brain search --help`
Expected: the help shows `[TERMS]...`, `--json`, `--limit <LIMIT>` with `[default: 50]`, and `--in <BUCKET>` with the possible values `projects, areas, resources, capture, scratch, archive`.

- [ ] **Step 8: Commit**

In `Cargo.toml` line 8 set `version = "0.118.0"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add src/cli/search.rs src/cli/mod.rs src/command/search.rs src/command/mod.rs src/command/dispatch.rs src/workspace/bootstrap_policy.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
feat(search): add brain search

Finds notes by content and by path without the TUI: every word on one line
of a note, or all of them in its path, over projects, areas, resources,
capture, the root scratch.md, and archive (last). --limit (default 50),
--in, and --json; grouped, themed rows for people. With no terms a person
at a terminal is asked; anything else gets the usage.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 25: Integration test: `brain search` through the binary

**Files:**
- Create: `tests/search_cli.rs`

- [ ] **Step 1: Write the test**

Create `tests/search_cli.rs`:

```rust
//! `brain search` through the compiled binary, over invented notes.
#![allow(dead_code)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` holding a few invented notes.
fn notes_workspace(fixture: &Fixture) {
    let root = fixture.home.path().join("scratch");
    assert_success(&fixture.run(&[
        "workspace",
        "create",
        "--name",
        "scratch",
        "--root",
        path_arg(&root),
    ]));
    fixture.make_ready("scratch");
    for (relative, body) in [
        (
            "areas/home/car-maintenance.md",
            "# Car maintenance\n\n| Date | Work |\n| 2026-09-14 | Oil change |\n",
        ),
        ("resources/cars/oil-change-intervals/notes.md", "Every 10,000 km.\n"),
        ("archive/2025/old-car.md", "Oil change at the old garage\n"),
        ("areas/.drafts/oil-change.md", "oil change\n"),
    ] {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("note directory");
        std::fs::write(path, body).expect("note");
    }
}

fn search_json(fixture: &Fixture, args: &[&str]) -> serde_json::Value {
    let mut all = vec!["search"];
    all.extend_from_slice(args);
    all.extend(["--json", "-w", "scratch"]);
    let output = fixture.run(&all);
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("one JSON object on stdout")
}

#[test]
fn lines_and_paths_are_found_with_archive_last() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    assert_eq!(
        search_json(&fixture, &["oil", "change"]),
        serde_json::json!({
            "query": "oil change",
            "total": 3,
            "truncated": false,
            "hits": [
                {"path": "areas/home/car-maintenance.md", "line": 4,
                 "text": "| 2026-09-14 | Oil change |", "bucket": "areas"},
                {"path": "resources/cars/oil-change-intervals/notes.md", "line": null,
                 "text": null, "bucket": "resources"},
                {"path": "archive/2025/old-car.md", "line": 1,
                 "text": "Oil change at the old garage", "bucket": "archive"},
            ],
        })
    );
}

#[test]
fn the_limit_truncates_and_in_narrows() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    let limited = search_json(&fixture, &["oil", "change", "--limit", "1"]);
    assert_eq!(limited["total"], 3);
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["hits"].as_array().map(Vec::len), Some(1));

    let archived = search_json(&fixture, &["oil", "change", "--in", "archive"]);
    assert_eq!(archived["total"], 1);
    assert_eq!(archived["hits"][0]["bucket"], "archive");
}

#[test]
fn no_terms_off_a_terminal_is_the_usage_error() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    let output = fixture.run(&["search", "-w", "scratch"]);

    assert_failure_contains(&output, &["brain search <terms...>"]);
    assert!(output.stdout.is_empty());
}

#[test]
fn people_get_grouped_rows_and_a_count_on_stderr() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    let output = fixture.run(&["search", "oil", "change", "-w", "scratch"]);

    assert_success(&output);
    assert!(output.stdout.is_empty(), "the rows are not machine output");
    let rows = String::from_utf8_lossy(&output.stderr);
    assert!(rows.contains("3 hit(s) for \"oil change\""), "{rows}");
    assert!(rows.contains("areas/home/car-maintenance.md:4"), "{rows}");
}
```

`Command::output()` (used by `Fixture::run`) gives the child a closed stdin, so `no_terms_off_a_terminal_is_the_usage_error` exercises the non-interactive path. Helpers used from `tests/support/workspace_cli_support.rs`: `Fixture::{new, run, make_ready}`, `assert_success`, `assert_failure_contains`, `path_arg`.

- [ ] **Step 2: Run the test**

Run: `cargo test --release --test search_cli`
Expected: PASS, 4 tests.

- [ ] **Step 3: Watch it fail once, then restore**

Temporarily change `"line": 4,` to `"line": 3,` in the expected JSON and rerun `cargo test --release --test search_cli`.
Expected: FAIL in `lines_and_paths_are_found_with_archive_last`. Restore `4` and rerun; expected: PASS.

- [ ] **Step 4: Lint**

Run: `cargo fmt` then `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Commit**

In `Cargo.toml` line 8 set `version = "0.118.1"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add tests/search_cli.rs Cargo.toml Cargo.lock
git commit -F - <<'EOF'
test(search): pin brain search through the compiled binary

A line hit, a path-only hit, and an archived hit come back in bucket order
with archive last, a dotted folder is skipped, --limit truncates while the
total counts everything, --in narrows, no terms off a terminal is the usage
error, and people get grouped rows on stderr.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

### Task 26: Document `brain search`

**Files:**
- Modify: `docs/features.md` (row after `brain tasks search <q>` at line 470; new section before the `brain config` heading)
- Modify: `docs/architecture.md` (new `search/` section before the `picker/` heading at line 1307)
- Modify: `docs/glossary.md` (row after the **bucket** row at line 40)
- Modify: `docs/decisions.md` (append)
- Modify: `docs/testing.md` (row after `tests/verbose_cli.rs`)

- [ ] **Step 1: Update `docs/features.md`**

Insert this row immediately after the `brain tasks search <q>` row of the Subcommands table:

```markdown
| `brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...` | Find notes by content and by path without the TUI: every word on one line of a note, or all of them in its path, over the buckets and the root `scratch.md`, with `archive/` last. With no terms a person at a terminal is asked. See [`brain search`](#brain-search). |
```

Insert this section immediately before the `brain config` heading:

````markdown
### `brain search`

```
brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...
```

Finds notes by content and by path without the TUI. It walks `projects/`,
`areas/`, `resources/`, `capture/`, `archive/`, and the root `scratch.md`,
skipping dotted names and any file that is not `.md`, `.txt`, or `.csv` or is
larger than 1 MiB.

- **Matching:** the terms are split into words, and every word must appear,
  ignoring case, on one line, or all of them in the file's workspace-relative
  path. A file whose path matches while none of its lines do yields one
  path-only hit, with `line` and `text` set to `null`.
- **Order:** by bucket (`projects`, `areas`, `resources`, `capture`,
  `scratch`, then `archive`), then path, then line. `--limit` (default 50) caps
  the hits printed; `total` still counts them all and `truncated` says whether
  any were left out. `--in` (repeatable) searches only the named buckets.
- **Output:** grouped, themed `path:line  text` rows and a count on stderr, or
  with `--json` one object on stdout:

```json
{"query": "oil change", "total": 2, "truncated": false, "hits": [
  {"path": "areas/home/car-maintenance.md", "line": 7, "text": "| 2026-09-14 | Oil change | ...", "bucket": "areas"},
  {"path": "resources/cars/oil-change-intervals/notes.md", "line": null, "text": null, "bucket": "resources"}
]}
```

A line longer than 200 characters is cut and ends in `...`. With no terms, a
person at a terminal is asked for them; anywhere else the command exits with
its usage. It is not the brain search view: that view fuzzy-matches names
inside the TUI, while this command reads contents.
````

- [ ] **Step 2: Update `docs/architecture.md`**

Insert this section immediately before the `picker/` heading (line 1307):

```markdown
### `search/`
The pure core behind `brain search`. `bucket` names the places a search covers
(`Bucket`, whose declaration order is the result order with `archive/` last,
and `Bucket::selected` for `--in`); `matcher` owns `Query` (whitespace-split
words matched ignoring case) and the per-file hits (every matching line, else
one path-only hit); `walk` reads the files (`walkdir` under each bucket with
the dotted-name rule from `entry::hidden_below`, `.md`, `.txt`, and `.csv`
only, at most `MAX_FILE_BYTES`, unreadable or non-UTF-8 files skipped); and
`report` orders, counts, and truncates into the serializable `Report`. `run` in
`mod.rs` is the glue. The CLI is `cli/search.rs` (`NotesSearchArgs`); the
shell, the interactive fallback for missing terms, and the themed rows are
`command::search`. It shares nothing with the picker: the picker
fuzzy-matches names for a person, this reads contents for a script.
```

- [ ] **Step 3: Update `docs/glossary.md`**

Insert this row immediately after the **bucket** row of the two-axis layout table:

```markdown
| **search command** / **`brain search`** | The non-interactive note search for scripts and agents: every word on one line of a note, or all of them in its path, over the buckets and the root `scratch.md`. Not the brain search view, which fuzzy-matches names inside the TUI. | `search::` (`src/search/`); `command::search`; `cli::NotesSearchArgs` |
```

- [ ] **Step 4: Update `docs/decisions.md`**

Append at the end of the file:

```markdown
## `brain search` matches words on one line, with no index

| Choice | Why |
| --- | --- |
| Every word on one line, or all of them in the path | Deterministic and easy to predict, which a small model needs more than ranking. A fact split across lines is missed; if recall needs it, the fix is a whole-file fallback here, not logic in a caller. |
| A path-only hit only when no line of the file matches | A file named for the topic is still found, and a file with matching lines is not reported twice. |
| A plain walk with a size cap, no index | Workspaces are small enough for a walk to be fast, and an index would be one more thing that goes stale or has to sync. |
| Active buckets before `archive/` | Retired material stays findable but never crowds current notes out of a `--limit`. |
| It shares nothing with the picker | The picker ranks names fuzzily for a person; this matches contents exactly for a script. |
```

- [ ] **Step 5: Update `docs/testing.md`**

Insert this row immediately after the `tests/verbose_cli.rs` row of the Test layout table:

```markdown
| `tests/search_cli.rs` + `search::` and `command::search` tests | Word-on-one-line and whole-path matching, path-only hits only when no line matches, excerpt cutting, the walk's dotted-name, text-type, and size skips, bucket-then-path-then-line order with `archive/` last, limit truncation that keeps the total, the exact JSON contract, the no-terms prompt decision, the themed rows, and through the compiled binary the JSON, narrowed, limited, refused, and human forms. |
```

- [ ] **Step 6: Check the docs contract tests**

Run: `cargo test --release --test workspace_docs`
Expected: PASS.

- [ ] **Step 7: Commit**

In `Cargo.toml` line 8 set `version = "0.118.2"`, then run `cargo metadata --format-version 1 > /dev/null`.

```bash
git add docs/features.md docs/architecture.md docs/glossary.md docs/decisions.md docs/testing.md Cargo.toml Cargo.lock
git commit -F - <<'EOF'
docs(search): document brain search

Features gains the command row and a section with the matching rules, the
order, and the JSON shape; the architecture, glossary, decisions, and test
layout record the search module, how the command differs from the brain
search view, and why it matches words on one line with no index.

Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>
EOF
```

---

## Final verification

### Task 27: Full suite, strict lint, and side-effect-free smoke run

**Files:** none changed. If a step fails, fix the cause in the task that owns the file, commit that fix with its own patch bump, and rerun this task from Step 1.

- [ ] **Step 1: Run the whole release suite**

Run: `cargo test --release`
Expected: PASS for both crates (several minutes), including `due_phrase_cli`, `project_list_cli`, `stats_cli`, `search_cli`, `workspace_docs`, `workspace_readiness`, and `module_structure`.

- [ ] **Step 2: Strict lint and formatting**

Run: `cargo clippy --release --all-targets -- -D warnings`
Expected: no warnings.

Run: `cargo fmt --check` and then `git diff --check`
Expected: both print nothing.

- [ ] **Step 3: No em dashes were added**

Run: `git diff 4d2f98a2..HEAD -U0 -- src tests docs/features.md docs/architecture.md docs/data-model.md docs/glossary.md docs/decisions.md docs/testing.md | grep '^+' | grep -c $'\xe2\x80\x94'`
Expected: `0`. (`4d2f98a2` is the spec commit this plan starts from; the paths are the ones this plan touches.)

- [ ] **Step 4: Help for every new surface**

Run, one after another:

```bash
./target/release/brain --help
./target/release/brain search --help
./target/release/brain stats --help
./target/release/brain project list --help
./target/release/brain tasks add --help
./target/release/brain tasks set --help
./target/release/brain tasks defer --help
```

Expected: `search` and `stats` appear in the root help; each command's help shows the flags and the due-date phrases documented above.

- [ ] **Step 5: The AGENTS.md smoke commands**

Run, one after another (read-only; they print local workspace data to this terminal only):

```bash
./target/release/brain workspace list
./target/release/brain config list -b brain
./target/release/brain sync status -b family
./target/release/brain receiver status -b family
./target/release/brain server status
./target/release/brain tasks today --no-tui -b brain
./target/release/brain stats -b brain
./target/release/brain project list -b brain
```

Expected: each succeeds as before this plan; `stats` prints the six-row summary and `project list` the table, both on stderr.

- [ ] **Step 6: Version and lock agree**

Run: `grep '^version' Cargo.toml && grep -A1 '^name = "brain"$' Cargo.lock`
Expected: the same version in both, `0.118.2` when the phases landed in order 1 to 4.

- [ ] **Step 7: Hand off for review**

Follow AGENTS.md "Finishing a plan": resolve loose ends, then run `/avandar-code-review` in Auto mode and the full `/diff-review` in Initial mode across the branch. No push, merge, or pull request without the owner's explicit request.

---

## Self-review

Checked against the spec and the brief after writing:

| Requirement | Where |
| --- | --- |
| 6.1.1 `resolve_due_phrase(raw, today) -> Result<Option<NaiveDate>>` in `src/tasks/due_phrase.rs`, every row of the table | Task 2 (each row has a case in `every_documented_form_resolves_against_today` or `an_empty_phrase_means_no_date`; "anything else" in `anything_else_is_refused_with_every_accepted_form`) |
| Weekday arithmetic extracted, selector unchanged | Task 1 (selector tests are the guard) |
| `add` rejects unparseable and stores ISO; regression for `--due tomorrow` | Task 3 (`a_due_phrase_is_stored_as_the_date_it_names`), Task 6 through the binary |
| `set` replaces `normalize_due` | Task 4 |
| `defer` keeps `+Nd`, everything else through the grammar | Task 5 |
| `due` in `add --json` (`created[].due`) and `set --json` (top-level `due`), existing fields unchanged | Tasks 3 and 4, exact-string tests |
| 6.1.2 `brain search`: buckets, dot-directories, text filter with a size cap, same-line or whole-path, ordering, `--json` shape, human rows and count, prompt on a terminal, `--limit`, `--in` | Tasks 20 to 25 |
| 6.1.3 `brain project list`: `--status` repeatable, `--archived`, open means not `done`, JSON shape, themed table headed by counts | Tasks 8 to 11 |
| 6.1.4 `brain stats`: JSON shape, `tasks.types` without `mit`, counts from view and scan functions or bounded file counts, no sync lock, no network, short themed summary | Tasks 13 to 18 |
| Section 8 docs | Tasks 7, 12, 19, 26 (plus D2, D3) |
| Section 9: red-green on each pure core, one integration test per command | Every core task starts with a failing test; Tasks 6, 11, 18, 25 |
| Section 10 phases 1 to 4, independent | Phases 1 to 4 here; Task 8 and Task 13 share one module behind a skip check |

Placeholder scan: no "TBD", no step without its code or command, no reference to another task's code (Task 13 repeats Task 8 in full). Type consistency: `ProjectRecord`, `ProjectScan`, `StatusCounts`, `record_from_json`, `scan` (Tasks 8 and 13); `ProjectList`, `parse_statuses`, `list` (Task 9, used in Task 10); `TaskCounts`, `HabitCounts`, `task_counts`, `habit_counts` (Task 14), `NoteCounts`, `InboxCounts`, `note_counts`, `inbox_counts`, `WALK_LIMIT` (Task 15), `Snapshot`, `Sources`, `assemble`, `collect` (Task 16, used in Task 17); `Bucket` (Task 20), `Query`, `Hit`, `file_hits`, `excerpt`, `MAX_TEXT_CHARS` (Task 21), `collect_hits`, `is_text_file`, `MAX_FILE_BYTES` (Task 22), `Report`, `build`, `DEFAULT_LIMIT`, `run` (Task 23, used in Task 24); `resolve_due_phrase`, `resolve_weekday_phrase`, `DUE_PHRASES` (Tasks 1 and 2, used in Tasks 3 to 5); `CreatedRow.due` (Task 3), `SetPlan.due` and `SetReport.due` (Task 4); `When::parse(raw, today)` (Task 5).

## Assumptions to confirm during implementation

1. **Clap's ranged parser for `usize`.** `clap::builder::RangedU64ValueParser::<usize>::new().range(1..)` with `default_value_t = crate::search::DEFAULT_LIMIT` is read from clap_builder 4.6 sources, not compiled. If the derive rejects it, make `limit: u64` with `value_parser = clap::value_parser!(u64).range(1..)` and convert with `usize::try_from(args.limit).unwrap_or(usize::MAX)` in `command::search::run`; the tests stay the same.
2. **The included test support under `#![allow(dead_code)]`.** Each new integration test includes `tests/support/workspace_cli_support.rs` and uses only part of it; the crate-level allow is expected to keep `clippy -D warnings` clean. If clippy still flags something in the support file, list it in the allow (for example `#![allow(dead_code, unused_imports)]`) rather than editing the shared support.
3. **A fresh workspace seeds no notes.** The stats integration test expects zero notes in `areas/`, `resources/`, and `archive/` of a workspace made by `workspace create` plus its first commands (seeding writes only directories, CSVs, counters, and `.config`, per `src/workspace/initialize/seed.rs`). If a future seed adds a Markdown file to a bucket, the expected counts move with it.
4. **Bootstrap for the read-only commands.** `search` and `stats` use the ordinary ready-workspace bootstrap (deviation D8). On a machine that has never had the workspace root, that bootstrap may run the first-use setup sync before the command, and when this machine's person has no persona it prompts on a terminal or prints a one-line notice on stderr (`src/workspace/bootstrap.rs:161`), as it does for every ordinary command. Neither touches stdout, so the JSON contracts hold; the commands themselves take no lock and contact no remote. If Pigeon's per-request `brain stats` call should skip the persona hook, that is a one-line addition to `prompts_for_missing_persona` (`src/personalization/onboarding.rs:56`) and a decision for the owner.
5. **`tasks add --start` still stores its raw text.** Only `--due` is in this spec. `--start` has the same class of bug (a phrase is stored verbatim); it is left for a later change.
6. **Midnight in integration tests.** The task and stats integration tests skip their date-relative assertions when the local date changes mid-test, rather than asserting against two days.
7. **Line numbers.** Locations such as `src/tasks/add.rs:288-316` are from the plan's base commit `4d2f98a2`. Earlier tasks shift later lines in the same file; edits are anchored on the quoted code, not the numbers.
