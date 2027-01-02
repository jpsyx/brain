# Multi-TUI M3 Live Ownership Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give every running conversation exactly one owner on the whole machine, keep that true through crashes, server restarts and late events, and show it in `brain server status` and `brain receiver status`.

**Architecture:** A new module, `src/ownership/`, keeps one SQLite file per boot that lists TUIs, launches and claims. A note outside it says that this boot has one, so a lost file is never replaced. The controller claims before an agent exists, the agent hooks claim when a conversation changes, and each agent runs below a small guard process that is the only one to signal it after its TUI is gone. Recovery frees a claim only with proof that its agent stopped. The shared server keeps its job of routing messages: it checks each registration against that file and never decides who owns a conversation.

**Tech Stack:** Rust 2024, clap, ratatui, rusqlite, fs2, nix, uuid, serde, portable-pty and vt100 as they are used today; the Python 3 hooks; the pi TypeScript extension. No new dependency.

---

## Inputs and boundaries

Read first: [repository rules](/AGENTS.md), [glossary](/docs/glossary.md), [architecture](/docs/architecture.md), [testing](/docs/testing.md), the [approved M3 design](/docs/superpowers/specs/2026-12-26-multi-tui-m3-live-ownership-design.md) and the M3 section of the [roadmap](/docs/superpowers/plans/2026-12-16-multi-tui-roadmap.md). The [M1](/docs/superpowers/specs/2026-12-17-multi-tui-m1-prompt-free-trust-design.md) and [M2](/docs/superpowers/specs/2026-12-19-multi-tui-m2-close-sessions-reopen-main-design.md) contracts still hold.

- **Approval.** Pablo approved the design (G1 to G4, and H1 with one change). The written spec and this plan are approved by their writer only, which is what Pablo chose for this job.
- **Branch and baseline.** `feat/m3-live-ownership`, from `84c030d6eae08921dafed849c4f281f8cd7c74c9`, Brain 0.124.0. Three documentation commits follow it, so Task 1 finds 0.124.3 and ends with 0.124.4.
- **In scope:** what the spec lists, for Claude, Codex and pi, on macOS and Linux.
- **Out of scope:** more than one TUI per workspace, saved-set selection and a designated receiver owner (M4), automatic receiver takeover (M5), anything later, and any force option for a protected conversation (H1).
- **Unchanged:** workspace database schema 14, registry 5, users 1, tasks 2. **Stop and report with evidence** if a task seems to need a change to one of these, a new dependency, or a different decision from the spec.
- **Never:** install or update Brain on a Mac that runs it for real, touch production services, use real providers or real conversations, print credentials, push, merge or publish.

**Between Task 7 and Task 9 every build is a test build only.** Task 7 starts writing the record, Task 8 changes the hooks and Task 9 is what installs them.

The numbered implementation tasks are complete on the milestone branch. Their
step checkboxes preserve the original procedure; the release evidence is tracked
under [the full gate](#the-full-gate-once-by-the-coordinator).

### File and responsibility map

| File | Job after M3 |
| --- | --- |
| `src/ownership/{model,decision}.rs` | Plain types, and every decision as a pure function |
| `src/ownership/process.rs` | Start times, process groups, boot ID. The only place in this module that runs `ps`. It never sends a signal. |
| `src/ownership/guard/` | `brain __agent-guard`: leads the group of one agent, holds its lock, and is the only process that signals an agent whose TUI is gone |
| `src/ownership/witness.rs` | The note: whether this boot has a record, and which one |
| `src/ownership/{schema.rs,store/}` | The file, its identity and permissions, and short transactions |
| `src/ownership/{recovery,handle,lease}.rs` | Judge, settle and sweep; this TUI's claims; one launch's row |
| `src/ownership/{service,release,report}.rs` | What a TUI does besides claiming; `brain server release`; the status model |
| `src/agent/controller/{mod,preparation,ownership}.rs`, `bundle/grant.rs` | Claim before the spawn, release after a confirmed exit, grant 2 |
| `src/agent/controller/{watch,refusal}.rs` | Read what a launch's hooks reported: the conversation it is bound to, and `binding-refused.json` |
| `src/main.rs`, `src/pty_pane.rs`, `src/agent/frontend.rs` | Become a guard when asked, and start an agent below one |
| `scripts/agent_session_{start,stop}_hook.py`, `scripts/receiver_observation_bridge.py`, `scripts/pi_brain_extension.ts` | Claim a new conversation, bind it, report a refusal |
| `src/startup_migration/live_ownership.rs`, `src/startup_migration/assets/v0_124_0/` | Up, down, the frozen 0.124.0 hooks |
| `src/tui/app_ownership/` (new) | Startup recovery, the 30 second maintenance, refusals |
| `src/tui/{runtime,state,app_brain,app_manual_session,app_skill_session,draw,handlers}/` | Registration, stopped tabs, order of a quit |
| `src/state/{mod,database,protection}.rs`, `src/state/receiver/store/reconciliation/cleanup.rs` | Free a lock only when nothing protects it |
| `src/server/{control,lifecycle}/`, with `src/server/control/server/live_tuis.rs` (new) | Protocol 4 |
| `src/command/server/`, `src/cli/`, `src/tui/{action,palette,app_actions}/` | `status.rs` and `release.rs` (new), `killall`, receiver rows, the palette row and `palette/stuck.rs` (new) |
| `tests/agent_guard.rs`, `tests/ownership_processes.rs`, `tests/ownership_processes/`, `tests/ownership_hooks.rs`, `tests/support/{ownership_grant,live_tui}.rs`, `tests/fixtures/m1/m3_*.py`, `scripts/check_m3_ownership.py` | Evidence |

Files near the 400-line budget get a new child module, not more lines: `src/agent/controller/preparation.rs`, `src/agent/controller/mod.rs`, `src/tui/state/brain.rs`, `src/server/control/server.rs`. Move a responsibility, keep the architecture guards meaningful (`tests/module_structure.rs`, `tests/agent_registry_boundary.rs`, `tests/tui_construction_boundary.rs`, `tests/tui_dependencies_architecture`), and extend their source lists when a module is added.

### Execution and evidence contract

Run everything from the repository root of the worktree, in one shell:

```sh
# No `-e`: red runs are supposed to fail. Look at every exit status.
set -uo pipefail
PLAN=docs/superpowers/plans/2026-12-26-multi-tui-m3-live-ownership.md
export CARGO_TERM_COLOR=never
evidence=$(umask 077 && mktemp -d "${TMPDIR:-/tmp}/brain-m3.XXXXXXXX")
runtest() { cargo test --profile fast-test "$@"; }
# Write one file that this plan holds in full: plan_file <path> [other target].
plan_file() {
  python3 -I -B - "$PLAN" "$1" "${2:-$1}" <<'PY'
import pathlib, re, sys
plan, path, where = sys.argv[1:]
text = pathlib.Path(plan).read_text()
found = re.search(r"\*\*File `%s`\*\*\n\n```[a-z]*\n(.*?)\n```\n" % re.escape(path), text, re.S)
if found is None:
    sys.exit(f"{path} is not in the plan")
target = pathlib.Path(where)
target.parent.mkdir(parents=True, exist_ok=True)
target.write_text(found.group(1) + "\n")
PY
}
# Processes whose command names a folder. Only for a folder that this run made.
left() {
  local listing
  listing=$(ps -axww -o pid=,command=)
  printf '%s\n' "$listing" | grep -F -- "$1" || true
}
git status --short --branch
cargo build --release --locked --bin brain && cp target/release/brain "$evidence/brain-0.124"
```

`$evidence/brain-0.124` is the older Brain for the compatibility cases. Evidence files are private (`0600`), live outside Git, and hold no prompts, answers, addresses or credentials.

- **Files in this plan.** A block headed **File `path`** is the whole file. Use `plan_file path` instead of retyping it. See **What was tried** below for how far each was tested.
- **Other blocks** show the code to add and where. Names that do not exist yet are defined in this plan.
- **Red first.** Write the test, run the named command, see it fail for the stated reason, then write the code. A test for a new module fails to compile first: that counts only together with the assertions that then pass. Zero matched tests is a setup failure.
- **Exit status.** A command that is piped into `tee`, `grep` or `tail` succeeds only with `pipefail`. For a result that counts, write the output to a file and look at the command's own status, as Task 22 does.
- **Processes.** A test or a check ends only processes that it started and still holds, or whose command names its own temporary folder. It never searches the computer by a common name such as `sleep`, `brain` or `claude`: this Mac runs the real ones.
- **No sleeps as synchronization.** Wait on a pipe, a socket, a lock or an observed state, with a deadline.
- **Tests use** a temporary home, a temporary workspace and fixture agents. Never the real `~/.cache/brain`.
- **Format** only the files a task touches, with `rustfmt --edition 2024 <file>`. It also formats the child modules of that file, so keep only this task's hunks. Never `cargo fmt`.

**What was tried while writing this plan**, on macOS, in a copy of the repository outside it:

| Tasks | Tried |
| --- | --- |
| 1 to 5 | Built one after the other from this text, in a clean copy of the repository. After each task its tests and strict Clippy pass. |
| 6, 8 and 9 | Applied to a second copy. Their tests pass, and so do the existing `agent::`, `state::`, `pty_pane::`, hook, bridge, `startup_migration` and `live_updates` suites. |
| 10, 11, 14 and 15 | Their whole files, the state changes of Task 10 and both commands compile and pass their tests in the second copy. The snippets that connect them to the TUI, the palette and protocol 4 were never compiled. |
| 12 | `may_register`, its clock and its two tests ran in the second copy. The rest was never compiled. |
| 7, 13 and 16 | Written from the code, never compiled. Expect to fix imports and signatures here and in every snippet named above. |
| 17 | All of it runs in the second copy, with a status that does not ask the server. Step 3 needs protocol 4 and has not run. |
| 18 to 20 | All offline harness tests pass, and O07's launcher was killed, kept and stopped below the real guard. Before this revision every row except O08 ran on at least one frontend against real Brain 0.124.1, with a stand-in for the status it does not have yet, as far as 0.124.1 can go. No row has run since. O08, the update and downgrade of O12, and Brain's own refusal text have never run. |

The guard, the lost record and the rules for process evidence were also tested the other way round: the changes in the tables of Tasks 5, 8 and 17 were made one at a time, and each made the named test fail.

Nothing has run on Linux.

- **A changed signature** also changes its existing callers and tests. Give them the neutral argument (`None`, `&mut None`). A changed *expectation* in an existing test needs a reason from the spec.
- **An item whose first caller comes in a later task** fails Clippy as unused. Mark it `#[cfg_attr(not(test), expect(dead_code))]` and remove the mark in that task. The compiler reports a mark that is no longer needed.

**Commit gate G.** Before each commit:

1. The task's documentation is in the same change.
2. The task's focused tests pass, then `cargo clippy --release --all-targets -- -D warnings`.
3. `Cargo.toml` and `Cargo.lock` hold the version the task names. If `main` moved past it, take the next free one, and change `LIVE_OWNERSHIP_VERSION` (Task 9) to the version that really introduces the migration.
4. Stage only the files the task lists, by name:

```sh
git add Cargo.toml Cargo.lock <the files of this task>
git diff --cached --check && git diff --cached --stat
git commit -m "<the task's subject>" -m "Co-Authored-By: <the model that wrote it>"
```

Do not commit a red state. Task 22 runs the suites of this milestone together. The whole test suite and the live matrices run once, in the [full gate](#the-full-gate-once-by-the-coordinator), and not after each task.

### Order

Tasks 1 to 5 build the module. Only Task 3 touches the program itself: it adds the guard, which nothing starts before Task 6. Tasks 6 to 13 connect the module. Tasks 14 to 16 are what people see. Tasks 17 to 22 prove it. The final review and the full gate follow, and the gate is the Coordinator's. Each task depends on the ones before it, so run them in order.

## Phase A: The ownership module

### Task 1: The decisions and the evidence for them

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/ownership/{mod,model,decision,process}.rs`
- Modify: `src/lib.rs`, `src/startup_migration/live/mod.rs`, `docs/architecture.md`, `docs/data-model.md`, `docs/glossary.md`, `docs/testing.md`
- Test: `src/ownership/{decision_tests,process_tests,test_agent}.rs`, `src/startup_migration/live/tests.rs`

**Provides:** the types of `model.rs`, the pure decisions, `ProcessProbe`, `SystemProbe`, `boot_id()`, `live::lock_held(home, name) -> Option<bool>` and `LiveGuard::lock_name() -> &str`.

Two rules of the spec live here. **A start time can only prove that two processes differ**, so an equal one gives `Unproven::Unidentified`. **Nothing in `process.rs` sends a signal**, because an ID can change hands between the look and the signal. The `0` and `None` signals in it only ask whether something exists.

- [ ] **Step 1: Add the module.** In `src/lib.rs` add `pub mod ownership;` in alphabetical order. Create `src/ownership/mod.rs`:

```rust
//! Which TUI owns which conversation on this computer.

pub mod decision;
pub mod model;
pub mod process;

#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod test_agent;
```

- [ ] **Step 2: Write the failing tests.** `plan_file` these three. The first holds every row of the spec's tables for `tui_life`, `agent_life`, the claim and the release, with an ID that was reused within the same second among them.

**File `src/ownership/decision_tests.rs`**

```rust
use super::decision::{
    AgentLife, ClaimDecision, GroupEvidence, Observed, ReleaseDecision, TuiLife, Unproven,
    agent_life, claim_decision, claimable, release_decision, tui_life,
};
use super::model::{
    AgentProcess, LaunchRow, LaunchState, NativeConversation, Owner, SessionRole, TuiId, TuiRow,
};
use crate::agent::AgentKind;

fn process(started: Option<&str>) -> AgentProcess {
    AgentProcess {
        pid: 4242,
        started: started.map(str::to_owned),
    }
}

fn started(text: &str) -> Observed {
    Observed::Started(text.to_owned())
}

fn owner(tui_id: TuiId, nonce: &str, state: LaunchState) -> Owner {
    Owner {
        launch: LaunchRow {
            launch_nonce: nonce.to_owned(),
            tui_id,
            workspace_id: "w".to_owned(),
            instance_id: None,
            tab_title: "Main".to_owned(),
            role: SessionRole::Main,
            frontend: AgentKind::Claude,
            native_id: None,
            state,
            agent: None,
            revision: 1,
        },
        tui: TuiRow {
            tui_id,
            workspace_id: "w".to_owned(),
            workspace_name: "brain".to_owned(),
            brain_version: "0.0.0".to_owned(),
            process: process(Some("then")),
            live_lock: "tui.lock".to_owned(),
            started_at: 1,
            superseded: false,
        },
    }
}

#[test]
fn a_tui_is_gone_only_with_proof() {
    let then = process(Some("then"));
    for (lock_held, observed, superseded, expected) in [
        (Some(true), Observed::Missing, false, TuiLife::Live),
        (Some(true), Observed::Missing, true, TuiLife::Live),
        (Some(false), Observed::Missing, false, TuiLife::Gone),
        (Some(false), started("later"), false, TuiLife::Gone),
        (Some(false), started("then"), true, TuiLife::Gone),
        (Some(false), started("then"), false, TuiLife::Unknown),
        (Some(false), Observed::Unreadable, false, TuiLife::Unknown),
        (None, Observed::Missing, false, TuiLife::Unknown),
        (None, started("then"), true, TuiLife::Unknown),
    ] {
        let life = tui_life(&then, lock_held, &observed, superseded);
        assert_eq!(life, expected, "{lock_held:?} {observed:?} {superseded}");
    }
    // An unrecorded start time never proves that an ID was reused.
    assert_eq!(
        tui_life(&process(None), Some(false), &started("later"), false),
        TuiLife::Unknown
    );
}

#[test]
fn an_agent_is_stopped_only_with_proof() {
    let recorded = process(Some("then"));
    let unknown = process(None);
    let present = |leader| GroupEvidence::Present { leader };
    let unproven = AgentLife::Unproven;
    let free = Some(false);
    for (agent, guarded, group, expected) in [
        (&recorded, free, GroupEvidence::Empty, AgentLife::Stopped),
        (&recorded, None, GroupEvidence::Empty, AgentLife::Stopped),
        (
            &recorded,
            free,
            present(started("later")),
            AgentLife::Stopped,
        ),
        // The guard alone identifies a running agent, whatever else is seen.
        (
            &recorded,
            Some(true),
            present(started("then")),
            AgentLife::Running,
        ),
        (
            &unknown,
            Some(true),
            GroupEvidence::Unreadable,
            AgentLife::Running,
        ),
        // The same second is not the same process.
        (
            &recorded,
            free,
            present(started("then")),
            unproven(Unproven::Unidentified),
        ),
        (
            &recorded,
            None,
            present(started("then")),
            unproven(Unproven::Unidentified),
        ),
        (
            &unknown,
            free,
            present(started("later")),
            unproven(Unproven::Unidentified),
        ),
        (
            &recorded,
            free,
            present(Observed::Missing),
            unproven(Unproven::ChildrenRemain),
        ),
        (
            &recorded,
            free,
            present(Observed::Unreadable),
            unproven(Unproven::Unreadable),
        ),
        (
            &recorded,
            free,
            GroupEvidence::Unreadable,
            unproven(Unproven::Unreadable),
        ),
    ] {
        for state in [
            LaunchState::Spawning,
            LaunchState::Running,
            LaunchState::Stopping,
        ] {
            let life = agent_life(state, Some(agent), guarded, &group);
            assert_eq!(life, expected, "{state:?} {guarded:?} {group:?}");
        }
    }
}

#[test]
fn a_launch_without_a_process_is_stopped_only_when_none_was_started() {
    let life = |state| agent_life(state, None, None, &GroupEvidence::Unreadable);
    assert_eq!(life(LaunchState::Claimed), AgentLife::Stopped);
    assert_eq!(life(LaunchState::Reserved), AgentLife::Stopped);
    for state in [LaunchState::Spawning, LaunchState::Running] {
        assert_eq!(
            life(state),
            AgentLife::Unproven(Unproven::NoProcessRecorded)
        );
    }
}

#[test]
fn a_conversation_has_one_owner() {
    let mine = TuiId::new();
    let other = TuiId::new();
    let decide = |owner: &Owner, tui, agent| claim_decision("new", mine, Some((owner, tui, agent)));
    let running = owner(other, "old", LaunchState::Running);

    assert_eq!(claim_decision("new", mine, None), ClaimDecision::Grant);
    assert_eq!(
        decide(
            &owner(mine, "new", LaunchState::Running),
            TuiLife::Live,
            AgentLife::Running
        ),
        ClaimDecision::Grant
    );
    assert_eq!(
        decide(
            &owner(mine, "old", LaunchState::Reserved),
            TuiLife::Live,
            AgentLife::Stopped
        ),
        ClaimDecision::Transfer
    );
    for (tui, agent, expected) in [
        (TuiLife::Live, AgentLife::Running, ClaimDecision::RefuseOpen),
        (
            TuiLife::Unknown,
            AgentLife::Stopped,
            ClaimDecision::RefuseOpen,
        ),
        (
            TuiLife::Gone,
            AgentLife::Stopped,
            ClaimDecision::ClearThenGrant,
        ),
        (
            TuiLife::Gone,
            AgentLife::Running,
            ClaimDecision::StopThenDecideAgain,
        ),
        (
            TuiLife::Gone,
            AgentLife::Unproven(Unproven::ChildrenRemain),
            ClaimDecision::RefuseProtected(Unproven::ChildrenRemain),
        ),
    ] {
        assert_eq!(decide(&running, tui, agent), expected);
    }
    // Reserved belongs to its TUI, and to nobody else while that TUI lives.
    assert_eq!(
        decide(
            &owner(other, "old", LaunchState::Reserved),
            TuiLife::Live,
            AgentLife::Stopped
        ),
        ClaimDecision::RefuseOpen
    );
}

#[test]
fn a_manual_release_needs_the_same_proof() {
    for why in [
        Unproven::NoProcessRecorded,
        Unproven::ChildrenRemain,
        Unproven::Unidentified,
        Unproven::Unreadable,
    ] {
        assert_eq!(
            release_decision(TuiLife::Gone, AgentLife::Unproven(why)),
            ReleaseDecision::RefuseProtected(why)
        );
    }
    assert_eq!(
        release_decision(TuiLife::Gone, AgentLife::Stopped),
        ReleaseDecision::Clear
    );
    assert_eq!(
        release_decision(TuiLife::Gone, AgentLife::Running),
        ReleaseDecision::AskToStop
    );
    assert_eq!(
        release_decision(TuiLife::Unknown, AgentLife::Stopped),
        ReleaseDecision::RefuseLive
    );
    assert_eq!(
        release_decision(TuiLife::Live, AgentLife::Stopped),
        ReleaseDecision::RefuseLive
    );
}

#[test]
fn a_placeholder_is_never_a_conversation() {
    let named = |id: &str| NativeConversation {
        frontend: AgentKind::Codex,
        native_id: id.to_owned(),
    };
    assert_eq!(claimable(named("pending-receiver-1")), None);
    assert_eq!(claimable(named(" ")), None);
    assert!(claimable(named("0199a7c4-55d2-7c31-8f0a-2f9f2f0f7a10")).is_some());
}
```

**File `src/ownership/process_tests.rs`**

```rust
use super::decision::{GroupEvidence, Observed};
use super::process::{ProcessProbe as _, SystemProbe, boot_id};
use super::test_agent::Agent;

#[test]
fn a_start_time_is_stable_and_belongs_to_one_process() {
    let me = std::process::id();
    let first = SystemProbe.started(me);
    assert!(matches!(&first, Observed::Started(text) if !text.is_empty()));
    assert_eq!(first, SystemProbe.started(me));
}

#[test]
fn a_group_is_seen_and_gone() {
    let mut agent = Agent::start("exec sleep 600");
    let pid = agent.pid();
    let leader = SystemProbe.started(pid);
    assert_eq!(SystemProbe.group(pid), GroupEvidence::Present { leader });
    assert_eq!(SystemProbe.members(pid).unwrap().len(), 1);
    agent.end();
    assert_eq!(SystemProbe.group(pid), GroupEvidence::Empty);
    assert_eq!(SystemProbe.started(pid), Observed::Missing);
    assert_eq!(SystemProbe.members(pid), Some(Vec::new()));
}

#[test]
fn a_group_without_its_leader_is_still_there() {
    let mut agent = Agent::start("sleep 600 >/dev/null & echo ready");
    agent.wait_until_ready();
    agent.0.wait().unwrap();
    let left = GroupEvidence::Present {
        leader: Observed::Missing,
    };
    assert_eq!(SystemProbe.group(agent.pid()), left);
}

#[test]
fn an_id_no_agent_can_have_is_unreadable() {
    let own_group = u32::try_from(nix::unistd::getpgrp().as_raw()).unwrap();
    for pid in [0, 1, own_group, u32::MAX] {
        assert_eq!(SystemProbe.group(pid), GroupEvidence::Unreadable);
    }
}

#[test]
fn a_boot_id_is_stable_and_safe_in_a_file_name() {
    let id = boot_id().unwrap();
    assert_eq!(id, boot_id().unwrap());
    assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
}
```

**File `src/ownership/test_agent.rs`**

```rust
//! A process for tests that looks like an agent: it leads its own group.

use std::io::BufRead as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

/// The group never outlives the test.
pub(crate) struct Agent(pub(crate) Child);

impl Agent {
    pub(crate) fn start(script: &str) -> Self {
        let command = Command::new("/bin/sh")
            .args(["-c", script])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        Self(command.unwrap())
    }

    pub(crate) fn pid(&self) -> u32 {
        self.0.id()
    }

    /// Until the script printed a line.
    pub(crate) fn wait_until_ready(&mut self) {
        let mut line = String::new();
        std::io::BufReader::new(self.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
    }

    pub(crate) fn end(&mut self) {
        // The test is its parent: until `wait`, the ID cannot be reused. What
        // it left behind keeps the group's ID taken as well.
        let _ = killpg(
            Pid::from_raw(i32::try_from(self.pid()).unwrap()),
            Signal::SIGKILL,
        );
        let _ = self.0.wait();
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.end();
    }
}
```

Append to `src/startup_migration/live/tests.rs`:

```rust
#[test]
fn a_live_lock_reads_as_held_until_its_tui_ends() {
    let home = tempfile::tempdir().unwrap();
    let guard = LiveGuard::register_tui(home.path(), WorkspaceId::new(), "brain").unwrap();
    let name = guard.lock_name().to_owned();
    assert_eq!(lock_held(home.path(), &name), Some(true));
    // A killed TUI leaves its file behind without the lock.
    let left_behind = live_dir(home.path()).join("tui-1-left.lock");
    fs::write(&left_behind, "{}").unwrap();
    assert_eq!(lock_held(home.path(), "tui-1-left.lock"), Some(false));
    drop(guard);
    assert_eq!(lock_held(home.path(), &name), Some(false));
}

#[test]
fn a_live_lock_that_cannot_be_checked_is_not_called_free() {
    let home = tempfile::tempdir().unwrap();
    let live = prepare_live_dir(home.path()).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", live.join("tui-1-link.lock")).unwrap();
    assert_eq!(lock_held(home.path(), "tui-1-link.lock"), None);
    assert_eq!(lock_held(home.path(), "../escape.lock"), None);
}
```

- [ ] **Step 3: See them fail.** Run `runtest --lib ownership::`, then `runtest --lib startup_migration::live`. Expected: `file not found for module` for `decision`, `model` and `process`, then no `lock_name` and no `lock_held`.

- [ ] **Step 4: Write the code.** `plan_file` these three, then add to `src/startup_migration/live/mod.rs`:

**File `src/ownership/model.rs`**

```rust
//! Plain types shared by the ownership record, its decisions and its readers.

use std::fmt::{Display, Formatter};

use uuid::Uuid;

use crate::agent::AgentKind;

/// One run of the persistent shell. **Restart brain** makes a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TuiId(Uuid);

impl TuiId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Uuid::parse_str(value).ok().map(Self)
    }

    /// The eight characters status output shows.
    #[must_use]
    pub fn short(self) -> String {
        self.to_string()[..8].to_owned()
    }
}

impl Default for TuiId {
    fn default() -> Self {
        Self::new()
    }
}

impl Display for TuiId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// A frontend and the session ID that frontend uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeConversation {
    pub frontend: AgentKind,
    pub native_id: String,
}

/// Defines an enum stored as fixed lowercase text.
macro_rules! stored_text {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            #[must_use]
            pub fn parse(value: &str) -> Option<Self> {
                match value { $($text => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

stored_text! {
    /// What a launch is for.
    SessionRole {
        Main => "main",
        Additional => "additional",
        Skill => "skill",
        Email => "email",
        Sms => "sms",
    }
}

stored_text! {
    /// How far a launch got.
    LaunchState {
        Claimed => "claimed",
        Spawning => "spawning",
        Running => "running",
        Stopping => "stopping",
        Reserved => "reserved",
    }
}

/// An agent process. Its process group has the same ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProcess {
    pub pid: u32,
    pub started: Option<String>,
}

/// One `tuis` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiRow {
    pub tui_id: TuiId,
    pub workspace_id: String,
    pub workspace_name: String,
    pub brain_version: String,
    pub process: AgentProcess,
    pub live_lock: String,
    pub started_at: i64,
    /// The same process has since registered a newer TUI (**Restart brain**).
    /// Read from the record, ignored when writing.
    pub superseded: bool,
}

/// One `launches` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRow {
    pub launch_nonce: String,
    pub tui_id: TuiId,
    pub workspace_id: String,
    pub instance_id: Option<String>,
    pub tab_title: String,
    pub role: SessionRole,
    pub frontend: AgentKind,
    pub native_id: Option<String>,
    pub state: LaunchState,
    pub agent: Option<AgentProcess>,
    pub revision: i64,
}

/// A launch with the TUI that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub launch: LaunchRow,
    pub tui: TuiRow,
}
```

**File `src/ownership/decision.rs`**

```rust
//! Pure ownership decisions. Everything uncertain protects the conversation.

use super::model::{AgentProcess, LaunchState, NativeConversation, Owner, TuiId};

/// What a probe saw at one process ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observed {
    Missing,
    Started(String),
    Unreadable,
}

/// What a probe saw of one process group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupEvidence {
    Empty,
    Present { leader: Observed },
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiLife {
    Live,
    Gone,
    /// Treated as live.
    Unknown,
}

/// Why nothing proves that an agent stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unproven {
    /// Its TUI ended before it recorded a process ID.
    NoProcessRecorded,
    /// The recorded process is gone, but its group is not empty.
    ChildrenRemain,
    /// A process has the recorded ID, and nothing proves that it is this agent.
    Unidentified,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentLife {
    Stopped,
    /// Its guard holds its lock, so this is certainly the agent Brain started.
    Running,
    Unproven(Unproven),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimDecision {
    Grant,
    /// Take the claim over from this TUI's own reserved Main.
    Transfer,
    ClearThenGrant,
    StopThenDecideAgain,
    RefuseOpen,
    RefuseProtected(Unproven),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseDecision {
    Clear,
    AskToStop,
    RefuseLive,
    RefuseProtected(Unproven),
}

/// `lock_held` is `None` when the live lock could not be checked.
#[must_use]
pub fn tui_life(
    recorded: &AgentProcess,
    lock_held: Option<bool>,
    process: &Observed,
    superseded: bool,
) -> TuiLife {
    match lock_held {
        Some(true) => TuiLife::Live,
        None => TuiLife::Unknown,
        Some(false) if superseded => TuiLife::Gone,
        Some(false) => match (process, recorded.started.as_deref()) {
            (Observed::Missing, _) => TuiLife::Gone,
            (Observed::Started(now), Some(then)) if now != then => TuiLife::Gone,
            _ => TuiLife::Unknown,
        },
    }
}

/// Only meaningful once the launch's TUI is [`TuiLife::Gone`]. `guarded` is
/// `None` when the guard's lock could not be checked.
///
/// A start time can only prove that two processes differ. Equal ones prove
/// nothing: the system reports whole seconds, and an ID can come back sooner.
#[must_use]
pub fn agent_life(
    state: LaunchState,
    agent: Option<&AgentProcess>,
    guarded: Option<bool>,
    group: &GroupEvidence,
) -> AgentLife {
    if matches!(state, LaunchState::Claimed | LaunchState::Reserved) {
        return AgentLife::Stopped;
    }
    let Some(agent) = agent else {
        return AgentLife::Unproven(Unproven::NoProcessRecorded);
    };
    if guarded == Some(true) {
        return AgentLife::Running;
    }
    match group {
        GroupEvidence::Empty => AgentLife::Stopped,
        GroupEvidence::Unreadable => AgentLife::Unproven(Unproven::Unreadable),
        GroupEvidence::Present { leader } => match (leader, agent.started.as_deref()) {
            // The kernel does not reuse an ID while its group exists, so the
            // agent's group was empty when this other process started.
            (Observed::Started(now), Some(then)) if now != then => AgentLife::Stopped,
            (Observed::Started(_), _) => AgentLife::Unproven(Unproven::Unidentified),
            (Observed::Missing, _) => AgentLife::Unproven(Unproven::ChildrenRemain),
            (Observed::Unreadable, _) => AgentLife::Unproven(Unproven::Unreadable),
        },
    }
}

/// Decide a claim by launch `nonce` of `tui`. `owner` carries the lives of the
/// current owner's TUI and agent.
#[must_use]
pub fn claim_decision(
    nonce: &str,
    tui: TuiId,
    owner: Option<(&Owner, TuiLife, AgentLife)>,
) -> ClaimDecision {
    let Some((owner, tui_life, agent_life)) = owner else {
        return ClaimDecision::Grant;
    };
    if owner.launch.launch_nonce == nonce {
        return ClaimDecision::Grant;
    }
    if owner.launch.tui_id == tui && owner.launch.state == LaunchState::Reserved {
        return ClaimDecision::Transfer;
    }
    match (tui_life, agent_life) {
        (TuiLife::Live | TuiLife::Unknown, _) => ClaimDecision::RefuseOpen,
        (TuiLife::Gone, AgentLife::Stopped) => ClaimDecision::ClearThenGrant,
        (TuiLife::Gone, AgentLife::Running) => ClaimDecision::StopThenDecideAgain,
        (TuiLife::Gone, AgentLife::Unproven(why)) => ClaimDecision::RefuseProtected(why),
    }
}

/// Decide `brain server release`. There is no answer that skips the proof.
#[must_use]
pub const fn release_decision(tui: TuiLife, agent: AgentLife) -> ReleaseDecision {
    match (tui, agent) {
        (TuiLife::Live | TuiLife::Unknown, _) => ReleaseDecision::RefuseLive,
        (TuiLife::Gone, AgentLife::Stopped) => ReleaseDecision::Clear,
        (TuiLife::Gone, AgentLife::Running) => ReleaseDecision::AskToStop,
        (TuiLife::Gone, AgentLife::Unproven(why)) => ReleaseDecision::RefuseProtected(why),
    }
}

/// The real session ID a launch may claim, or `None` for a placeholder.
#[must_use]
pub fn claimable(conversation: NativeConversation) -> Option<NativeConversation> {
    let id = conversation.native_id.trim();
    (!id.is_empty() && !id.starts_with("pending-receiver-")).then_some(conversation)
}
```

**File `src/ownership/process.rs`**

```rust
//! Process facts from the operating system. Slow: keep it off the UI thread.
//!
//! Nothing here sends a signal. Between looking at a process and signaling it
//! the ID could change hands, so only an agent's own guard may signal it.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{kill, killpg};
use nix::unistd::Pid;

use super::decision::{GroupEvidence, Observed};

const PS_LIMIT: Duration = Duration::from_secs(2);

/// The process facts ownership needs. Tests supply their own.
pub trait ProcessProbe: Send + Sync {
    /// The start time of `pid`, in the system's own resolution: whole seconds
    /// on macOS, hundredths on Linux.
    fn started(&self, pid: u32) -> Observed;
    /// The process group whose ID is `pid`.
    fn group(&self, pid: u32) -> GroupEvidence;
    /// Process IDs and command names left in that group, for a message.
    /// `None` when they could not be read.
    fn members(&self, pid: u32) -> Option<Vec<(u32, String)>>;
}

/// The real probe.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProbe;

/// `None` for an ID that no agent can have.
fn agent_id(pid: u32) -> Option<Pid> {
    let raw = i32::try_from(pid).ok().filter(|raw| *raw > 1)?;
    (raw != nix::unistd::getpgrp().as_raw()).then(|| Pid::from_raw(raw))
}

/// Exit success and output. Bounded, because on macOS a process another thread
/// starts at the same moment can inherit this pipe and hold it open. In its own
/// group, so that a guard does not count it.
fn ps(arguments: &[&str]) -> Option<(bool, String)> {
    let mut child = Command::new("/bin/ps")
        .args(arguments)
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = output.read_to_string(&mut text).map(|_| text);
        let _ = sender.send(read);
    });
    let text = receiver.recv_timeout(PS_LIMIT);
    if text.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().ok()?;
    Some((status.success(), text.ok()?.ok()?.trim().to_owned()))
}

#[cfg(target_os = "macos")]
fn start_time(pid: u32) -> Option<String> {
    let (_, text) = ps(&["-o", "lstart=", "-p", &pid.to_string()])?;
    (!text.is_empty()).then_some(text)
}

#[cfg(not(target_os = "macos"))]
fn start_time(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 22, counted after the command name, which may hold spaces.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(19).map(str::to_owned)
}

/// The processes of group `pid` that have not ended. `None` when unreadable.
pub(super) fn members(pid: u32) -> Option<Vec<(u32, String)>> {
    let (true, listing) = ps(&["-axo", "pid=,pgid=,stat=,comm="])? else {
        return None;
    };
    let member = |line: &str| {
        let mut fields = line.split_whitespace();
        let member = fields.next()?.parse().ok()?;
        let group: u32 = fields.next()?.parse().ok()?;
        let ended = fields.next()?.starts_with('Z');
        let command = fields.collect::<Vec<_>>().join(" ");
        let name = command.rsplit('/').next().unwrap_or_default().to_owned();
        (group == pid && !ended).then_some((member, name))
    };
    Some(listing.lines().filter_map(member).collect())
}

impl ProcessProbe for SystemProbe {
    fn started(&self, pid: u32) -> Observed {
        // Only the kernel's own "no such process" counts as missing.
        if agent_id(pid).is_some_and(|id| kill(id, None) == Err(Errno::ESRCH)) {
            return Observed::Missing;
        }
        start_time(pid).map_or(Observed::Unreadable, Observed::Started)
    }

    fn group(&self, pid: u32) -> GroupEvidence {
        let Some(group) = agent_id(pid) else {
            return GroupEvidence::Unreadable;
        };
        match killpg(group, None) {
            Ok(()) => GroupEvidence::Present {
                leader: self.started(pid),
            },
            Err(Errno::ESRCH) => GroupEvidence::Empty,
            // macOS answers EPERM while only an unreaped leader is left.
            Err(_) => GroupEvidence::Unreadable,
        }
    }

    fn members(&self, pid: u32) -> Option<Vec<(u32, String)>> {
        members(pid)
    }
}

/// This boot's ID. Its error stops a launch: without it no reboot can be proven.
pub fn boot_id() -> std::io::Result<String> {
    #[cfg(target_os = "macos")]
    let raw = {
        let output = Command::new("/usr/sbin/sysctl")
            .args(["-n", "kern.bootsessionuuid"])
            .stdin(Stdio::null())
            .output()?;
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    #[cfg(not(target_os = "macos"))]
    let raw = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    uuid::Uuid::parse_str(raw.trim())
        .map(|id| id.to_string())
        .map_err(|_| std::io::Error::other("this computer's boot ID could not be read"))
}
```

```rust
impl LiveGuard {
    /// This lock's file name, which the ownership record stores.
    #[must_use]
    pub fn lock_name(&self) -> &str {
        self.path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or_default()
    }
}

/// Whether the live lock `name` is held. `None` when that cannot be checked.
/// The kernel drops the lock when its TUI ends, however it ends.
#[must_use]
pub fn lock_held(home: &Path, name: &str) -> Option<bool> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(live_dir(home).join(name));
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    match fs2::FileExt::try_lock_shared(&file) {
        Ok(()) => Some(false),
        Err(error) if error.kind() == fs2::lock_contended_error().kind() => Some(true),
        Err(_) => None,
    }
}
```

The lock methods are named in full, here and in `src/ownership/`, because recent Rust has inherent methods of the same names with another error type. `live` is already a public module, so nothing needs a new export.

- [ ] **Step 5: See them pass.** Run `runtest --lib ownership::`. Expected: 14 passed. Three of them are receiver tests that existed before and have `ownership::` in their path. Then `runtest --lib startup_migration::live`: every test passes, the two new ones included.

- [ ] **Step 6: Document.** Architecture: the module, its units, the rule that decisions are pure, and the spec's table of what each piece of evidence proves. Data model: the types in `model.rs`. Glossary: TUI ID, launch, native conversation, ownership record, claim, leftover agent, protected, guard and lost record, in the words of the spec's **Terms**. Testing: these tests use real processes and end their own process groups.

- [ ] **Step 7: Commit** with gate G. Version 0.124.4. Subject: `feat(ownership): decide who owns a conversation, and on what evidence (v0.124.4)`.

### Task 2: One record per boot

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/ownership/{schema,witness}.rs`, `src/ownership/store/{mod,tuis,launches,claims,read}.rs`
- Modify: `src/ownership/mod.rs`, `docs/data-model.md`, `docs/decisions.md`
- Test: `src/ownership/{store_tests,witness_tests}.rs`

**Provides:** `Record::{open,open_read_only}` and its short transactions, `RecordFile::require_current`, `RecordError::{Damaged,Lost,Unavailable}`, `ownership_dir`, `record_path`, `remove_earlier_boots`, `is_present`, `remove_all`.

**A boot gets one record, and `Record::open` is the only code that creates it.** The note in `witness.rs` tells a computer that never had a record from one that lost it. Every row of the spec's table in **A lost record** has a test in `witness_tests.rs`.

- [ ] **Step 1: Write the failing tests.** Add `pub mod schema;`, `pub mod store;`, `mod witness;` and both test modules, then `plan_file` both files.

**File `src/ownership/store_tests.rs`**

```rust
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use super::model::{
    AgentProcess, LaunchRow, LaunchState, NativeConversation, SessionRole, TuiId, TuiRow,
};
use super::schema::{Record, RecordError, ownership_dir, record_path, remove_earlier_boots};
use super::store::{ClaimOutcome, Expected};
use super::witness::witness_path;
use crate::agent::AgentKind;

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";

fn tui(workspace: &str) -> TuiRow {
    TuiRow {
        tui_id: TuiId::new(),
        workspace_id: format!("{workspace}-id"),
        workspace_name: workspace.to_owned(),
        brain_version: "0.0.0".to_owned(),
        process: AgentProcess {
            pid: 4242,
            started: Some("then".to_owned()),
        },
        live_lock: format!("{workspace}.lock"),
        started_at: 1,
        superseded: false,
    }
}

fn launch(tui: &TuiRow, nonce: &str) -> LaunchRow {
    LaunchRow {
        launch_nonce: nonce.to_owned(),
        tui_id: tui.tui_id,
        workspace_id: tui.workspace_id.clone(),
        instance_id: Some(format!("{nonce}-tab")),
        tab_title: "Main".to_owned(),
        role: SessionRole::Main,
        frontend: AgentKind::Claude,
        native_id: None,
        state: LaunchState::Claimed,
        agent: None,
        revision: 1,
    }
}

fn conversation(id: &str) -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Claude,
        native_id: id.to_owned(),
    }
}

fn open(home: &Path) -> Record {
    Record::open(home, BOOT).unwrap()
}

#[test]
fn the_record_is_private_and_reopens_unchanged() {
    let home = tempfile::tempdir().unwrap();
    open(home.path()).insert_tui(&tui("brain")).unwrap();
    let path = record_path(home.path(), BOOT);
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(open(home.path()).contents().unwrap().tuis.len(), 1);
}

#[test]
fn unsafe_and_newer_records_are_damaged() {
    let home = tempfile::tempdir().unwrap();
    let path = record_path(home.path(), BOOT);
    drop(open(home.path()));

    rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    assert!(matches!(
        Record::open(home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    std::fs::write(&path, b"not a database, and long enough to be read as one").unwrap();
    assert!(matches!(
        Record::open(home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        Record::open(home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));
}

#[test]
fn reading_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_none());
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn a_new_boot_starts_empty() {
    let home = tempfile::tempdir().unwrap();
    let earlier = "11111111-1111-1111-1111-111111111111";
    drop(Record::open(home.path(), earlier).unwrap());
    open(home.path()).insert_tui(&tui("brain")).unwrap();
    // Where the guards of each boot keep their locks.
    let guards =
        [earlier, BOOT].map(|boot| ownership_dir(home.path()).join(format!("{boot}.guards")));
    for directory in &guards {
        std::fs::create_dir(directory).unwrap();
        std::fs::write(directory.join("one.lock"), "").unwrap();
    }
    remove_earlier_boots(home.path(), BOOT).unwrap();
    assert!(!record_path(home.path(), earlier).exists());
    assert!(!witness_path(home.path(), earlier).exists());
    assert!(!guards[0].exists() && guards[1].join("one.lock").exists());
    assert_eq!(open(home.path()).contents().unwrap().tuis.len(), 1);
}

#[test]
fn a_second_claim_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let (first, second) = (tui("brain"), tui("family"));
    record.insert_tui(&first).unwrap();
    record.insert_tui(&second).unwrap();
    let wanted = conversation("shared");
    let claim = |record: &mut Record, launch: &LaunchRow| {
        record.claim(launch, Some(&wanted), Expected::Free).unwrap()
    };
    assert_eq!(
        claim(&mut record, &launch(&first, "one")),
        ClaimOutcome::Granted
    );
    assert_eq!(
        claim(&mut record, &launch(&second, "two")),
        ClaimOutcome::Changed
    );
    assert!(record.launch("two").unwrap().is_none());
    assert_eq!(
        record
            .owner_of(&wanted)
            .unwrap()
            .unwrap()
            .launch
            .launch_nonce,
        "one"
    );
}

#[test]
fn stale_writers_change_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let (mine, other) = (tui("brain"), tui("family"));
    record.insert_tui(&mine).unwrap();
    record.insert_tui(&other).unwrap();
    let wanted = conversation("one");
    record
        .claim(&launch(&mine, "new"), Some(&wanted), Expected::Free)
        .unwrap();
    let seen = record.owner_of(&wanted).unwrap().unwrap();
    assert!(
        record
            .advance(mine.tui_id, "new", LaunchState::Spawning)
            .unwrap()
    );
    let before = record.contents().unwrap();

    // An old launch, another TUI, and a decision from before the last change.
    assert!(
        !record
            .advance(mine.tui_id, "old", LaunchState::Running)
            .unwrap()
    );
    assert!(!record.release(mine.tui_id, "old").unwrap());
    assert!(!record.release(other.tui_id, "new").unwrap());
    assert!(!record.clear("new", seen.launch.revision).unwrap());
    let late = record.claim(
        &launch(&other, "late"),
        Some(&wanted),
        Expected::Replace(&seen),
    );
    assert_eq!(late.unwrap(), ClaimOutcome::Changed);
    assert_eq!(record.contents().unwrap(), before);
}

#[test]
fn a_finished_rotation_frees_only_the_previous_conversation() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let mine = tui("brain");
    record.insert_tui(&mine).unwrap();
    let (old, new, nested) = (
        conversation("old"),
        conversation("new"),
        conversation("nested"),
    );
    record
        .claim(&launch(&mine, "one"), Some(&old), Expected::Free)
        .unwrap();
    assert!(
        !record.settle_rotation("one", &new).unwrap(),
        "new is not claimed yet"
    );
    record.add_claim(&new, "one").unwrap();
    record.add_claim(&nested, "one").unwrap();
    assert!(record.settle_rotation("one", &new).unwrap());
    assert!(record.owner_of(&old).unwrap().is_none());
    assert_eq!(
        record
            .owner_of(&new)
            .unwrap()
            .unwrap()
            .launch
            .native_id
            .as_deref(),
        Some("new")
    );
    assert!(record.owner_of(&nested).unwrap().is_some());
}

#[test]
fn a_restarted_tui_supersedes_the_one_before_it() {
    let home = tempfile::tempdir().unwrap();
    let record = open(home.path());
    record.insert_tui(&tui("brain")).unwrap();
    record.insert_tui(&tui("brain")).unwrap();
    let tuis = record.contents().unwrap().tuis;
    assert_eq!(
        tuis.iter().map(|tui| tui.superseded).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn a_late_start_time_cannot_revive_a_closed_main() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let mine = tui("brain");
    record.insert_tui(&mine).unwrap();
    record
        .claim(&launch(&mine, "one"), None, Expected::Free)
        .unwrap();
    record
        .advance(mine.tui_id, "one", LaunchState::Spawning)
        .unwrap();
    assert!(record.record_agent(mine.tui_id, "one", 77).unwrap());
    record
        .advance(mine.tui_id, "one", LaunchState::Reserved)
        .unwrap();
    record
        .record_start_time(mine.tui_id, "one", 77, "then")
        .unwrap();
    let launch = record.launch("one").unwrap().unwrap().launch;
    assert_eq!((launch.state, launch.agent), (LaunchState::Reserved, None));
}
```

**File `src/ownership/witness_tests.rs`**

```rust
//! Which file is this boot's record: first use, normal use, and a lost one.

use super::schema::{Record, RecordError, ownership_dir, record_path, remove_all};
use super::witness::{Writer, witness_path};

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";

fn is_lost<T>(result: &Result<T, RecordError>) -> bool {
    matches!(result, Err(RecordError::Lost))
}

/// Break a used record with `change`. Nobody may open it, and nothing may
/// appear in its place.
fn is_lost_after(change: impl FnOnce(&std::path::Path, &std::path::Path)) {
    let home = tempfile::tempdir().unwrap();
    let path = record_path(home.path(), BOOT);
    drop(Record::open(home.path(), BOOT).unwrap());
    change(&path, &witness_path(home.path(), BOOT));
    let before = std::fs::read(&path).ok();
    assert!(is_lost(&Record::open(home.path(), BOOT)));
    assert!(is_lost(&Record::open_read_only(home.path(), BOOT)));
    assert_eq!(std::fs::read(&path).ok(), before);
}

#[test]
fn a_used_record_is_never_replaced() {
    is_lost_after(|record, _| std::fs::remove_file(record).unwrap());
    is_lost_after(|record, _| std::fs::remove_dir_all(record.parent().unwrap()).unwrap());
    // A copy is another file, and what was written after it is missing in it.
    is_lost_after(|record, _| {
        let copy = record.with_extension("copy");
        std::fs::copy(record, &copy).unwrap();
        std::fs::rename(&copy, record).unwrap();
    });
    is_lost_after(|record, _| {
        std::fs::remove_file(record).unwrap();
        std::fs::write(record, b"").unwrap();
    });
}

#[test]
fn a_record_without_its_note_or_with_a_broken_one_is_lost() {
    is_lost_after(|_, note| std::fs::remove_file(note).unwrap());
    is_lost_after(|_, note| std::fs::write(note, b"{").unwrap());
    is_lost_after(|_, note| {
        std::fs::write(note, br#"{"schema_version":2,"record":null}"#).unwrap();
    });
}

#[test]
fn an_interrupted_first_use_starts_over() {
    let home = tempfile::tempdir().unwrap();
    // Brain died after the first note, then after half a record.
    Writer::lock(home.path())
        .unwrap()
        .write(BOOT, None)
        .unwrap();
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_none());
    std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
    std::fs::write(record_path(home.path(), BOOT), b"half").unwrap();
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_none());
    drop(Record::open(home.path(), BOOT).unwrap());
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_some());
}

#[test]
fn processes_that_start_together_agree_on_one_record() {
    let home = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(8);
    let identities = std::thread::scope(|scope| {
        let open = || {
            barrier.wait();
            Record::open(home.path(), BOOT).unwrap().file.identity
        };
        let threads = [(); 8].map(|()| scope.spawn(open));
        threads.map(|thread| thread.join().unwrap())
    });
    assert!(identities.iter().all(|identity| *identity == identities[0]));
}

#[test]
fn a_connection_from_before_the_loss_cannot_write() {
    let home = tempfile::tempdir().unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    let mode: String = record
        .conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete", "a write-ahead log would allow the write");
    std::fs::remove_file(&record.file.path).unwrap();
    let written = record
        .conn
        .execute("INSERT INTO meta (record_id) VALUES ('other')", []);
    assert!(is_lost(&written.map_err(RecordError::from)));
}

#[test]
fn removing_everything_leaves_a_computer_that_never_had_a_record() {
    let home = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        drop(Record::open(home.path(), BOOT).unwrap());
        remove_all(home.path(), BOOT).unwrap();
        assert!(!super::schema::is_present(home.path()));
        remove_all(home.path(), BOOT).unwrap();
    }
    // Interrupted after the record was deleted.
    drop(Record::open(home.path(), BOOT).unwrap());
    Writer::lock(home.path())
        .unwrap()
        .write(BOOT, None)
        .unwrap();
    std::fs::remove_dir_all(ownership_dir(home.path())).unwrap();
    drop(Record::open(home.path(), BOOT).unwrap());
}
```

- [ ] **Step 2: See them fail.** Run `runtest --lib ownership::`. Expected: `schema`, `store` and `witness` are missing.

- [ ] **Step 3: Write the record.** `plan_file` each of these seven files.

**File `src/ownership/schema.rs`**

```rust
//! Where the ownership record lives, and how it is opened safely.

use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use super::witness::{self, Witness};

pub const OWNERSHIP_SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const CREATE: &str = "
CREATE TABLE meta (
  record_id TEXT NOT NULL
);
CREATE TABLE tuis (
  tui_id          TEXT PRIMARY KEY,
  workspace_id    TEXT NOT NULL,
  workspace_name  TEXT NOT NULL,
  brain_version   TEXT NOT NULL,
  pid             INTEGER NOT NULL CHECK (pid > 1),
  process_started TEXT,
  live_lock       TEXT NOT NULL,
  started_at      INTEGER NOT NULL
);
CREATE TABLE launches (
  launch_nonce  TEXT PRIMARY KEY,
  tui_id        TEXT NOT NULL REFERENCES tuis(tui_id),
  workspace_id  TEXT NOT NULL,
  instance_id   TEXT,
  tab_title     TEXT NOT NULL,
  role          TEXT NOT NULL CHECK (role IN ('main','additional','skill','email','sms')),
  frontend      TEXT NOT NULL,
  native_id     TEXT,
  state         TEXT NOT NULL CHECK (state IN ('claimed','spawning','running','stopping','reserved')),
  agent_pid     INTEGER CHECK (agent_pid IS NULL OR agent_pid > 1),
  agent_started TEXT,
  revision      INTEGER NOT NULL DEFAULT 1,
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL
);
CREATE TABLE claims (
  frontend     TEXT NOT NULL,
  native_id    TEXT NOT NULL,
  launch_nonce TEXT NOT NULL REFERENCES launches(launch_nonce),
  claimed_at   INTEGER NOT NULL,
  PRIMARY KEY (frontend, native_id)
);
CREATE INDEX claims_by_launch ON claims (launch_nonce);
PRAGMA user_version = 1;
";

/// The ownership record could not be used.
#[derive(Debug)]
pub enum RecordError {
    /// Unsafe path, foreign owner, newer schema, or not a database.
    Damaged(String),
    /// This boot had a record, and the file at its path is not that one. What
    /// it protected is unknown, so nothing may be claimed until the next boot.
    Lost,
    /// Anything that may pass, such as a busy file.
    Unavailable(String),
}

pub(super) const DAMAGED: &str =
    "Brain's ownership record is damaged. Restart this computer to start a new one.";
pub(super) const LOST: &str = "Brain lost its record of running conversations. Agents that are \
     running continue, but no other one can start until you restart this computer.";
pub(super) const BUSY: &str = "Brain's ownership record is busy. Try again.";

impl std::fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Damaged(_) => formatter.write_str(DAMAGED),
            Self::Lost => formatter.write_str(LOST),
            Self::Unavailable(_) => formatter.write_str(BUSY),
        }
    }
}

impl std::error::Error for RecordError {}

impl From<rusqlite::Error> for RecordError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        // SQLite refuses to write through a connection whose file was deleted
        // or replaced. It does so only without a write-ahead log.
        if error
            .sqlite_error()
            .is_some_and(|found| found.extended_code == rusqlite::ffi::SQLITE_READONLY_DBMOVED)
        {
            return Self::Lost;
        }
        match error.sqlite_error_code() {
            Some(DatabaseCorrupt | NotADatabase) => Self::Damaged(error.to_string()),
            _ => Self::Unavailable(error.to_string()),
        }
    }
}

impl From<std::io::Error> for RecordError {
    fn from(error: std::io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

#[must_use]
pub fn ownership_dir(home: &Path) -> PathBuf {
    home.join(".cache/brain/ownership")
}

#[must_use]
pub fn record_path(home: &Path, boot_id: &str) -> PathBuf {
    ownership_dir(home).join(format!("{boot_id}.db"))
}

/// Which file a record is.
#[derive(Debug, Clone)]
pub struct RecordFile {
    pub path: PathBuf,
    /// Names the record: its own random ID and its file number. A copy has
    /// another number, and a new file that reuses the number another ID.
    pub identity: String,
    device_and_number: (u64, u64),
}

impl RecordFile {
    fn new(path: &Path, identity: String, found: &fs::Metadata) -> Self {
        Self {
            path: path.to_path_buf(),
            identity,
            device_and_number: (found.dev(), found.ino()),
        }
    }

    /// Fails once the path no longer names this file. One look at the file
    /// system, so the UI thread may ask.
    pub fn require_current(&self) -> Result<(), RecordError> {
        match fs::symlink_metadata(&self.path) {
            Ok(found) if (found.dev(), found.ino()) == self.device_and_number => Ok(()),
            _ => Err(RecordError::Lost),
        }
    }
}

/// One open record and the file it was opened from.
pub struct Record {
    pub(super) conn: Connection,
    pub file: RecordFile,
}

impl Record {
    /// Open this boot's record for writing. Creates it only when this boot
    /// never had one.
    pub fn open(home: &Path, boot_id: &str) -> Result<Self, RecordError> {
        if let Witness::Names(identity) = witness::read(home, boot_id)? {
            return Self::open_known(home, boot_id, &identity);
        }
        let writer = witness::Writer::lock(home)?;
        // Another TUI may have finished in the meantime.
        match witness::read(home, boot_id)? {
            Witness::Names(identity) => Self::open_known(home, boot_id, &identity),
            Witness::Missing if exists(&record_path(home, boot_id))? => Err(RecordError::Lost),
            Witness::Missing | Witness::Unfinished => Self::create(home, boot_id, &writer),
        }
    }

    fn open_known(home: &Path, boot_id: &str, identity: &str) -> Result<Self, RecordError> {
        let path = record_path(home, boot_id);
        let record = Self::open_with(&path, OpenFlags::SQLITE_OPEN_READ_WRITE, identity)?;
        record.prepare_to_write()?;
        Ok(record)
    }

    /// The note says "unfinished" until the record is complete, so whoever comes
    /// after an interruption starts over, and nobody uses half a record.
    fn create(home: &Path, boot_id: &str, writer: &witness::Writer) -> Result<Self, RecordError> {
        writer.write(boot_id, None)?;
        let directory = ownership_dir(home);
        fs::create_dir_all(&directory)?;
        verify_directory(&directory)?;
        fs::set_permissions(&directory, Permissions::from_mode(0o700))?;
        let path = record_path(home, boot_id);
        for unfinished in [path.clone(), path.with_extension("db-journal")] {
            match fs::remove_file(unfinished) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
        }
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let record_id = uuid::Uuid::new_v4().to_string();
        let conn = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.execute_batch(&format!("BEGIN IMMEDIATE;{CREATE}COMMIT;"))?;
        conn.execute("INSERT INTO meta (record_id) VALUES (?1)", [&record_id])?;
        let found = created.metadata()?;
        let identity = format!("{record_id}:{}", found.ino());
        let file = RecordFile::new(&path, identity, &found);
        let record = Self { conn, file };
        record.prepare_to_write()?;
        record.file.require_current()?;
        writer.write(boot_id, Some(&record.file.identity))?;
        Ok(record)
    }

    fn prepare_to_write(&self) -> rusqlite::Result<()> {
        // Losing the last write to a power cut is harmless: that is a new boot.
        self.conn.pragma_update(None, "synchronous", "OFF")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")
    }

    /// Open for reading only. `None` when this boot has no record yet. Writes
    /// and creates nothing.
    pub fn open_read_only(home: &Path, boot_id: &str) -> Result<Option<Self>, RecordError> {
        let path = record_path(home, boot_id);
        let mut witness = witness::read(home, boot_id)?;
        if witness == Witness::Missing && exists(&path)? {
            // The note is written before the record, so it is there by now.
            witness = witness::read(home, boot_id)?;
            if witness == Witness::Missing {
                return Err(RecordError::Lost);
            }
        }
        let Witness::Names(identity) = witness else {
            return Ok(None);
        };
        Self::open_with(&path, OpenFlags::SQLITE_OPEN_READ_ONLY, &identity).map(Some)
    }

    /// Open the record that is known as `identity`, and nothing else.
    fn open_with(path: &Path, mode: OpenFlags, identity: &str) -> Result<Self, RecordError> {
        let (record_id, number) = identity.rsplit_once(':').ok_or(RecordError::Lost)?;
        let found = match fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(RecordError::Lost);
            }
            found => found?,
        };
        if found.ino().to_string() != number {
            return Err(RecordError::Lost);
        }
        if !found.is_file()
            || found.nlink() != 1
            || found.uid() != nix::unistd::geteuid().as_raw()
            || found.mode() & 0o777 != 0o600
        {
            return Err(RecordError::Damaged("unsafe ownership file".to_owned()));
        }
        let conn = connect(path, mode)?;
        let schema = schema_version(&conn)?;
        if schema != OWNERSHIP_SCHEMA_VERSION {
            return Err(RecordError::Damaged(format!("ownership schema {schema}")));
        }
        let own: String = conn.query_row("SELECT record_id FROM meta", [], |row| row.get(0))?;
        if own != record_id {
            return Err(RecordError::Lost);
        }
        let file = RecordFile::new(path, identity.to_owned(), &found);
        // It may have been replaced between the look at the file and its opening.
        file.require_current()?;
        Ok(Self { conn, file })
    }
}

fn connect(path: &Path, mode: OpenFlags) -> rusqlite::Result<Connection> {
    // Not SQLITE_OPEN_NOFOLLOW: it also refuses a home below a symlink.
    let conn = Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Whether anything is at `path`, a dangling link included.
fn exists(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        found => found.map(|_| true),
    }
}

fn schema_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn verify_directory(directory: &Path) -> Result<(), RecordError> {
    let found = fs::symlink_metadata(directory)?;
    if found.is_dir() && found.uid() == nix::unistd::geteuid().as_raw() {
        return Ok(());
    }
    Err(RecordError::Damaged(
        "unsafe ownership directory".to_owned(),
    ))
}

/// Delete what earlier boots left. Nothing they name can still run. Several
/// TUIs may do this at once.
pub fn remove_earlier_boots(home: &Path, boot_id: &str) -> std::io::Result<()> {
    for directory in [ownership_dir(home), witness::witness_dir(home)] {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.trim_start_matches('.').starts_with(boot_id) || witness::is_lock(&name) {
                continue;
            }
            let removed = if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())
            } else {
                fs::remove_file(entry.path())
            };
            match removed {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Whether this computer keeps anything about ownership, or did.
#[must_use]
pub fn is_present(home: &Path) -> bool {
    ownership_dir(home).exists() || witness::witness_dir(home).exists()
}

/// Delete everything, for a Brain that keeps no record. Interrupted, it leaves
/// a computer that never had one. Only without a running TUI.
pub fn remove_all(home: &Path, boot_id: &str) -> std::io::Result<()> {
    let witnesses = witness::witness_dir(home);
    if exists(&witnesses)? {
        witness::Writer::lock(home)?.write(boot_id, None)?;
    }
    for directory in [ownership_dir(home), witnesses] {
        match fs::remove_dir_all(directory) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}
```

**File `src/ownership/witness.rs`**

```rust
//! A note, away from the record, of which record this boot uses.
//!
//! Brain's cache can be deleted at any time. Without this note, a computer that
//! lost its record would look like one that never had any, and a new record
//! would hand out conversations that a running agent still writes.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fs2::FileExt as _;
use serde::{Deserialize, Serialize};

use super::schema::RecordError;

const LOCK_LIMIT: Duration = Duration::from_secs(5);
const LOCK: &str = "lock";

/// What the note of one boot says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Witness {
    /// This boot has not used a record yet.
    Missing,
    /// Its first record was being created. Nobody could use it yet.
    Unfinished,
    /// This record, and no other until the next boot.
    Names(String),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    schema_version: u32,
    record: Option<String>,
}

/// Not in the cache, and not moved by `XDG_CONFIG_HOME`, which two shells may
/// set differently.
#[must_use]
pub fn witness_dir(home: &Path) -> PathBuf {
    home.join(".config/brain/ownership")
}

pub(super) fn witness_path(home: &Path, boot_id: &str) -> PathBuf {
    witness_dir(home).join(format!("{boot_id}.json"))
}

/// A note that cannot be understood proves nothing, so the record counts as lost.
pub(super) fn read(home: &Path, boot_id: &str) -> Result<Witness, RecordError> {
    let bytes = match fs::read(witness_path(home, boot_id)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Witness::Missing),
        Err(_) => return Err(RecordError::Lost),
    };
    match serde_json::from_slice(&bytes) {
        Ok(Note {
            schema_version: 1,
            record,
        }) => Ok(record.map_or(Witness::Unfinished, Witness::Names)),
        _ => Err(RecordError::Lost),
    }
}

/// The only writer of the note, for as long as it exists.
pub(super) struct Writer {
    directory: PathBuf,
    _lock: File,
}

impl Writer {
    pub(super) fn lock(home: &Path) -> io::Result<Self> {
        let directory = witness_dir(home);
        fs::create_dir_all(&directory)?;
        fs::set_permissions(&directory, Permissions::from_mode(0o700))?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW)
            .open(directory.join(LOCK))?;
        let deadline = Instant::now() + LOCK_LIMIT;
        while let Err(error) = lock.try_lock_exclusive() {
            if error.kind() != fs2::lock_contended_error().kind() || Instant::now() > deadline {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(Self {
            directory,
            _lock: lock,
        })
    }

    /// Replaces the note in one step. A power cut may lose it, and is a new boot.
    pub(super) fn write(&self, boot_id: &str, record: Option<&str>) -> io::Result<()> {
        let note = Note {
            schema_version: 1,
            record: record.map(str::to_owned),
        };
        let temporary = self
            .directory
            .join(format!(".{boot_id}.{}", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        serde_json::to_writer(&mut file, &note)?;
        fs::rename(&temporary, self.directory.join(format!("{boot_id}.json")))
    }
}

/// Whether `name` is the lock, which every boot uses.
pub(super) fn is_lock(name: &str) -> bool {
    name == LOCK
}
```

**File `src/ownership/store/mod.rs`**

```rust
//! Short transactions on the ownership record. No probe or wait runs in here.

mod claims;
mod launches;
mod read;
mod tuis;

pub use claims::{ClaimOutcome, Expected};
pub use read::Contents;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}
```

**File `src/ownership/store/tuis.rs`**

```rust
//! The `tuis` table.

use rusqlite::params;

use crate::ownership::model::{TuiId, TuiRow};
use crate::ownership::schema::{Record, RecordError};

impl Record {
    /// Add this TUI. Adding it again changes nothing.
    pub fn insert_tui(&self, tui: &TuiRow) -> Result<(), RecordError> {
        self.conn.execute(
            "INSERT INTO tuis (tui_id, workspace_id, workspace_name, brain_version, pid,
                               process_started, live_lock, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
            params![
                tui.tui_id.to_string(),
                tui.workspace_id,
                tui.workspace_name,
                tui.brain_version,
                tui.process.pid,
                tui.process.started,
                tui.live_lock,
                tui.started_at,
            ],
        )?;
        Ok(())
    }

    /// Remove a TUI that owns no launch.
    pub fn remove_idle_tui(&self, tui: TuiId) -> Result<bool, RecordError> {
        Ok(self.conn.execute(
            "DELETE FROM tuis WHERE tui_id = ?1
             AND NOT EXISTS (SELECT 1 FROM launches WHERE launches.tui_id = tuis.tui_id)",
            [tui.to_string()],
        )? == 1)
    }
}
```

**File `src/ownership/store/launches.rs`**

```rust
//! The `launches` table, written by the TUI that owns each launch.

use rusqlite::{TransactionBehavior, params};

use super::{claims::delete_launch, now};
use crate::ownership::model::{LaunchState, NativeConversation, TuiId};
use crate::ownership::schema::{Record, RecordError};

impl Record {
    /// Move our own launch to `state`. `false` when it is no longer ours.
    ///
    /// Only the owner calls this, so it needs no revision. Everyone else passes
    /// the revision their decision was based on ([`Record::clear`]).
    pub fn advance(
        &self,
        tui: TuiId,
        nonce: &str,
        state: LaunchState,
    ) -> Result<bool, RecordError> {
        Ok(self.conn.execute(
            "UPDATE launches SET state = ?3, revision = revision + 1, updated_at = ?4,
                    agent_pid = CASE ?3 WHEN 'reserved' THEN NULL ELSE agent_pid END,
                    agent_started = CASE ?3 WHEN 'reserved' THEN NULL ELSE agent_started END
             WHERE launch_nonce = ?1 AND tui_id = ?2",
            params![nonce, tui.to_string(), state.as_str(), now()],
        )? == 1)
    }

    /// The agent of our own launch exists.
    pub fn record_agent(&self, tui: TuiId, nonce: &str, pid: u32) -> Result<bool, RecordError> {
        Ok(self.conn.execute(
            "UPDATE launches SET state = 'running', agent_pid = ?3, revision = revision + 1,
                    updated_at = ?4
             WHERE launch_nonce = ?1 AND tui_id = ?2 AND state = 'spawning'",
            params![nonce, tui.to_string(), pid, now()],
        )? == 1)
    }

    /// Add the start time of that agent. Too late is fine: nothing changes. While
    /// the launch runs, its TUI has not collected the process, so the ID is not
    /// free for another one.
    pub fn record_start_time(
        &self,
        tui: TuiId,
        nonce: &str,
        pid: u32,
        started: &str,
    ) -> Result<(), RecordError> {
        self.conn.execute(
            "UPDATE launches SET agent_started = ?4, revision = revision + 1, updated_at = ?5
             WHERE launch_nonce = ?1 AND tui_id = ?2 AND agent_pid = ?3 AND state = 'running'",
            params![nonce, tui.to_string(), pid, started, now()],
        )?;
        Ok(())
    }

    /// Change the title of our own tab.
    pub fn rename(&self, tui: TuiId, instance: &str, title: &str) -> Result<(), RecordError> {
        self.conn.execute(
            "UPDATE launches SET tab_title = ?3, revision = revision + 1, updated_at = ?4
             WHERE instance_id = ?1 AND tui_id = ?2",
            params![instance, tui.to_string(), title, now()],
        )?;
        Ok(())
    }

    /// Delete our own launch and everything it claims.
    pub fn release(&mut self, tui: TuiId, nonce: &str) -> Result<bool, RecordError> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let revision = transaction.query_row(
            "SELECT revision FROM launches WHERE launch_nonce = ?1 AND tui_id = ?2",
            params![nonce, tui.to_string()],
            |row| row.get::<_, i64>(0),
        );
        let released = match revision {
            Ok(revision) => delete_launch(&transaction, nonce, revision)?,
            Err(rusqlite::Error::QueryReturnedNoRows) => false,
            Err(error) => return Err(error.into()),
        };
        transaction.commit()?;
        Ok(released)
    }

    /// Finish a rotation the start hook could not: the launch now runs `bound`,
    /// so its previous conversation is free.
    pub fn settle_rotation(
        &mut self,
        nonce: &str,
        bound: &NativeConversation,
    ) -> Result<bool, RecordError> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let settled = transaction.execute(
            "DELETE FROM claims WHERE launch_nonce = ?1
             AND native_id = (SELECT native_id FROM launches WHERE launch_nonce = ?1)
             AND native_id != ?2
             AND EXISTS (SELECT 1 FROM claims AS held WHERE held.launch_nonce = ?1
                         AND held.frontend = ?3 AND held.native_id = ?2)",
            params![nonce, bound.native_id, bound.frontend.as_str()],
        )? == 1;
        if settled {
            transaction.execute(
                "UPDATE launches SET native_id = ?2, revision = revision + 1, updated_at = ?3
                 WHERE launch_nonce = ?1",
                params![nonce, bound.native_id, now()],
            )?;
        }
        transaction.commit()?;
        Ok(settled)
    }
}
```

**File `src/ownership/store/claims.rs`**

```rust
//! The `claims` table: one conversation, one launch.

use rusqlite::{OptionalExtension as _, Transaction, TransactionBehavior, params};

use super::now;
use crate::ownership::model::{LaunchRow, NativeConversation, Owner};
use crate::ownership::schema::{Record, RecordError};

/// What the decision was based on.
#[derive(Debug, Clone, Copy)]
pub enum Expected<'a> {
    /// Nobody holds the conversation.
    Free,
    /// Exactly this launch, at this revision, holds it and may be replaced.
    Replace(&'a Owner),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimOutcome {
    Granted,
    /// The record moved on since the decision. Decide again.
    Changed,
}

impl Record {
    /// Add `launch` and its claim in one transaction, or change nothing.
    pub fn claim(
        &mut self,
        launch: &LaunchRow,
        conversation: Option<&NativeConversation>,
        expected: Expected<'_>,
    ) -> Result<ClaimOutcome, RecordError> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Expected::Replace(owner) = expected
            && !delete_launch(
                &transaction,
                &owner.launch.launch_nonce,
                owner.launch.revision,
            )?
        {
            return Ok(ClaimOutcome::Changed);
        }
        transaction.execute(
            "INSERT INTO launches (launch_nonce, tui_id, workspace_id, instance_id, tab_title,
                                   role, frontend, native_id, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'claimed', ?9, ?9)",
            params![
                launch.launch_nonce,
                launch.tui_id.to_string(),
                launch.workspace_id,
                launch.instance_id,
                launch.tab_title,
                launch.role.as_str(),
                launch.frontend.as_str(),
                conversation.map(|found| found.native_id.as_str()),
                now(),
            ],
        )?;
        if let Some(conversation) = conversation
            && !insert_claim(&transaction, conversation, &launch.launch_nonce)?
        {
            return Ok(ClaimOutcome::Changed);
        }
        transaction.commit()?;
        Ok(ClaimOutcome::Granted)
    }

    /// Claim one more conversation for a running launch of ours.
    pub fn add_claim(
        &mut self,
        conversation: &NativeConversation,
        nonce: &str,
    ) -> Result<ClaimOutcome, RecordError> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let granted = insert_claim(&transaction, conversation, nonce)?;
        transaction.commit()?;
        Ok(if granted {
            ClaimOutcome::Granted
        } else {
            ClaimOutcome::Changed
        })
    }

    /// Delete a launch and its claims, if it is still at `revision`.
    pub fn clear(&mut self, nonce: &str, revision: i64) -> Result<bool, RecordError> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cleared = delete_launch(&transaction, nonce, revision)?;
        transaction.commit()?;
        Ok(cleared)
    }
}

/// Whether `nonce` holds `conversation` afterwards.
pub(super) fn insert_claim(
    transaction: &Transaction<'_>,
    conversation: &NativeConversation,
    nonce: &str,
) -> rusqlite::Result<bool> {
    let key = (conversation.frontend.as_str(), &conversation.native_id);
    transaction.execute(
        "INSERT INTO claims (frontend, native_id, launch_nonce, claimed_at)
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
        params![key.0, key.1, nonce, now()],
    )?;
    let holder: Option<String> = transaction
        .query_row(
            "SELECT launch_nonce FROM claims WHERE frontend = ?1 AND native_id = ?2",
            params![key.0, key.1],
            |row| row.get(0),
        )
        .optional()?;
    Ok(holder.as_deref() == Some(nonce))
}

/// The revision guards both tables: claims are deleted only with their launch.
pub(super) fn delete_launch(
    transaction: &Transaction<'_>,
    nonce: &str,
    revision: i64,
) -> rusqlite::Result<bool> {
    let current: Option<i64> = transaction
        .query_row(
            "SELECT revision FROM launches WHERE launch_nonce = ?1",
            [nonce],
            |row| row.get(0),
        )
        .optional()?;
    if current != Some(revision) {
        return Ok(false);
    }
    transaction.execute("DELETE FROM claims WHERE launch_nonce = ?1", [nonce])?;
    transaction.execute("DELETE FROM launches WHERE launch_nonce = ?1", [nonce])?;
    Ok(true)
}
```

**File `src/ownership/store/read.rs`**

```rust
//! Reads that never write, shared by decisions and status.

use rusqlite::{OptionalExtension as _, Row};

use crate::agent::AgentKind;
use crate::ownership::model::{
    AgentProcess, LaunchRow, LaunchState, NativeConversation, Owner, SessionRole, TuiId, TuiRow,
};
use crate::ownership::schema::{Record, RecordError};

/// Everything in the record.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Contents {
    pub tuis: Vec<TuiRow>,
    pub owners: Vec<Owner>,
}

const OWNER: &str = "
SELECT launches.launch_nonce, launches.tui_id, launches.workspace_id, launches.instance_id,
       launches.tab_title, launches.role, launches.frontend, launches.native_id, launches.state,
       launches.agent_pid, launches.agent_started, launches.revision,
       tuis.workspace_id, tuis.workspace_name, tuis.brain_version, tuis.pid,
       tuis.process_started, tuis.live_lock, tuis.started_at,
       EXISTS (SELECT 1 FROM tuis AS newer WHERE newer.pid = tuis.pid
               AND newer.process_started = tuis.process_started AND newer.rowid > tuis.rowid)
FROM launches JOIN tuis ON tuis.tui_id = launches.tui_id";

const TUI: &str = "
SELECT tuis.tui_id, tuis.workspace_id, tuis.workspace_name, tuis.brain_version, tuis.pid,
       tuis.process_started, tuis.live_lock, tuis.started_at,
       EXISTS (SELECT 1 FROM tuis AS newer WHERE newer.pid = tuis.pid
               AND newer.process_started = tuis.process_started AND newer.rowid > tuis.rowid)
FROM tuis ORDER BY tuis.rowid";

impl Record {
    /// The launch that holds `conversation`.
    pub fn owner_of(
        &self,
        conversation: &NativeConversation,
    ) -> Result<Option<Owner>, RecordError> {
        let sql = format!(
            "{OWNER} JOIN claims ON claims.launch_nonce = launches.launch_nonce
             WHERE claims.frontend = ?1 AND claims.native_id = ?2"
        );
        Ok(self
            .conn
            .query_row(
                &sql,
                (conversation.frontend.as_str(), &conversation.native_id),
                owner,
            )
            .optional()?)
    }

    /// The launch `nonce`.
    pub fn launch(&self, nonce: &str) -> Result<Option<Owner>, RecordError> {
        let sql = format!("{OWNER} WHERE launches.launch_nonce = ?1");
        Ok(self.conn.query_row(&sql, [nonce], owner).optional()?)
    }

    /// Whether anything unfinished is recorded for this tab or receiver run.
    pub fn instance_owners(&self, instance: &str) -> Result<Vec<Owner>, RecordError> {
        self.owners(
            &format!("{OWNER} WHERE launches.instance_id = ?1"),
            [instance],
        )
    }

    /// Every TUI, and every launch with its TUI, in start order.
    pub fn contents(&self) -> Result<Contents, RecordError> {
        let mut statement = self.conn.prepare(TUI)?;
        let tuis = statement
            .query_map([], |row| tui(row, text_id(row, 0)?, 1))?
            .collect::<rusqlite::Result<_>>()?;
        let owners = self.owners(&format!("{OWNER} ORDER BY launches.rowid"), [])?;
        Ok(Contents { tuis, owners })
    }

    fn owners(
        &self,
        sql: &str,
        parameters: impl rusqlite::Params,
    ) -> Result<Vec<Owner>, RecordError> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map(parameters, owner)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn owner(row: &Row<'_>) -> rusqlite::Result<Owner> {
    let tui_id = text_id(row, 1)?;
    let pid: Option<u32> = row.get(9)?;
    let started: Option<String> = row.get(10)?;
    Ok(Owner {
        launch: LaunchRow {
            launch_nonce: row.get(0)?,
            tui_id,
            workspace_id: row.get(2)?,
            instance_id: row.get(3)?,
            tab_title: row.get(4)?,
            role: parsed(row, 5, SessionRole::parse)?,
            frontend: parsed(row, 6, AgentKind::parse_exact)?,
            native_id: row.get(7)?,
            state: parsed(row, 8, LaunchState::parse)?,
            agent: pid.map(|pid| AgentProcess { pid, started }),
            revision: row.get(11)?,
        },
        tui: tui(row, tui_id, 12)?,
    })
}

/// A TUI whose columns after `tui_id` start at `first`.
fn tui(row: &Row<'_>, tui_id: TuiId, first: usize) -> rusqlite::Result<TuiRow> {
    Ok(TuiRow {
        tui_id,
        workspace_id: row.get(first)?,
        workspace_name: row.get(first + 1)?,
        brain_version: row.get(first + 2)?,
        process: AgentProcess {
            pid: row.get(first + 3)?,
            started: row.get(first + 4)?,
        },
        live_lock: row.get(first + 5)?,
        started_at: row.get(first + 6)?,
        superseded: row.get(first + 7)?,
    })
}

fn text_id(row: &Row<'_>, column: usize) -> rusqlite::Result<TuiId> {
    parsed(row, column, TuiId::parse)
}

fn parsed<T>(
    row: &Row<'_>,
    column: usize,
    parse: impl FnOnce(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let text: String = row.get(column)?;
    parse(&text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            "unknown ownership value".into(),
        )
    })
}
```

- [ ] **Step 4: See them pass.** Same command. Expected: 29 passed. Run it 10 times in a row: no failure.

- [ ] **Step 5: Document.** Data model: the four tables, the per-boot file, its identity, the note, permissions, and what is never stored. Decisions: one file per boot is the reboot evidence. A lost record is not replaced or rebuilt, because nobody could speak for a leftover agent or an interrupted start. SQLite's rollback journal stays, because a connection to a deleted file can still write with a write-ahead log. Claims are keyed by frontend and session ID only. `synchronous = OFF` is safe because the file never has to survive a power loss.

- [ ] **Step 6: Commit** with gate G. Version 0.124.5. Subject: `feat(ownership): keep one record per boot and never replace it (v0.124.5)`.

### Task 3: The guard

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/ownership/guard/{mod,files,run}.rs`
- Modify: `src/ownership/mod.rs`, `src/main.rs`, `src/agent/frontend.rs`, `src/pty_pane.rs`, `src/command/server/killall.rs`, `docs/architecture.md`, `docs/integrations.md`, `docs/decisions.md`, `docs/testing.md`
- Test: `src/ownership/guard/tests.rs`, `tests/agent_guard.rs`, `src/pty_pane/tests.rs`, `src/command/server/killall.rs`

**Provides:** `Guards::{new,lock,stop,create,is_held,request_stop,remove}`, `AgentGuard { program, lock, live }`, `guard::run_if_asked`, `guard::COMMAND`, `LaunchSpec::guard: Option<AgentGuard>`.

The guard leads the agent's process group, holds a lock that nobody else takes, and is the only process that signals an agent of a dead TUI. It addresses its own group as process 0, so the kernel never looks up an ID. No launch has a guard until Task 6 gives it one.

- [ ] **Step 1: Write the failing tests.** Add `pub mod guard;` to `src/ownership/mod.rs`, then `plan_file` these two. The second runs the real guard in a real terminal.

**File `src/ownership/guard/tests.rs`**

```rust
use std::time::{Duration, Instant};

use fs2::FileExt as _;

use super::{AgentGuard, COMMAND, Guards, run_if_asked};
use crate::ownership::schema::ownership_dir;

fn guards(home: &tempfile::TempDir) -> Guards {
    std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
    Guards::new(home.path(), "boot")
}

#[test]
fn a_guard_is_known_by_its_lock_alone() {
    let home = tempfile::tempdir().unwrap();
    let guards = guards(&home);
    assert_eq!(guards.is_held("one"), None, "nothing was started");
    guards.create("one").unwrap();
    assert_eq!(guards.is_held("one"), Some(false));
    let held = std::fs::File::open(guards.lock("one")).unwrap();
    held.lock_exclusive().unwrap();
    assert_eq!(guards.is_held("one"), Some(true));
    drop(held);
    // A process that another test starts at this moment has the file open too,
    // until it runs its own program.
    let deadline = Instant::now() + Duration::from_secs(5);
    while guards.is_held("one") == Some(true) && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert_eq!(guards.is_held("one"), Some(false));
    // A link could point at a lock that somebody else holds.
    std::os::unix::fs::symlink(guards.lock("one"), guards.lock("two")).unwrap();
    assert_eq!(guards.is_held("two"), None);
}

#[test]
fn a_stop_request_can_be_repeated_and_leaves_with_the_launch() {
    let home = tempfile::tempdir().unwrap();
    let guards = guards(&home);
    guards.create("one").unwrap();
    assert!(guards.create("one").is_err(), "a launch has one guard");
    guards.request_stop("one").unwrap();
    guards.request_stop("one").unwrap();
    assert!(guards.stop("one").exists());
    guards.remove("one");
    assert!(!guards.stop("one").exists() && !guards.lock("one").exists());
}

#[test]
fn a_lost_directory_does_not_come_back_for_a_guard() {
    let home = tempfile::tempdir().unwrap();
    assert!(Guards::new(home.path(), "boot").create("one").is_err());
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn only_the_guard_command_runs_a_guard() {
    let guard = AgentGuard {
        program: "/bin/brain".into(),
        lock: "/lock".into(),
        live: "/live".into(),
    };
    let arguments = guard.arguments("exec claude 'a b'");
    let expected = [
        COMMAND,
        "/lock",
        "/live",
        "/bin/sh",
        "-c",
        "exec claude 'a b'",
    ];
    assert_eq!(arguments, expected);
    let run = |words: &[&str]| run_if_asked(words.iter().map(Into::into));
    assert_eq!(run(&["brain"]), None);
    assert_eq!(run(&["brain", "tasks", COMMAND]), None);
    assert_eq!(run(&["brain", COMMAND]), Some(125));
}
```

**File `tests/agent_guard.rs`**

```rust
//! The real guard process, in a real terminal, below a TUI that this test
//! plays: it holds the live lock, and dropping that lock is how a TUI ends.

use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use brain::ownership::decision::{GroupEvidence, Observed};
use brain::ownership::guard::{AgentGuard, Guards};
use brain::ownership::process::{ProcessProbe as _, SystemProbe};
use brain::ownership::schema::ownership_dir;
use brain::startup_migration::live::LiveGuard;
use brain::workspace::WorkspaceId;
use portable_pty::{Child, CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem as _};

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";
const NONCE: &str = "one";
/// Longer than a guard needs to notice a request.
const NOTHING_HAPPENS: Duration = Duration::from_millis(400);

struct Launch {
    _home: tempfile::TempDir,
    guards: Guards,
    tui: Option<LiveGuard>,
    /// The live lock once more, to see who else holds it.
    live: File,
    child: Box<dyn Child + Send + Sync>,
    pid: u32,
    /// Closing it is a hangup of its own.
    _terminal: Box<dyn MasterPty + Send>,
    output: BufReader<Box<dyn std::io::Read + Send>>,
}

impl Launch {
    fn start(script: &str) -> Self {
        Self::start_with(script, true)
    }

    fn start_with(script: &str, tui_lives: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let tui = LiveGuard::register_tui(home.path(), WorkspaceId::new(), "brain").unwrap();
        std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
        let guards = Guards::new(home.path(), BOOT);
        guards.create(NONCE).unwrap();
        let guard = AgentGuard {
            program: PathBuf::from(env!("CARGO_BIN_EXE_brain")),
            lock: guards.lock(NONCE),
            live: home.path().join(".cache/brain/live").join(tui.lock_name()),
        };
        let mut tui = Some(tui);
        if !tui_lives {
            // A TUI that is killed leaves its file behind.
            drop(tui.take());
            std::fs::write(&guard.live, "{}").unwrap();
        }
        let live = File::open(&guard.live).unwrap();
        let pair = NativePtySystem::default()
            .openpty(PtySize::default())
            .unwrap();
        let mut command = CommandBuilder::new(&guard.program);
        command.args(guard.arguments(script));
        let child = pair.slave.spawn_command(command).unwrap();
        Self {
            _home: home,
            guards,
            tui,
            live,
            pid: child.process_id().unwrap(),
            child,
            output: BufReader::new(pair.master.try_clone_reader().unwrap()),
            _terminal: pair.master,
        }
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line.trim_end().to_owned()
    }

    fn end_tui(&mut self) {
        drop(self.tui.take());
    }

    fn exit_code(&mut self) -> u32 {
        self.child.wait().unwrap().exit_code()
    }

    /// Whether an update of Brain would find no TUI. A guard may look at the lock
    /// at the same moment, but must not keep it.
    fn live_lock_is_free(&self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if fs2::FileExt::try_lock_exclusive(&self.live).is_ok() {
                return fs2::FileExt::unlock(&self.live).is_ok();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }

    fn members(&self) -> Vec<String> {
        let members = SystemProbe.members(self.pid).unwrap();
        members.into_iter().map(|(_, name)| name).collect()
    }

    /// Reap the guard, then wait until its group is gone.
    fn ends(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let _ = self.child.try_wait();
            if SystemProbe.group(self.pid) == GroupEvidence::Empty {
                return self.guards.is_held(NONCE) == Some(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        // The group is this test's own, and exists for as long as it matters.
        if SystemProbe.group(self.pid) != GroupEvidence::Empty {
            let group = nix::unistd::Pid::from_raw(i32::try_from(self.pid).unwrap());
            let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        }
        let _ = self.child.wait();
    }
}

#[test]
fn an_agent_that_ends_by_itself_takes_its_guard_with_it() {
    let mut launch = Launch::start("echo ready; exit 7");
    assert_eq!(launch.line(), "ready");
    assert_eq!(launch.exit_code(), 7);
    assert!(launch.ends());
}

#[test]
fn a_stop_of_the_whole_group_reaches_the_agent_as_it_does_without_a_guard() {
    let mut launch = Launch::start("trap 'exit 9' HUP; echo ready; while :; do sleep 0.05; done");
    assert_eq!(launch.line(), "ready");
    // What a live TUI sends. This test has not reaped the leader.
    let group = nix::unistd::Pid::from_raw(i32::try_from(launch.pid).unwrap());
    nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGHUP).unwrap();
    assert_eq!(launch.exit_code(), 9);
    assert!(launch.ends());
}

#[test]
fn a_tui_that_ends_hangs_up_on_its_agent() {
    let mut launch = Launch::start("echo ready; exec sleep 600");
    assert_eq!(launch.line(), "ready");
    assert_eq!(launch.guards.is_held(NONCE), Some(true));
    launch.end_tui();
    assert!(launch.ends(), "without any request");
}

#[test]
fn an_agent_that_goes_on_is_stopped_on_request_but_never_under_a_live_tui() {
    for script in [
        "trap '' HUP; echo ready; exec sleep 600",
        "trap '' HUP TERM; echo ready; while :; do sleep 1; done",
        // The agent itself ends. What it started does not.
        "(trap '' HUP; exec sleep 600) </dev/null >/dev/null 2>&1 & echo ready; exec sleep 601",
    ] {
        let mut launch = Launch::start(script);
        assert_eq!(launch.line(), "ready");
        launch.guards.request_stop(NONCE).unwrap();
        std::thread::sleep(NOTHING_HAPPENS);
        assert_eq!(launch.guards.is_held(NONCE), Some(true));
        std::fs::remove_file(launch.guards.stop(NONCE)).unwrap();

        launch.end_tui();
        std::thread::sleep(NOTHING_HAPPENS);
        assert_eq!(launch.guards.is_held(NONCE), Some(true), "{script}");
        assert!(launch.members().contains(&"brain".to_owned()));
        assert!(launch.members().contains(&"sleep".to_owned()));
        assert!(launch.live_lock_is_free());
        launch.guards.request_stop(NONCE).unwrap();
        assert!(launch.ends(), "{script}");
    }
}

#[test]
fn a_guard_whose_tui_is_gone_starts_nothing() {
    let mut launch = Launch::start_with("echo started; exec sleep 600", false);
    let refusal = "brain: this agent was not started: its TUI has ended";
    assert_eq!(launch.line(), refusal);
    assert_eq!(launch.exit_code(), 125);
    assert!(launch.ends());
}

#[test]
fn what_a_killed_guard_leaves_is_not_identified() {
    let mut launch = Launch::start("trap '' HUP; echo ready; sleep 600");
    assert_eq!(launch.line(), "ready");
    // Its own unreaped child, so the ID cannot be anybody else's.
    let guard = nix::unistd::Pid::from_raw(i32::try_from(launch.pid).unwrap());
    nix::sys::signal::kill(guard, nix::sys::signal::Signal::SIGKILL).unwrap();
    launch.child.wait().unwrap();
    assert_eq!(launch.guards.is_held(NONCE), Some(false));
    let left = GroupEvidence::Present {
        leader: Observed::Missing,
    };
    assert_eq!(SystemProbe.group(launch.pid), left);
}
```

Add to `src/pty_pane/tests.rs`:

```rust
/// The real guard has its own tests in `tests/agent_guard.rs`. This one only
/// writes down that it was started, and then runs what it was given.
#[test]
fn a_launch_with_a_guard_starts_the_agent_below_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name);
    let program = path("guard");
    std::fs::write(
        &program,
        "#!/bin/sh\necho \"$1|$2|$3|$$\" > guarded\nshift 3\n\"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut spec = spec("echo \"it's $$\" > ran", directory.path());
    spec.guard = Some(AgentGuard {
        program,
        lock: "/a lock".into(),
        live: "/live".into(),
    });
    let mut pty = PtyPane::new(24, 80);
    AgentTransport::spawn(&mut pty, &spec).unwrap();
    let leader = pty.child_pid.unwrap();
    wait_until_stopped(&pty);
    assert_eq!(
        std::fs::read_to_string(path("guarded")).unwrap(),
        format!("__agent-guard|/a lock|/live|{leader}\n")
    );
    let ran = std::fs::read_to_string(path("ran")).unwrap();
    assert!(ran.starts_with("it's ") && ran != format!("it's {leader}\n"));
}
```

Add to the tests in `src/command/server/killall.rs`:

```rust
    #[test]
    fn an_agents_guard_is_neither_a_server_nor_a_tui() {
        let guard = "/usr/local/bin/brain __agent-guard /a.lock /b.lock /bin/sh -c claude 'What \
                     does brain server run do?'";
        assert!(!is_server_process(guard));
        assert!(!is_tui_process(guard));
    }
```

- [ ] **Step 2: See them fail.** Run `runtest --lib ownership::guard`. Expected: `guard` is missing.

- [ ] **Step 3: Write the guard.** `plan_file` these three.

**File `src/ownership/guard/mod.rs`**

```rust
//! The process that leads an agent's process group and stops it once its TUI is
//! gone.
//!
//! A process ID can come back within the second the system reports, so no other
//! process can prove that an ID still belongs to an agent, or signal it without
//! a gap in between. The guard needs no such proof. It holds a kernel lock for
//! as long as it lives, which nobody else can hold, and it signals only its own
//! process group, which cannot become another one while it is in it.

mod files;
mod run;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use files::Guards;
pub use run::run_if_asked;

/// The first argument of a guard. A guard is not a TUI, whatever it runs.
pub const COMMAND: &str = "__agent-guard";

/// How to start an agent below its guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentGuard {
    /// This Brain.
    pub program: PathBuf,
    /// The lock the guard holds for as long as it lives.
    pub lock: PathBuf,
    /// The lock its TUI holds for as long as it lives.
    pub live: PathBuf,
}

impl AgentGuard {
    /// Arguments of [`Self::program`] that run `command` with `/bin/sh`. A TUI
    /// may start a Brain that replaced its own, so these never change within
    /// one compatibility epoch.
    #[must_use]
    pub fn arguments(&self, command: &str) -> Vec<OsString> {
        let path = |path: &Path| path.as_os_str().to_owned();
        vec![
            COMMAND.into(),
            path(&self.lock),
            path(&self.live),
            "/bin/sh".into(),
            "-c".into(),
            command.into(),
        ]
    }
}
```

**File `src/ownership/guard/files.rs`**

```rust
//! The two files through which Brain and a guard know each other.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use fs2::FileExt;

use crate::ownership::schema::ownership_dir;

/// The guards of this boot's launches.
#[derive(Debug, Clone)]
pub struct Guards {
    directory: PathBuf,
}

impl Guards {
    #[must_use]
    pub fn new(home: &Path, boot_id: &str) -> Self {
        Self {
            directory: ownership_dir(home).join(format!("{boot_id}.guards")),
        }
    }

    #[must_use]
    pub fn lock(&self, nonce: &str) -> PathBuf {
        self.directory.join(format!("{nonce}.lock"))
    }

    /// Whoever writes this file asks the guard to stop its agent.
    #[must_use]
    pub fn stop(&self, nonce: &str) -> PathBuf {
        self.lock(nonce).with_extension("stop")
    }

    /// Create the lock a guard takes. Before the launch counts as started.
    pub fn create(&self, nonce: &str) -> io::Result<()> {
        match fs::create_dir(&self.directory) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        private(&self.lock(nonce)).map(drop)
    }

    /// Whether the guard lives. `None` when that cannot be told.
    #[must_use]
    pub fn is_held(&self, nonce: &str) -> Option<bool> {
        let file = open(&self.lock(nonce)).ok()?;
        match FileExt::try_lock_shared(&file) {
            Ok(()) => Some(false),
            Err(error) if error.kind() == fs2::lock_contended_error().kind() => Some(true),
            Err(_) => None,
        }
    }

    /// Ask the guard to stop its agent. It does so only once its TUI is gone.
    pub fn request_stop(&self, nonce: &str) -> io::Result<()> {
        match private(&self.stop(nonce)) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            _ => Ok(()),
        }
    }

    /// Forget a launch without an agent.
    pub fn remove(&self, nonce: &str) {
        let _ = fs::remove_file(self.stop(nonce));
        let _ = fs::remove_file(self.lock(nonce));
    }
}

fn private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Open a lock file that has to exist. Never through a link.
pub(super) fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
}
```

**File `src/ownership/guard/run.rs`**

```rust
//! What the guard process does.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;

use fs2::FileExt;
use nix::sys::signal::{SigSet, Signal, kill};
use nix::unistd::{Pid, getpgrp, getpid};

use super::files::open;
use crate::ownership::process::members;

/// The stages of a normal quit, with the same waits.
const STAGES: [(Signal, Duration); 3] = [
    (Signal::SIGHUP, Duration::from_millis(400)),
    (Signal::SIGTERM, Duration::from_millis(600)),
    (Signal::SIGKILL, Duration::from_secs(1)),
];
const STOP_POLL: Duration = Duration::from_millis(100);
/// Slower, because this one lists every process.
const GROUP_POLL: Duration = Duration::from_secs(1);
/// The exit code of a command that could not run its own command.
const NOT_STARTED: i32 = 125;

/// What the terminal or a stop sends to the whole group. The guard has to
/// outlive the agent, so only SIGKILL ends it early.
const FOR_THE_AGENT: [Signal; 7] = [
    Signal::SIGHUP,
    Signal::SIGINT,
    Signal::SIGQUIT,
    Signal::SIGTERM,
    Signal::SIGTSTP,
    Signal::SIGTTIN,
    Signal::SIGTTOU,
];

/// Run as a guard if the arguments say so, and return the exit code. Call it
/// before anything else, because these arguments are not for the command line
/// parser.
#[must_use]
pub fn run_if_asked(arguments: impl Iterator<Item = OsString>) -> Option<i32> {
    let mut arguments = arguments.skip(1);
    if arguments.next()? != super::COMMAND {
        return None;
    }
    Some(
        guard(&arguments.collect::<Vec<_>>()).unwrap_or_else(|error| {
            eprintln!("brain: this agent was not started: {error}");
            NOT_STARTED
        }),
    )
}

fn guard(arguments: &[OsString]) -> io::Result<i32> {
    let [lock, live, program, rest @ ..] = arguments else {
        return Err(io::Error::other("wrong arguments"));
    };
    let me = getpid();
    if getpgrp() != me {
        return Err(io::Error::other("its guard does not lead a process group"));
    }
    let held = open(lock.as_ref())?;
    FileExt::lock_exclusive(&held)?;
    let (live, watched) = (open(live.as_ref())?, open(live.as_ref())?);
    if !is_held(&live) {
        return Err(io::Error::other("its TUI has ended"));
    }
    // A child inherits what is blocked, so it starts first.
    let mut agent = Command::new(program).args(rest).spawn()?;
    FOR_THE_AGENT
        .into_iter()
        .collect::<SigSet>()
        .thread_block()?;
    let stop = PathBuf::from(lock).with_extension("stop");
    std::thread::spawn(move || after_the_tui(&watched, &stop));
    let status = agent.wait()?;
    // A live TUI handles what the agent left behind, as part of its own stop.
    while !is_held(&live) && !is_alone(me) {
        std::thread::sleep(GROUP_POLL);
    }
    drop(held);
    Ok(exit_code(status))
}

/// Wait for the TUI to end, hang up like its terminal does, then stop the group
/// when asked.
fn after_the_tui(live: &File, stop: &Path) {
    if FileExt::lock_shared(live)
        .and_then(|()| FileExt::unlock(live))
        .is_err()
    {
        return;
    }
    // The kernel hangs up the session leader only, and that is this process.
    signal_own_group(Signal::SIGHUP);
    while !stop.exists() {
        std::thread::sleep(STOP_POLL);
    }
    for (signal, wait) in STAGES {
        signal_own_group(signal);
        std::thread::sleep(wait);
    }
}

/// Process 0 means the caller's own group: no ID that could be somebody else's.
fn signal_own_group(signal: Signal) {
    let _ = kill(Pid::from_raw(0), signal);
}

/// Unlocks at once: a lock that stays would make the TUI look alive.
fn is_held(live: &File) -> bool {
    FileExt::try_lock_shared(live)
        .and_then(|()| FileExt::unlock(live))
        .is_err()
}

/// An unreadable list means no.
fn is_alone(me: Pid) -> bool {
    u32::try_from(me.as_raw())
        .ok()
        .and_then(members)
        .is_some_and(|left| {
            left.iter()
                .all(|(pid, _)| i32::try_from(*pid) == Ok(me.as_raw()))
        })
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}
```

- [ ] **Step 4: Start agents below it.** In `src/main.rs`, before anything else in `main`:

```rust
    // An agent's guard. Before the parser, because the rest of its arguments
    // are the agent's.
    if let Some(code) = brain::ownership::guard::run_if_asked(std::env::args_os()) {
        std::process::exit(code);
    }
```

In `src/agent/frontend.rs`, with `use crate::ownership::guard::AgentGuard;`, give `LaunchSpec` this field. `LaunchSpec::new` sets it to `None`, and the `Debug` output shows it.

```rust
    /// The process that has to lead the agent's group. `None` for a launch that
    /// no ownership record knows.
    pub guard: Option<AgentGuard>,
```

In `src/pty_pane.rs`, `start_shell_command` takes `guard: Option<&AgentGuard>` as its first argument and starts `shell_command(guard, command)` instead of `/bin/sh`. `AgentTransport::spawn` passes `spec.guard.as_ref()`, and the constructor for plain shell commands passes `None`.

```rust
/// `command` in a shell, below its guard when the launch has one. The guard then
/// leads the process group that every stop here signals.
fn shell_command(guard: Option<&AgentGuard>, command: &str) -> CommandBuilder {
    let (program, arguments) = guard.map_or_else(
        || ("/bin/sh".into(), vec!["-c".into(), command.into()]),
        |guard| (guard.program.clone().into_os_string(), guard.arguments(command)),
    );
    let mut builder = CommandBuilder::new(program);
    builder.args(arguments);
    builder
}
```

In `src/command/server/killall.rs` a guard is not a TUI, because its last words are its agent's command and may hold any text:

```rust
/// An agent's guard does not count: its other words are its agent's command,
/// which may hold any text, and it stops with its TUI.
fn is_brain_command(command: &str) -> bool {
    let mut words = command.split_whitespace();
    words
        .next()
        .and_then(|executable| Path::new(executable).file_name())
        .is_some_and(|name| name == "brain")
        && words.next() != Some(crate::ownership::guard::COMMAND)
}
```

- [ ] **Step 5: See them pass.** Run `runtest --lib ownership::guard` (4 passed), `runtest --lib pty_pane::`, `runtest --lib command::server::killall` and `runtest --test agent_guard` (6 passed). Run the last one 10 times in a row: no failure. Each of its tests waits until the group it started is empty, so a passing run leaves nothing behind.

- [ ] **Step 6: Document.** Architecture: the guard, its two files and its life. Integrations: an agent now runs below `brain __agent-guard`, which leads its process group and passes on its exit code. Decisions: why no start time and no process-bound system call replaces it, in the words of the spec's **What the system can prove**. Testing: `tests/agent_guard.rs` plays the TUI, and dropping its live lock is how that TUI ends.

- [ ] **Step 7: Commit** with gate G. Version 0.124.6. Subject: `feat(ownership): stop an agent only through its own guard (v0.124.6)`.

### Task 4: Claiming and recovery

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/ownership/{recovery,handle,lease}.rs`
- Modify: `src/ownership/mod.rs`, `docs/architecture.md`, `docs/decisions.md`
- Test: `src/ownership/{test_support,race_tests}.rs`

**Provides:** `Home::new(path, lock_held)`, `Ownership::{register,claim,home,tui_id,record_file}`, `LaunchIdentity`, `ClaimRefusal`, `LaunchLease`, `Judge`, `Reach`, `Settled`, `sweep`.

`Ownership::with_record` checks that the path still names this TUI's record before and after every transaction. `Judge::stop` asks the guard and then waits for proof. It never signals.

- [ ] **Step 1: Write the failing tests.** Add the three modules, `#[cfg(test)] pub(crate) mod test_support;` and `#[cfg(test)] mod race_tests;`. Then `plan_file` both files. The controller and TUI tests reuse `test_support` from Task 6 on, which is why it is `pub(crate)`.

**File `src/ownership/test_support.rs`**

```rust
//! TUIs and agents for tests: real processes, real SQLite, real locks.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use fs2::FileExt as _;

use super::decision::Observed;
use super::guard::Guards;
use super::handle::{Home, LaunchIdentity, Ownership};
use super::lease::LaunchLease;
use super::model::{AgentProcess, SessionRole, TuiId, TuiRow};
use super::process::{ProcessProbe as _, SystemProbe};
use super::schema::Record;
pub(crate) use super::test_agent::Agent;
use crate::agent::AgentKind;

pub(crate) const BOOT: &str = "00000000-0000-0000-0000-00000000b007";

/// This computer as recovery, release and status see it.
pub(crate) fn computer(home: &Path) -> Home {
    Home {
        path: home.to_path_buf(),
        boot_id: BOOT.to_owned(),
        probe: Arc::new(SystemProbe),
        lock_held,
        guard_program: None,
    }
}

pub(crate) fn started(pid: u32) -> Option<String> {
    match SystemProbe.started(pid) {
        Observed::Started(text) => Some(text),
        _ => None,
    }
}

/// `alive` decides whether the TUI's live lock reads as held.
pub(crate) fn tui(workspace: &str, alive: bool, pid: u32) -> TuiRow {
    TuiRow {
        tui_id: TuiId::new(),
        workspace_id: format!("{workspace}-id"),
        workspace_name: workspace.to_owned(),
        brain_version: "0.0.0".to_owned(),
        process: AgentProcess {
            pid,
            started: started(pid),
        },
        live_lock: format!("{workspace}-{}", if alive { "held" } else { "free" }),
        started_at: 1,
        superseded: false,
    }
}

pub(crate) fn ownership(home: &Path, workspace: &str, alive: bool, pid: u32) -> Ownership {
    Ownership::register(computer(home), tui(workspace, alive, pid)).unwrap()
}

/// A TUI that has ended.
pub(crate) fn ended(home: &Path, workspace: &str) -> Ownership {
    ownership(home, workspace, false, ended_pid())
}

#[allow(clippy::unnecessary_wraps)] // The seam's signature.
pub(crate) fn lock_held(_home: &Path, name: &str) -> Option<bool> {
    Some(name.ends_with("held"))
}

pub(crate) fn identity(nonce: &str, id: &str, role: SessionRole) -> LaunchIdentity {
    LaunchIdentity {
        nonce: nonce.to_owned(),
        instance_id: None,
        tab_title: format!("{nonce} tab"),
        role,
        frontend: AgentKind::Codex,
        native_id: Some(id.to_owned()),
    }
}

/// An ID whose process has ended.
pub(crate) fn ended_pid() -> u32 {
    let mut child = Agent::start("exit 0");
    child.0.wait().unwrap();
    child.pid()
}

/// Record `agent` as the process of the launch `nonce`.
pub(crate) fn run(home: &Path, lease: &mut LaunchLease, nonce: &str, agent: &AgentProcess) {
    lease.mark_spawning().unwrap();
    let record = Record::open(home, BOOT).unwrap();
    let tui = record.launch(nonce).unwrap().unwrap().tui.tui_id;
    assert!(record.record_agent(tui, nonce, agent.pid).unwrap());
    if let Some(started) = &agent.started {
        record
            .record_start_time(tui, nonce, agent.pid, started)
            .unwrap();
    }
}

/// An agent below a stand-in for its guard: this test process holds the lock
/// and ends the agent when asked. `tests/agent_guard.rs` runs the real guard.
pub(crate) struct Guarded {
    pub(crate) pid: u32,
    guard: Option<JoinHandle<()>>,
    finished: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl Guarded {
    pub(crate) fn start(home: &Path, lease: &mut LaunchLease, nonce: &str) -> Self {
        let mut agent = Agent::start("exec sleep 600");
        let pid = agent.pid();
        let process = AgentProcess {
            pid,
            started: started(pid),
        };
        run(home, lease, nonce, &process);
        let guards = Guards::new(home, BOOT);
        let lock = std::fs::File::open(guards.lock(nonce)).unwrap();
        lock.try_lock_exclusive().unwrap();
        let finished = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(true));
        let (stop, finish) = (guards.stop(nonce), Arc::clone(&finished));
        let ended = Arc::clone(&running);
        let guard = std::thread::spawn(move || {
            while !stop.exists() && !finish.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            agent.end();
            // Before the lock, which is what everybody else waits for.
            ended.store(false, Ordering::SeqCst);
            drop(lock);
        });
        Self {
            pid,
            guard: Some(guard),
            finished,
            running,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

impl Drop for Guarded {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::SeqCst);
        let _ = self.guard.take().map(JoinHandle::join);
    }
}
```

**File `src/ownership/race_tests.rs`**

```rust
//! Races, crash points and recovery with real processes.

use super::decision::{GroupEvidence, Unproven};
use super::handle::ClaimRefusal;
use super::model::{AgentProcess, SessionRole};
use super::process::{ProcessProbe as _, SystemProbe};
use super::recovery::{Reach, Settled, sweep};
use super::schema::{Record, RecordError, record_path};
use super::test_support::{
    Agent, BOOT, Guarded, computer, ended, identity, ownership, run, started,
};

#[test]
fn two_windows_race_for_one_conversation() {
    let home = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(2);
    let me = std::process::id();
    let refusals = std::thread::scope(|scope| {
        let race = |workspace: &'static str| {
            let (home, barrier) = (home.path(), &barrier);
            scope.spawn(move || {
                let ownership = ownership(home, workspace, true, me);
                barrier.wait();
                match ownership.claim(identity(workspace, "shared", SessionRole::Main)) {
                    Ok(mut lease) => {
                        lease.mark_spawning().unwrap();
                        None
                    }
                    Err(ClaimRefusal::Open { workspace, .. }) => Some(workspace),
                    Err(other) => panic!("{other:?}"),
                }
            })
        };
        let (left, right) = (race("brain"), race("family"));
        [left.join().unwrap(), right.join().unwrap()]
    });
    assert_eq!(refusals.iter().flatten().count(), 1, "{refusals:?}");
}

#[test]
fn a_leftover_agent_is_stopped_before_its_conversation_is_reused() {
    let home = tempfile::tempdir().unwrap();
    let mut bystander = Agent::start("exec sleep 600");
    let dead = ended(home.path(), "brain");
    let mut old = dead
        .claim(identity("old", "shared", SessionRole::Main))
        .unwrap();
    let left_behind = Guarded::start(home.path(), &mut old, "old");

    let next = ownership(home.path(), "brain", true, std::process::id());
    let lease = next
        .claim(identity("new", "shared", SessionRole::Main))
        .unwrap();
    assert!(!left_behind.is_running());
    assert_eq!(SystemProbe.group(left_behind.pid), GroupEvidence::Empty);
    assert!(
        bystander.0.try_wait().unwrap().is_none(),
        "only the leftover agent was stopped"
    );
    assert!(!computer(home.path()).guards().lock("old").exists());
    drop(lease);
}

#[test]
fn every_crash_point_keeps_what_it_cannot_prove() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let claimed = dead
        .claim(identity("claimed", "a", SessionRole::Main))
        .unwrap();
    std::mem::forget(claimed);
    let mut spawning = dead
        .claim(identity("spawning", "b", SessionRole::Additional))
        .unwrap();
    spawning.mark_spawning().unwrap();
    let mut survivor = Agent::start("sleep 600 >/dev/null & echo ready");
    survivor.wait_until_ready();
    let mut children = dead
        .claim(identity("children", "c", SessionRole::Skill))
        .unwrap();
    let pid = survivor.pid();
    let leader = AgentProcess {
        pid,
        started: Some("then".to_owned()),
    };
    run(home.path(), &mut children, "children", &leader);
    survivor.0.wait().unwrap();

    let mut record = Record::open(home.path(), BOOT).unwrap();
    let computer = computer(home.path());
    let settled = sweep(
        &mut record,
        &computer.judge(),
        Reach::StopIdentified,
        |_| true,
    )
    .unwrap();
    let results = settled
        .iter()
        .map(|(owner, settled)| (owner.launch.launch_nonce.as_str(), *settled))
        .collect::<Vec<_>>();
    assert_eq!(
        results,
        [
            ("claimed", Settled::Cleared),
            ("spawning", Settled::Protected(Unproven::NoProcessRecorded)),
            ("children", Settled::Protected(Unproven::ChildrenRemain)),
        ]
    );
    let members = SystemProbe.members(pid).unwrap();
    assert_eq!(
        members
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>(),
        ["sleep"]
    );
}

#[test]
fn a_closed_main_belongs_to_its_tui_until_that_tui_ends() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut main = mine
        .claim(identity("main", "a", SessionRole::Main))
        .unwrap();
    main.mark_spawning().unwrap();
    main.confirm_exit().unwrap();
    main.confirm_exit().unwrap();

    let other = ownership(home.path(), "family", true, std::process::id());
    assert!(matches!(
        other.claim(identity("thief", "a", SessionRole::Main)),
        Err(ClaimRefusal::Open { .. })
    ));
    let mut reopened = mine
        .claim(identity("again", "a", SessionRole::Main))
        .unwrap();
    reopened.mark_spawning().unwrap();
    let mut tab = mine
        .claim(identity("tab", "b", SessionRole::Additional))
        .unwrap();
    tab.mark_spawning().unwrap();
    tab.confirm_exit().unwrap();
    assert!(
        other
            .claim(identity("next", "b", SessionRole::Main))
            .is_ok()
    );
}

#[test]
fn a_running_agent_gets_its_start_time() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let running = Agent::start("sleep 600");
    let mut lease = mine.claim(identity("one", "a", SessionRole::Main)).unwrap();
    lease.mark_spawning().unwrap();
    lease.mark_running(running.pid()).unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let recorded = loop {
        let agent = record.launch("one").unwrap().unwrap().launch.agent.unwrap();
        if agent.started.is_some() || std::time::Instant::now() > deadline {
            break agent;
        }
        std::thread::yield_now();
    };
    assert_eq!(
        recorded,
        AgentProcess {
            pid: running.pid(),
            started: started(running.pid())
        }
    );
}

#[test]
fn a_damaged_record_stops_new_launches() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let path = record_path(home.path(), BOOT);
    // Overwritten in place: still the same file.
    std::fs::write(&path, b"not a database, and long enough to be read as one").unwrap();
    assert!(matches!(
        mine.claim(identity("one", "a", SessionRole::Main)),
        Err(ClaimRefusal::Record(RecordError::Damaged(_)))
    ));
}
```

- [ ] **Step 2: See them fail.** Run `runtest --lib ownership::race_tests`. Expected: the three modules are missing.

- [ ] **Step 3: Write the code.** `plan_file` each file.

**File `src/ownership/recovery.rs`**

```rust
//! Clearing what dead TUIs left behind, and stopping their agents.

use std::path::Path;
use std::time::{Duration, Instant};

use super::decision::{AgentLife, GroupEvidence, TuiLife, Unproven, agent_life, tui_life};
use super::guard::Guards;
use super::model::{LaunchState, Owner, TuiRow};
use super::process::ProcessProbe;
use super::schema::{Record, RecordError};

/// Longer than all the stages of a guard's stop together.
const STOP_LIMIT: Duration = Duration::from_secs(4);
const POLL: Duration = Duration::from_millis(15);

/// How far recovery may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    ClearStopped,
    StopIdentified,
}

/// What became of one launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Cleared,
    /// Its TUI is live, or not proven gone.
    InUse,
    /// Identified and running, and `reach` did not allow stopping it.
    StillRunning,
    Protected(Unproven),
    /// The record moved on since it was read.
    Changed,
}

/// Judges launches with real evidence. Never call it on the UI thread or while
/// a transaction is open.
pub struct Judge<'a> {
    pub home: &'a Path,
    pub probe: &'a dyn ProcessProbe,
    pub guards: Guards,
    pub lock_held: &'a dyn Fn(&Path, &str) -> Option<bool>,
}

impl Judge<'_> {
    #[must_use]
    pub fn tui(&self, tui: &TuiRow) -> TuiLife {
        let held = (self.lock_held)(self.home, &tui.live_lock);
        // A held lock needs no probe.
        if held == Some(true) {
            return TuiLife::Live;
        }
        let process = self.probe.started(tui.process.pid);
        tui_life(&tui.process, held, &process, tui.superseded)
    }

    #[must_use]
    pub fn agent(&self, owner: &Owner) -> AgentLife {
        let launch = &owner.launch;
        let unseen = GroupEvidence::Unreadable;
        let started = !matches!(launch.state, LaunchState::Claimed | LaunchState::Reserved);
        let Some(agent) = launch.agent.as_ref().filter(|_| started) else {
            return agent_life(launch.state, None, None, &unseen);
        };
        // The guard first: if it ends after this, the group shows the rest.
        let guarded = self.guards.is_held(&launch.launch_nonce);
        let group = match guarded {
            Some(true) => unseen,
            _ => self.probe.group(agent.pid),
        };
        agent_life(launch.state, Some(agent), guarded, &group)
    }

    /// Clear `owner` once its agent is proven stopped. `open` is called only for
    /// the short write, so no lock is held while this waits.
    pub fn settle(
        &self,
        owner: &Owner,
        reach: Reach,
        clear: &mut dyn FnMut(&str, i64) -> Result<bool, RecordError>,
    ) -> Result<Settled, RecordError> {
        if self.tui(&owner.tui) != TuiLife::Gone {
            return Ok(Settled::InUse);
        }
        let mut life = self.agent(owner);
        if life == AgentLife::Running {
            if reach == Reach::ClearStopped {
                return Ok(Settled::StillRunning);
            }
            life = self.stop(owner);
        }
        match life {
            AgentLife::Stopped => {
                if !clear(&owner.launch.launch_nonce, owner.launch.revision)? {
                    return Ok(Settled::Changed);
                }
                self.guards.remove(&owner.launch.launch_nonce);
                Ok(Settled::Cleared)
            }
            AgentLife::Running => Ok(Settled::StillRunning),
            AgentLife::Unproven(why) => Ok(Settled::Protected(why)),
        }
    }

    /// Ask the agent's guard to stop it, and wait for proof. This process never
    /// signals an agent: it could not prove whom a process ID belongs to at the
    /// moment of the signal.
    fn stop(&self, owner: &Owner) -> AgentLife {
        if self
            .guards
            .request_stop(&owner.launch.launch_nonce)
            .is_err()
        {
            return AgentLife::Running;
        }
        let deadline = Instant::now() + STOP_LIMIT;
        loop {
            // While a group ends, its evidence can be unclear for a moment.
            let life = self.agent(owner);
            if life == AgentLife::Stopped || Instant::now() > deadline {
                return life;
            }
            std::thread::sleep(POLL);
        }
    }
}

/// Settle every launch `include` accepts, then drop TUIs that are gone and own
/// nothing. Takes its own [`Record`], because stopping an agent can take seconds.
pub fn sweep(
    record: &mut Record,
    judge: &Judge<'_>,
    reach: Reach,
    include: impl Fn(&Owner) -> bool,
) -> Result<Vec<(Owner, Settled)>, RecordError> {
    let contents = record.contents()?;
    let mut results = Vec::new();
    for owner in contents.owners.into_iter().filter(include) {
        let settled = judge.settle(&owner, reach, &mut |nonce, revision| {
            record.clear(nonce, revision)
        })?;
        results.push((owner, settled));
    }
    for tui in &contents.tuis {
        if judge.tui(tui) == TuiLife::Gone {
            record.remove_idle_tui(tui.tui_id)?;
        }
    }
    Ok(results)
}
```

**File `src/ownership/handle.rs`**

```rust
//! This TUI's place in the ownership record.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::decision::{AgentLife, ClaimDecision, TuiLife, Unproven, claim_decision, claimable};
use super::guard::Guards;
use super::lease::LaunchLease;
use super::model::{LaunchRow, LaunchState, NativeConversation, Owner, SessionRole, TuiId, TuiRow};
use super::process::{ProcessProbe, SystemProbe, boot_id};
use super::recovery::{Judge, Reach, Settled};
use super::schema::{Record, RecordError, RecordFile};
use super::store::{ClaimOutcome, Expected};
use crate::agent::AgentKind;

/// Decisions restart when the record moved on. This many times is a defect.
const MAX_DECISIONS: usize = 8;

/// Why a launch may not have a conversation.
#[derive(Debug)]
pub enum ClaimRefusal {
    Open { workspace: String, title: String },
    Protected { owner: Box<Owner>, why: Unproven },
    Record(RecordError),
}

impl From<RecordError> for ClaimRefusal {
    fn from(error: RecordError) -> Self {
        Self::Record(error)
    }
}

/// What the controller knows about a launch before it starts.
#[derive(Debug, Clone)]
pub struct LaunchIdentity {
    pub nonce: String,
    pub instance_id: Option<String>,
    pub tab_title: String,
    pub role: SessionRole,
    pub frontend: AgentKind,
    /// `None` when the frontend picks the session ID itself.
    pub native_id: Option<String>,
}

/// Where this boot's record is, and how to look at processes and live locks.
#[derive(Clone)]
pub struct Home {
    pub path: PathBuf,
    pub boot_id: String,
    pub probe: Arc<dyn ProcessProbe>,
    pub lock_held: fn(&Path, &str) -> Option<bool>,
    /// The Brain that runs as an agent's guard. `None` only in tests.
    pub guard_program: Option<PathBuf>,
}

impl Home {
    /// This computer, since its last start.
    pub fn new(path: PathBuf, lock_held: fn(&Path, &str) -> Option<bool>) -> std::io::Result<Self> {
        Ok(Self {
            path,
            boot_id: boot_id()?,
            probe: Arc::new(SystemProbe),
            lock_held,
            guard_program: Some(std::env::current_exe()?),
        })
    }

    #[must_use]
    pub fn guards(&self) -> Guards {
        Guards::new(&self.path, &self.boot_id)
    }

    pub(super) fn judge(&self) -> Judge<'_> {
        Judge {
            home: &self.path,
            probe: &*self.probe,
            guards: self.guards(),
            lock_held: &self.lock_held,
        }
    }
}

pub(super) struct Inner {
    pub(super) home: Home,
    pub(super) tui: TuiRow,
    file: RecordFile,
    record: Mutex<Record>,
}

/// Cheap to clone. Every controller of this TUI shares it.
#[derive(Clone)]
pub struct Ownership(pub(super) Arc<Inner>);

impl Ownership {
    /// Add this TUI to this boot's record.
    pub fn register(home: Home, tui: TuiRow) -> Result<Self, RecordError> {
        let record = Record::open(&home.path, &home.boot_id)?;
        record.insert_tui(&tui)?;
        Ok(Self(Arc::new(Inner {
            home,
            tui,
            file: record.file.clone(),
            record: Mutex::new(record),
        })))
    }

    #[must_use]
    pub fn tui_id(&self) -> TuiId {
        self.0.tui.tui_id
    }

    /// The record this TUI is in. `require_current` fails once it is lost.
    #[must_use]
    pub fn record_file(&self) -> &RecordFile {
        &self.0.file
    }

    /// Run one short transaction on this boot's record. Its result counts only
    /// if the record was still this boot's one afterwards.
    pub(super) fn with_record<T>(
        &self,
        run: impl FnOnce(&mut Record) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        let mut record = self.0.record.lock().unwrap_or_else(PoisonError::into_inner);
        self.0.file.require_current()?;
        let value = run(&mut record)?;
        drop(record);
        self.0.file.require_current()?;
        Ok(value)
    }

    #[must_use]
    pub fn home(&self) -> &Home {
        &self.0.home
    }

    pub(super) fn judge(&self) -> Judge<'_> {
        self.0.home.judge()
    }

    /// Claim before the agent exists. Slow: it may stop a leftover agent. Never
    /// on the UI thread.
    pub fn claim(&self, launch: LaunchIdentity) -> Result<LaunchLease, ClaimRefusal> {
        let frontend = launch.frontend;
        let conversation = launch
            .native_id
            .map(|native_id| NativeConversation {
                frontend,
                native_id,
            })
            .and_then(claimable);
        let row = LaunchRow {
            launch_nonce: launch.nonce,
            tui_id: self.tui_id(),
            workspace_id: self.0.tui.workspace_id.clone(),
            instance_id: launch.instance_id,
            tab_title: launch.tab_title,
            role: launch.role,
            frontend,
            native_id: conversation.as_ref().map(|found| found.native_id.clone()),
            state: LaunchState::Claimed,
            agent: None,
            revision: 1,
        };
        for _ in 0..MAX_DECISIONS {
            let owner = match &conversation {
                Some(conversation) => self.with_record(|record| record.owner_of(conversation))?,
                None => None,
            };
            let Some(expected) = self.decide(&row.launch_nonce, owner.as_ref())? else {
                continue;
            };
            let outcome =
                self.with_record(|record| record.claim(&row, conversation.as_ref(), expected))?;
            if outcome == ClaimOutcome::Granted {
                if let Expected::Replace(ended) = expected {
                    self.0.home.guards().remove(&ended.launch.launch_nonce);
                }
                return Ok(LaunchLease::new(self.clone(), row.launch_nonce, row.role));
            }
        }
        Err(RecordError::Unavailable("the claim kept changing".to_owned()).into())
    }

    /// `None` means decide again.
    fn decide<'a>(
        &self,
        nonce: &str,
        owner: Option<&'a Owner>,
    ) -> Result<Option<Expected<'a>>, ClaimRefusal> {
        let Some(found) = owner else {
            return Ok(Some(Expected::Free));
        };
        let judge = self.judge();
        let tui = judge.tui(&found.tui);
        // The agent of a live TUI is that TUI's business.
        let agent = if tui == TuiLife::Gone {
            judge.agent(found)
        } else {
            AgentLife::Running
        };
        match claim_decision(nonce, self.tui_id(), Some((found, tui, agent))) {
            ClaimDecision::Grant => Ok(Some(Expected::Free)),
            ClaimDecision::Transfer | ClaimDecision::ClearThenGrant => {
                Ok(Some(Expected::Replace(found)))
            }
            ClaimDecision::StopThenDecideAgain => {
                let settled =
                    judge.settle(found, Reach::StopIdentified, &mut |nonce, revision| {
                        self.with_record(|record| record.clear(nonce, revision))
                    })?;
                match settled {
                    Settled::Protected(why) => Err(protected(found, why)),
                    Settled::StillRunning => Err(protected(found, Unproven::Unreadable)),
                    Settled::Cleared | Settled::Changed | Settled::InUse => Ok(None),
                }
            }
            ClaimDecision::RefuseOpen => Err(ClaimRefusal::Open {
                workspace: found.tui.workspace_name.clone(),
                title: found.launch.tab_title.clone(),
            }),
            ClaimDecision::RefuseProtected(why) => Err(protected(found, why)),
        }
    }
}

fn protected(owner: &Owner, why: Unproven) -> ClaimRefusal {
    ClaimRefusal::Protected {
        owner: Box::new(owner.clone()),
        why,
    }
}
```

**File `src/ownership/lease.rs`**

```rust
//! One launch's row, held by the controller that starts the agent.

use super::decision::Observed;
use super::guard::AgentGuard;
use super::handle::Ownership;
use super::model::{LaunchState, SessionRole};
use super::schema::{Record, RecordError};
use crate::startup_migration::live::live_dir;

/// Dropping it before the agent starts gives the claim back. Afterwards only
/// proof does: a confirmed exit here, or recovery once this TUI is gone.
pub struct LaunchLease {
    ownership: Ownership,
    nonce: String,
    role: SessionRole,
    may_have_started: bool,
}

impl LaunchLease {
    pub(super) const fn new(ownership: Ownership, nonce: String, role: SessionRole) -> Self {
        Self {
            ownership,
            nonce,
            role,
            may_have_started: false,
        }
    }

    /// Commit this before the process can exist. Returns how to start it.
    pub fn mark_spawning(&mut self) -> Result<Option<AgentGuard>, RecordError> {
        let home = self.ownership.home();
        let guards = home.guards();
        let tui = self.ownership.tui_id();
        self.write(|record| {
            guards.create(&self.nonce)?;
            record.advance(tui, &self.nonce, LaunchState::Spawning)
        })?;
        let guard = home.guard_program.clone().map(|program| AgentGuard {
            program,
            lock: guards.lock(&self.nonce),
            live: live_dir(&home.path).join(&self.ownership.0.tui.live_lock),
        });
        self.may_have_started = true;
        Ok(guard)
    }

    /// The transport refused to start it, so no agent exists.
    pub fn spawn_failed(&mut self) -> Result<(), RecordError> {
        self.release()
    }

    /// Record the process right after it started, then its start time from a
    /// worker, because reading that is slow.
    pub fn mark_running(&self, pid: u32) -> Result<(), RecordError> {
        let ownership = self.ownership.clone();
        let nonce = self.nonce.clone();
        self.write(|record| record.record_agent(self.ownership.tui_id(), &self.nonce, pid))?;
        std::thread::spawn(move || {
            if let Observed::Started(started) = ownership.0.home.probe.started(pid) {
                let tui = ownership.tui_id();
                let _ = ownership
                    .with_record(|record| record.record_start_time(tui, &nonce, pid, &started));
            }
        });
        Ok(())
    }

    pub fn mark_stopping(&self) -> Result<(), RecordError> {
        self.write(|record| {
            record.advance(self.ownership.tui_id(), &self.nonce, LaunchState::Stopping)
        })
    }

    /// The controller confirmed that the whole process group exited. A closed
    /// Main keeps its conversation for this TUI.
    pub fn confirm_exit(&mut self) -> Result<(), RecordError> {
        if self.role == SessionRole::Main {
            let tui = self.ownership.tui_id();
            // Without a row there is nothing to keep.
            self.ownership
                .with_record(|record| record.advance(tui, &self.nonce, LaunchState::Reserved))?;
            self.ownership.home().guards().remove(&self.nonce);
            return Ok(());
        }
        self.release()
    }

    /// Give the claim back. Only for a launch without an agent.
    pub fn release(&mut self) -> Result<(), RecordError> {
        let tui = self.ownership.tui_id();
        self.ownership
            .with_record(|record| record.release(tui, &self.nonce))?;
        self.ownership.home().guards().remove(&self.nonce);
        self.may_have_started = true;
        Ok(())
    }

    fn write(
        &self,
        run: impl FnOnce(&mut Record) -> Result<bool, RecordError>,
    ) -> Result<(), RecordError> {
        if self.ownership.with_record(run)? {
            return Ok(());
        }
        Err(RecordError::Unavailable(
            "this launch is no longer recorded".to_owned(),
        ))
    }
}

impl Drop for LaunchLease {
    fn drop(&mut self) {
        if !self.may_have_started {
            let _ = self.release();
        }
    }
}
```

- [ ] **Step 4: See them pass.** Same command. Expected: 6 passed. Then prove it is not luck:

```sh
bin=$(runtest --lib --no-run --message-format=json 2>/dev/null | python3 -I -c 'import json,sys
print([m["executable"] for m in map(json.loads, sys.stdin) if m.get("executable")][-1])')
passed=0
for run in $(seq 30); do "$bin" ownership::race_tests --quiet || break; passed=$run; done
echo "$passed of 30 runs passed"
```

Expected: `30 of 30 runs passed`.

`Agent` and `Guarded` end and reap their own process groups when they are dropped, so no process list has to be searched afterwards.

- [ ] **Step 5: Document.** Architecture: the claim path and what happens on each decision. Decisions: a leftover agent is stopped only through its guard and only after its TUI's end is proven (G2), its conversation is freed only after a second look, and a second launch never waits for another TUI.

- [ ] **Step 6: Commit** with gate G. Version 0.124.7. Subject: `feat(ownership): claim, judge and recover (v0.124.7)`.

### Task 5: What a TUI and the user do with it

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/ownership/service.rs`, `src/ownership/release.rs`
- Modify: `src/ownership/mod.rs`, `docs/architecture.md`, `docs/decisions.md`
- Test: `src/ownership/{service_tests,release_tests,evidence_tests,lost_record_tests}.rs`

**Provides:** `Ownership::{recover,maintain,protects,judge_refusal,rename,release_reserved_main,leave}`, `Scope`, `Held`, `RefusalVerdict`, `Target`, `Released`, `Reason`, `StuckSession`, `address()`, `Home::{stuck,release,clear_all}`.

**Task 5 review repair contract (December 29).** The implemented APIs supersede
this task's sample signatures: `maintain` takes a receipt-reader callback and
snapshots its own launches before calling it; `settle_rotation` takes the owning
TUI, expected launch snapshot, and a `BindingReceipt` carrying the hook's binding
revision. `add_claim` advances the revision even for an already-held ID.
`Judge::settle` takes a `SettlementStore` and rechecks record/owner identity after
slow probes immediately before guard stop I/O. Uncertain process lists are
observations with unverified ownership; changed group evidence suppresses them,
and their messages never suggest termination.

Tasks 8 and 10 must carry the binding revision captured inside the hook's claim
transaction through receipt publication, final binding, and maintenance. Never
synthesize it after reading a receipt. Final binding must compare that revision
before releasing old claims; receipts without this proof must be ignored for
cleanup. Task 8's skill path binds before writing its receipt, while its manual
path writes the receipt before final binding, so both crash orders need tests.
The receipt readers, including lost-record fallback, must recognize the new
fields without treating an unversioned receipt as cleanup authority. These are
integration requirements, not hook or TUI changes implemented by Task 5.

The last two test files hold the two rules that fail closed. `evidence_tests.rs` chooses what the system answers, so no test waits for a real reused ID. `lost_record_tests.rs` deletes or replaces the record while live, leftover and uncertain launches exist, then tries everything a process can do to get a conversation.

- [ ] **Step 1: Write the failing tests.** Add both modules and the four test modules, then `plan_file` the test files.

**File `src/ownership/service_tests.rs`**

```rust
use super::handle::Ownership;
use super::model::{NativeConversation, SessionRole};
use super::recovery::{Reach, Settled};
use super::schema::Record;
use super::service::{Held, RefusalVerdict, Scope};
use super::test_support::{BOOT, Guarded, ended, identity, ownership};
use crate::agent::AgentKind;

fn conversation(id: &str) -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Codex,
        native_id: id.to_owned(),
    }
}

fn window(home: &tempfile::TempDir, workspace: &str) -> Ownership {
    ownership(home.path(), workspace, true, std::process::id())
}

#[test]
fn startup_recovery_stops_agents_of_its_own_workspace_only() {
    let home = tempfile::tempdir().unwrap();
    let agents = ["brain", "family"].map(|workspace| {
        let dead = ended(home.path(), workspace);
        let mut lease = dead
            .claim(identity(workspace, workspace, SessionRole::Main))
            .unwrap();
        Guarded::start(home.path(), &mut lease, workspace)
    });
    let next = window(&home, "brain");
    let settled = next
        .recover(Reach::StopIdentified, Scope::Workspace)
        .unwrap();
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].1, Settled::Cleared);
    assert!(agents[1].is_running());
    let machine = next.recover(Reach::ClearStopped, Scope::Machine).unwrap();
    assert_eq!(machine[0].1, Settled::StillRunning);
    assert!(agents[1].is_running());
}

#[test]
fn a_dead_tui_protects_its_session_and_tab_but_ours_never_do() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut identity = identity("old", "a", SessionRole::Email);
    identity.instance_id = Some("receiver-1".to_owned());
    let mut lease = dead.claim(identity).unwrap();
    lease.mark_spawning().unwrap();
    let next = window(&home, "brain");
    assert!(next.protects(Held::Session(&conversation("a"))));
    assert!(next.protects(Held::Instance("receiver-1")));
    assert!(!next.protects(Held::Session(&conversation("b"))));
    assert!(!dead.protects(Held::Instance("receiver-1")));
}

#[test]
fn a_refusal_is_checked_against_the_record() {
    let home = tempfile::tempdir().unwrap();
    let (mine, other) = (window(&home, "brain"), window(&home, "family"));
    let mut tab = mine
        .claim(identity("mine", "a", SessionRole::Main))
        .unwrap();
    tab.mark_spawning().unwrap();
    let mut theirs = other
        .claim(identity("theirs", "b", SessionRole::Main))
        .unwrap();
    theirs.mark_spawning().unwrap();
    let judge = |id: &str| mine.judge_refusal("mine", &conversation(id)).unwrap();
    assert_eq!(judge("a"), RefusalVerdict::Ours);
    assert_eq!(judge("c"), RefusalVerdict::FreeNow);
    assert_eq!(
        judge("b"),
        RefusalVerdict::OpenElsewhere {
            workspace: "family".to_owned(),
            title: "theirs tab".to_owned()
        }
    );
    let dead = ended(home.path(), "work");
    std::mem::forget(
        dead.claim(identity("left", "d", SessionRole::Main))
            .unwrap(),
    );
    let mut unknown = dead
        .claim(identity("unknown", "e", SessionRole::Skill))
        .unwrap();
    unknown.mark_spawning().unwrap();
    assert_eq!(judge("d"), RefusalVerdict::LeftBehind);
    assert_eq!(judge("d"), RefusalVerdict::FreeNow);
    assert_eq!(judge("e"), RefusalVerdict::Protected);
}

#[test]
fn maintenance_finishes_an_interrupted_rotation() {
    let home = tempfile::tempdir().unwrap();
    let mine = window(&home, "brain");
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    // The hook claimed the new conversation, then its process ended.
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();
    mine.maintain(&[("tab".to_owned(), conversation("b"))])
        .unwrap();
    assert!(record.owner_of(&conversation("a")).unwrap().is_none());
    let owner = record.owner_of(&conversation("b")).unwrap().unwrap();
    assert_eq!(owner.launch.native_id.as_deref(), Some("b"));
}

#[test]
fn leaving_keeps_only_agents_that_would_not_stop() {
    let home = tempfile::tempdir().unwrap();
    let mine = window(&home, "brain");
    let mut main = mine
        .claim(identity("main", "a", SessionRole::Main))
        .unwrap();
    main.mark_spawning().unwrap();
    main.confirm_exit().unwrap();
    let mut stubborn = mine
        .claim(identity("tab", "b", SessionRole::Additional))
        .unwrap();
    stubborn.mark_spawning().unwrap();
    let left = mine.leave().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].launch.launch_nonce, "tab");
    stubborn.confirm_exit().unwrap();
    assert!(mine.leave().unwrap().is_empty());
    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(record.contents().unwrap().tuis, []);
}

#[test]
fn a_renamed_tab_is_shown_under_its_new_title() {
    let home = tempfile::tempdir().unwrap();
    let mine = window(&home, "brain");
    let mut tab = identity("tab", "a", SessionRole::Additional);
    tab.instance_id = Some("tab-1".to_owned());
    let _lease = mine.claim(tab).unwrap();
    window(&home, "family")
        .rename("tab-1", "Not yours")
        .unwrap();
    mine.rename("tab-1", "Taxes").unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(
        record.contents().unwrap().owners[0].launch.tab_title,
        "Taxes"
    );
}
```

**File `src/ownership/release_tests.rs`**

```rust
use super::model::{AgentProcess, SessionRole};
use super::release::{Reason, Released, Target};
use super::schema::{Record, record_path};
use super::test_support::{Agent, BOOT, Guarded, computer, ended, identity, ownership, run};
use crate::agent::AgentKind;

fn try_release(home: &tempfile::TempDir, id: &str, stop: bool) -> Released {
    let target = Target::parse(AgentKind::Codex, id);
    computer(home.path())
        .release(&target, &mut |_| stop)
        .unwrap()
}

#[test]
fn nothing_is_created_or_changed_when_there_is_nothing_to_clear() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(try_release(&home, "a", true), Released::NothingThere);
    assert!(!record_path(home.path(), BOOT).exists());
}

#[test]
fn a_live_owner_is_named_and_kept() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let _lease = live.claim(identity("one", "a", SessionRole::Main)).unwrap();
    let before = std::fs::read(record_path(home.path(), BOOT)).unwrap();
    let refused = try_release(&home, "a", true);
    assert!(matches!(&refused, Released::InUse { workspace, .. } if workspace == "brain"));
    assert_eq!(refused.exit_code(), 1);
    assert_eq!(
        std::fs::read(record_path(home.path(), BOOT)).unwrap(),
        before
    );
}

#[test]
fn a_running_agent_is_stopped_only_after_a_yes() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut lease = dead.claim(identity("one", "a", SessionRole::Main)).unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "one");
    assert_eq!(try_release(&home, "a", false), Released::Declined);
    assert!(agent.is_running());
    assert_eq!(try_release(&home, "a", true), Released::Cleared);
    assert_eq!(try_release(&home, "a", true), Released::NothingThere);
}

#[test]
fn an_unknown_process_needs_a_restart_and_remaining_children_are_listed() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut unnamed = identity("0123456789", "", SessionRole::Skill);
    unnamed.native_id = None;
    dead.claim(unnamed).unwrap().mark_spawning().unwrap();
    assert_eq!(
        try_release(&home, "launch:01234567", true),
        Released::NeedsRestart
    );
    assert_eq!(try_release(&home, "launch:0", true), Released::NothingThere);

    let mut parent = Agent::start("sleep 600 >/dev/null & echo ready");
    parent.wait_until_ready();
    let mut lease = dead.claim(identity("two", "b", SessionRole::Main)).unwrap();
    let process = AgentProcess {
        pid: parent.pid(),
        started: Some("then".to_owned()),
    };
    run(home.path(), &mut lease, "two", &process);
    parent.0.wait().unwrap();
    let refused = try_release(&home, "b", true);
    assert!(refused.message().contains("sleep ("), "{refused:?}");

    let expected = [
        ("codex launch:01234567", Reason::RestartNeeded),
        ("codex b", Reason::ProcessesRemain),
    ];
    for left in [
        computer(home.path()).stuck().unwrap(),
        computer(home.path()).clear_all().unwrap(),
    ] {
        let left = left
            .iter()
            .map(|session| (session.address.as_str(), session.reason))
            .collect::<Vec<_>>();
        assert_eq!(left, expected);
    }
}

#[test]
fn clearing_everything_stops_what_is_identified_and_leaves_live_tuis_alone() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(computer(home.path()).clear_all().unwrap(), []);
    assert!(!record_path(home.path(), BOOT).exists());

    let live = ownership(home.path(), "brain", true, std::process::id());
    let _lease = live.claim(identity("one", "a", SessionRole::Main)).unwrap();
    let dead = ended(home.path(), "family");
    let mut lease = dead.claim(identity("two", "b", SessionRole::Main)).unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "two");
    assert_eq!(computer(home.path()).clear_all().unwrap(), []);
    assert!(!agent.is_running());
    let record = Record::open(home.path(), BOOT).unwrap();
    let owners = record.contents().unwrap().owners;
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].launch.native_id.as_deref(), Some("a"));
}
```

**File `src/ownership/evidence_tests.rs`**

```rust
//! What Brain does when the system's facts are not proof. Every fact here is
//! chosen by the test, so nothing depends on timing or on real ID reuse.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::decision::{GroupEvidence, Observed, Unproven};
use super::handle::{ClaimRefusal, Home};
use super::model::{AgentProcess, SessionRole};
use super::process::ProcessProbe;
use super::release::{Released, Target};
use super::schema::Record;
use super::test_support::{BOOT, Guarded, computer, identity, ownership, run, tui};
use crate::agent::AgentKind;

/// An ID far above any the system gives out: the fake below describes it.
const PID: u32 = 1_999_999_999;
const SAME_SECOND: &str = "Sat Dec 26 10:00:00 2026";

/// Answers from a list, and repeats the last answer.
struct Facts {
    groups: Mutex<Vec<GroupEvidence>>,
    asked: AtomicUsize,
}

impl Facts {
    fn new(groups: &[GroupEvidence]) -> Arc<Self> {
        Arc::new(Self {
            groups: Mutex::new(groups.to_vec()),
            asked: AtomicUsize::new(0),
        })
    }
}

impl ProcessProbe for Facts {
    fn started(&self, _pid: u32) -> Observed {
        Observed::Missing
    }

    fn group(&self, _pid: u32) -> GroupEvidence {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let mut groups = self.groups.lock().unwrap();
        if groups.len() > 1 {
            groups.remove(0)
        } else {
            groups[0].clone()
        }
    }

    fn members(&self, _pid: u32) -> Option<Vec<(u32, String)>> {
        Some(vec![(PID, "stranger".to_owned())])
    }
}

fn present(started: &str) -> GroupEvidence {
    GroupEvidence::Present {
        leader: Observed::Started(started.to_owned()),
    }
}

/// A launch `old` of an ended TUI, recorded with `started`, and what the system
/// says about its process ID from now on.
fn left_behind(home: &tempfile::TempDir, started: Option<&str>, facts: &Arc<Facts>) -> Home {
    let dead = ownership(home.path(), "brain", false, PID);
    let mut lease = dead.claim(identity("old", "a", SessionRole::Main)).unwrap();
    let agent = AgentProcess {
        pid: PID,
        started: started.map(str::to_owned),
    };
    run(home.path(), &mut lease, "old", &agent);
    let probe: Arc<dyn ProcessProbe> = Arc::<Facts>::clone(facts);
    Home {
        probe,
        ..computer(home.path())
    }
}

fn release(computer: &Home) -> Released {
    let target = Target::parse(AgentKind::Codex, "a");
    computer
        .release(&target, &mut |_| panic!("nothing here is identified"))
        .unwrap()
}

fn is_recorded(home: &tempfile::TempDir) -> bool {
    let record = Record::open(home.path(), BOOT).unwrap();
    record.launch("old").unwrap().is_some()
}

#[test]
fn a_process_from_the_same_second_is_neither_stopped_nor_taken_for_a_stopped_agent() {
    for started in [Some(SAME_SECOND), None] {
        let home = tempfile::tempdir().unwrap();
        let facts = Facts::new(&[present(SAME_SECOND)]);
        let computer = left_behind(&home, started, &facts);

        let refused = release(&computer);

        assert_eq!(
            refused,
            Released::Unidentified(vec![(PID, "stranger".to_owned())])
        );
        assert!(refused.message().contains("stranger (1999999999)"));
        assert_eq!(computer.clear_all().unwrap().len(), 1);
        let next = super::handle::Ownership::register(
            computer.clone(),
            tui("brain", true, std::process::id()),
        )
        .unwrap();
        assert!(matches!(
            next.claim(identity("new", "a", SessionRole::Main)),
            Err(ClaimRefusal::Protected {
                why: Unproven::Unidentified,
                ..
            })
        ));
        assert!(is_recorded(&home));
        assert!(!computer.guards().stop("old").exists(), "nobody was asked");
    }
}

#[test]
fn an_id_that_provably_went_to_another_process_frees_the_conversation() {
    let home = tempfile::tempdir().unwrap();
    let facts = Facts::new(&[present("Sat Dec 26 10:00:01 2026")]);
    let computer = left_behind(&home, Some(SAME_SECOND), &facts);
    assert_eq!(release(&computer), Released::Cleared);
    assert!(!computer.guards().stop("old").exists(), "nobody was asked");
}

#[test]
fn missing_evidence_protects() {
    let gone = GroupEvidence::Present {
        leader: Observed::Missing,
    };
    let unreadable = GroupEvidence::Present {
        leader: Observed::Unreadable,
    };
    for (group, expected) in [
        (GroupEvidence::Unreadable, Released::Unreadable),
        (unreadable, Released::Unreadable),
        (
            gone,
            Released::ChildrenRemain(vec![(PID, "stranger".to_owned())]),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let facts = Facts::new(&[group]);
        let computer = left_behind(&home, Some(SAME_SECOND), &facts);
        assert_eq!(release(&computer), expected);
        assert!(is_recorded(&home));
    }
}

#[test]
fn evidence_is_read_again_before_a_conversation_is_cleared() {
    let home = tempfile::tempdir().unwrap();
    // The first look says "stopped". By the next one the ID is in use again,
    // in the same second.
    let facts = Facts::new(&[GroupEvidence::Empty, present(SAME_SECOND)]);
    let computer = left_behind(&home, Some(SAME_SECOND), &facts);
    assert!(matches!(release(&computer), Released::Unidentified(_)));
    assert_eq!(facts.asked.load(Ordering::SeqCst), 2);
    assert!(is_recorded(&home));
}

#[test]
fn a_guard_that_ends_during_the_stop_proves_nothing_by_itself() {
    let home = tempfile::tempdir().unwrap();
    let dead = ownership(home.path(), "brain", false, PID);
    let mut lease = dead.claim(identity("old", "a", SessionRole::Main)).unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "old");
    // Its guard ends, and the ID is taken over in the same second.
    let facts = Facts::new(&[present(&super::test_support::started(agent.pid).unwrap())]);
    let probe: Arc<dyn ProcessProbe> = Arc::<Facts>::clone(&facts);
    let computer = Home {
        probe,
        ..computer(home.path())
    };
    let target = Target::parse(AgentKind::Codex, "a");
    let refused = computer.release(&target, &mut |_| true).unwrap();
    assert!(matches!(refused, Released::Unidentified(_)), "{refused:?}");
    assert!(is_recorded(&home));
}
```

**File `src/ownership/lost_record_tests.rs`**

```rust
//! A record that disappears, or is replaced, while conversations are in use.

use std::path::Path;

use super::handle::{ClaimRefusal, Ownership};
use super::model::{NativeConversation, SessionRole};
use super::recovery::{Reach, Settled};
use super::schema::{Record, RecordError, ownership_dir, record_path};
use super::service::{Held, Scope};
use super::test_support::{BOOT, Guarded, computer, ended, identity, ownership, tui};
use crate::agent::AgentKind;

const NEXT_BOOT: &str = "00000000-0000-0000-0000-00000000b008";

fn refuses(result: &Result<super::lease::LaunchLease, ClaimRefusal>) -> bool {
    matches!(result, Err(ClaimRefusal::Record(RecordError::Lost)))
}

fn is_lost<T>(result: &Result<T, RecordError>) -> bool {
    matches!(result, Err(RecordError::Lost))
}

fn main_of(ownership: &Ownership, nonce: &str) -> Result<super::lease::LaunchLease, ClaimRefusal> {
    ownership.claim(identity(nonce, "shared", SessionRole::Main))
}

/// Everything a process can do to get the conversation `shared` is refused, and
/// no record appears.
fn nobody_can_claim(home: &Path, registered: &[&Ownership]) {
    let before = std::fs::read(record_path(home, BOOT)).ok();
    assert!(is_lost(&Record::open(home, BOOT)));
    assert!(is_lost(&Record::open_read_only(home, BOOT)));
    assert!(is_lost(&Ownership::register(
        computer(home),
        tui("fresh", true, std::process::id())
    )));
    for other in registered {
        assert!(refuses(&main_of(other, "again")));
        assert!(is_lost(&other.record_file().require_current()));
        assert!(is_lost(&other.maintain(&[])));
        assert!(is_lost(
            &other.recover(Reach::StopIdentified, Scope::Machine)
        ));
        let shared = NativeConversation {
            frontend: AgentKind::Codex,
            native_id: "shared".to_owned(),
        };
        assert!(other.protects(Held::Session(&shared)));
    }
    assert!(is_lost(&computer(home).clear_all()));
    assert_eq!(std::fs::read(record_path(home, BOOT)).ok(), before);
}

#[test]
fn a_fresh_process_cannot_claim_after_the_record_was_deleted() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let other = ownership(home.path(), "family", true, std::process::id());
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();
    // Nobody would ever put this one back: its TUI is gone, and nothing tells
    // whether its agent runs.
    let mut uncertain = ended(home.path(), "work")
        .claim(identity("two", "uncertain", SessionRole::Skill))
        .unwrap();
    uncertain.mark_spawning().unwrap();

    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    nobody_can_claim(home.path(), &[&live, &other]);
    std::fs::remove_dir_all(ownership_dir(home.path())).unwrap();
    nobody_can_claim(home.path(), &[&live, &other]);
    assert!(!ownership_dir(home.path()).exists());
}

#[test]
fn a_leftover_agent_of_a_lost_record_is_neither_stopped_nor_replaced() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut lease = main_of(&dead, "old").unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "old");
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    nobody_can_claim(home.path(), &[]);
    assert!(agent.is_running());
}

#[test]
fn a_replaced_record_is_as_lost_as_a_deleted_one() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let path = record_path(home.path(), BOOT);
    let copy = path.with_extension("copy");
    // Valid, and older than the claim below.
    std::fs::copy(&path, &copy).unwrap();
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();

    std::fs::rename(&copy, &path).unwrap();
    nobody_can_claim(home.path(), &[&live]);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"").unwrap();
    nobody_can_claim(home.path(), &[&live]);
}

#[test]
fn the_same_record_counts_again_when_it_comes_back() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let path = record_path(home.path(), BOOT);
    let away = path.with_extension("away");
    std::fs::rename(&path, &away).unwrap();
    nobody_can_claim(home.path(), &[&live]);
    std::fs::rename(&away, &path).unwrap();
    assert!(main_of(&live, "one").is_ok());
}

#[test]
fn a_restart_starts_over() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();

    let mut restarted = computer(home.path());
    restarted.boot_id = NEXT_BOOT.to_owned();
    let next = Ownership::register(restarted, tui("brain", true, std::process::id())).unwrap();
    assert!(main_of(&next, "two").is_ok());
    assert!(
        refuses(&main_of(&live, "three")),
        "an old handle stays lost"
    );
}

#[test]
fn a_loss_during_a_transaction_takes_the_answer_back() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let answer = live.with_record(|_| {
        std::fs::remove_file(record_path(home.path(), BOOT))?;
        Ok("granted")
    });
    assert!(is_lost(&answer));
}

#[test]
fn a_stop_that_was_confirmed_after_the_loss_lets_the_tab_go() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    assert!(is_lost(&lease.confirm_exit()));
    assert!(is_lost(&live.leave()));
    assert_eq!(
        live.recover(Reach::ClearStopped, Scope::Machine).ok(),
        None::<Vec<(_, Settled)>>
    );
}
```

- [ ] **Step 2: See them fail.** Run `runtest --lib ownership::`. Expected: `service` and `release` are missing.

- [ ] **Step 3: Write the code.** `plan_file` both files.

**File `src/ownership/service.rs`**

```rust
//! What a TUI does with the record besides claiming. Slow parts belong on a
//! worker.

use super::decision::TuiLife;
use super::handle::Ownership;
use super::model::{LaunchState, NativeConversation, Owner};
use super::recovery::{Reach, Settled, sweep};
use super::schema::{Record, RecordError};

/// Which launches of dead TUIs a sweep looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    Machine,
}

/// What a row in the workspace database still names.
#[derive(Debug, Clone, Copy)]
pub enum Held<'a> {
    Session(&'a NativeConversation),
    Instance(&'a str),
}

/// What the TUI finds when a hook refused a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalVerdict {
    /// The refusal is out of date: this launch holds the conversation.
    Ours,
    OpenElsewhere {
        workspace: String,
        title: String,
    },
    /// A dead TUI's agent had it. It is stopped and cleared now.
    LeftBehind,
    /// Its owner ended in the meantime.
    FreeNow,
    Protected,
}

impl Ownership {
    /// Settle launches of dead TUIs. Uses its own connection, because stopping
    /// an agent can take seconds.
    pub fn recover(
        &self,
        reach: Reach,
        scope: Scope,
    ) -> Result<Vec<(Owner, Settled)>, RecordError> {
        let mut record = self.open_again()?;
        let workspace = &self.0.tui.workspace_id;
        sweep(&mut record, &self.judge(), reach, |owner| {
            scope == Scope::Machine || &owner.launch.workspace_id == workspace
        })
    }

    /// Every 30 seconds and after a server reconnect. `bound` holds the
    /// conversation each own launch last reported.
    pub fn maintain(&self, bound: &[(String, NativeConversation)]) -> Result<(), RecordError> {
        for (nonce, conversation) in bound {
            self.with_record(|record| record.settle_rotation(nonce, conversation))?;
        }
        self.recover(Reach::ClearStopped, Scope::Machine)?;
        Ok(())
    }

    /// Whether another TUI's launch still holds this. An unreadable record
    /// protects everything.
    #[must_use]
    pub fn protects(&self, held: Held<'_>) -> bool {
        let owners = self.with_record(|record| match held {
            Held::Session(conversation) => Ok(record.owner_of(conversation)?.into_iter().collect()),
            Held::Instance(instance) => record.instance_owners(instance),
        });
        owners.map_or(true, |owners: Vec<Owner>| {
            owners
                .iter()
                .any(|owner| owner.launch.tui_id != self.tui_id())
        })
    }

    /// Check a refusal file against the record. The file alone proves nothing.
    pub fn judge_refusal(
        &self,
        nonce: &str,
        conversation: &NativeConversation,
    ) -> Result<RefusalVerdict, RecordError> {
        let Some(owner) = self.with_record(|record| record.owner_of(conversation))? else {
            return Ok(RefusalVerdict::FreeNow);
        };
        if owner.launch.launch_nonce == nonce {
            return Ok(RefusalVerdict::Ours);
        }
        let judge = self.judge();
        if judge.tui(&owner.tui) != TuiLife::Gone {
            return Ok(RefusalVerdict::OpenElsewhere {
                workspace: owner.tui.workspace_name,
                title: owner.launch.tab_title,
            });
        }
        let settled = judge.settle(&owner, Reach::StopIdentified, &mut |nonce, revision| {
            self.with_record(|record| record.clear(nonce, revision))
        })?;
        Ok(match settled {
            Settled::Cleared => RefusalVerdict::LeftBehind,
            Settled::Changed => RefusalVerdict::FreeNow,
            Settled::InUse => RefusalVerdict::OpenElsewhere {
                workspace: owner.tui.workspace_name,
                title: owner.launch.tab_title,
            },
            Settled::StillRunning | Settled::Protected(_) => RefusalVerdict::Protected,
        })
    }

    /// Show `title` for the tab `instance` from now on.
    pub fn rename(&self, instance: &str, title: &str) -> Result<(), RecordError> {
        let tui = self.tui_id();
        self.with_record(|record| record.rename(tui, instance, title))
    }

    /// Let go of the closed Main's conversation: this TUI quits, or Main starts
    /// over with another one.
    pub fn release_reserved_main(&self) -> Result<(), RecordError> {
        let tui = self.tui_id();
        self.with_record(|record| {
            for Owner { launch, .. } in record.contents()?.owners {
                if launch.tui_id == tui && launch.state == LaunchState::Reserved {
                    record.release(tui, &launch.launch_nonce)?;
                }
            }
            Ok(())
        })
    }

    /// The last step of a quit. Returns the launches whose agents would not stop.
    pub fn leave(&self) -> Result<Vec<Owner>, RecordError> {
        self.release_reserved_main()?;
        let tui = self.tui_id();
        self.with_record(|record| {
            record.remove_idle_tui(tui)?;
            let owners = record.contents()?.owners;
            Ok(owners
                .into_iter()
                .filter(|owner| owner.launch.tui_id == tui)
                .collect())
        })
    }

    fn open_again(&self) -> Result<Record, RecordError> {
        Record::open(&self.0.home.path, &self.0.home.boot_id)
    }
}
```

**File `src/ownership/release.rs`**

```rust
//! What `brain server release`, **Clear a stuck session**, `brain killall` and a
//! downgrade do with the conversations of ended TUIs.

use serde::Serialize;

use super::decision::{AgentLife, ReleaseDecision, TuiLife, Unproven, release_decision};
use super::handle::Home;
use super::model::{NativeConversation, Owner};
use super::recovery::{Judge, Reach, Settled, sweep};
use super::schema::{Record, RecordError};
use crate::agent::AgentKind;

/// How a launch without a session ID yet is named on the command line.
const LAUNCH_PREFIX: &str = "launch:";

/// What the user named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Session(NativeConversation),
    Launch { frontend: AgentKind, nonce: String },
}

impl Target {
    #[must_use]
    pub fn parse(frontend: AgentKind, id: &str) -> Self {
        id.strip_prefix(LAUNCH_PREFIX).map_or_else(
            || {
                Self::Session(NativeConversation {
                    frontend,
                    native_id: id.to_owned(),
                })
            },
            |nonce| Self::Launch {
                frontend,
                nonce: nonce.to_owned(),
            },
        )
    }

    fn find(&self, record: &Record) -> Result<Option<Owner>, RecordError> {
        match self {
            Self::Session(conversation) => record.owner_of(conversation),
            Self::Launch { frontend, nonce } if nonce.len() >= 8 => {
                Ok(record.contents()?.owners.into_iter().find(|owner| {
                    owner.launch.frontend == *frontend
                        && owner.launch.launch_nonce.starts_with(nonce.as_str())
                }))
            }
            Self::Launch { .. } => Ok(None),
        }
    }
}

/// The two words that name `owner` for `brain server release`.
#[must_use]
pub fn address(owner: &Owner) -> String {
    let launch = &owner.launch;
    let id = launch.native_id.clone().unwrap_or_else(|| {
        let short = launch.launch_nonce.chars().take(8).collect::<String>();
        format!("{LAUNCH_PREFIX}{short}")
    });
    format!("{} {id}", launch.frontend.as_str())
}

/// Why a conversation of an ended TUI is still held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    AgentRunning,
    ProcessesRemain,
    Unidentified,
    RestartNeeded,
    Unknown,
}

impl Reason {
    #[must_use]
    pub const fn of(life: AgentLife) -> Option<Self> {
        match life {
            AgentLife::Stopped => None,
            AgentLife::Running => Some(Self::AgentRunning),
            AgentLife::Unproven(Unproven::ChildrenRemain) => Some(Self::ProcessesRemain),
            AgentLife::Unproven(Unproven::Unidentified) => Some(Self::Unidentified),
            AgentLife::Unproven(Unproven::NoProcessRecorded) => Some(Self::RestartNeeded),
            AgentLife::Unproven(Unproven::Unreadable) => Some(Self::Unknown),
        }
    }

    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::AgentRunning => "Its TUI ended and its agent is still running.",
            Self::ProcessesRemain => {
                "Its TUI ended and some of its processes may still be running."
            }
            Self::Unidentified => "Its TUI ended and a process that may be its agent is running.",
            Self::RestartNeeded => {
                "Its TUI ended while starting it. Restarting this computer clears it."
            }
            Self::Unknown => "Its TUI ended and the agent may still be running.",
        }
    }
}

/// A conversation that an ended TUI still holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckSession {
    pub target: Target,
    pub workspace: String,
    pub address: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Released {
    Cleared,
    NothingThere,
    Declined,
    InUse {
        workspace: String,
        title: String,
    },
    StillRunning,
    /// The recorded process is gone, but its group is not empty.
    ChildrenRemain(Vec<(u32, String)>),
    /// A process has the recorded ID, and nothing proves that it is the agent.
    Unidentified(Vec<(u32, String)>),
    /// No process ID was recorded.
    NeedsRestart,
    Unreadable,
}

impl Released {
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Cleared | Self::NothingThere | Self::Declined => 0,
            _ => 1,
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Cleared => "Cleared. The conversation can be opened again.".to_owned(),
            Self::NothingThere => "Nothing to clear.".to_owned(),
            Self::Declined => "Nothing changed.".to_owned(),
            Self::InUse { workspace, title } => {
                format!("This conversation is open in {workspace}, tab {title}. Close it there.")
            }
            Self::StillRunning => "The agent did not stop. Try again.".to_owned(),
            Self::ChildrenRemain(processes) => format!(
                "Some of its processes may still be running: {}. End them, then run this again.",
                list(processes)
            ),
            Self::Unidentified(processes) => format!(
                "Brain cannot tell whether {} belongs to this agent, so it did not stop it. If it \
                 does, end it and run this again. Restarting this computer clears it too.",
                list(processes)
            ),
            Self::NeedsRestart => "Brain cannot tell whether this agent stopped, because its TUI \
                                   ended while starting it. Restart this computer to clear it."
                .to_owned(),
            Self::Unreadable => {
                "Brain could not check this agent's processes. Try again.".to_owned()
            }
        }
    }
}

fn list(processes: &[(u32, String)]) -> String {
    if processes.is_empty() {
        return "a process".to_owned();
    }
    processes
        .iter()
        .map(|(pid, name)| format!("{name} ({pid})"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// All of these look at processes and may wait for one to end, so never call
/// them on the UI thread.
impl Home {
    /// Every launch whose TUI is gone and whose agent is not proven stopped.
    pub fn stuck(&self) -> Result<Vec<StuckSession>, RecordError> {
        let Some(record) = Record::open_read_only(&self.path, &self.boot_id)? else {
            return Ok(Vec::new());
        };
        let owners = record.contents()?.owners;
        drop(record);
        let judge = self.judge();
        let row = |owner: Owner| {
            if judge.tui(&owner.tui) != TuiLife::Gone {
                return None;
            }
            let reason = Reason::of(judge.agent(&owner))?;
            let address = address(&owner);
            let (_, id) = address.split_once(' ')?;
            Some(StuckSession {
                target: Target::parse(owner.launch.frontend, id),
                workspace: owner.tui.workspace_name,
                address,
                reason,
            })
        };
        Ok(owners.into_iter().filter_map(row).collect())
    }

    /// Clear one conversation once its agent is proven stopped. `confirm` is
    /// asked before a running agent is stopped. Opens the record for writing
    /// only when it is about to clear something.
    pub fn release(
        &self,
        target: &Target,
        confirm: &mut dyn FnMut(&Owner) -> bool,
    ) -> Result<Released, RecordError> {
        let Some(record) = Record::open_read_only(&self.path, &self.boot_id)? else {
            return Ok(Released::NothingThere);
        };
        let Some(owner) = target.find(&record)? else {
            return Ok(Released::NothingThere);
        };
        drop(record);
        let judge = self.judge();
        match release_decision(judge.tui(&owner.tui), judge.agent(&owner)) {
            ReleaseDecision::RefuseLive => return Ok(in_use(owner)),
            ReleaseDecision::RefuseProtected(why) => return Ok(protected(why, &judge, &owner)),
            ReleaseDecision::AskToStop if !confirm(&owner) => return Ok(Released::Declined),
            ReleaseDecision::Clear | ReleaseDecision::AskToStop => {}
        }
        let mut record = Record::open(&self.path, &self.boot_id)?;
        let settled = judge.settle(&owner, Reach::StopIdentified, &mut |nonce, revision| {
            record.clear(nonce, revision)
        })?;
        Ok(match settled {
            Settled::Cleared => Released::Cleared,
            // Another recovery settled it, or a TUI took it, during the wait.
            Settled::Changed => match target.find(&record)? {
                None => Released::Cleared,
                Some(now) if judge.tui(&now.tui) == TuiLife::Gone => Released::StillRunning,
                Some(now) => in_use(now),
            },
            Settled::InUse => in_use(owner),
            Settled::StillRunning => Released::StillRunning,
            Settled::Protected(why) => protected(why, &judge, &owner),
        })
    }

    /// Stop every agent of an ended TUI that can be identified, and clear what
    /// is proven stopped. Returns what is left.
    pub fn clear_all(&self) -> Result<Vec<StuckSession>, RecordError> {
        if Record::open_read_only(&self.path, &self.boot_id)?.is_some() {
            let mut record = Record::open(&self.path, &self.boot_id)?;
            sweep(&mut record, &self.judge(), Reach::StopIdentified, |_| true)?;
        }
        self.stuck()
    }
}

fn in_use(owner: Owner) -> Released {
    Released::InUse {
        workspace: owner.tui.workspace_name,
        title: owner.launch.tab_title,
    }
}

fn protected(why: Unproven, judge: &Judge<'_>, owner: &Owner) -> Released {
    let Some(agent) = &owner.launch.agent else {
        return Released::NeedsRestart;
    };
    let members = || judge.probe.members(agent.pid).unwrap_or_default();
    match why {
        Unproven::NoProcessRecorded => Released::NeedsRestart,
        Unproven::ChildrenRemain => Released::ChildrenRemain(members()),
        Unproven::Unidentified => Released::Unidentified(members()),
        Unproven::Unreadable => Released::Unreadable,
    }
}
```

- [ ] **Step 4: See them pass.** Same command. Expected: 62 passed, three of them from before M3.

- [ ] **Step 5: See each rule fail without its code.** Make each change alone, run the command, see exactly this failure, and undo it. A rule whose removal breaks no test is not tested.

| Change | Fails |
| --- | --- |
| `open` creates a new file when the note names one that is missing | `a_used_record_is_never_replaced`, and four in `lost_record_tests` |
| `open_with` does not compare the file number | `a_used_record_is_never_replaced`, `a_replaced_record_is_as_lost_as_a_deleted_one` |
| `with_record` does not look again after the transaction | `a_loss_during_a_transaction_takes_the_answer_back` |
| `agent_life` calls an equal start time `Running` | `an_agent_is_stopped_only_with_proof`, and three in `evidence_tests` |
| `agent_life` calls an unreadable group `Stopped` | `an_agent_is_stopped_only_with_proof`, `missing_evidence_protects` |
| `agent_life` calls a free guard lock `Stopped` | `an_agent_is_stopped_only_with_proof`, four in `evidence_tests`, `every_crash_point_keeps_what_it_cannot_prove`, `an_unknown_process_needs_a_restart_and_remaining_children_are_listed` |

- [ ] **Step 6: Document.** Decisions: H1. A manual release needs the same proof as automatic recovery, there is no force option, and a launch without a recorded process, or a lost record, waits for a restart of the computer. An ID with the same start time identifies nothing.

- [ ] **Step 7: Commit** with gate G. Version 0.124.8. Subject: `feat(ownership): recover, release and quit (v0.124.8)`.

## Phase B: Connecting it

### Task 6: The controller claims before it starts an agent

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/agent/controller/ownership.rs`, `src/agent/controller/tests/ownership.rs`
- Modify: `src/agent/mod.rs`, `src/agent/frontend.rs`, `src/agent/registry.rs`, `src/agent/controller/{mod,preparation,tests}.rs`, `src/agent/controller/preparation/tests.rs`, `docs/architecture.md`, `docs/adding-an-agent-frontend.md`

**Provides:** `AgentController::with_ownership(Option<Ownership>)`, `LaunchRequest::with_session_role(SessionRole, impl Into<String>)`, `FrontendRegistration::accepts_session_id()`, `AgentError::{ConversationOpen,ConversationProtected,OwnershipUnavailable}`. A controller without an `Ownership` behaves as today, which is what most unit tests use.

**Task 6 implementation checkpoint (December 29).** Stage 1 uses version
0.124.21, superseding this task's sample 0.124.9. The controller claims and
passes guard custody without activating ordinary TUI ownership yet. The spawn
barrier is split into `controller/preparation/spawn.rs`, and ownership shutdown
lives with claim helpers in `controller/ownership.rs`. An owned spawn error is
treated as possibly partial: group exit must be confirmed, and bundle/record release
failures retain retry custody. Active leases block replacement launches, and
reused controllers reset their shutdown latch. PTY observer failures are also
covered: pre-reap errors retain the unreaped child/PGID and retry attachment;
errors after group-empty proof and a reap attempt retain no signal target.
The Task 6 spec repair separates transport reuse refusal from a partial new
spawn: PTY readiness refusal preserves the previous child and bundle without
ownership, while drained PTYs still reuse. Failed launches retain a release
disposition through bundle and record cleanup retries, so failed Main attempts
never become reserved; successfully launched Main reservation is unchanged.
Unowned spawn errors preserve the existing rollback path and leave transport
shutdown to the caller. The D64 ordinary/recovery receiver regressions pass for
both email and SMS without changing receiver cleanup policy.
The quality repair resets cleanup eligibility at the actual transport spawn
call, so an unowned partial error after an earlier successful shutdown still
receives the caller's first shutdown attempt. Transport readiness refusal preserves
completed cleanup. Configured Claude, Codex, and pi regressions use real PTYs
and cover both immediate caller cleanup and failed cleanup followed by retry.
The whole-review repair rechecks captured ownership after grant publication,
revokes on refusal, and shares exact never-spawned cleanup retry custody with
`Ownership`. Busy-record retries survive discarded preparations and quiescent
controllers without clearing changed or foreign launches. The residual cleanup
repair captures the complete `Spawning` snapshot in the publication transaction
and retains it before post-commit file checks. Queued snapshots survive lost or
damaged record refusals until the exact original file returns; replacement
records remain untouched. Deterministic contention and file-return regressions
cover same-conversation retry. Ownership diagnostics
and pending error banners omit private titles and release IDs while preserving
user-facing details. Ordinary/recovery receiver callers retain already pending
owned cleanup before another shutdown; Email and SMS regressions cover durable
terminalization and FIFO blocking. Task 7 activation remains gated separately.
These safety corrections supersede the sample's unconditional give-back on
spawn error. The Task 5 receipt checkpoint remains for Tasks 8 and 10.


- [ ] **Step 1: Write the failing tests.** Append `mod ownership;` to `src/agent/controller/tests.rs`, then `plan_file` this one:

**File `src/agent/controller/tests/ownership.rs`**

```rust
//! The controller claims before it spawns and releases after a confirmed exit.

use std::sync::{Arc, Mutex};

use super::*;
use crate::ownership::handle::Ownership;
use crate::ownership::model::{LaunchState, SessionRole};
use crate::ownership::schema::Record;
use crate::ownership::test_support as owned;

/// Starts a real child, so the recorded process is real.
#[derive(Default)]
struct ChildTransport {
    child: Option<owned::Agent>,
    refuse: bool,
    /// What it was asked to start.
    spec: Arc<Mutex<Option<LaunchSpec>>>,
}

fn child_transport(refuse: bool) -> Box<dyn AgentTransport> {
    Box::new(ChildTransport {
        refuse,
        ..ChildTransport::default()
    })
}

impl AgentTransport for ChildTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        *self.spec.lock().unwrap() = Some(spec.clone());
        if self.refuse {
            return Err(AgentError::Transport("spawn failed".to_owned()));
        }
        self.child = Some(owned::Agent::start("exec sleep 600"));
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.child.is_some()
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.child = None; // Kills the group and waits.
        Ok(())
    }

    fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(owned::Agent::pid)
    }
}

fn owner(home: &tempfile::TempDir, workspace: &str) -> Ownership {
    owned::ownership(home.path(), workspace, true, std::process::id())
}

fn start(
    ownership: &Ownership,
    transport: Box<dyn AgentTransport>,
    role: SessionRole,
    plan: SessionPlan,
) -> (AgentController, Result<(), AgentError>) {
    let (mut controller, _, workspace, actor) = controller();
    controller.transport = transport;
    let mut controller = controller.with_ownership(Some(ownership.clone()));
    let launch = request(workspace, actor, plan).with_session_role(role, "Taxes");
    let result = controller.launch(&launch);
    (controller, result)
}

fn resume(id: &str) -> SessionPlan {
    SessionPlan::Resume(AgentSession::new(id).unwrap())
}

fn states(home: &tempfile::TempDir) -> Vec<(Option<String>, LaunchState)> {
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    let owners = record.contents().unwrap().owners;
    owners
        .into_iter()
        .map(|owner| (owner.launch.native_id, owner.launch.state))
        .collect()
}

#[test]
fn a_launch_is_recorded_with_its_process_and_released_after_its_exit() {
    let home = tempfile::tempdir().unwrap();
    let (mut controller, result) =
        start(&owner(&home, "brain"), child_transport(false), SessionRole::Additional, resume("a"));
    result.unwrap();
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    let row = record.contents().unwrap().owners.remove(0).launch;
    assert_eq!((row.state, row.tab_title.as_str()), (LaunchState::Running, "Taxes"));
    assert_eq!(row.agent.unwrap().pid, controller.transport.child_pid().unwrap());
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn the_transport_gets_the_guard_of_this_launch() {
    let home = tempfile::tempdir().unwrap();
    let mut computer = owned::computer(home.path());
    computer.guard_program = Some("/somewhere/brain".into());
    let tui = owned::tui("brain", true, std::process::id());
    let mine = Ownership::register(computer, tui).unwrap();
    let transport = ChildTransport::default();
    let spec = Arc::clone(&transport.spec);
    let (mut controller, result) =
        start(&mine, Box::new(transport), SessionRole::Main, resume("a"));
    result.unwrap();
    let guard = spec.lock().unwrap().take().unwrap().guard.unwrap();
    assert_eq!(guard.program, std::path::Path::new("/somewhere/brain"));
    assert!(guard.lock.is_file(), "it exists before the agent does");
    controller.shutdown().unwrap();
    assert!(!guard.lock.exists());
}

#[test]
fn a_conversation_open_in_another_workspace_starts_nothing() {
    let home = tempfile::tempdir().unwrap();
    let (_first, result) =
        start(&owner(&home, "brain"), child_transport(false), SessionRole::Main, resume("a"));
    result.unwrap();
    let (second, result) =
        start(&owner(&home, "family"), child_transport(false), SessionRole::Main, resume("a"));
    assert_eq!(
        result.unwrap_err(),
        AgentError::ConversationOpen { workspace: "brain".to_owned(), title: "Taxes".to_owned() }
    );
    assert!(!second.transport.is_alive());
    assert!(second.active_bundle.is_none());
    assert_eq!(states(&home).len(), 1);
}

#[test]
fn a_failed_spawn_gives_the_claim_back() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (_controller, result) =
        start(&mine, child_transport(true), SessionRole::Additional, resume("a"));
    assert_eq!(result.unwrap_err(), AgentError::Transport("spawn failed".to_owned()));
    assert!(states(&home).is_empty());
}

#[test]
fn a_prepared_launch_that_never_starts_gives_the_claim_back() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let controller = controller.with_ownership(Some(owner(&home, "brain")));
    let launch = request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    assert_eq!(states(&home), [(Some("a".to_owned()), LaunchState::Claimed)]);
    drop(prepared);
    assert!(states(&home).is_empty());
}

#[test]
fn a_closed_main_is_reserved_and_reopens_in_the_same_tui() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (mut main, result) = start(&mine, child_transport(false), SessionRole::Main, resume("a"));
    result.unwrap();
    main.shutdown().unwrap();
    assert_eq!(states(&home), [(Some("a".to_owned()), LaunchState::Reserved)]);
    let (_main, result) = start(&mine, child_transport(false), SessionRole::Main, resume("a"));
    result.unwrap();
    assert_eq!(states(&home), [(Some("a".to_owned()), LaunchState::Running)]);
}

#[test]
fn an_agent_that_does_not_stop_keeps_its_claim() {
    let home = tempfile::tempdir().unwrap();
    let transport = Box::new(ShutdownOutcomeTransport {
        recording: Recording::default(),
        outcome: ShutdownOutcome::StillRunning,
    });
    let (mut controller, result) =
        start(&owner(&home, "brain"), transport, SessionRole::Additional, resume("a"));
    result.unwrap();
    controller.shutdown().unwrap_err();
    assert!(controller.has_pending_cleanup());
    assert_eq!(states(&home), [(Some("a".to_owned()), LaunchState::Stopping)]);
}

#[test]
fn a_launch_without_a_role_is_refused_when_ownership_is_on() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mut controller = controller.with_ownership(Some(owner(&home, "brain")));
    assert!(matches!(
        controller.launch(&request(workspace, actor, resume("a"))),
        Err(AgentError::OwnershipUnavailable(_))
    ));
    assert!(states(&home).is_empty());
}

#[test]
fn only_an_id_that_is_really_known_is_claimed_before_the_agent_starts() {
    let fresh = SessionPlan::fresh(AgentSession::new("new").unwrap());
    for (kind, accepts) in [(AgentKind::Claude, true), (AgentKind::Codex, false), (AgentKind::Pi, true)] {
        let id = |plan: &SessionPlan, receiver| {
            crate::agent::controller::ownership::known_native_id(kind, plan, receiver)
        };
        assert_eq!(id(&resume("old"), false).as_deref(), Some("old"));
        assert_eq!(id(&resume("old"), true).as_deref(), Some("old"));
        assert_eq!(id(&fresh, false).is_some(), accepts, "{}", kind.as_str());
        assert_eq!(id(&fresh, true), None);
    }
}
```

`ShutdownOutcomeTransport::spawn` starts nothing and reports no process ID, so its row stays `spawning` until the shutdown marks it `stopping`. That is what an agent without a known process looks like.

- [ ] **Step 2: See them fail.** Run `runtest --lib agent::controller::tests::ownership`. Expected: no `with_ownership`, `with_session_role`, `ConversationOpen` or `ownership` module.

- [ ] **Step 3: Add the errors, the role and the frontend fact.** In `src/agent/mod.rs`:

```rust
    /// Another TUI, or another tab, has this conversation open.
    ConversationOpen { workspace: String, title: String },
    /// An agent of an ended TUI may still be running this conversation.
    ConversationProtected { address: String, restart: bool },
    /// The ownership record could not be used.
    OwnershipUnavailable(String),
```

```rust
            Self::ConversationOpen { workspace, title } => write!(
                formatter,
                "This conversation is already open in {workspace}, tab {title}."
            ),
            Self::ConversationProtected { restart: true, .. } => formatter.write_str(
                "The TUI that had this conversation ended while starting it. Restart this computer to open it again.",
            ),
            Self::ConversationProtected { address, .. } => write!(
                formatter,
                "An earlier agent may still be running this conversation. Check it with: brain server release {address}"
            ),
            Self::OwnershipUnavailable(message) => formatter.write_str(message),
```

In `src/agent/frontend.rs` give `LaunchRequest` the field `session_role: Option<(SessionRole, String)>` (`None` in `new`), and:

```rust
    /// What the launch is for and how its tab is called, for the ownership record.
    #[must_use]
    pub fn with_session_role(mut self, role: SessionRole, title: impl Into<String>) -> Self {
        self.session_role = Some((role, title.into()));
        self
    }

    pub(crate) fn session_role(&self) -> Option<(SessionRole, &str)> {
        self.session_role.as_ref().map(|(role, title)| (*role, title.as_str()))
    }
```

In `src/agent/registry.rs` add `accepts_session_id: bool` to `FrontendRegistration` with a `const` getter: `true` for Claude and pi, `false` for Codex. Codex picks its own ID, and its start hook reports it.

- [ ] **Step 4: Write `src/agent/controller/ownership.rs`** and add `pub(crate) mod ownership;` to the controller:

```rust
//! The controller's side of the ownership record.

use crate::agent::{AgentError, AgentKind, LaunchRequest, SessionPlan, registration};
use crate::ownership::decision::Unproven;
use crate::ownership::handle::{ClaimRefusal, LaunchIdentity, Ownership};
use crate::ownership::lease::LaunchLease;
use crate::ownership::release::address;
use crate::ownership::schema::RecordError;

impl From<RecordError> for AgentError {
    fn from(error: RecordError) -> Self {
        crate::logging::log(format!("ownership record failed: {error:?}"));
        Self::OwnershipUnavailable(error.to_string())
    }
}

impl From<ClaimRefusal> for AgentError {
    fn from(refusal: ClaimRefusal) -> Self {
        match refusal {
            ClaimRefusal::Open { workspace, title } => Self::ConversationOpen { workspace, title },
            ClaimRefusal::Protected { owner, why } => Self::ConversationProtected {
                address: address(&owner),
                restart: why == Unproven::NoProcessRecorded,
            },
            ClaimRefusal::Record(error) => error.into(),
        }
    }
}

/// The session ID the agent will really use, when that is known before it
/// starts. A fresh receiver run has only a placeholder.
pub(super) fn known_native_id(kind: AgentKind, plan: &SessionPlan, receiver: bool) -> Option<String> {
    match plan {
        SessionPlan::Resume(session) => Some(session.as_str().to_owned()),
        SessionPlan::Fresh(session) if registration(kind).accepts_session_id() && !receiver => {
            Some(session.as_str().to_owned())
        }
        SessionPlan::Fresh(_) => None,
    }
}

/// Claim before the agent exists. `None` when this controller has no record.
pub(super) fn claim_launch(
    ownership: Option<&Ownership>,
    kind: AgentKind,
    request: &LaunchRequest,
    instance_id: Option<&str>,
    nonce: &str,
) -> Result<Option<LaunchLease>, AgentError> {
    let Some(ownership) = ownership else {
        return Ok(None);
    };
    let Some((role, title)) = request.session_role() else {
        return Err(AgentError::OwnershipUnavailable(
            "Brain could not record what this session is for.".to_owned(),
        ));
    };
    let receiver = request.actor().channel().as_str() != "interactive";
    let lease = ownership.claim(LaunchIdentity {
        nonce: nonce.to_owned(),
        instance_id: instance_id.map(str::to_owned),
        tab_title: title.to_owned(),
        role,
        frontend: kind,
        native_id: known_native_id(kind, request.session_plan(), receiver),
    })?;
    Ok(Some(lease))
}

/// No agent was started, so nothing has to be proven.
pub(super) fn give_back(lease: &mut Option<LaunchLease>) {
    if let Some(mut lease) = lease.take()
        && let Err(error) = lease.spawn_failed()
    {
        crate::logging::log(format!("ownership claim was not given back: {error:?}"));
    }
}

/// The agent exists, or may exist. From here only proof frees the conversation.
pub(super) fn keep_running(
    lease: Option<LaunchLease>,
    child_pid: Option<u32>,
) -> Option<LaunchLease> {
    if let (Some(lease), Some(pid)) = (lease.as_ref(), child_pid)
        && let Err(error) = lease.mark_running(pid)
    {
        crate::logging::log(format!("ownership record missed a started agent: {error:?}"));
    }
    lease
}
```

- [ ] **Step 5: Claim in `Preparation::begin`.** It takes `ownership: Option<&Ownership>` as a new argument, and `PreparedLaunch` gets `lease: Option<LaunchLease>`, whose own `Drop` gives an unused claim back. Right after `let generation = …`:

```rust
        let lease = match super::ownership::claim_launch(
            ownership,
            frontend.kind(),
            &prepared,
            instance_id.as_deref(),
            bundle.launch_nonce(),
        ) {
            Ok(lease) => lease,
            Err(error) => {
                let _ = frontend.rollback_launch(&prepared);
                let _ = bundle.cleanup_before_spawn();
                return Err(error);
            }
        };
```

- [ ] **Step 6: Record each step of `Preparation::spawn`.** It takes `active_lease: &mut Option<LaunchLease>`. Four additions, in order:

```rust
        // 1. After `bundle.mark_spawning()`, before `write_grant`: from the next
        // line on a process may exist, so this must be committed first. The agent
        // then starts below its guard (Task 3).
        if let Some(lease) = prepared.lease.as_mut() {
            match lease.mark_spawning() {
                Ok(guard) => prepared.spec.guard = guard,
                Err(error) => {
                    let _ = frontend.rollback_launch(&prepared.prepared_request);
                    if let Some(bundle) = prepared.bundle.take() {
                        let _ = bundle.cleanup_before_spawn();
                    }
                    return Err(error.into());
                }
            }
        }
```

```rust
        // 2. First line of the `write_grant` failure branch, of the
        // `transport.spawn` failure branch, and of the post-spawn recheck branch
        // whose `transport.shutdown()` succeeded.
        super::ownership::give_back(&mut prepared.lease);
```

```rust
        // 3. In the post-spawn recheck branch whose shutdown failed, next to
        // `*active_bundle = Some(bundle)`.
        *active_lease = super::ownership::keep_running(prepared.lease.take(), transport.child_pid());
```

```rust
        // 4. Next to the final `*active_bundle = prepared.bundle.take()`.
        *active_lease = super::ownership::keep_running(prepared.lease.take(), transport.child_pid());
```

A `PtyPane` whose `spawn` fails has already ended and reaped its own group, so branch 2 is safe there.

- [ ] **Step 7: Release in the controller.** `AgentController` gets `ownership: Option<Ownership>` and `active_lease: Option<LaunchLease>` (both `None` in `new`), and:

```rust
    /// Record this controller's launches in the machine's ownership record.
    #[must_use]
    pub fn with_ownership(mut self, ownership: Option<Ownership>) -> Self {
        self.ownership = ownership;
        self
    }
```

`prepare_launch` passes `self.ownership.as_ref()`, `spawn_prepared` passes `&mut self.active_lease`. The six direct calls in `src/agent/controller/preparation/tests.rs` pass `None` and `&mut None`. In `shutdown()`:

```rust
        // Before `self.transport.shutdown()`.
        if let Some(lease) = self.active_lease.as_ref()
            && let Err(error) = lease.mark_stopping()
        {
            crate::logging::log(format!("ownership record missed a stop: {error:?}"));
        }
```

```rust
        // After the bundle is confirmed and cleaned, before `self.shutdown = true`.
        if let Some(lease) = self.active_lease.as_mut() {
            match lease.confirm_exit() {
                // Nobody can use a damaged or lost record, so it holds no tab open.
                Ok(()) | Err(RecordError::Damaged(_) | RecordError::Lost) => self.active_lease = None,
                Err(error) => return Err(error.into()),
            }
        }
```

`has_pending_cleanup()` becomes also true when the agent stopped but its release is still owed, so the existing retry of retained controllers finishes it:

```rust
            || (self.active_lease.is_some() && self.active_bundle.is_none())
```

- [ ] **Step 8: See them pass.** Run the Step 2 command: 9 passed. Then `runtest --lib agent::` and `runtest --test agent_registry_boundary`: nothing else changed. If `controller/mod.rs` or `preparation.rs` grew past its budget, move the claim and release code to `controller/ownership.rs`, not the tests' expectations.

- [ ] **Step 9: Document.** Architecture: where the claim sits in a launch, and that the lease ends only with a confirmed exit. The process ID that Brain records is the guard's, which leads the agent's group. Adding a frontend: `accepts_session_id`, and that a new frontend must report its session ID through the start hook.

- [ ] **Step 10: Commit** with gate G. Version 0.124.9. Subject: `feat(agent): claim a conversation before its agent starts (v0.124.9)`.

### Task 7: The TUI registers itself and names its launches

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/tui/runtime/ownership.rs`, `src/tui/app_brain/tests/manual_session/ownership.rs`
- Modify: `src/tui/runtime/{mod,builder,shutdown}.rs`, `src/tui/app_state/construct.rs`, `src/tui/state/context.rs`, `src/tui/app_brain/launch.rs`, `src/tui/app_brain/receiver/launch/probing.rs`, `src/tui/app_brain/receiver/recovery_launch.rs`, `src/tui/app_brain/receiver/recovery_launch/probing.rs`, `src/tui/app_manual_session/{launch,lifecycle,retire}.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/tui/app_brain/tests/{fixtures,manual_session,skill_session,receiver_durable_launch}.rs`, `tests/tui_state_aggregates_architecture/support/constants.rs`, `docs/architecture.md`, `docs/features.md`

**Task 7 implementation checkpoint (December 29).** Stage 1 uses version
0.124.22, superseding the sample 0.124.10. TUI registration, context propagation,
all actual role/title/frontend launch paths, Main reservation/reopen, rename, and
fail-closed feedback are wired. Runtime registration is also retired on a later
startup failure. Existing Task 6 privacy and D64 semantics are preserved; receiver
regressions now use real app ownership instead of a synthetic preparation swap.
Claude and pi accept supplied fresh interactive IDs; Codex does not. Ordinary
receiver IDs remain unknown, while recovery claims its actual resumed ID. New
fixture suites live in focused ownership child modules. This is a test-only build
until Task 9; no hook, migration, protocol, or Task 8+ behavior is added here.

**Task 7 S1 correction (December 29, 0.124.23).** Renaming a pending Additional
keeps the preparation's exact machine claim unchanged until spawn is accepted.
The workspace and visible name still update immediately; successful spawn reloads
and synchronizes the latest saved title. The resumed-conversation cancellation
regression and the accepted-spawn title regression were independently observed RED
before their respective fixes. Claude, Codex, and pi share the accepted-spawn and
active-rename checks. No ownership CAS, original-file, or Task 6 cleanup rule changes.

**Task 7 whole-review corrections (December 29, 0.124.24).** T7-W1 registration
now validates existing rows and claim storage in the same immediate transaction
before insertion or server lease acquisition. T7-W2 validates claim storage for
every launch, including fresh Codex and all fresh receiver paths, then compares
the original conversation and published launch against exact claim evidence at
the final barrier. Schema-key checks preserve bounded indexed lookups. RED/GREEN
regressions cover malformed and missing storage, missing or redirected claims,
original-ID substitution, grant revocation, and retained exact cleanup custody.
No ownership schema, dependency, neutral-controller, or Task 6 cleanup contract
changes; this remains a test-only Task 7 build.

**Task 7 verification exception.** The unfiltered TUI gate reproduces the existing
`receiver_durable_attachment_prompt::localized_attachment_prompts_are_bounded_after_final_paths_for_every_frontend_and_history`
failure (Codex Fresh, shell command exceeds the 96 KiB argument safety limit).
The same exact test fails on accepted base
`7c1bdf8a6b67bbc63198b69e8aca680688261eb1` under isolated short temporary homes.
The Coordinator authorized excluding only that case from this task's TUI gate,
retaining both failures as private evidence and passing it to integration
reconciliation. Command sizing is unchanged. Version 0.124.22 is a pre-migration
staging patch; product activation's minor bump remains Task 9.

**Provides:** `AppContext::ownership() -> Option<Ownership>`, `runtime::ownership::{register, leave}`.

- [x] **Step 1: Write the failing tests.** In `src/tui/app_brain/tests/fixtures.rs` add `ownership: None` to the `AppInit`, and:

```rust
/// `test_app` that records its launches, as a real TUI does.
pub(super) fn test_app_with_ownership(
    temporary: &tempfile::TempDir,
    agent_kind: AgentKind,
) -> (App, crate::ownership::handle::Ownership) {
    let mut app = test_app(temporary, &Cli::parse_from(["tasks"]), agent_kind);
    let ownership = crate::ownership::test_support::ownership(
        &temporary.path().join("ownership-home"),
        "family",
        true,
        std::process::id(),
    );
    app.context = app.context.with_ownership_for_test(ownership.clone());
    (app, ownership)
}

pub(super) fn owned_launches(
    temporary: &tempfile::TempDir,
) -> Vec<crate::ownership::model::LaunchRow> {
    crate::ownership::schema::Record::open(
        &temporary.path().join("ownership-home"),
        crate::ownership::test_support::BOOT,
    )
    .and_then(|record| record.contents())
    .unwrap()
    .owners
    .into_iter()
    .map(|owner| owner.launch)
    .collect()
}
```

Create the directory `ownership-home` with mode `0700` before use. Then add `mod ownership;` to `src/tui/app_brain/tests/manual_session.rs` and create `src/tui/app_brain/tests/manual_session/ownership.rs`:

```rust
use super::*;
use crate::manual_session::MAIN_SESSION_TITLE;
use crate::ownership::model::{LaunchState, SessionRole};

fn rows(temporary: &tempfile::TempDir) -> Vec<(SessionRole, String, LaunchState)> {
    owned_launches(temporary)
        .into_iter()
        .map(|row| (row.role, row.tab_title, row.state))
        .collect()
}

#[test]
fn main_keeps_its_conversation_after_a_close_and_gives_it_back_at_the_end() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let main = |state| vec![(SessionRole::Main, MAIN_SESSION_TITLE.to_owned(), state)];
    // The recording transport has no process, so the row stays `spawning`.
    assert_eq!(rows(&temporary), main(LaunchState::Spawning));

    app.close_main_session();
    assert_eq!(rows(&temporary), main(LaunchState::Reserved));

    assert!(ownership.leave().unwrap().is_empty());
    assert!(rows(&temporary).is_empty());
}

#[test]
fn a_main_that_starts_over_gives_its_old_conversation_back() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let first = owned_launches(&temporary)[0].native_id.clone();
    app.close_main_session();
    // No transcript exists for the closed conversation, so Main starts fresh.
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let after = owned_launches(&temporary);
    assert_eq!(after.len(), 1);
    assert_ne!(after[0].native_id, first);
}

#[test]
fn a_renamed_tab_is_renamed_in_the_record() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Taxes"));
    let tab = active_additional(&app);
    assert_eq!(rows(&temporary)[0].1, "Taxes");
    // Codex picks its own ID, so none is known yet.
    assert_eq!(owned_launches(&temporary)[0].native_id, None);
    app.rename_manual_session(tab, &name("Accounts")).unwrap();
    assert_eq!(rows(&temporary)[0].1, "Accounts");
}

#[test]
fn a_conversation_open_elsewhere_is_named_in_the_message() {
    let error = anyhow::Error::from(crate::agent::AgentError::ConversationOpen {
        workspace: "brain".to_owned(),
        title: MAIN_SESSION_TITLE.to_owned(),
    });
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.report_manual_launch_error(&error);
    let shown = app.status.error().unwrap_or_default();
    assert!(shown.contains("already open in brain, tab Brain"), "{shown}");
}
```

`name` and `active_additional` are the helpers of `manual_session.rs`. Main's tab is titled with `MAIN_SESSION_TITLE`, which is "Brain". Add one skill row (`SessionRole::Skill`, the spec's title) to `src/tui/app_brain/tests/skill_session/`, and one email and one SMS row to `src/tui/app_brain/tests/receiver_durable_launch.rs`, each asserting role, frontend and `native_id: None`. In `src/tui/runtime/ownership.rs` add:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tui_is_listed_while_it_runs_and_gone_after_it_leaves() {
        let home = tempfile::tempdir().unwrap();
        let live = crate::startup_migration::live::LiveGuard::register_tui(
            home.path(),
            crate::workspace::WorkspaceId::new(),
            "brain",
        )
        .unwrap();
        let ownership = register_at(home.path(), "id-1", "brain", live.lock_name()).unwrap();
        let record = crate::ownership::schema::Record::open(
            home.path(),
            &crate::ownership::process::boot_id().unwrap(),
        )
        .unwrap();
        let tui = record.contents().unwrap().tuis.remove(0);
        assert_eq!((tui.workspace_name.as_str(), tui.process.pid), ("brain", std::process::id()));
        assert!(tui.process.started.is_some());
        assert_eq!(leave(&ownership), None);
        assert!(record.contents().unwrap().tuis.is_empty());
    }

    #[test]
    fn a_tui_does_not_open_without_this_boots_record() {
        let home = tempfile::tempdir().unwrap();
        drop(register_at(home.path(), "id-1", "brain", "one.lock").unwrap());
        std::fs::remove_dir_all(crate::ownership::schema::ownership_dir(home.path())).unwrap();
        let refused = register_at(home.path(), "id-2", "family", "two.lock").unwrap_err();
        assert!(refused.to_string().contains("until you restart this computer"), "{refused}");
        assert!(!crate::ownership::schema::ownership_dir(home.path()).exists());
    }
}
```

- [x] **Step 2: See them fail.** Run `runtest --lib tui::app_brain::tests::manual_session::ownership` and `runtest --lib tui::runtime::ownership`. Expected: no `ownership` field, accessor or module.

- [x] **Step 3: Register and leave.** `src/tui/runtime/ownership.rs`:

```rust
//! This TUI's entry in the machine's ownership record.

use std::path::Path;

use anyhow::{Context as _, Result};

use crate::ownership::decision::Observed;
use crate::ownership::handle::{Home, Ownership};
use crate::ownership::model::{AgentProcess, TuiId, TuiRow};
use crate::ownership::process::{ProcessProbe as _, SystemProbe};
use crate::startup_migration::live;

pub(super) fn register(
    workspace: &crate::workspace::WorkspaceContext,
    live: &live::LiveGuard,
) -> Result<Ownership> {
    let home = crate::startup_migration::home_dir()?;
    register_at(&home, &workspace.id().to_string(), workspace.name().as_str(), live.lock_name())
}

fn register_at(home: &Path, workspace_id: &str, name: &str, live_lock: &str) -> Result<Ownership> {
    let computer = Home::new(home.to_path_buf(), live::lock_held)
        .context("Brain could not tell when this computer started")?;
    let boot = computer.boot_id.clone();
    let pid = std::process::id();
    let started = match SystemProbe.started(pid) {
        Observed::Started(started) => Some(started),
        Observed::Missing | Observed::Unreadable => None,
    };
    let row = TuiRow {
        tui_id: TuiId::new(),
        workspace_id: workspace_id.to_owned(),
        workspace_name: name.to_owned(),
        brain_version: env!("CARGO_PKG_VERSION").to_owned(),
        process: AgentProcess { pid, started },
        live_lock: live_lock.to_owned(),
        started_at: chrono::Utc::now().timestamp(),
        superseded: false,
    };
    let ownership = Ownership::register(computer, row)?;
    if let Err(error) = crate::ownership::schema::remove_earlier_boots(home, &boot) {
        crate::logging::log(format!("ownership records of earlier boots stay: {error}"));
    }
    crate::logging::log(format!("tui ownership registered tui={}", ownership.tui_id().short()));
    Ok(ownership)
}

/// Leave the record. The text says what did not stop, for the exit message.
pub(super) fn leave(ownership: &Ownership) -> Option<String> {
    match ownership.leave() {
        Ok(left) if left.is_empty() => None,
        Ok(left) => Some(format!(
            "{} agent(s) did not stop. See: brain server status",
            left.len()
        )),
        Err(error) => {
            crate::logging::log(format!("ownership was not released: {error:?}"));
            Some(error.to_string())
        }
    }
}
```

- [x] **Step 4: Call them.**

  - `builder.rs`: after `register_live_tui_and_handoff_guard` and before `start_server_lease`, `let ownership = timed_stage("register_ownership", || self.register_ownership(&live))?;`, which records the new `AcquisitionStage::Ownership` between `WorkspaceSingleton` and `ServerLease`. Keep a clone for `AppInit { ownership: Some(ownership), .. }`. `TuiRuntime` gets `ownership: Option<Ownership>`; `for_test` takes it from `app.context.ownership()`.
  - `shutdown.rs`: a new `ShutdownStage::LeaveOwnership` directly after `ReleaseSessionLocks`. In `mod.rs` it runs `if let Some(text) = self.ownership.as_ref().and_then(ownership::leave) { settlement_errors.push(text) }`. Task 13 moves it into the final order. Update the order tests in `shutdown.rs`.
  - A lost or damaged record is an error of `register`, so the TUI does not open and prints that error's own text. It holds no session, so nothing else has to be undone.
  - `AppInit`, `AppContextInit` and `AppContext` get `ownership: Option<Ownership>`. `AppContext::ownership()` returns a clone, `replacing_config` keeps it, and `#[cfg(test)] with_ownership_for_test(&self, ownership) -> Self` replaces it. The architecture guard pins the fields of `AppContext`, so add `"ownership"` to `CONTEXT_FIELDS` in `tests/tui_state_aggregates_architecture/support/constants.rs`.
  - `controller_for_transport` and the controller in `recovery_launch.rs` end with `.with_ownership(self.context.ownership())`.

- [x] **Step 5: Name every launch.** Add one line to each of the five places that build a `LaunchRequest`:

| Place | Role and title |
| --- | --- |
| `app_manual_session/launch.rs`, `ManualLaunchTarget::Main` | `SessionRole::Main`, `MAIN_SESSION_TITLE` |
| `app_manual_session/launch.rs`, `ManualLaunchTarget::Additional { record, .. }` | `SessionRole::Additional`, the record's name |
| `app_skill_session/lifecycle.rs` | `SessionRole::Skill`, `spec.title.clone()` |
| `app_brain/receiver/launch/probing.rs` | `receiver_role(actor.channel())`, `"Email"` or `"SMS"` |
| `app_brain/receiver/recovery_launch/probing.rs` | the same |

`receiver_role` is one shared function in `src/tui/app_brain/receiver/launch/mod.rs`:

```rust
/// A receiver run always answers a message, so an interactive actor cannot occur.
pub(super) const fn receiver_role(channel: crate::actor::Channel) -> (SessionRole, &'static str) {
    match channel {
        crate::actor::Channel::Email => (SessionRole::Email, "Email"),
        crate::actor::Channel::Sms | crate::actor::Channel::Interactive => (SessionRole::Sms, "SMS"),
    }
}
```

- [x] **Step 6: Let go of Main's old conversation.** Add to `retire.rs`:

```rust
    /// Main no longer keeps a closed conversation, so nobody has to wait for it.
    pub(in crate::tui) fn release_reserved_main_claim(&self) {
        if let Some(ownership) = self.context.ownership()
            && let Err(error) = ownership.release_reserved_main()
        {
            crate::logging::log(format!("reserved Main stays claimed: {error:?}"));
        }
    }
```

Call it at the end of `finalize_main_retirement` when `main_history()` is not `Reserved(_)`, and in `finish_prepared_manual_launch` inside `if reserved_main.is_some() && resumed_session_id.is_none()`. In `rename_manual_session`, after the workspace database accepted the name, synchronize the machine title only when the tab has a spawned controller bundle, logging any failure. Pending preparations retain their exact claim snapshot; `finish_prepared_manual_launch` reloads the current saved name and synchronizes it after successful spawn.

If a reopened Main fails before its agent starts, its claim is given back while the workspace database still reserves it. The next reopen claims it again, or says where it is open.

- [x] **Step 7: Show the new errors.** In `report_manual_launch_error`:

```rust
            Some(
                error @ (crate::agent::AgentError::ConversationOpen { .. }
                | crate::agent::AgentError::ConversationProtected { .. }
                | crate::agent::AgentError::OwnershipUnavailable(_)),
            ) => error.to_string(),
```

- [x] **Step 8: See them pass.** Run the Step 2 commands, then `runtest --lib tui::` and `runtest --test tui_construction_boundary --test module_structure --test tui_state_aggregates_architecture`. Expected: all pass. Any test that builds an `App` without the fixture gets `ownership: None`.

- [x] **Step 9: Document.** Architecture: startup and shutdown order with the new stage. Features: a conversation that is open in another workspace is refused, with the message above, and a TUI does not open while the record of this boot is lost or damaged.

- [x] **Step 10: Commit** with gate G. Version 0.124.22. Subject: `feat(tui): record every TUI and launch (v0.124.22)`.

### Task 8: The hooks claim, bind and refuse

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Task 8 implementation checkpoint (December 29).** Stage 1 uses version
0.124.25, superseding the sample 0.124.11. The real schema lives in
`ownership/schema/record.rs`. Both hooks require grant 2, verify the original
record file around transactions, and carry versioned binding proof from the
claim transaction through pending recovery and final binding. The proof names
TUI, nonce, frontend, native ID, and revision; retries advance the revision even
for an already-held claim. Final binding and failed-attempt cleanup compare it.
Skill rotation invalidates the older receipt before releasing its claim, so
a crash cannot revive that released conversation after record loss.
Manual receipt-before-bind and skill bind-before-receipt crash paths have focused
regressions, alongside ordinary/recovery email/SMS parity. No migration,
compatibility epoch, protocol, or Task 10 reader is activated in this test build.

**Task 8 review repair (December 29, 0.124.26).** Stop reconciles committed
pending proof under the existing exact grant/workspace checks before ownership
protection, preserving the original revision after record loss. Pre-commit
pending bindings and unpublished skill bindings still refuse. Both hooks use
restricted exact receipt fallback for damaged claim keys/indexes; final binding
and failed-attempt cleanup also reject that damaged metadata. Focused real
SQLite/crash tests cover all frontends and ordinary/recovery email/SMS launches.

**Task 8 contention repair (December 29, 0.124.27).** A failed workspace
transaction start no longer skips Stop's missed-Start protection. Stop closes
the workspace connection, then independently claims a free ID or publishes a
conflict, without completion, pending reconciliation, or cleanup authority.
Successful completion retains the exact committed-pending reconciliation and
workspace-before-ownership order above. Real busy-writer tests cross both lock
modes, free/conflict outcomes, all frontends, and manual/ordinary/recovery
email/SMS launches.

**Task 8 whole-review repair (December 29, 0.124.28).** Each Start carries a
unique pending attempt across workspace commit, including same-ID retries;
publication and compensation require the original grant and exact pending
object. Newer bindings and receipts survive older work. Start removes only its
observed prior refusal under a filesystem-only refusal lock, shared with Stop.
Workspace open/setup failures take the same connection-closed protection path
as contention. Both hooks check the private immediate record parent at open
and every identity recheck. pi forwards successful empty-text settlement once
for ownership protection without an answer. Focused fixtures reproduce W1–W5
using real Python/TypeScript entry points, SQLite, and process interleavings.
The Task 5 binding revision and Task 8 S1/S2/Q1 contracts remain unchanged.

**Files:**
- Create: `tests/fixtures/ownership/test_hooks.py`, `tests/ownership_hooks.rs`, `tests/support/ownership_grant.rs`
- Modify: `scripts/agent_session_start_hook.py`, `scripts/agent_session_stop_hook.py`, `scripts/receiver_observation_bridge.py`, `scripts/pi_brain_extension.ts`, `src/agent/controller/bundle/grant.rs`, `src/agent/controller/preparation.rs`, `src/startup_migration/prompt_free/recognized_digests.rs`, `src/ownership/test_support.rs`, the test grants listed in Step 6, `docs/integrations.md`, `docs/data-model.md`, `docs/adding-an-agent-frontend.md`

**Provides:** launch grant 2 with `tui_id`, `ownership_db` and `ownership_id`; `binding-refused.json` in the launch's lifecycle directory: `{"launch_nonce", "session_id", "reason": "conflict" | "unavailable"}`.

The order inside the start hook is the point of this task:

1. Open the `state.db` transaction and check the grant, as today.
2. Claim the new session ID in the ownership record. Refused: write `binding-refused.json`, roll back, stop.
3. Update and commit `state.db`. If that fails, drop the claim from step 2.
4. Write the receipt, then record the new ID as current and let go of the previous one.

A crash after any step leaves an extra claim on the same launch and never a conversation without its claim.

**A hook uses no record but its own.** `ownership_id` in the grant names it. A hook checks the open file and the path against that identity before it claims and again after its commit. Without its record it answers `unavailable`, with one exception: the conversation this launch was already bound to, which `binding-receipt.json` in its private directory names together with its nonce. So a running agent continues after a loss, and no hook can claim anything new.

The hooks commit the ownership record with `execute("COMMIT")`, not `.commit()`. Three existing crash tests in `hook_integration` stop a hook at its first `.commit()`, and that must stay the one of `state.db`.

- [ ] **Step 1: Write the failing tests.** `plan_file tests/fixtures/ownership/test_hooks.py`:

**File `tests/fixtures/ownership/test_hooks.py`**

```python
"""The real agent hooks against a real ownership record and a real state.db shape."""

import fcntl
import json
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parents[3]
CREATE = re.search(r'const CREATE: &str = "(.*?)";', (REPO / "src/ownership/schema.rs").read_text(), re.S).group(1)
SHARED = (
  "_is_the_record", "_without_record", "_open_ownership", "_claim_native", "_bind_native", "_drop_new_claim",
  "_write_refusal",
)
FRONTENDS = ("claude", "codex", "pi")


class Launch:
  """One launch `n1` of TUI `t1`, and another TUI's launch `n2`."""

  def __init__(self, role="manual", frontend="claude"):
    self.dir = os.path.realpath(tempfile.mkdtemp())
    self.role, self.frontend = role, frontend
    self.lifecycle = os.path.join(self.dir, "bundle/lifecycle")
    os.makedirs(self.lifecycle, 0o700)
    self.lock = open(os.path.join(self.dir, "bundle/owner.lock"), "w")
    os.chmod(self.lock.name, 0o600)
    fcntl.flock(self.lock, fcntl.LOCK_EX)
    self.record_path = os.path.join(self.dir, "record.db")
    os.close(os.open(self.record_path, os.O_CREAT | os.O_WRONLY, 0o600))
    self.record = sqlite3.connect(self.record_path, isolation_level=None)
    self.record.executescript(CREATE)
    self.record.execute("INSERT INTO meta VALUES ('record-1')")
    for tui, nonce in (("t1", "n1"), ("t2", "n2")):
      self.record.execute("INSERT INTO tuis VALUES (?, 'w', 'brain', '0', 99, 'x', 'l', 1)", (tui,))
      self.record.execute(
        "INSERT INTO launches VALUES (?, ?, 'w', NULL, 'T', 'main', ?, NULL, 'running', NULL, NULL, 1, 1, 1)",
        (nonce, tui, frontend),
      )
    self.state_path = os.path.join(self.dir, "state.db")
    self.state = sqlite3.connect(self.state_path, isolation_level=None)
    self.state.executescript(
      """CREATE TABLE brain_sessions (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
           workspace_id, actor_id, channel, created_at, last_active_at, completion_status,
           PRIMARY KEY (agent_kind, agent_session_id, workspace_id, actor_id, channel));
         CREATE TABLE manual_sessions (manual_session_id, agent_kind, agent_session_id, workspace_id, actor_id, channel);
         CREATE TABLE receiver_session_registrations (workspace_id, agent_kind, actor_id, channel, brain_instance_id);"""
    )
    owner = os.fstat(self.lock.fileno())
    self.grant = {
      "schema_version": 2, "launch_nonce": "n1", "generation": 1, "role": role, "workspace_id": "w", "actor_id": "a",
      "channel": "interactive", "frontend": frontend, "owner_lock_id": f"{owner.st_dev}:{owner.st_ino}",
      "tui_id": "t1", "ownership_db": self.record_path,
      "ownership_id": f"record-1:{os.stat(self.record_path).st_ino}",
    }
    if role == "manual":
      self.lock_session("old", "i1", 77)
      self.state.execute("INSERT INTO manual_sessions VALUES ('i1', ?, 'old', 'w', 'a', 'interactive')", (frontend,))
      self.grant.update(instance_id="i1", pid=77, expected_native_id="old", response_id="r1")
    self.write_grant()

  def close(self):
    self.record.close()
    self.state.close()
    self.lock.close()
    shutil.rmtree(self.dir)

  def lock_session(self, session, instance, pid):
    self.state.execute(
      "INSERT INTO brain_sessions VALUES (?, ?, ?, ?, 'startup', 'w', 'a', 'interactive', 1, 1, 'active')",
      (self.frontend, session, instance, pid),
    )

  def write_grant(self, **changes):
    self.grant.update(changes)
    path = os.path.join(self.lifecycle, "grant.json")
    pathlib.Path(path).write_text(json.dumps(self.grant))
    os.chmod(path, 0o600)

  def _run(self, hook, session, **payload):
    environment = {
      "PATH": os.environ["PATH"], "HOME": self.dir, "BRAIN_WORKSPACE_ID": "w", "BRAIN_WORKSPACE": "brain",
      "BRAIN_ROOT": self.dir, "BRAIN_ACTOR_ID": "a", "BRAIN_CHANNEL": "interactive",
      "BRAIN_AGENT_KIND": self.frontend, "BRAIN_LIFECYCLE_DIR": self.lifecycle, "BRAIN_LAUNCH_NONCE": "n1",
    }
    if self.role == "manual":
      environment.update(
        BRAIN_STATE_DB=self.state_path, BRAIN_INSTANCE_ID="i1", BRAIN_PID="77", BRAIN_RESPONSE_ID="r1",
        BRAIN_RESPONSE_DIR=os.path.join(self.dir, "responses"),
      )
    key = "thread_id" if self.frontend == "codex" else "session_id"
    done = subprocess.run(
      [sys.executable, "-B", str(REPO / "scripts" / hook)],
      input=json.dumps({key: session, **payload}), text=True, env=environment, capture_output=True, timeout=60,
    )
    if done.returncode or done.stderr:
      raise AssertionError(f"{hook}: {done.returncode} {done.stderr}")

  def start(self, session):
    self._run("agent_session_start_hook.py", session, source="startup")

  def stop(self, session):
    self._run("agent_session_stop_hook.py", session, last_assistant_message="hi", turn_id="t")

  def other_owns(self, session):
    self.record.execute("INSERT INTO claims VALUES (?, ?, 'n2', 1)", (self.frontend, session))

  @property
  def claims(self):
    return sorted(row[0] for row in self.record.execute("SELECT native_id FROM claims WHERE launch_nonce = 'n1'"))

  @property
  def current(self):
    return self.record.execute("SELECT native_id FROM launches WHERE launch_nonce = 'n1'").fetchone()[0]

  @property
  def saved(self):
    """What the workspace database says about this tab."""
    locked = self.state.execute("SELECT agent_session_id FROM brain_sessions WHERE locked_pid = 77").fetchall()
    return self.state.execute("SELECT agent_session_id FROM manual_sessions").fetchone()[0], sorted(r[0] for r in locked)

  @property
  def refusal(self):
    path = pathlib.Path(self.lifecycle, "binding-refused.json")
    return json.loads(path.read_text()) if path.exists() else None

  @property
  def ready(self):
    return os.path.exists(os.path.join(self.lifecycle, "ready"))

  @property
  def answered(self):
    return os.path.exists(os.path.join(self.dir, "responses/r1.json"))


class Hooks(unittest.TestCase):
  def launch(self, **options):
    launch = Launch(**options)
    self.addCleanup(launch.close)
    return launch

  def each(self, **options):
    for frontend in FRONTENDS:
      with self.subTest(frontend=frontend):
        yield self.launch(frontend=frontend, **options)

  def test_a_new_conversation_moves_the_claim_and_the_saved_tab(self):
    for launch in self.each():
      launch.start("old")
      self.assertEqual((launch.claims, launch.current, launch.saved), (["old"], "old", ("old", ["old"])))
      launch.start("new")
      self.assertEqual((launch.claims, launch.current, launch.saved), (["new"], "new", ("new", ["new"])))
      launch.stop("new")
      self.assertTrue(launch.answered)

  def test_a_refused_switch_changes_nothing_and_publishes_nothing(self):
    for launch in self.each():
      launch.start("old")
      launch.other_owns("taken")
      launch.start("taken")
      self.assertEqual(launch.refusal, {"launch_nonce": "n1", "session_id": "taken", "reason": "conflict"})
      self.assertEqual((launch.claims, launch.current, launch.saved), (["old"], "old", ("old", ["old"])))
      launch.stop("taken")
      self.assertFalse(launch.answered)

  def test_a_later_allowed_switch_takes_the_refusal_back(self):
    launch = self.launch()
    launch.start("old")
    launch.other_owns("taken")
    launch.start("taken")
    launch.start("free")
    self.assertIsNone(launch.refusal)
    self.assertEqual(launch.claims, ["free"])

  def test_a_turn_without_a_start_event_is_held_but_not_saved(self):
    for launch in self.each():
      launch.start("old")
      launch.stop("lost")
      self.assertEqual((launch.claims, launch.saved), (["lost", "old"], ("old", ["old"])))
      self.assertFalse(launch.answered)
      self.assertIsNone(launch.refusal)

  def test_a_skill_session_claims_before_it_counts_as_ready(self):
    for launch in self.each(role="skill"):
      launch.start("s1")
      self.assertEqual((launch.claims, launch.ready), (["s1"], True))
      launch.start("s2")
      self.assertEqual(launch.claims, ["s2"])
      launch.stop("s3")
      self.assertEqual(launch.claims, ["s2", "s3"])

  def test_a_refused_skill_session_is_never_ready(self):
    for launch in self.each(role="skill"):
      launch.other_owns("s1")
      launch.start("s1")
      self.assertEqual((launch.refusal["reason"], launch.ready), ("conflict", False))

  def lose(self, launch, how):
    path = launch.record_path
    if how == "deleted":
      os.unlink(path)
    elif how == "copied":
      # Valid, and the same rows. Only its file number tells.
      shutil.copy2(path, path + ".copy")
      os.replace(path + ".copy", path)
    elif how == "another":
      launch.record.execute("UPDATE meta SET record_id = 'record-2'")

  def test_a_lost_record_refuses_a_switch_and_lets_the_running_conversation_go_on(self):
    for how in ("deleted", "copied", "another"):
      for role in ("manual", "skill"):
        with self.subTest(how=how, role=role):
          launch = self.launch(role=role)
          launch.start("old")
          self.lose(launch, how)
          before = os.path.exists(launch.record_path) and pathlib.Path(launch.record_path).read_bytes()
          launch.start("old")
          launch.stop("old")
          self.assertIsNone(launch.refusal)
          self.assertEqual(launch.answered, role == "manual")
          launch.start("new")
          self.assertEqual(launch.refusal["reason"], "unavailable")
          self.assertEqual(launch.saved if role == "manual" else None, ("old", ["old"]) if role == "manual" else None)
          launch.stop("new")
          self.assertEqual(launch.refusal["session_id"], "new")
          after = os.path.exists(launch.record_path) and pathlib.Path(launch.record_path).read_bytes()
          self.assertEqual(after, before)

  def test_a_record_that_was_never_there_starts_nothing(self):
    launch = self.launch(role="skill")
    os.unlink(launch.record_path)
    launch.start("s1")
    self.assertEqual((launch.refusal["reason"], launch.ready), ("unavailable", False))

  def test_a_conversation_from_before_a_loss_belongs_to_its_own_launch_only(self):
    launch = self.launch()
    launch.start("old")
    os.unlink(launch.record_path)
    receipt = pathlib.Path(launch.lifecycle, "binding-receipt.json")
    receipt.write_text(json.dumps({"session_id": "old", "launch_nonce": "n2"}))
    launch.stop("old")
    self.assertEqual((launch.refusal["reason"], launch.answered), ("unavailable", False))

  def test_events_of_a_stopping_or_older_launch_change_nothing(self):
    launch = self.launch()
    launch.start("old")
    launch.record.execute("UPDATE launches SET state = 'stopping' WHERE launch_nonce = 'n1'")
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved), (["old"], ("old", ["old"])))
    launch = self.launch()
    launch.start("old")
    launch.write_grant(launch_nonce="later")
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved, launch.refusal), (["old"], ("old", ["old"]), None))

  def test_a_claim_is_dropped_when_the_workspace_database_refuses(self):
    launch = self.launch()
    launch.start("old")
    launch.lock_session("busy", "i2", 88)
    launch.start("busy")
    self.assertEqual((launch.claims, launch.refusal["reason"]), (["old"], "conflict"))

  def test_a_claim_is_dropped_when_the_receipt_cannot_be_written(self):
    launch = self.launch()
    launch.start("old")
    os.mkdir(os.path.join(launch.lifecycle, "binding-receipt.pending.json"))
    launch.start("new")
    self.assertEqual((launch.claims, launch.saved), (["old"], ("old", ["old"])))

  def test_both_hooks_carry_the_same_ownership_code(self):
    def functions(name):
      source = (REPO / "scripts" / name).read_text()
      return [re.search(rf"^def {shared}\(.*?(?=^\S)", source, re.S | re.M).group(0).rstrip() for shared in SHARED]

    self.assertEqual(functions("agent_session_start_hook.py"), functions("agent_session_stop_hook.py"))


if __name__ == "__main__":
  unittest.main()
```

Create `tests/ownership_hooks.rs`:

```rust
//! Runs the real agent hooks against a real ownership record.

#[test]
fn the_agent_hooks_claim_bind_and_refuse() {
    let output = std::process::Command::new("python3")
        .args(["-B", "-m", "unittest", "discover", "-s", "tests/fixtures/ownership"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the hook tests");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
```

- [ ] **Step 2: See them fail.** Run `runtest --test ownership_hooks`. Expected: `Ran 13 tests`, then `FAILED`. The old hooks accept only grant 1 and claim nothing.

- [ ] **Step 3: Change the hooks.** Write the patch and apply it:

```sh
plan_file hooks-m3.diff "$evidence/hooks-m3.diff"
git apply --check "$evidence/hooks-m3.diff" && git apply "$evidence/hooks-m3.diff"
```

**File `hooks-m3.diff`**

```diff
diff --git a/scripts/agent_session_start_hook.py b/scripts/agent_session_start_hook.py
index 711dc57..9853782 100644
--- a/scripts/agent_session_start_hook.py
+++ b/scripts/agent_session_start_hook.py
@@ -13,6 +13,7 @@ import sqlite3
 import stat
 import sys
 import time
+import urllib.parse
 
 
 
@@ -121,7 +122,7 @@ def _load_verified_grant(launch: dict[str, str | None], instance: str | None, pi
   except OSError:
     return False, None
   g = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
-  if not g or g.get("schema_version") != 1 or g.get("launch_nonce") != nonce:
+  if not g or g.get("schema_version") != 2 or g.get("launch_nonce") != nonce:
     return False, None
   gen, role, ch = g.get("generation"), g.get("role"), launch.get("BRAIN_CHANNEL")
   if not isinstance(gen, int) or isinstance(gen, bool) or gen < 1 or role not in ("manual", "skill", "receiver"):
@@ -221,6 +222,136 @@ def _write_ready_marker(kind: str) -> bool:
   return False
 
 
+def _is_the_record(grant: dict, conn: sqlite3.Connection) -> bool:
+  """Whether conn and the path still name the record this launch was started with."""
+  try:
+    record_id = conn.execute("SELECT record_id FROM meta").fetchone()[0]
+    return grant.get("ownership_id") == f"{record_id}:{os.lstat(grant['ownership_db']).st_ino}"
+  except (OSError, TypeError, sqlite3.Error):
+    return False
+
+
+def _without_record(grant: dict, session_id: str) -> str:
+  """The record is lost or cannot be used, so nobody can claim anything new.
+
+  The conversation this launch already runs is still its own.
+  """
+  receipt = _read_private_json(os.path.join(os.environ.get("BRAIN_LIFECYCLE_DIR", ""), "binding-receipt.json"), 8192)
+  bound = {"session_id": session_id, "launch_nonce": grant["launch_nonce"]}
+  return "held" if receipt == bound else "unavailable"
+
+
+def _open_ownership(grant: dict) -> sqlite3.Connection | None:
+  path = grant.get("ownership_db")
+  if not isinstance(path, str) or not os.path.isabs(path):
+    return None
+  try:
+    if not _private_reg_ok(os.lstat(path)):
+      return None
+    conn = sqlite3.connect(f"file:{urllib.parse.quote(path)}?mode=rw", uri=True, timeout=5, isolation_level=None)
+  except (OSError, sqlite3.Error):
+    return None
+  try:
+    conn.execute("PRAGMA synchronous = OFF")
+    conn.execute("PRAGMA foreign_keys = ON")
+    if conn.execute("PRAGMA user_version").fetchone()[0] == 1 and _is_the_record(grant, conn):
+      return conn
+  except sqlite3.Error:
+    pass
+  conn.close()
+  return None
+
+
+def _claim_native(grant: dict, session_id: str) -> str:
+  """Claim session_id for this launch: "new", "held", "conflict" or "unavailable"."""
+  conn = _open_ownership(grant)
+  if conn is None:
+    return _without_record(grant, session_id)
+  frontend, nonce = grant["frontend"], grant["launch_nonce"]
+  try:
+    conn.execute("BEGIN IMMEDIATE")
+    launch = conn.execute(
+      "SELECT state FROM launches WHERE launch_nonce = ? AND tui_id = ? AND frontend = ?",
+      (nonce, grant.get("tui_id"), frontend),
+    ).fetchone()
+    if launch is None or launch[0] not in ("spawning", "running"):
+      conn.execute("ROLLBACK")
+      return "unavailable"
+    added = conn.execute(
+      "INSERT INTO claims (frontend, native_id, launch_nonce, claimed_at) VALUES (?, ?, ?, ?) "
+      "ON CONFLICT DO NOTHING",
+      (frontend, session_id, nonce, int(time.time())),
+    ).rowcount == 1
+    owner = conn.execute(
+      "SELECT launch_nonce FROM claims WHERE frontend = ? AND native_id = ?", (frontend, session_id)
+    ).fetchone()
+    conn.execute("COMMIT")
+    if not _is_the_record(grant, conn):
+      return _without_record(grant, session_id)
+    if owner is None or owner[0] != nonce:
+      return "conflict"
+    return "new" if added else "held"
+  except sqlite3.Error:
+    return _without_record(grant, session_id)
+  finally:
+    conn.close()
+
+
+def _bind_native(grant: dict, session_id: str, previous: str | None) -> None:
+  """After state.db committed: record session_id as current and free the previous one."""
+  conn = _open_ownership(grant)
+  if conn is None:
+    return
+  frontend, nonce = grant["frontend"], grant["launch_nonce"]
+  try:
+    conn.execute("BEGIN IMMEDIATE")
+    held = conn.execute(
+      "SELECT 1 FROM claims WHERE frontend = ? AND native_id = ? AND launch_nonce = ?",
+      (frontend, session_id, nonce),
+    ).fetchone()
+    if held:
+      # Its own earlier value covers a start whose hook died before this step.
+      conn.execute(
+        "DELETE FROM claims WHERE launch_nonce = ?1 AND native_id != ?2 AND native_id IN "
+        "(?3, (SELECT native_id FROM launches WHERE launch_nonce = ?1))",
+        (nonce, session_id, previous),
+      )
+      conn.execute(
+        "UPDATE launches SET native_id = ?, revision = revision + 1, updated_at = ? WHERE launch_nonce = ?",
+        (session_id, int(time.time()), nonce),
+      )
+    conn.execute("COMMIT")
+  except sqlite3.Error:
+    pass
+  finally:
+    conn.close()
+
+
+def _drop_new_claim(grant: dict, session_id: str) -> None:
+  """Undo _claim_native() == "new" when state.db did not commit."""
+  conn = _open_ownership(grant)
+  if conn is None:
+    return
+  try:
+    conn.execute(
+      "DELETE FROM claims WHERE frontend = ? AND native_id = ? AND launch_nonce = ?",
+      (grant["frontend"], session_id, grant["launch_nonce"]),
+    )
+  except sqlite3.Error:
+    pass
+  finally:
+    conn.close()
+
+
+def _write_refusal(lifecycle_dir: str, nonce: str, session_id: str, reason: str) -> None:
+  """Tell the TUI that this launch may not have session_id. The TUI checks it itself."""
+  _atomic_write_private_json(
+    lifecycle_dir,
+    "binding-refused.json",
+    {"launch_nonce": nonce, "session_id": session_id, "reason": reason},
+  )
+
+
 def _has_manual_sessions_table(conn: sqlite3.Connection) -> bool:
   return conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='manual_sessions'").fetchone() is not None
 
@@ -334,12 +465,21 @@ def main() -> None:
         _hook_log("session-start", "grant-lock-invalid")
         return
       fcntl.flock(lock_fd, fcntl.LOCK_EX)
-      ok, _ = _load_verified_grant(launch, None, pid, expect_skill=True)
-      if ok:
-        if _write_ready_marker(launch["BRAIN_AGENT_KIND"]):
-          _hook_log("session-start", "skill-ready")
-      else:
+      ok, grant = _load_verified_grant(launch, None, pid, expect_skill=True)
+      if not ok or not isinstance(grant, dict):
         _hook_log("session-start", "grant-revoked")
+        return
+      claim = _claim_native(grant, session_id)
+      if claim not in ("new", "held"):
+        _hook_log("session-start", f"ownership-{claim}")
+        _write_refusal(lifecycle_dir, grant["launch_nonce"], session_id, claim)
+      elif _write_ready_marker(launch["BRAIN_AGENT_KIND"]):
+        _bind_native(grant, session_id, None)
+        _atomic_write_private_json(
+          lifecycle_dir, "binding-receipt.json", {"session_id": session_id, "launch_nonce": grant["launch_nonce"]}
+        )
+        _unlink_quiet(os.path.join(lifecycle_dir, "binding-refused.json"))
+        _hook_log("session-start", "skill-ready")
     finally:
       try:
         fcntl.flock(lock_fd, fcntl.LOCK_UN)
@@ -352,6 +492,8 @@ def main() -> None:
   lifecycle_dir = os.environ.get("BRAIN_LIFECYCLE_DIR") or ""
   pending_path = os.path.join(lifecycle_dir, "binding-receipt.pending.json") if lifecycle_dir else ""
   wrote_pending = False
+  claim: str | None = None
+  db_committed = False
 
   try:
     conn = sqlite3.connect(db_path, timeout=5, isolation_level=None)
@@ -449,6 +591,14 @@ def main() -> None:
       else:
         prior_owned_session = session_id if exact else lineage[0]
 
+    # The machine-wide owner comes first. Lock order: state.db, then ownership.
+    claim = _claim_native(grant, session_id)
+    if claim not in ("new", "held"):
+      _hook_log("session-start", f"ownership-{claim}")
+      _write_refusal(lifecycle_dir, nonce, session_id, claim)
+      conn.rollback()
+      return
+
     # Reject any occupied target row (including same-instance / different-PID).
     target_existed = False
     target_prior_row = None
@@ -462,6 +612,7 @@ def main() -> None:
       if target is not None:
         if target[1] is not None:
           _hook_log("session-start", "target-conflict")
+          _write_refusal(lifecycle_dir, nonce, session_id, "conflict")
           conn.rollback()
           return
         target_existed, target_prior_row = True, target
@@ -517,6 +668,7 @@ def main() -> None:
         (instance, *scope, prior_owned_session, pid),
       )
     conn.commit()
+    db_committed = True
   except Exception as error:
     _hook_log("session-start", f"error-{type(error).__name__}")
     if wrote_pending:
@@ -528,6 +680,9 @@ def main() -> None:
       pass
     conn.close()
     return
+  finally:
+    if claim == "new" and not db_committed:
+      _drop_new_claim(grant, session_id)
 
   # Transaction 2: Renew BEGIN IMMEDIATE + grant + DB authority before publishing.
   try:
@@ -593,10 +748,14 @@ def main() -> None:
               rolled_back = True
         if not rolled_back:
           conn.rollback()
+        elif claim == "new":
+          _drop_new_claim(grant, session_id)
         _hook_log("session-start", "receipt-write-error")
         return
       if wrote_pending:
         _unlink_quiet(pending_path)
+      _bind_native(grant, session_id, prior_owned_session)
+      _unlink_quiet(os.path.join(lifecycle_dir, "binding-refused.json"))
     if not _write_ready_marker(launch["BRAIN_AGENT_KIND"]):
       conn.commit()
       return
diff --git a/scripts/agent_session_stop_hook.py b/scripts/agent_session_stop_hook.py
index cd21529..069964e 100644
--- a/scripts/agent_session_stop_hook.py
+++ b/scripts/agent_session_stop_hook.py
@@ -10,6 +10,8 @@ import stat
 import subprocess
 import sys
 import tempfile
+import time
+import urllib.parse
 
 
 
@@ -281,6 +283,236 @@ def _read_private_json(path: str, max_bytes: int) -> dict | None:
   return parsed if isinstance(parsed, dict) else None
 
 
+def _private_reg_ok(st: os.stat_result) -> bool:
+  return (
+    stat.S_ISREG(st.st_mode)
+    and st.st_nlink == 1
+    and st.st_uid == os.getuid()
+    and (stat.S_IMODE(st.st_mode) & 0o777) == 0o600
+  )
+
+
+def _preflight_private_file_target(path: str) -> bool:
+  try:
+    return _private_reg_ok(os.lstat(path))
+  except FileNotFoundError:
+    return True
+  except OSError:
+    return False
+
+
+def _unlink_quiet(path: str) -> None:
+  try:
+    os.unlink(path)
+  except OSError:
+    pass
+
+
+def _sync_dir_best_effort(directory: str) -> None:
+  try:
+    fd = os.open(directory, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
+  except OSError:
+    return
+  try:
+    os.fsync(fd)
+  except OSError:
+    pass
+  finally:
+    os.close(fd)
+
+
+def _atomic_write_private_bytes(lifecycle_dir: str, filename: str, body: bytes) -> bool:
+  if not lifecycle_dir or not os.path.isabs(lifecycle_dir):
+    return False
+  target = os.path.join(lifecycle_dir, filename)
+  if not _preflight_private_file_target(target):
+    return False
+  tmp = os.path.join(lifecycle_dir, f".{filename}.{os.getpid()}.{os.urandom(6).hex()}.tmp")
+  created = False
+  try:
+    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
+    created = True
+    with os.fdopen(fd, "wb") as handle:
+      handle.write(body)
+      handle.flush()
+      os.fsync(handle.fileno())
+    os.replace(tmp, target)
+    _sync_dir_best_effort(lifecycle_dir)
+    return True
+  except OSError:
+    if created:
+      _unlink_quiet(tmp)
+    return False
+
+
+def _atomic_write_private_json(lifecycle_dir: str, filename: str, payload: dict[str, object]) -> bool:
+  return _atomic_write_private_bytes(lifecycle_dir, filename, json.dumps(payload).encode("utf-8"))
+
+
+def _is_the_record(grant: dict, conn: sqlite3.Connection) -> bool:
+  """Whether conn and the path still name the record this launch was started with."""
+  try:
+    record_id = conn.execute("SELECT record_id FROM meta").fetchone()[0]
+    return grant.get("ownership_id") == f"{record_id}:{os.lstat(grant['ownership_db']).st_ino}"
+  except (OSError, TypeError, sqlite3.Error):
+    return False
+
+
+def _without_record(grant: dict, session_id: str) -> str:
+  """The record is lost or cannot be used, so nobody can claim anything new.
+
+  The conversation this launch already runs is still its own.
+  """
+  receipt = _read_private_json(os.path.join(os.environ.get("BRAIN_LIFECYCLE_DIR", ""), "binding-receipt.json"), 8192)
+  bound = {"session_id": session_id, "launch_nonce": grant["launch_nonce"]}
+  return "held" if receipt == bound else "unavailable"
+
+
+def _open_ownership(grant: dict) -> sqlite3.Connection | None:
+  path = grant.get("ownership_db")
+  if not isinstance(path, str) or not os.path.isabs(path):
+    return None
+  try:
+    if not _private_reg_ok(os.lstat(path)):
+      return None
+    conn = sqlite3.connect(f"file:{urllib.parse.quote(path)}?mode=rw", uri=True, timeout=5, isolation_level=None)
+  except (OSError, sqlite3.Error):
+    return None
+  try:
+    conn.execute("PRAGMA synchronous = OFF")
+    conn.execute("PRAGMA foreign_keys = ON")
+    if conn.execute("PRAGMA user_version").fetchone()[0] == 1 and _is_the_record(grant, conn):
+      return conn
+  except sqlite3.Error:
+    pass
+  conn.close()
+  return None
+
+
+def _claim_native(grant: dict, session_id: str) -> str:
+  """Claim session_id for this launch: "new", "held", "conflict" or "unavailable"."""
+  conn = _open_ownership(grant)
+  if conn is None:
+    return _without_record(grant, session_id)
+  frontend, nonce = grant["frontend"], grant["launch_nonce"]
+  try:
+    conn.execute("BEGIN IMMEDIATE")
+    launch = conn.execute(
+      "SELECT state FROM launches WHERE launch_nonce = ? AND tui_id = ? AND frontend = ?",
+      (nonce, grant.get("tui_id"), frontend),
+    ).fetchone()
+    if launch is None or launch[0] not in ("spawning", "running"):
+      conn.execute("ROLLBACK")
+      return "unavailable"
+    added = conn.execute(
+      "INSERT INTO claims (frontend, native_id, launch_nonce, claimed_at) VALUES (?, ?, ?, ?) "
+      "ON CONFLICT DO NOTHING",
+      (frontend, session_id, nonce, int(time.time())),
+    ).rowcount == 1
+    owner = conn.execute(
+      "SELECT launch_nonce FROM claims WHERE frontend = ? AND native_id = ?", (frontend, session_id)
+    ).fetchone()
+    conn.execute("COMMIT")
+    if not _is_the_record(grant, conn):
+      return _without_record(grant, session_id)
+    if owner is None or owner[0] != nonce:
+      return "conflict"
+    return "new" if added else "held"
+  except sqlite3.Error:
+    return _without_record(grant, session_id)
+  finally:
+    conn.close()
+
+
+def _bind_native(grant: dict, session_id: str, previous: str | None) -> None:
+  """After state.db committed: record session_id as current and free the previous one."""
+  conn = _open_ownership(grant)
+  if conn is None:
+    return
+  frontend, nonce = grant["frontend"], grant["launch_nonce"]
+  try:
+    conn.execute("BEGIN IMMEDIATE")
+    held = conn.execute(
+      "SELECT 1 FROM claims WHERE frontend = ? AND native_id = ? AND launch_nonce = ?",
+      (frontend, session_id, nonce),
+    ).fetchone()
+    if held:
+      # Its own earlier value covers a start whose hook died before this step.
+      conn.execute(
+        "DELETE FROM claims WHERE launch_nonce = ?1 AND native_id != ?2 AND native_id IN "
+        "(?3, (SELECT native_id FROM launches WHERE launch_nonce = ?1))",
+        (nonce, session_id, previous),
+      )
+      conn.execute(
+        "UPDATE launches SET native_id = ?, revision = revision + 1, updated_at = ? WHERE launch_nonce = ?",
+        (session_id, int(time.time()), nonce),
+      )
+    conn.execute("COMMIT")
+  except sqlite3.Error:
+    pass
+  finally:
+    conn.close()
+
+
+def _drop_new_claim(grant: dict, session_id: str) -> None:
+  """Undo _claim_native() == "new" when state.db did not commit."""
+  conn = _open_ownership(grant)
+  if conn is None:
+    return
+  try:
+    conn.execute(
+      "DELETE FROM claims WHERE frontend = ? AND native_id = ? AND launch_nonce = ?",
+      (grant["frontend"], session_id, grant["launch_nonce"]),
+    )
+  except sqlite3.Error:
+    pass
+  finally:
+    conn.close()
+
+
+def _write_refusal(lifecycle_dir: str, nonce: str, session_id: str, reason: str) -> None:
+  """Tell the TUI that this launch may not have session_id. The TUI checks it itself."""
+  _atomic_write_private_json(
+    lifecycle_dir,
+    "binding-refused.json",
+    {"launch_nonce": nonce, "session_id": session_id, "reason": reason},
+  )
+
+
+def _protect_turn(session_id: str) -> bool:
+  """Hold the conversation of a finished turn, in case its start event never came.
+
+  It never changes which conversation the tab is saved under: the turn may
+  belong to another agent that runs inside this one.
+  """
+  lifecycle_dir, nonce = os.environ.get("BRAIN_LIFECYCLE_DIR"), os.environ.get("BRAIN_LAUNCH_NONCE")
+  if not lifecycle_dir or not nonce or not os.path.isabs(lifecycle_dir):
+    return False
+  grant = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
+  if not grant or grant.get("schema_version") != 2 or grant.get("launch_nonce") != nonce:
+    return False
+  if not _verify_owner_lock(lifecycle_dir, grant.get("owner_lock_id")):
+    return False
+  claim = _claim_native(grant, session_id)
+  if claim in ("new", "held"):
+    return True
+  _write_refusal(lifecycle_dir, nonce, session_id, claim)
+  return False
+
+
+def _protect_skill_turn() -> None:
+  """A skill session publishes no answer, so its launch has no state.db scope."""
+  try:
+    payload = json.load(sys.stdin)
+  except ValueError:
+    return
+  if not isinstance(payload, dict) or payload.get("parent_session_id") or payload.get("parentID") or payload.get("parent_id"):
+    return
+  session_id = payload.get("session_id") or payload.get("thread_id")
+  if isinstance(session_id, str) and session_id and not _protect_turn(session_id):
+    _hook_log("session-stop", "ownership-refused")
+
+
 def _read_binding_receipt(lifecycle_dir: str, expected_nonce: str) -> str | None:
   receipt = _read_private_json(os.path.join(lifecycle_dir, "binding-receipt.json"), 8192)
   if receipt and receipt.get("launch_nonce") == expected_nonce:
@@ -393,7 +625,7 @@ def _grant_is_current(
   except OSError:
     return False
   grant = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
-  if not grant or grant.get("schema_version") != 1 or grant.get("launch_nonce") != nonce:
+  if not grant or grant.get("schema_version") != 2 or grant.get("launch_nonce") != nonce:
     return False
   generation = grant.get("generation")
   if not isinstance(generation, int) or isinstance(generation, bool) or generation < 1:
@@ -442,6 +674,8 @@ def main() -> None:
   )
   launch = {name: os.environ.get(name) for name in required}
   if not all(launch.values()):
+    if not launch["BRAIN_INSTANCE_ID"] and os.environ.get("BRAIN_LAUNCH_NONCE"):
+      _protect_skill_turn()
     _hook_log("session-stop", "missing-env")
     return
   conn = None
@@ -459,6 +693,9 @@ def main() -> None:
     session_id = payload.get("session_id")
     if not session_id and launch["BRAIN_AGENT_KIND"] == "codex":
       session_id = payload.get("thread_id")
+    if session_id and not _protect_turn(session_id):
+      _hook_log("session-stop", "ownership-refused")
+      return
     response_id = os.environ.get("BRAIN_RESPONSE_ID") or session_id
     message = resolve_final_message(payload, launch["BRAIN_AGENT_KIND"])
     if not session_id or not response_id or not message:
diff --git a/scripts/pi_brain_extension.ts b/scripts/pi_brain_extension.ts
index 5de9ce3..870232b 100644
--- a/scripts/pi_brain_extension.ts
+++ b/scripts/pi_brain_extension.ts
@@ -120,7 +120,7 @@ const grantIsCurrent = (dir) => {
       fs.closeSync(fd);
     }
     const grant = JSON.parse(raw);
-    if (!grant || grant.schema_version !== 1 || grant.launch_nonce !== nonce) return false;
+    if (!grant || grant.schema_version !== 2 || grant.launch_nonce !== nonce) return false;
     if (!Number.isInteger(grant.generation) || grant.generation < 1) return false;
     const role = grant.role;
     const channel = process.env.BRAIN_CHANNEL;
diff --git a/scripts/receiver_observation_bridge.py b/scripts/receiver_observation_bridge.py
index cb11c17..dd207e9 100644
--- a/scripts/receiver_observation_bridge.py
+++ b/scripts/receiver_observation_bridge.py
@@ -184,7 +184,7 @@ def _grant_is_current(
   except OSError:
     return False
   grant = _read_private_json(os.path.join(lifecycle_dir, "grant.json"), 16384)
-  if not grant or grant.get("schema_version") != 1 or grant.get("launch_nonce") != nonce:
+  if not grant or grant.get("schema_version") != 2 or grant.get("launch_nonce") != nonce:
     return False
   generation = grant.get("generation")
   if not isinstance(generation, int) or isinstance(generation, bool) or generation < 1:
```

`_is_the_record`, `_without_record`, `_open_ownership`, `_claim_native`, `_bind_native`, `_drop_new_claim` and `_write_refusal` are identical in both hooks, because each installed hook is one file. A test holds them together.

- [ ] **Step 4: See them pass.** Run the Step 2 command. Expected: `Ran 13 tests`, `OK`.

- [ ] **Step 5: Write grant 2.** In `src/agent/controller/bundle/grant.rs` set `GRANT_SCHEMA_VERSION` to `2`, and add to `LaunchGrant` (`None` in `new`):

```rust
    /// Which TUI launched this, and which file its ownership record is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tui_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ownership_db: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ownership_id: Option<String>,
```

```rust
    #[must_use]
    pub(crate) fn with_ownership(mut self, ownership: Option<&Ownership>) -> Self {
        let file = ownership.map(Ownership::record_file);
        self.tui_id = ownership.map(|found| found.tui_id().to_string());
        self.ownership_db = file.map(|file| file.path.clone());
        self.ownership_id = file.map(|file| file.identity.clone());
        self
    }
```

In `Preparation::begin` end the grant with `.with_response_id(response_id).with_ownership(ownership)`. Write this test first, in `src/agent/controller/tests/ownership.rs`:

```rust
#[test]
fn the_hooks_learn_which_record_this_launch_is_in() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let transport = ChildTransport::default();
    let spec = Arc::clone(&transport.spec);
    let (_controller, result) =
        start(&mine, Box::new(transport), SessionRole::Main, resume("a"));
    result.unwrap();
    let environment = spec.lock().unwrap().take().unwrap().environment;
    let lifecycle = environment
        .iter()
        .find_map(|(name, value)| (name == "BRAIN_LIFECYCLE_DIR").then_some(value))
        .unwrap();
    let grant = std::fs::read(std::path::Path::new(lifecycle).join("grant.json")).unwrap();
    let grant: serde_json::Value = serde_json::from_slice(&grant).unwrap();
    let record = mine.record_file();
    assert_eq!(grant["schema_version"], 2);
    assert_eq!(grant["tui_id"], mine.tui_id().to_string());
    assert_eq!(grant["ownership_db"], record.path.display().to_string());
    assert_eq!(grant["ownership_id"], record.identity);
}
```

- [ ] **Step 6: Move the hand-written test grants to schema 2.** Create `tests/support/ownership_grant.rs`:

**File `tests/support/ownership_grant.rs`**

```rust
/// Give a hand-written test grant what a real launch has: grant schema 2 and a
/// row in an ownership record beside the bundle.
pub(crate) fn own_grant(lifecycle: &std::path::Path, grant: &mut serde_json::Value) {
    use std::os::unix::fs::PermissionsExt as _;

    let home = lifecycle.parent().unwrap().join("ownership-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let record = Record::open(&home, "test-boot").unwrap();
    let file = record.file.clone();
    drop(record);
    let connection = rusqlite::Connection::open(&file.path).unwrap();
    connection
        .execute(
            "INSERT OR IGNORE INTO tuis VALUES ('test-tui', 'w', 'test', '0', 4242, NULL, 'lock', 1)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT OR IGNORE INTO launches VALUES
               (?1, 'test-tui', 'w', NULL, 'Test', 'main', ?2, NULL, 'running', NULL, NULL, 1, 1, 1)",
            [grant["launch_nonce"].as_str().unwrap(), grant["frontend"].as_str().unwrap()],
        )
        .unwrap();
    grant["schema_version"] = 2.into();
    grant["tui_id"] = "test-tui".into();
    grant["ownership_db"] = file.path.display().to_string().into();
    grant["ownership_id"] = file.identity.into();
}
```

Integration tests take it with this block, and call `owned::own_grant(&lifecycle, &mut grant)`. From a subdirectory the path is `../support/…`.

```rust
mod owned {
    use brain::ownership::schema::Record;
    include!("support/ownership_grant.rs");
}
```

`src/ownership/test_support.rs` gets `include!("../../tests/support/ownership_grant.rs");` below its imports, for the two test grants inside the crate: `crate::ownership::test_support::own_grant(…)`. Call it once per grant, right before the grant is written:

| File | Where |
| --- | --- |
| `tests/hook_integration.rs` | `attach_live_test_grant` |
| `tests/hook_integration/grant.rs` | inside `write_grant`, on a copy of its argument, as `super::owned::own_grant` |
| `tests/hook_integration/start_transaction.rs` | `GrantFixture::write_grant`, as `super::owned::own_grant` |
| `tests/stop_hook_actor.rs` | `attach_live_test_grant` |
| `tests/receiver_observation_privacy.rs` | the grant near line 272 |
| `tests/receiver_observation_privacy/harness.rs` | its own grant, as `super::owned::own_grant` |
| `tests/agent_characterization.rs` | its own grant |
| `tests/receiver_observation_bridge/fixture_support.rs` | `attach_live_receiver_grant` |
| `tests/pi_extension.rs` | the grant near line 175 |
| `src/tui/app_brain/tests/receiver_durable_producer_support.rs` | the grant near line 145 |
| `src/command/server/receiver/hooks/tests_support.rs` | its own grant |

A test that expects a wrong grant to be refused must still be refused for its own reason, so `own_grant` never repairs the fields such a test breaks.

- [ ] **Step 7: Recognize the 0.124.0 hooks as Brain's own.** Without this an upgrade calls them edited files. In `recognized_digests.rs` add to `START_HOOK_PRIOR_SHA256` and `RECEIVER_BRIDGE_PRIOR_SHA256`. The other two files did not change since 0.122.60 and are already listed.

```rust
    // 0.124.0, start hook
    "a533fefb7b6c8c906ffc668258860efb484c63e86354efbbfe5a59aa7f609198",
```

```rust
    // 0.124.0, observation bridge
    "6609dba7680c6f96f36429b61b6ab1e0dd3443dad1d8fa3450a9c08602278c9d",
```

Check both with `git show 84c030d6eae08921dafed849c4f281f8cd7c74c9:scripts/<name> | shasum -a 256`.

- [ ] **Step 8: See everything pass.** Run `runtest --test ownership_hooks --test hook_integration --test stop_hook_actor --test receiver_observation_privacy --test receiver_observation_bridge --test pi_extension --test agent_characterization`, then `runtest --lib agent::controller`, `runtest --lib command::server::receiver::hooks` and `runtest --lib receiver_durable`. Expected: all pass, with no changed expectation in an existing test. Then make each of these changes alone in both hooks, see the named test of `test_hooks.py` fail, and undo it:

| Change | Fails |
| --- | --- |
| `_is_the_record` always answers yes | `test_a_lost_record_refuses_a_switch_and_lets_the_running_conversation_go_on` |
| `_without_record` always answers `unavailable` | the same |
| `_without_record` accepts any receipt | the same, and `test_a_conversation_from_before_a_loss_belongs_to_its_own_launch_only` |

- [ ] **Step 9: Document.** Integrations: the four-step order, grant 2, the refusal file, what a hook does without its record, and what the stop hook does for a turn without a start event. Data model: grant 2 and the refusal file. Adding a frontend: a new frontend's start and stop events must go through these two hooks.

- [ ] **Step 10: Commit** with gate G. Version 0.124.11. Subject: `feat(hooks): claim each conversation an agent switches to (v0.124.11)`.

### Task 9: The migration, up and down

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=irreversible verified=yes)

**Files:**
- Create: `src/startup_migration/live_ownership.rs`, `src/startup_migration/assets/v0_124_0/` (four files), `tests/startup_migration/live_ownership.rs`
- Modify: `src/startup_migration/{mod,compat,session_grant}.rs`, `tests/startup_migration.rs`, `tests/live_updates/upgrade.rs`, `docs/architecture.md`, `docs/integrations.md`, `docs/data-model.md`, `docs/decisions.md`

This is the first release that claims, so its version is 0.125.0 and the compatibility epoch goes from 4 to 5.

- [ ] **Step 1: Freeze the 0.124.0 hooks.** They come from the commit, not from the working tree:

```sh
frozen=src/startup_migration/assets/v0_124_0
mkdir -p "$frozen"
for name in agent_session_start_hook.py agent_session_stop_hook.py receiver_observation_bridge.py pi_brain_extension.ts; do
  git show "84c030d6eae08921dafed849c4f281f8cd7c74c9:scripts/$name" > "$frozen/$name"
done
shasum -a 256 "$frozen"/*
```

Expected digests, in the order printed: `a533fefb…`, `0b91df63…`, `e35971f1…`, `6609dba7…`.

- [ ] **Step 2: Write the failing tests.** `plan_file tests/startup_migration/live_ownership.rs`, and in `tests/startup_migration.rs`, next to `mod opencode_removal`:

```rust
mod live_ownership {
    use super::*;

    include!("startup_migration/live_ownership.rs");
}
```

**File `tests/startup_migration/live_ownership.rs`**

```rust
const LAST_WITHOUT_OWNERSHIP: &str = "0.124.0";
const HOOKS: [&str; 4] = [
    "agent_session_start_hook.py",
    "agent_session_stop_hook.py",
    "receiver_observation_bridge.py",
    "pi_brain_extension.ts",
];

fn repository(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// Whether every workspace holds exactly the hooks in `source`.
fn hooks_match(fixture: &Fixture, source: &str) -> bool {
    [&fixture.family, &fixture.work].iter().all(|root| {
        HOOKS.iter().all(|name| {
            std::fs::read(root.join(".brain/hooks").join(name)).unwrap()
                == std::fs::read(repository(source).join(name)).unwrap()
        })
    })
}

const FROZEN: &str = "src/startup_migration/assets/v0_124_0";

fn succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn record_directory(fixture: &Fixture) -> PathBuf {
    fixture.home.join(".cache/brain/ownership")
}

/// The record's directory and that of the notes about it.
fn directories(fixture: &Fixture) -> [PathBuf; 2] {
    [
        record_directory(fixture),
        fixture.home.join(".config/brain/ownership"),
    ]
}

fn nothing_is_left(fixture: &Fixture) -> bool {
    directories(fixture).iter().all(|path| !path.exists())
}

fn record_files(fixture: &Fixture) -> Vec<PathBuf> {
    std::fs::read_dir(record_directory(fixture))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "db"))
        .collect()
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// A machine as Brain 0.124.0 left it, reached through this binary's own `down`.
fn machine_on_the_last_release() -> Fixture {
    let fixture = Fixture::new();
    succeeded(&fixture.run(&["workspace", "list"]));
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(nothing_is_left(&fixture));
    assert!(hooks_match(&fixture, FROZEN));
    fixture
}

#[test]
fn upgrading_installs_the_claiming_hooks_and_a_private_record() {
    let fixture = machine_on_the_last_release();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert!(hooks_match(&fixture, "scripts"));
    for directory in directories(&fixture) {
        assert_eq!(mode(&directory), 0o700);
    }
    let files = record_files(&fixture);
    assert_eq!(files.len(), 1, "one record per boot: {files:?}");
    assert_eq!(mode(&files[0]), 0o600);
}

#[test]
fn an_edited_hook_stops_the_upgrade_before_anything_changes() {
    let fixture = machine_on_the_last_release();
    let edited = fixture.work.join(".brain/hooks/agent_session_stop_hook.py");
    std::fs::write(&edited, "# my own edit\n").unwrap();

    let output = fixture.run(&["workspace", "list"]);

    assert!(!output.status.success());
    assert!(nothing_is_left(&fixture));
    assert_eq!(std::fs::read_to_string(&edited).unwrap(), "# my own edit\n");
    assert_eq!(
        std::fs::read(fixture.family.join(".brain/hooks").join(HOOKS[0])).unwrap(),
        std::fs::read(repository(FROZEN).join(HOOKS[0])).unwrap(),
        "the other workspace must not be half upgraded"
    );
}

#[test]
fn downgrading_waits_for_a_protected_conversation_and_changes_nothing_until_then() {
    let fixture = machine_on_the_last_release();
    succeeded(&fixture.run(&["workspace", "list"]));
    let mut ended = Command::new("true").spawn().unwrap();
    ended.wait().unwrap();
    let record = rusqlite::Connection::open(&record_files(&fixture)[0]).unwrap();
    // Its TUI ended between "about to start the agent" and "started".
    record
        .execute(
            "INSERT INTO tuis VALUES ('7f3a5c21-0000-4000-8000-000000000001', 'w', 'family',
                '0.125.0', ?1, NULL, 'gone.lock', 1)",
            [ended.id()],
        )
        .unwrap();
    record
        .execute_batch(
            "INSERT INTO launches VALUES ('abcdef12-rest', '7f3a5c21-0000-4000-8000-000000000001',
                'w', NULL, 'Brain', 'main', 'codex', NULL, 'spawning', NULL, NULL, 1, 1, 1)",
        )
        .unwrap();

    let refused = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("family: brain server release codex launch:abcdef12"),
        "{stderr}"
    );
    assert!(stderr.contains("restart this computer"), "{stderr}");
    assert!(
        hooks_match(&fixture, "scripts"),
        "nothing may be restored yet"
    );

    // The same row without a started agent is proof that nothing runs.
    record
        .execute("UPDATE launches SET state = 'claimed'", [])
        .unwrap();
    for _ in 0..2 {
        succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
        assert!(hooks_match(&fixture, FROZEN));
        assert!(nothing_is_left(&fixture));
    }
}

#[test]
fn a_lost_record_is_neither_replaced_nor_downgraded_until_the_next_boot() {
    let fixture = machine_on_the_last_release();
    succeeded(&fixture.run(&["workspace", "list"]));
    let [records, notes] = directories(&fixture);
    std::fs::remove_dir_all(&records).unwrap();

    // Commands that start no agent work as before.
    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(!records.exists(), "a lost record is not replaced");
    let refused = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("Brain was not downgraded"), "{stderr}");
    assert!(stderr.contains("restart this computer"), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"));

    // After a restart the note is one of an earlier boot.
    let note = std::fs::read_dir(&notes)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|extension| extension == "json"))
        .unwrap();
    std::fs::rename(note, notes.join("an-earlier-boot.json")).unwrap();
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}
```

In `tests/live_updates/upgrade.rs` give `register_old_tui_guard` a third parameter `compat_epoch: u32` (existing calls pass `1`), and add:

```rust
#[test]
fn an_open_0_124_tui_defers_the_ownership_migration_and_is_named() {
    let fixture = LiveFixture::new("0.124.0");
    let installed = fixture.bin_dir.join("brain");
    let installed_sha = LiveFixture::write_stub_executable(&installed, "0.124.0");
    let (staged, staged_sha) = fixture.stage_current_binary("target");
    let old_tui = register_old_tui_guard(&fixture, "0.124.0", 4);
    let version = env!("CARGO_PKG_VERSION");
    let record = fixture.home.join(".cache/brain/ownership");

    fixture.assert_prepare_and_preflight(&staged, version, &staged_sha, "0.124.0");
    let apply = fixture.run_refresh_apply(
        &staged,
        version,
        &staged_sha,
        "0.124.0",
        &installed,
        &installed_sha,
    );

    let stderr = String::from_utf8_lossy(&apply.stderr);
    assert!(apply.status.success(), "deferred apply failed: {stderr}");
    assert!(stderr.contains("breaking migrations deferred"), "{stderr}");
    assert!(stderr.contains("alpha"), "the open TUI is named: {stderr}");
    assert!(!record.exists(), "nothing is written while it is open");

    drop(old_tui);
    let settled = fixture.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "{}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert!(record.is_dir());
}
```

- [ ] **Step 3: See them fail.** Run `runtest --test startup_migration live_ownership` and `runtest --test live_updates an_open_0_124`. Expected: `down` leaves the new hooks in place, and the apply does not defer because both epochs are 4.

- [ ] **Step 4: Write the migration.** `plan_file src/startup_migration/live_ownership.rs`:

**File `src/startup_migration/live_ownership.rs`**

```rust
//! The ownership record and the hooks that write it.
//!
//! `up` creates this boot's record and installs the hooks that claim
//! conversations. `down` first settles what dead TUIs left behind and stops
//! before changing anything if one conversation is still protected, or if the
//! record was lost and nobody knows what it protected. Then it puts the exact
//! 0.124.0 hooks back and deletes the record last.

use std::path::Path;

use anyhow::{Context as _, Result, bail};

use super::prompt_free::transition;
use super::session_grant::{validate_registry_and_roots, workspace_hooks_already_current};
use crate::ownership::handle::Home;
use crate::ownership::process::boot_id;
use crate::ownership::schema::{self, Record};

/// The managed files 0.124.0 installs that differ from this release's.
const LAST_RELEASE: [(&str, &[u8], bool); 4] = [
    (
        "agent_session_start_hook.py",
        include_bytes!("assets/v0_124_0/agent_session_start_hook.py"),
        true,
    ),
    (
        "agent_session_stop_hook.py",
        include_bytes!("assets/v0_124_0/agent_session_stop_hook.py"),
        true,
    ),
    (
        "receiver_observation_bridge.py",
        include_bytes!("assets/v0_124_0/receiver_observation_bridge.py"),
        true,
    ),
    (
        "pi_brain_extension.ts",
        include_bytes!("assets/v0_124_0/pi_brain_extension.ts"),
        false,
    ),
];

pub(super) fn up(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    let Some(roots) = validate_registry_and_roots(&store, home, true)? else {
        return Ok(());
    };
    let stale = roots
        .iter()
        .filter(|root| !workspace_hooks_already_current(root))
        .collect::<Vec<_>>();
    for root in &stale {
        transition::verify_workspace(root)?;
    }
    // Each TUI creates the record of its own boot. This one only proves early
    // that Brain can, and a failure must not block commands that need no record.
    // Something is left of a record that was lost, so this never replaces one.
    if !schema::is_present(home)
        && let Err(error) = create_record(home)
    {
        crate::logging::log(format!(
            "startup migration: no ownership record yet: {error:#}"
        ));
    }
    for root in stale {
        transition::apply_up(root)?;
    }
    Ok(())
}

fn create_record(home: &Path) -> Result<()> {
    Record::open(home, &boot_id()?)?;
    Ok(())
}

pub(super) fn down(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    let roots = validate_registry_and_roots(&store, home, false)?.unwrap_or_default();
    for root in &roots {
        transition::verify_workspace_for_downgrade(root)?;
    }
    settle_leftovers(home)?;
    for root in &roots {
        let hooks = root.join(".brain/hooks");
        // A root without managed hooks gets none: 0.124.0 installs those itself.
        if std::fs::symlink_metadata(&hooks).is_ok_and(|found| found.is_dir()) {
            for (name, bytes, executable) in LAST_RELEASE {
                transition::atomic_write(&hooks.join(name), bytes, executable)
                    .with_context(|| format!("restore {name} in {}", root.display()))?;
            }
        }
    }
    if schema::is_present(home) {
        schema::remove_all(home, &boot_id()?).context("delete Brain's ownership record")?;
    }
    Ok(())
}

/// Clear and stop what can be proven. An older Brain knows nothing about the
/// rest, so going back would let two agents write one conversation.
fn settle_leftovers(home: &Path) -> Result<()> {
    if !schema::is_present(home) {
        return Ok(());
    }
    let computer = Home::new(home.to_path_buf(), super::live::lock_held)
        .context("Brain could not tell when this computer started")?;
    let left = computer
        .clear_all()
        .context("Brain was not downgraded")?
        .iter()
        .map(|session| {
            format!(
                "  {}: brain server release {}",
                session.workspace, session.address
            )
        })
        .collect::<Vec<_>>();
    if left.is_empty() {
        let record = Record::open_read_only(home, &computer.boot_id)?;
        if record.map_or(Ok(true), |record| {
            record.contents().map(|contents| contents.owners.is_empty())
        })? {
            return Ok(());
        }
        bail!("A Brain TUI may still be open, so Brain was not downgraded. Close it and try again.")
    }
    bail!(
        "These conversations may still have a running agent, so Brain was not downgraded:\n{}\n\
         Run each command. If it cannot clear one, restart this computer and try again.",
        left.join("\n")
    )
}
```

Make `workspace_hooks_already_current` in `session_grant.rs` `pub(super)`. In `mod.rs` add `mod live_ownership;`, the version and the 23rd entry, and make the array `[Migration; 23]`:

```rust
/// The first Brain that records which TUI owns a conversation.
const LIVE_OWNERSHIP_VERSION: Version = Version::new(0, 125, 0);
```

```rust
    Migration {
        introduced: LIVE_OWNERSHIP_VERSION,
        compat_epoch: 5,
        up: live_ownership::up,
        down: live_ownership::down,
    },
```

In `compat.rs` set `RUNTIME_COMPAT_EPOCH` and its pinned assertion to `5`. The protocol pin stays 3 until Task 12.

`up` creates a record only on a computer that keeps nothing about ownership yet, so it cannot replace a lost one. `down` runs only after the existing check that no TUI and no server is live, so every TUI it finds in the record is gone or unproven. A lost or damaged record stops it before it changes anything, because then nobody knows what is still protected.

- [ ] **Step 5: See them pass.** Run the Step 3 commands, then `runtest --test startup_migration`, `runtest --test live_updates`, `runtest --test install_script` and `runtest --lib startup_migration`. Expected: all pass.

- [ ] **Step 6: Document.** Architecture: the migration's place, and that `up` runs again on later starts. Integrations: which hooks 0.124.0 and 0.125.0 install. Data model: the compatibility table of the spec. Decisions: why a downgrade stops for a protected conversation or a lost record, and why there is no force option.

- [ ] **Step 7: Commit** with gate G. Version 0.125.0. Subject: `feat(migration): install live ownership, reversibly (v0.125.0)`.

### Task 10: Recover before starting, then every 30 seconds

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/state/protection.rs`, `src/agent/controller/watch.rs`, `src/tui/app_ownership/{mod,worker}.rs`
- Modify: `src/state/{mod,database}.rs`, `src/state/receiver/store/reconciliation/cleanup.rs`, `src/agent/{mod.rs,controller/{mod,ownership}.rs}`, `src/tui/mod.rs`, `src/tui/runtime/{builder,tick}.rs`, `src/tui/state/{brain,services}.rs`, `src/tui/state/brain/sessions.rs`, `src/tui/app_state/construct.rs`, `src/tui/app_manual_session/pending.rs`, `src/tui/app_brain/receiver/dispatch.rs`, `docs/architecture.md`, `docs/data-model.md`, `docs/features.md`
- Test: `src/state/tests_sections/session_store.rs`, `src/state/receiver/tests/reconciliation/cleanup.rs`, `src/tui/receiver/failure_tests.rs`, `src/tui/app_brain/tests/{fixtures,manual_session/ownership}.rs`, `tests/tui_state_aggregates_architecture/support/constants.rs`

**Implementation adjustment (December 29).** Task 10 completes the existing
M3 ownership behavior at patch 0.125.8; the migration threshold stays 0.125.0.
The actual receipt reader carries Task 8's schema-1 TUI, nonce, frontend, native
ID and captured positive revision into the Task 5 callback. Post-recovery lock
reaping also runs on a worker, and pending ordinary/recovery preparations retain
custody while record health blocks starts. A transient busy result cannot clear
known record damage. `AppServices` keeps receiver retry forwarding in its
existing `receiver_recovery` module to preserve the module-size boundary.

**T10-S1 correction (December 29, 0.125.9).** Absent receiver cleanup now
runs the stale-registration/ownership proof, file effects and acknowledgement
on a cancellable worker. The exact workspace/effect survives the wait; a
workspace change-version check under the acknowledgement transaction rejects
intervening changes before effects. Existing reconstruction tests await the
worker, and a held ownership writer regression exercises the actual tick.
The migration threshold remains 0.125.0; Task 11 is unchanged.

**Provides:** `Db::with_ownership`, `Db::lock_is_free`, `WatchedLaunch`, `AgentController::watched_launch()`, `BrainPanelState::watched_launches()`, `OwnershipWork`, `App::receiver_may_start()`.

A TUI prepares its saved tabs in parallel with recovery, as today, but starts no agent until recovery has ended. The tabs show **Starting…** in the meantime.

- [ ] **Step 1: Write the failing tests for locks.** Append to `src/state/tests_sections/session_store.rs`:

```rust
#[test]
fn a_dead_lock_stays_while_the_ownership_record_protects_it() {
    use crate::ownership::{model::SessionRole, test_support as owned};

    let home = tempfile::tempdir().unwrap();
    let dead = owned::ended(home.path(), "brain");
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let mut identity = owned::identity("nonce-1", "held", SessionRole::Additional);
    identity.frontend = crate::agent::AgentKind::Claude;
    identity.instance_id = Some("tab-of-the-dead".to_owned());
    // Killed before the process ID was recorded: nothing proves it stopped.
    let mut lease = dead.claim(identity).unwrap();
    lease.mark_spawning().unwrap();
    let db = Db::open_in_memory()
        .unwrap()
        .with_pid_alive(|_| false)
        .with_ownership(Some(mine));
    seed(&db, "held", "i1", Some(1), 100);
    seed(&db, "same-tab", "tab-of-the-dead", Some(1), 200);
    seed(&db, "free", "i3", Some(1), 300);
    db.reap_dead_locks().unwrap();
    assert_eq!(db.sessions_by_recency(&scope()), vec!["free"]);
    lease.confirm_exit().unwrap();
    db.reap_dead_locks().unwrap();
    assert_eq!(
        db.sessions_by_recency(&scope()),
        vec!["free", "same-tab", "held"]
    );
}
```

Append to `src/state/receiver/tests/reconciliation/cleanup.rs`:

```rust
#[test]
fn a_cleanup_waits_while_the_ownership_record_protects_its_instance() {
    use crate::ownership::{model::SessionRole, test_support as owned};

    let home = tempfile::tempdir().unwrap();
    let dead = owned::ended(home.path(), "brain");
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let mut identity = owned::identity("nonce-1", "native-session", SessionRole::Email);
    identity.instance_id = Some("ordinary-instance".to_owned());
    let mut lease = dead.claim(identity).unwrap();
    lease.mark_spawning().unwrap();
    let fixture = accepted_run_in(
        Db::open_in_memory()
            .unwrap()
            .with_pid_alive(|_| false)
            .with_ownership(Some(mine)),
        "protected-cleanup",
    );
    let effect = fixture
        .db
        .reconcile_next_receiver_job(301_400)
        .unwrap()
        .unwrap();
    let stale = || {
        fixture
            .db
            .receiver_cleanup_registration_is_stale(&effect)
            .unwrap()
    };
    assert!(!stale());
    lease.confirm_exit().unwrap();
    assert!(stale());
}
```

- [ ] **Step 2: See them fail.** Run `runtest --lib state::`. Expected: no method `with_ownership`.

- [ ] **Step 3: Ask the record before freeing a lock.** Create this file, and add `mod protection;` to `src/state/mod.rs`:

**File `src/state/protection.rs`**

```rust
//! When a lock of a dead process is really free.

use super::Db;
use crate::agent::AgentKind;
use crate::ownership::handle::Ownership;
use crate::ownership::model::NativeConversation;
use crate::ownership::service::Held;

impl Db {
    /// Ask the machine's ownership record before freeing a lock.
    #[must_use]
    pub(crate) fn with_ownership(mut self, ownership: Option<Ownership>) -> Self {
        self.ownership = ownership;
        self
    }

    /// The process that took the lock is gone, and no other TUI's launch still
    /// holds its conversation or its tab. Never call it inside a transaction.
    pub(super) fn lock_is_free(
        &self,
        pid: i32,
        session: Option<(&str, &str)>,
        instance: &str,
    ) -> bool {
        !(self.pid_alive)(pid) && !self.still_protected(session, instance)
    }

    fn still_protected(&self, session: Option<(&str, &str)>, instance: &str) -> bool {
        let Some(ownership) = &self.ownership else {
            return false;
        };
        let conversation = session.and_then(|(kind, id)| {
            Some(NativeConversation {
                frontend: AgentKind::parse_exact(kind)?,
                native_id: id.to_owned(),
            })
        });
        ownership.protects(Held::Instance(instance))
            || conversation.is_some_and(|found| ownership.protects(Held::Session(&found)))
    }
}
```

`Db` gets the field `ownership: Option<crate::ownership::handle::Ownership>`, `None` in its three constructors in `src/state/database.rs`. Then:

```rust
        // database.rs, `reap_dead_locks_after_sample`: the filter that finds `dead`.
            .filter(|(kind, session, instance, _, _, _, pid)| {
                self.lock_is_free(
                    i32::try_from(*pid).unwrap_or(0),
                    Some((kind, session)),
                    instance,
                )
            })
```

```rust
        // reconciliation/cleanup.rs, the three results in their order.
            return Ok(pid > 0 && self.lock_is_free(pid, None, instance));
        // …
                .all(|pid| i32::try_from(pid).is_ok_and(|p| p > 0 && self.lock_is_free(p, None, instance)));
        // …
        Ok(pid > 0 && self.lock_is_free(pid, None, instance))
```

Run the Step 2 command again: all pass. A database without an `Ownership` behaves as before.

- [ ] **Step 4: Write the failing tests for the worker.** Create both files. Their tests are inside them, so write the tests first and the code after the red run:

**File `src/agent/controller/watch.rs`**

```rust
//! What a running launch reported in its private directory.

use std::io::Read as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::agent::AgentKind;
use crate::ownership::model::NativeConversation;

const MAX_BYTES: u64 = 8192;
const BOUND: &str = "binding-receipt.json";

/// One running launch, with enough to read its reports off the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WatchedLaunch {
    pub(crate) nonce: String,
    pub(crate) frontend: AgentKind,
    pub(crate) lifecycle_dir: PathBuf,
}

/// What both of a launch's reports say.
#[derive(Deserialize)]
struct Named {
    launch_nonce: String,
    session_id: String,
}

impl WatchedLaunch {
    /// The conversation the start hook last bound to this launch.
    pub(crate) fn bound(&self) -> Option<NativeConversation> {
        self.conversation(&read_private(&self.lifecycle_dir, BOUND)?)
    }

    /// The conversation a report names, if this launch wrote it.
    pub(super) fn conversation(&self, report: &[u8]) -> Option<NativeConversation> {
        let named: Named = serde_json::from_slice(report).ok()?;
        (named.launch_nonce == self.nonce && !named.session_id.is_empty()).then_some(
            NativeConversation {
                frontend: self.frontend,
                native_id: named.session_id,
            },
        )
    }
}

/// A small regular file that only this user can read or replace.
pub(super) fn read_private(directory: &Path, name: &str) -> Option<Vec<u8>> {
    let owner = directory.symlink_metadata().ok()?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_CLOEXEC)
        .open(directory.join(name))
        .ok()?;
    let found = file.metadata().ok()?;
    let shared = |mode: u32| mode & 0o077 != 0;
    if !owner.is_dir()
        || shared(owner.mode())
        || !found.is_file()
        || shared(found.mode())
        || found.uid() != owner.uid()
        || found.nlink() != 1
        || found.len() > MAX_BYTES
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
pub(super) mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    pub(in crate::agent::controller) fn launch(directory: &tempfile::TempDir) -> WatchedLaunch {
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(directory.path(), private).unwrap();
        WatchedLaunch {
            nonce: "nonce-1".to_owned(),
            frontend: AgentKind::Codex,
            lifecycle_dir: directory.path().to_path_buf(),
        }
    }

    pub(in crate::agent::controller) fn write(
        directory: &tempfile::TempDir,
        name: &str,
        text: &str,
        mode: u32,
    ) {
        let path = directory.path().join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_receipt_of_another_launch_or_another_reader_says_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let launch = launch(&directory);
        assert_eq!(launch.bound(), None);
        let text = |nonce: &str| format!(r#"{{"launch_nonce":"{nonce}","session_id":"thread-1"}}"#);
        write(&directory, BOUND, &text("nonce-1"), 0o600);
        assert_eq!(launch.bound().unwrap().native_id, "thread-1");
        write(&directory, BOUND, &text("nonce-0"), 0o600);
        assert_eq!(launch.bound(), None);
        write(&directory, BOUND, &text("nonce-1"), 0o644);
        assert_eq!(launch.bound(), None);
        write(&directory, BOUND, "{", 0o600);
        assert_eq!(launch.bound(), None);
        std::fs::remove_file(directory.path().join(BOUND)).unwrap();
        write(&directory, "elsewhere.json", &text("nonce-1"), 0o600);
        std::os::unix::fs::symlink("elsewhere.json", directory.path().join(BOUND)).unwrap();
        assert_eq!(launch.bound(), None);
    }
}
```

**File `src/tui/app_ownership/worker.rs`**

```rust
//! The slow half of ownership: startup recovery and the 30 second maintenance.
//! The event loop only polls it.

use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::{Duration, Instant};

use crate::agent::WatchedLaunch;
use crate::ownership::handle::Ownership;
use crate::ownership::model::Owner;
use crate::ownership::recovery::{Reach, Settled};
use crate::ownership::schema::RecordError;
use crate::ownership::service::Scope;

const MAINTENANCE: Duration = Duration::from_secs(30);

/// Nothing starts in this TUI until `recovery` is `None`.
pub(crate) struct OwnershipWork {
    ownership: Option<Ownership>,
    recovery: Option<Receiver<()>>,
    maintenance: Option<Receiver<Result<(), RecordError>>>,
    due: Option<Instant>,
    /// The last maintenance could not use the record, and trying again is no help.
    broken: bool,
    /// The person was told that the record cannot be used.
    told: bool,
}

impl OwnershipWork {
    /// Start recovering at once. Without a record there is nothing to recover.
    pub(crate) fn start(ownership: Option<Ownership>) -> Self {
        let recovery = ownership.clone().map(|ownership| {
            in_background("brain-ownership-recovery", move || {
                report(ownership.recover(Reach::StopIdentified, Scope::Workspace));
                report(ownership.recover(Reach::ClearStopped, Scope::Machine));
            })
        });
        Self {
            ownership,
            recovery,
            maintenance: None,
            due: None,
            broken: false,
            told: false,
        }
    }

    /// Whether this TUI can still claim. One look at the file system, which sees a
    /// lost record at once. Maintenance finds a damaged one.
    pub(crate) fn record_is_usable(&self) -> bool {
        !self.broken
            && self
                .ownership
                .as_ref()
                .is_none_or(|ownership| ownership.record_file().require_current().is_ok())
    }

    pub(crate) const fn recovery_finished(&self) -> bool {
        self.recovery.is_none()
    }

    /// True once, on the tick that sees recovery end. A worker that died counts
    /// as ended: every claim is still decided on its own evidence.
    pub(crate) fn poll_recovery(&mut self) -> bool {
        let Some(worker) = &self.recovery else {
            return false;
        };
        match worker.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                crate::logging::log("ownership recovery ended without a result");
            }
            Ok(()) => {}
        }
        self.recovery = None;
        true
    }

    /// Run maintenance on the next tick, after a server reconnect.
    pub(crate) const fn run_soon(&mut self) {
        self.due = None;
    }

    /// Every 30 seconds: finish rotations and clear what is proven stopped.
    /// Returns what to tell the person, once, if the record cannot be used until
    /// the computer restarts.
    pub(crate) fn poll_maintenance(
        &mut self,
        now: Instant,
        launches: impl FnOnce() -> Vec<WatchedLaunch>,
    ) -> Option<String> {
        if let Some(worker) = &self.maintenance {
            let result = match worker.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Ok(()),
                Ok(result) => result,
            };
            self.maintenance = None;
            return self.tell(result);
        }
        let ownership = self.ownership.as_ref()?;
        if self.recovery.is_some() || self.due.is_some_and(|due| now < due) {
            return None;
        }
        self.due = Some(now + MAINTENANCE);
        let (ownership, launches) = (ownership.clone(), launches());
        self.maintenance = Some(in_background("brain-ownership-maintenance", move || {
            let bound: Vec<_> = launches
                .into_iter()
                .filter_map(|launch| Some((launch.nonce.clone(), launch.bound()?)))
                .collect();
            ownership.maintain(&bound)
        }));
        None
    }

    fn tell(&mut self, result: Result<(), RecordError>) -> Option<String> {
        self.broken = matches!(result, Err(RecordError::Lost | RecordError::Damaged(_)));
        let error = result.err()?;
        crate::logging::log(format!("ownership maintenance failed: {error:?}"));
        (self.broken && !std::mem::replace(&mut self.told, true)).then(|| error.to_string())
    }
}

/// Run `work` on its own thread. A thread that cannot start reads as one that
/// ended without a result.
pub(super) fn in_background<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (done, result) = sync_channel(1);
    let started = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = done.send(work());
        });
    if let Err(error) = started {
        crate::logging::log(format!("{name} did not start: {error}"));
    }
    result
}

fn report(result: Result<Vec<(Owner, Settled)>, RecordError>) {
    match result {
        Ok(settled) => {
            for (owner, settled) in settled {
                crate::logging::log(format!(
                    "ownership recovery launch={} frontend={} result={settled:?}",
                    owner.launch.launch_nonce.get(..8).unwrap_or("?"),
                    owner.launch.frontend.as_str(),
                ));
            }
        }
        Err(error) => crate::logging::log(format!("ownership recovery failed: {error:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::model::SessionRole;
    use crate::ownership::service::Held;
    use crate::ownership::test_support as owned;

    fn wait_for(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::yield_now();
        }
    }

    #[test]
    fn without_a_record_nothing_waits() {
        let mut work = OwnershipWork::start(None);
        assert!(work.recovery_finished());
        assert!(!work.poll_recovery());
        assert!(work.record_is_usable());
        let told = work.poll_maintenance(Instant::now(), || panic!("nothing to maintain"));
        assert_eq!(told, None);
    }

    #[test]
    fn startup_stops_a_leftover_agent_of_this_workspace_only() {
        let home = tempfile::tempdir().unwrap();
        let agents = ["brain", "family"].map(|workspace| {
            let mut lease = owned::ended(home.path(), workspace)
                .claim(owned::identity(workspace, workspace, SessionRole::Main))
                .unwrap();
            owned::Guarded::start(home.path(), &mut lease, workspace)
        });
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut work = OwnershipWork::start(Some(mine.clone()));
        wait_for(|| work.poll_recovery());
        assert!(work.recovery_finished() && !work.poll_recovery());
        assert!(!agents[0].is_running());
        assert!(agents[1].is_running());
        let held = |id: &str| {
            let conversation = crate::ownership::model::NativeConversation {
                frontend: crate::agent::AgentKind::Codex,
                native_id: id.to_owned(),
            };
            mine.protects(Held::Session(&conversation))
        };
        assert!(!held("brain"));
        assert!(held("family"));
    }

    #[test]
    fn maintenance_runs_at_once_then_every_thirty_seconds() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut work = OwnershipWork::start(Some(mine));
        wait_for(|| work.poll_recovery());
        let start = Instant::now();
        let asked = std::cell::Cell::new(0);
        let poll = |work: &mut OwnershipWork, now| {
            let told = work.poll_maintenance(now, || {
                asked.set(asked.get() + 1);
                Vec::new()
            });
            assert_eq!(told, None);
        };
        poll(&mut work, start);
        assert_eq!(asked.get(), 1);
        wait_for(|| {
            poll(&mut work, start);
            work.maintenance.is_none()
        });
        poll(&mut work, start + MAINTENANCE / 2);
        assert_eq!(asked.get(), 1);
        poll(&mut work, start + MAINTENANCE);
        assert_eq!(asked.get(), 2);
        wait_for(|| {
            poll(&mut work, start + MAINTENANCE);
            work.maintenance.is_none()
        });
        work.run_soon();
        poll(&mut work, start + MAINTENANCE);
        assert_eq!(asked.get(), 3);
    }

    /// Break the record, and return what two maintenances tell the person.
    fn told_after(
        home: &tempfile::TempDir,
        broken: impl FnOnce(&std::path::Path),
    ) -> (OwnershipWork, Vec<String>) {
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let path = mine.record_file().path.clone();
        let mut work = OwnershipWork::start(Some(mine));
        wait_for(|| work.poll_recovery());
        assert!(work.record_is_usable());
        broken(&path);
        let mut told = Vec::new();
        for round in 0..2 {
            let now = Instant::now() + MAINTENANCE * round;
            told.extend(work.poll_maintenance(now, Vec::new));
            wait_for(|| {
                told.extend(work.poll_maintenance(now, Vec::new));
                work.maintenance.is_none()
            });
        }
        (work, told)
    }

    #[test]
    fn a_lost_record_is_told_once_and_stops_new_receiver_work_at_once() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let path = mine.record_file().path.clone();
        let work = OwnershipWork::start(Some(mine));
        std::fs::remove_file(path).unwrap();
        assert!(!work.record_is_usable(), "before any maintenance");

        let home = tempfile::tempdir().unwrap();
        let (work, told) = told_after(&home, |path| std::fs::remove_file(path).unwrap());
        assert!(!work.record_is_usable());
        assert_eq!(told, [RecordError::Lost.to_string()]);
    }

    #[test]
    fn a_damaged_record_is_told_once_and_stops_new_receiver_work() {
        // The same file with other content.
        let home = tempfile::tempdir().unwrap();
        let (work, told) = told_after(&home, |path| std::fs::write(path, "no database").unwrap());
        assert!(!work.record_is_usable());
        assert_eq!(told, [RecordError::Damaged(String::new()).to_string()]);
    }
}
```

Add `pub(crate) mod watch;` to the controller and `pub(crate) use controller::watch::WatchedLaunch;` to `src/agent/mod.rs`.

- [ ] **Step 5: Write the failing tests for the app.** In `fixtures.rs`, `test_app_with_ownership` also calls `app.services.set_ownership_work_for_test(OwnershipWork::recovered_for_test(Some(ownership.clone())))`. Append to `src/tui/app_brain/tests/manual_session/ownership.rs`:

```rust
use crate::tui::app_ownership::OwnershipWork;

/// Tick until `done`, as the event loop does.
fn tick_until(app: &mut App, done: impl Fn(&App) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done(app) {
        assert!(std::time::Instant::now() < deadline, "timed out");
        app.tick_ownership();
        app.poll_pending_launches();
        std::thread::yield_now();
    }
}

#[test]
fn no_agent_starts_before_recovery_has_finished() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let (work, finish) = OwnershipWork::waiting_for_test(ownership);
    app.services.set_ownership_work_for_test(work);
    app.brain.use_real_async_workers_for_test();
    let recording = TransportRecording::default();
    app.brain.replace_manual_transport(recording.transport());

    app.start_manual_session(name("Taxes"));
    // The claim shows that preparation is done, so only recovery holds it back.
    tick_until(&mut app, |_| owned_launches(&temporary).len() == 1);
    app.poll_pending_launches();
    assert!(app.brain.has_pending_launches());
    assert!(recording.launch_specs().is_empty());

    finish.send(()).unwrap();
    tick_until(&mut app, |app| !app.brain.has_pending_launches());
    assert_eq!(recording.launch_specs().len(), 1);
}

#[test]
fn a_waiting_message_is_not_started_before_recovery_has_finished() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let (work, finish) = OwnershipWork::waiting_for_test(ownership);
    app.services.set_ownership_work_for_test(work);
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    let job = super::super::receiver_durable_support::accept_email_job(&app, &db, "hello", 100);
    let job = job.job_id();
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    let state = |db: &Db| db.receiver_job(job).unwrap().unwrap().state();
    assert_eq!(state(&db), crate::state::ReceiverJobState::Queued);

    finish.send(()).unwrap();
    app.tick_ownership();
    app.tick_receiver();
    assert_eq!(recording.launch_specs().len(), 1);
}

#[test]
fn a_waiting_message_stays_queued_once_the_record_is_lost() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    let job = super::super::receiver_durable_support::accept_email_job(&app, &db, "hello", 100);
    let job = job.job_id();
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    std::fs::remove_file(&ownership.record_file().path).unwrap();
    app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    assert_eq!(
        db.receiver_job(job).unwrap().unwrap().state(),
        crate::state::ReceiverJobState::Queued
    );
    tick_until(&mut app, |app| app.status.error().is_some());
    let told = app.status.error().unwrap();
    assert!(told.contains("until you restart this computer"), "{told}");
}

#[test]
fn a_lock_that_recovery_freed_can_be_used_at_once() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let (work, finish) = OwnershipWork::waiting_for_test(ownership);
    app.services.set_ownership_work_for_test(work);
    let scope = interactive_scope(&app);
    let session = crate::agent::AgentSession::new("left-behind").unwrap();
    crate::agent::SessionStore::register(
        &app.services,
        &session,
        "dead-tab",
        i32::try_from(crate::ownership::test_support::ended_pid()).unwrap(),
        &scope,
    )
    .unwrap();
    let free = |app: &App| crate::agent::SessionStore::sessions_by_recency(&app.services, &scope);
    app.tick_ownership();
    assert!(free(&app).is_empty());
    finish.send(()).unwrap();
    app.tick_ownership();
    assert_eq!(free(&app), ["left-behind"]);
}
```

In `src/tui/runtime/tick.rs`, expect `RecurringStage::TickOwnership` first in `recurring_coordinator_preserves_current_feature_order`, and `[RecurringStage; 7]`.

- [ ] **Step 6: See them fail.** Run `runtest --lib tui::app_ownership`, `runtest --lib tui::app_brain::tests::manual_session::ownership` and `runtest --lib tui::runtime::tick`. Expected: no module `app_ownership`, no stage `TickOwnership`.

- [ ] **Step 7: Connect it.** `src/tui/app_ownership/mod.rs`, with `pub(crate) mod app_ownership;` in `src/tui/mod.rs`:

```rust
//! Keeps this TUI's launches and the machine's ownership record in agreement.

mod worker;

pub(crate) use worker::OwnershipWork;

use crate::agent::SessionStore;
use crate::tui::App;

impl App {
    /// One step, without waiting.
    pub(in crate::tui) fn tick_ownership(&mut self) {
        let now = self.services.monotonic_now();
        if self.services.ownership_work().poll_recovery()
            // What recovery cleared is free for this workspace from here on.
            && let Err(error) = SessionStore::reap_dead_locks(&self.services)
        {
            crate::logging::log(format!("locks were not freed after recovery: {error:#}"));
        }
        let launches: Vec<_> = self
            .brain
            .watched_launches()
            .into_iter()
            .map(|(_, launch)| launch)
            .collect();
        let told = self
            .services
            .ownership_work()
            .poll_maintenance(now, || launches.clone());
        if let Some(text) = told {
            self.status.set_error(text);
        }
    }

    /// Whether the receiver may start another job. A job that could not claim its
    /// conversation stays queued instead of failing.
    pub(in crate::tui) fn receiver_may_start(&self) -> bool {
        self.services.ownership_recovered() && self.services.ownership_is_usable()
    }
}
```

Test constructors in `worker.rs`:

```rust
#[cfg(test)]
impl OwnershipWork {
    pub(crate) const fn recovered_for_test(ownership: Option<Ownership>) -> Self {
        Self {
            ownership,
            recovery: None,
            maintenance: None,
            due: None,
            broken: false,
            told: false,
        }
    }

    /// Recovery ends when the sender sends or is dropped.
    pub(crate) fn waiting_for_test(ownership: Ownership) -> (Self, std::sync::mpsc::SyncSender<()>) {
        let (finish, recovery) = sync_channel(1);
        let work = Self {
            recovery: Some(recovery),
            ..Self::recovered_for_test(Some(ownership))
        };
        (work, finish)
    }
}
```

The other places:

| Place | Change |
| --- | --- |
| `src/agent/controller/ownership.rs` | The method below |
| `src/tui/state/brain/sessions.rs` | `pub(super) fn controllers(&self) -> impl Iterator<Item = (SessionTabId, &AgentController)>` over `self.tabs` |
| `src/tui/state/brain.rs` | `watched_launches()`, below |
| `src/tui/state/services.rs` | Field `ownership: OwnershipWork`, `AppServicesInit::ownership: Option<Ownership>`, `OwnershipWork::start(init.ownership)` in `new`. Methods `ownership_work(&mut self) -> &mut OwnershipWork`, `const ownership_recovered(&self) -> bool` (`recovery_finished`), `ownership_is_usable(&self) -> bool` (`record_is_usable`), `#[cfg(test)] set_ownership_work_for_test`. |
| `src/tui/app_state/construct.rs` | Pass `ownership: init.ownership.clone()`. The two tests that build `AppServicesInit` pass `None`. |
| `src/tui/runtime/builder.rs` | `Db::open(&command_context.workspace)?.with_ownership(Some(ownership.clone()))`. Keep the reap that follows. It now frees only what nothing protects. |
| `src/tui/runtime/tick.rs` | `TickOwnership` is the first stage and calls `app.tick_ownership()`. On `HeartbeatEvent::Recovered` also call `app.services.ownership_work().run_soon()`. |
| `src/tui/app_manual_session/pending.rs` | In `poll_pending_launches`, right after `drain_retained_failed_controllers()`: `if !self.services.ownership_recovered() { return; }` |
| `src/tui/app_brain/receiver/dispatch.rs` | `RecoveryClaimed(..)` and `Idle`: replace the guard `receiver_enabled` with `receiver_enabled && self.receiver_may_start()`. The arms without a guard that follow already hold the job. |
| Architecture guard | Add `"ownership"` to `SERVICE_FIELDS` |

```rust
impl AgentController {
    /// The running launch, for reading what its hooks reported.
    pub(crate) fn watched_launch(&self) -> Option<WatchedLaunch> {
        self.active_bundle.as_ref().map(|bundle| WatchedLaunch {
            nonce: bundle.launch_nonce().to_owned(),
            frontend: self.frontend.kind(),
            lifecycle_dir: bundle.lifecycle_dir().to_path_buf(),
        })
    }
}
```

```rust
    /// Every tab whose agent runs, with its launch.
    pub(crate) fn watched_launches(&self) -> Vec<(BrainTab, crate::agent::WatchedLaunch)> {
        let main = self.main.iter().map(|main| (BrainTab::Main, main));
        let others = self
            .session_tabs
            .controllers()
            .map(|(id, controller)| (BrainTab::Session(id), controller));
        main.chain(others)
            .filter_map(|(tab, controller)| Some((tab, controller.watched_launch()?)))
            .collect()
    }
```

- [ ] **Step 8: See them pass.** Run the Step 6 commands, `runtest --lib agent::controller::watch`, `runtest --lib state::`, `runtest --lib tui::` and `runtest --test tui_state_aggregates_architecture --test tui_receiver_dispatch_architecture --test module_structure`.

- [ ] **Step 9: Document.** Architecture: the start order, the two recovery passes, the 30 second maintenance and what runs on which thread. Data model: `locked_pid` alone no longer means free. Features: tabs wait as **Starting…** while Brain settles what an ended TUI left behind, and what an open TUI does and says once the record is lost.

- [ ] **Step 10: Commit** with gate G. Version 0.125.8. Subject: `feat(tui): settle what an ended TUI left before starting agents (v0.125.8)`.

### Task 11: A refused switch stops the agent and keeps the tab

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Task 11 implementation adjustment (December 29, 0.125.10).** The actual
Task 8 refusal format and Task 10 versioned receipt reader supersede the sample
reader below. Refusal publication identity is rechecked under the hooks' shared
lock when clearing an obsolete report. Record judgment and controller shutdown
run off the UI thread, fenced by the exact watched launch and admission.
The complete suspended slot stays in cleanup custody. Restoration checks its
handle, kind, Closing phase, and vacant destination before attaching anything;
a late result for a replaced or removed admission never overwrites current state.
Orderly receiver quit cancels absent-cleanup and both delivery workers before
waiting for pending refusal shutdown and ordinary cleanup. An unfinished shutdown
keeps its slot, durable run, and files for retry/restart without bypassing cancellation.
A disconnected judgment worker retries on a later tick because it has returned
no verified decision. This intentionally replaces the sample's Unprotected
fallback on disconnection; a completed ownership error still stops Unprotected.

The continuation adds regressions for late restoration, failed cleanup custody,
worker disconnection, and pending receiver quit. Email and SMS normal-exit and
quit paths cover Claude, Codex, and pi. Main remains reserved through controller
shutdown until the existing TUI-exit release. The architecture aggregate guard
includes the new private refused-stop owner. The crate version is 0.125.10;
the migration threshold stays 0.125.0. Verification follows this task's focused
gates and the existing exact attachment-prompt exclusion, with no full suite,
live provider matrix, actual install/update, or later task activation.

**Task 11 completion (December 29).** Both cancellation regressions failed
behaviorally before the fix: delivery cancellation was skipped, and an uncancelled
absent-cleanup worker released its registration during quit. Both now pass.
The final focused checks pass: ownership workers 10, refusals 38, receiver gate
237, shortcut parity 10, and receiver-cleanup workers 4. Strict release all-target
Clippy passes after resolving the five findings without suppressions. The prior
controller, broader TUI, integration and architecture-boundary evidence is retained;
the affected receiver gate was rerun, and the exact attachment exception and
existing isolated-child helper ignore remain unchanged. Local-only commit gate G
is complete at 0.125.10. No later task or full-milestone gate was activated.

**Files:**
- Create: `src/agent/controller/refusal.rs`, `src/tui/app_ownership/{refusal,stop}.rs`, `src/tui/app_brain/tests/manual_session/refusal.rs`
- Modify: `src/agent/controller/mod.rs`, `src/tui/app_ownership/{mod,worker}.rs`, `src/tui/state/brain/admission.rs`, `src/tui/state/brain.rs`, `src/tui/state/mod.rs`, `src/tui/app_manual_session/{retire,lifecycle,admit,attach}.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/tui/app_brain/launch/session.rs`, `src/tui/app_actions/sessions.rs`, `src/tui/handlers/input.rs`, `src/tui/draw/{mod,brain_panel}.rs`, `src/tasks/shortcuts/table.rs`, `src/tui/action/global.rs`, `docs/{keybindings,features,integrations,glossary}.md`
- Test: `src/tui/app_brain/tests/manual_session.rs`, `src/tui/app_brain/tests/manual_session/{palette,refusal}.rs`, `src/tui/app_brain/tests/manual_session/refusal/{parity,worker}.rs`, `src/tui/app_brain/tests/{receiver_cleanup_worker,receiver_durable_delivery}.rs`, `src/agent/controller/refusal_tests.rs`, `src/tui/app_ownership/refusal/tests.rs`, `tests/tui_state_aggregates_architecture/support/constants.rs`

**Provides:** `AdmissionPhase::Stopped`, `StoppedNote`, `AdmissionRegistry::{set_note, mark_stopped, mark_starting}`, `Stop`, `App::{reopen_stopped_tab, reopen_any_stopped_tab}`.

A stopped tab has no agent. Its conversation stays with this TUI in the workspace database, exactly as for a closed Main today, so closing, quitting and restarting need no new rule.

- [x] **Step 1: Write the failing tests of the decision.** Create both files, tests first:

**File `src/agent/controller/refusal.rs`**

```rust
//! A hook's report that a launch may not have a conversation.

use serde::Deserialize;

use super::watch::{WatchedLaunch, read_private};
use crate::ownership::model::NativeConversation;

const REFUSED: &str = "binding-refused.json";

/// Never enough on its own: the TUI checks the ownership record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) conversation: NativeConversation,
    /// The hook could not use the ownership record at all.
    pub(crate) unavailable: bool,
}

#[derive(Deserialize)]
struct Reason {
    reason: String,
}

impl WatchedLaunch {
    /// Cheap enough for every tick: one `stat`.
    pub(crate) fn was_refused(&self) -> bool {
        self.lifecycle_dir.join(REFUSED).symlink_metadata().is_ok()
    }

    pub(crate) fn refusal(&self) -> Option<Refusal> {
        let report = read_private(&self.lifecycle_dir, REFUSED)?;
        let reason: Reason = serde_json::from_slice(&report).ok()?;
        Some(Refusal {
            conversation: self.conversation(&report)?,
            unavailable: reason.reason == "unavailable",
        })
    }

    /// Remove `refusal` when it no longer says anything, but not a newer one.
    pub(crate) fn forget(&self, refusal: &Refusal) {
        if self.refusal().as_ref() == Some(refusal) {
            let _ = std::fs::remove_file(self.lifecycle_dir.join(REFUSED));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::watch::tests::{launch, write};
    use super::*;

    #[test]
    fn a_refusal_names_the_conversation_and_can_be_forgotten() {
        let directory = tempfile::tempdir().unwrap();
        let launch = launch(&directory);
        assert!(!launch.was_refused());
        let report = |reason: &str| {
            let text = format!(
                r#"{{"launch_nonce":"nonce-1","session_id":"thread-2","reason":"{reason}"}}"#
            );
            write(&directory, REFUSED, &text, 0o600);
            launch.refusal().unwrap()
        };
        let conflict = report("conflict");
        assert_eq!(conflict.conversation.native_id, "thread-2");
        assert!(!conflict.unavailable);
        let unavailable = report("unavailable");
        assert!(unavailable.unavailable);
        launch.forget(&conflict);
        assert!(launch.was_refused());
        launch.forget(&unavailable);
        assert!(!launch.was_refused());
    }
}
```

**File `src/tui/app_ownership/refusal.rs`**

```rust
//! What happens to a launch that may not have the conversation it is in.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::agent::{AgentError, WatchedLaunch};
use crate::ownership::handle::Ownership;
use crate::ownership::service::RefusalVerdict;

/// Why Brain stops an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stop {
    OpenElsewhere {
        workspace: String,
        title: String,
    },
    /// A dead TUI's agent had it, and is stopped now.
    LeftBehind,
    /// Its owner ended before Brain looked.
    FreeNow,
    Protected {
        address: String,
    },
    /// The ownership record could not be used.
    Unprotected,
}

impl Stop {
    /// `reopens`: the tab has an earlier conversation to go back to.
    pub(crate) fn text(&self, reopens: bool) -> String {
        let why = match self {
            Self::OpenElsewhere { workspace, title } => AgentError::ConversationOpen {
                workspace: workspace.clone(),
                title: title.clone(),
            }
            .to_string(),
            Self::LeftBehind => {
                "This conversation was left behind by a TUI that ended. It is free now.".to_owned()
            }
            Self::FreeNow => "This conversation is free now.".to_owned(),
            Self::Protected { address } => AgentError::ConversationProtected {
                address: address.clone(),
                restart: false,
            }
            .to_string(),
            Self::Unprotected => {
                "Brain could not protect this conversation, so it was stopped.".to_owned()
            }
        };
        let next = match self {
            _ if !reopens => "Press Ctrl+X to close.",
            Self::LeftBehind | Self::FreeNow => {
                "Reopen the previous conversation, then switch again."
            }
            _ => "Press Enter to reopen the previous conversation, or Ctrl+X to close.",
        };
        format!("{why} {next}")
    }
}

/// Decide on the record, never on the file alone. `None` keeps the agent.
pub(super) fn judge(ownership: &Ownership, launch: &WatchedLaunch) -> Option<Stop> {
    let refusal = launch.refusal();
    let unavailable = refusal.as_ref().is_some_and(|found| found.unavailable);
    let conversation = refusal
        .as_ref()
        .map(|found| found.conversation.clone())
        .or_else(|| launch.bound())?;
    let verdict = ownership.judge_refusal(&launch.nonce, &conversation);
    let stop = match verdict {
        Ok(RefusalVerdict::Ours) => {
            if let Some(refusal) = &refusal {
                launch.forget(refusal);
            }
            return None;
        }
        Ok(RefusalVerdict::OpenElsewhere { workspace, title }) => {
            Stop::OpenElsewhere { workspace, title }
        }
        Ok(RefusalVerdict::LeftBehind) => Stop::LeftBehind,
        Ok(RefusalVerdict::FreeNow) if unavailable => Stop::Unprotected,
        Ok(RefusalVerdict::FreeNow) => Stop::FreeNow,
        Ok(RefusalVerdict::Protected) => Stop::Protected {
            address: format!(
                "{} {}",
                conversation.frontend.as_str(),
                conversation.native_id
            ),
        },
        Err(error) => {
            crate::logging::log(format!("ownership refusal was not checked: {error:?}"));
            Stop::Unprotected
        }
    };
    Some(stop)
}

/// Judges each refused launch once, on a worker.
#[derive(Default)]
pub(super) struct Refusals {
    judging: Vec<(String, Receiver<Option<Stop>>)>,
    stopped: HashSet<String>,
}

impl Refusals {
    /// Start judging launches with a refusal file.
    pub(super) fn look(&mut self, ownership: &Ownership, launches: &[WatchedLaunch]) {
        for launch in launches {
            let busy = self.judging.iter().any(|(nonce, _)| *nonce == launch.nonce)
                || self.stopped.contains(&launch.nonce);
            if busy || !launch.was_refused() {
                continue;
            }
            let (ownership, launch) = (ownership.clone(), launch.clone());
            self.judging.push((
                launch.nonce.clone(),
                super::worker::in_background("brain-ownership-refusal", move || {
                    judge(&ownership, &launch)
                }),
            ));
        }
    }

    /// Launches to stop now. A worker that died stops its launch: nothing says
    /// the launch may continue.
    pub(super) fn take(&mut self) -> Vec<(String, Stop)> {
        let mut stops = Vec::new();
        self.judging.retain(|(nonce, worker)| {
            let stop = match worker.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => Some(Stop::Unprotected),
                Ok(stop) => stop,
            };
            if let Some(stop) = stop {
                stops.push((nonce.clone(), stop));
            }
            false
        });
        self.stopped
            .extend(stops.iter().map(|(nonce, _)| nonce.clone()));
        stops
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::ownership::model::SessionRole;
    use crate::ownership::test_support as owned;

    const OPEN: &str = "This conversation is already open in family, tab other tab.";
    const REOPEN: &str = "Press Enter to reopen the previous conversation, or Ctrl+X to close.";

    fn launch(home: &tempfile::TempDir, nonce: &str) -> WatchedLaunch {
        let directory = home.path().join(nonce);
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        WatchedLaunch {
            nonce: nonce.to_owned(),
            frontend: crate::agent::AgentKind::Codex,
            lifecycle_dir: directory,
        }
    }

    fn refuse(launch: &WatchedLaunch, id: &str, reason: &str) {
        let path = launch.lifecycle_dir.join("binding-refused.json");
        let text = format!(
            r#"{{"launch_nonce":"{}","session_id":"{id}","reason":"{reason}"}}"#,
            launch.nonce
        );
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn every_reason_says_what_to_do_next() {
        let open = Stop::OpenElsewhere {
            workspace: "family".to_owned(),
            title: "other tab".to_owned(),
        };
        assert_eq!(open.text(true), format!("{OPEN} {REOPEN}"));
        assert_eq!(open.text(false), format!("{OPEN} Press Ctrl+X to close."));
        assert_eq!(
            Stop::LeftBehind.text(true),
            "This conversation was left behind by a TUI that ended. It is free now. Reopen the previous conversation, then switch again."
        );
        assert_eq!(
            Stop::Unprotected.text(true),
            format!("Brain could not protect this conversation, so it was stopped. {REOPEN}")
        );
        let protected = Stop::Protected {
            address: "codex held".to_owned(),
        };
        assert!(
            protected
                .text(true)
                .contains("brain server release codex held")
        );
    }

    #[test]
    fn the_record_decides_and_not_the_file() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let other = owned::ownership(home.path(), "family", true, std::process::id());
        let _mine = mine
            .claim(owned::identity("mine", "ours", SessionRole::Main))
            .unwrap();
        let _other = other
            .claim(owned::identity("other", "held", SessionRole::Main))
            .unwrap();
        let launch = launch(&home, "mine");
        refuse(&launch, "held", "conflict");
        assert_eq!(
            judge(&mine, &launch).unwrap().text(true),
            format!("{OPEN} {REOPEN}")
        );
        refuse(&launch, "nobody", "conflict");
        assert_eq!(judge(&mine, &launch), Some(Stop::FreeNow));
        refuse(&launch, "nobody", "unavailable");
        assert_eq!(judge(&mine, &launch), Some(Stop::Unprotected));
        assert!(launch.was_refused());
        // The launch holds this one, so the file is out of date.
        refuse(&launch, "ours", "conflict");
        assert_eq!(judge(&mine, &launch), None);
        assert!(!launch.was_refused());
        assert_eq!(judge(&mine, &launch), None);
    }

    #[test]
    fn a_launch_is_stopped_once() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let launches = [launch(&home, "quiet"), launch(&home, "refused")];
        refuse(&launches[1], "nobody", "conflict");
        let mut refusals = Refusals::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        let stops = loop {
            refusals.look(&mine, &launches);
            let stops = refusals.take();
            if !stops.is_empty() {
                break stops;
            }
            assert!(Instant::now() < deadline, "timed out");
            std::thread::yield_now();
        };
        assert_eq!(stops, [("refused".to_owned(), Stop::FreeNow)]);
        refusals.look(&mine, &launches);
        assert!(refusals.judging.is_empty());
    }
}
```

Add `pub(crate) mod refusal;` to the controller, and `mod refusal;`, `mod stop;` and `pub(crate) use refusal::Stop;` to `src/tui/app_ownership/mod.rs`. In `worker.rs`, `OwnershipWork` gets the field `refusals: Refusals` (`Refusals::default()` in every constructor, and `recovered_for_test` is no longer `const`), and:

```rust
    /// Launches that a hook refused and that must stop now.
    pub(crate) fn poll_refusals(&mut self, launches: &[WatchedLaunch]) -> Vec<(String, Stop)> {
        if let Some(ownership) = &self.ownership {
            self.refusals.look(ownership, launches);
        }
        self.refusals.take()
    }
```

- [x] **Step 2: Write the failing tests of the tab.** Add `mod refusal;` to `src/tui/app_brain/tests/manual_session.rs`, make `tick_until` in its `ownership.rs` `pub(super)`, and create `src/tui/app_brain/tests/manual_session/refusal.rs`:

```rust
use std::os::unix::fs::PermissionsExt as _;

use super::ownership::tick_until;
use super::*;
use crate::ownership::model::SessionRole;
use crate::tui::state::{AdmissionPhase, StoppedNote};
use ratatui::{Terminal, backend::TestBackend};

const REFUSED: &str = "This conversation is already open in family-2, tab other tab.";

struct Refused {
    temporary: tempfile::TempDir,
    app: App,
    /// Keeps the other TUI's claim.
    _other: crate::ownership::lease::LaunchLease,
}

/// A TUI beside another one that has the conversation `held` open.
fn beside_an_owner(kind: AgentKind) -> Refused {
    let temporary = tempfile::tempdir().unwrap();
    let (app, _ownership) = test_app_with_ownership(&temporary, kind);
    let other = crate::ownership::test_support::ownership(
        &temporary.path().join("ownership-home"),
        "family-2",
        true,
        std::process::id(),
    );
    let mut identity =
        crate::ownership::test_support::identity("other", "held", SessionRole::Main);
    identity.frontend = kind;
    let claim = other.claim(identity).unwrap();
    Refused {
        temporary,
        app,
        _other: claim,
    }
}

/// What the start hook writes when `tab` switches to `held`.
fn refuse(app: &App, tab: BrainTab) {
    let launch = app
        .brain
        .watched_launches()
        .into_iter()
        .find_map(|(found, launch)| (found == tab).then_some(launch))
        .unwrap();
    let path = launch.lifecycle_dir.join("binding-refused.json");
    let text = serde_json::json!({
        "launch_nonce": launch.nonce, "session_id": "held", "reason": "conflict",
    });
    std::fs::write(&path, text.to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn note(app: &App, tab: BrainTab) -> Option<StoppedNote> {
    let entry = app.brain.admissions().find_by_tab(tab)?;
    (entry.phase == AdmissionPhase::Stopped).then(|| entry.note.clone().unwrap())
}

fn screen(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| crate::tui::draw::draw(frame, app))
        .unwrap();
    let cells = &terminal.backend().buffer().content;
    let rows: Vec<String> = cells
        .chunks(120)
        .map(|row| row.iter().map(ratatui::buffer::Cell::symbol).collect())
        .collect();
    rows.join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    let key = Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    assert!(!crate::tui::event_loop::update_application(app, &key));
}

#[test]
fn a_refused_additional_tab_stops_says_why_and_reopens_its_conversation() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    let first = TransportRecording::default();
    app.brain.replace_manual_transport(first.transport());
    app.start_manual_session(name("Taxes"));
    let id = active_additional(app);
    let tab = BrainTab::Session(id);
    let saved = app
        .services
        .manual_sessions(&interactive_scope(app))
        .unwrap();
    let session = saved[0].agent_session.as_str().to_owned();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &session);

    refuse(app, tab);
    tick_until(app, |app| note(app, tab).is_some());
    assert_eq!(first.shutdowns(), 1);
    assert_eq!(app.effective_brain_tab(), Some(tab));
    assert!(app.active_brain_controller().is_none());
    let shown = screen(app);
    let words = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    for expected in ["already open in family-2", "Enter reopen", "^X close"] {
        assert!(words.contains(expected), "missing {expected}:\n{shown}");
    }
    // Only the other TUI's launch is left in the record.
    assert_eq!(owned_launches(&refused.temporary).len(), 1);
    // Typing goes nowhere.
    press(app, KeyCode::Char('x'));
    assert!(note(app, tab).is_some());

    let second = TransportRecording::default();
    app.brain.replace_manual_transport(second.transport());
    press(app, KeyCode::Enter);
    assert_eq!(app.brain.active_phase(tab), Some(AdmissionPhase::Live));
    assert!(second.launch_specs()[0].command.contains(&session));
    assert_eq!(
        app.services.manual_sessions(&interactive_scope(app)).unwrap(),
        saved
    );
}

#[test]
fn a_refused_main_reopens_its_conversation_from_the_palette() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &interactive_scope(app))
        .unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);

    refuse(app, BrainTab::Main);
    tick_until(app, |app| note(app, BrainTab::Main).is_some());
    assert_eq!(
        note(app, BrainTab::Main).unwrap().text,
        format!("{REFUSED} Press Enter to reopen the previous conversation, or Ctrl+X to close.")
    );
    app.focus_tasks();
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    app.retry_failed_session_command();
    assert_eq!(
        app.brain.active_phase(BrainTab::Main),
        Some(AdmissionPhase::Live)
    );
    assert!(second.launch_specs()[0].command.contains(&bound));
}

#[test]
fn a_stopped_tab_closes_like_any_other_and_a_quit_frees_the_rest() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let mut tabs = vec![BrainTab::Main];
    for title in ["Taxes", "Garden"] {
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name(title));
        tabs.push(BrainTab::Session(active_additional(app)));
    }
    for tab in &tabs {
        refuse(app, *tab);
    }
    tick_until(app, |app| tabs.iter().all(|tab| note(app, *tab).is_some()));

    app.select_brain_tab(tabs[1]);
    ctrl_x(app);
    assert_eq!(app.brain.admissions().find_by_tab(tabs[1]), None);
    assert!(app.status.error().is_none());
    let titles: Vec<_> = app
        .services
        .manual_sessions(&interactive_scope(app))
        .unwrap()
        .into_iter()
        .map(|record| record.name.as_str().to_owned())
        .collect();
    assert_eq!(titles, ["Brain", "Garden"]);
    app.release_manual_session_locks().unwrap();
}

#[test]
fn a_refused_skill_tab_only_offers_to_close() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_session_transport(TransportRecording::default().transport());
    app.open_triage_tab();
    let tab = app.effective_brain_tab().unwrap();
    refuse(app, tab);
    tick_until(app, |app| note(app, tab).is_some());
    assert_eq!(
        note(app, tab).unwrap(),
        StoppedNote {
            text: format!("{REFUSED} Press Ctrl+X to close."),
            reopens: false,
        }
    );
    press(app, KeyCode::Enter);
    assert!(note(app, tab).is_some());
    ctrl_x(app);
    assert_eq!(app.brain.admissions().find_by_tab(tab), None);
}

#[test]
fn an_agent_that_does_not_stop_keeps_closing_and_then_shows_why() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("still running");
    app.brain.replace_manual_transport(recording.transport());
    app.start_manual_session(name("Taxes"));
    let tab = BrainTab::Session(active_additional(app));
    refuse(app, tab);
    tick_until(app, |app| {
        app.brain.active_phase(tab) != Some(AdmissionPhase::Live)
    });
    // The retry of retained controllers finishes the stop.
    tick_until(app, |app| note(app, tab).is_some());
    assert_eq!(recording.shutdowns(), 2);
}

#[test]
fn a_refused_receiver_run_ends_like_any_other_exit() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    super::super::receiver_durable_support::accept_email_job(app, &db, "hello", 100);
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());
    app.tick_receiver();
    let tab = BrainTab::Session(app.brain.receiver_run_observations()[0].id);
    refuse(app, tab);
    tick_until(app, |_| recording.shutdowns() == 1);
    assert_eq!(note(app, tab), None);
    assert!(app.brain.receiver_run_observations()[0].exited);
}
```

- [x] **Step 3: See them fail.** Run `runtest --lib tui::app_brain::tests::manual_session::refusal` and `runtest --lib ownership::refusal`. Expected: no `AdmissionPhase::Stopped`, `StoppedNote` or `poll_refusals`.

- [x] **Step 4: Give a tab the stopped phase.** In `admission.rs`, with `StoppedNote` also exported from `src/tui/state/mod.rs`:

```rust
pub(crate) enum AdmissionPhase {
    Starting,
    Live,
    Closing,
    /// Brain stopped its agent. The tab says why.
    Stopped,
}

/// What a stopped tab says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoppedNote {
    pub(crate) text: String,
    /// Enter goes back to the tab's saved conversation.
    pub(crate) reopens: bool,
}
```

`AdmissionRecord` gets `note: Option<StoppedNote>` (`None` where records are made). `mark_live` also sets `note = None`. Next to it:

```rust
    /// Say why a tab is about to stop. Shown once it has stopped.
    pub(crate) fn set_note(&mut self, tab: BrainTab, note: StoppedNote) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.handle.tab == tab) {
            entry.note = Some(note);
        }
    }

    pub(crate) fn mark_stopped(&mut self, tab: BrainTab) {
        self.set_phase(tab, AdmissionPhase::Stopped);
    }

    /// A stopped tab starts again. Other phases do not change.
    pub(crate) fn mark_starting(&mut self, tab: BrainTab) {
        if self
            .find_by_tab(tab)
            .is_some_and(|entry| entry.phase == AdmissionPhase::Stopped)
        {
            self.set_phase(tab, AdmissionPhase::Starting);
        }
    }

    fn set_phase(&mut self, tab: BrainTab, phase: AdmissionPhase) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.handle.tab == tab) {
            entry.phase = phase;
        }
    }
```

- [x] **Step 5: Stop through the existing close paths.** Each one gets a way to keep its tab:

  - **Main.** `MainRetireReason::Refused` joins `ExplicitClose | NormalExit` in both matches of `retire.rs`, so Main's conversation is reserved as after a close. Before `self.brain.take_main()` at the end of `finalize_main_retirement`:

```rust
        if reason == MainRetireReason::Refused {
            let _ = self.brain.take_main_controller_only();
            self.brain.clear_session();
            self.brain.disarm_resume_arrival();
            self.brain.admissions_mut().mark_stopped(BrainTab::Main);
            return true;
        }
```

  - **Additional.** Add `AdditionalRetireKind::KeepTab`. Rename the body of `close_manual_session(id)` to `retire_manual_session(id, kind: AdditionalRetireKind)`, where `kind` replaces its three `AdditionalRetireKind::Close`, and let `close_manual_session` call it with `Close`. First lines of `finalize_additional_retirement`:

```rust
        if matches!(kind, AdditionalRetireKind::KeepTab) {
            // The workspace database keeps the conversation for this tab.
            let _ = self.brain.take_manual_controller_only(tab_id);
            self.brain
                .admissions_mut()
                .mark_stopped(BrainTab::Session(tab_id));
            return Ok(());
        }
```

  - **Skill.** Split `BrainPanelState::remove_skill_session(id)`: a new `detach_skill_session(id)` does everything except removing the admission, and `remove_skill_session` calls it and then removes the admission. The body of `close_skill_session(id)` moves to `retire_skill_session(id, keep_tab: bool) -> bool`, which calls `detach_skill_session`, and `close_skill_session(id)` calls it with `false`. In it, `self.reconcile_brain_after_change(&old_handles)` becomes:

```rust
        if keep_tab && shutdown_failure.is_none() {
            self.brain
                .admissions_mut()
                .mark_stopped(BrainTab::Session(id));
        } else {
            if let Some(handle) = self.brain.admissions().handle_for_tab(BrainTab::Session(id)) {
                self.brain.admissions_mut().remove(handle);
            }
            self.reconcile_brain_after_change(&old_handles);
        }
```

  - `rollback_failed_launch_admission` in `admit.rs` removes an entry whose phase is `Starting` **or** `Stopped`, which is how a stopped skill tab closes.
  - `owned_manual_session_ids` in `brain.rs`: Main counts as owned when its phase is neither `Starting` nor `Stopped`. A stopped Main with a saved conversation is `Reserved` and already counts.
  - `BrainPanelState::rename_manual_session` returns `Ok(())` after renaming the admission when the tab is `Stopped`, because no controller is attached.

- [x] **Step 6: Write `src/tui/app_ownership/stop.rs`:**

```rust
//! Stopping a launch that may not have its conversation, and going back.

use crate::tui::App;
use crate::tui::app_manual_session::{MainRetireReason, ManualLaunchTarget};
use crate::tui::model::BrainTab;
use crate::tui::state::{AdditionalRetireKind, AdmissionKind, AdmissionPhase, StoppedNote};

use super::Stop;

impl App {
    pub(super) fn stop_refused_launch(&mut self, nonce: &str, stop: &Stop) {
        let tab = self
            .brain
            .watched_launches()
            .into_iter()
            .find_map(|(tab, launch)| (launch.nonce == nonce).then_some(tab));
        let Some(record) = tab.and_then(|tab| self.brain.admissions().find_by_tab(tab).cloned())
        else {
            return;
        };
        crate::logging::log(format!(
            "ownership stopped launch={} kind={:?}",
            nonce.get(..8).unwrap_or("?"),
            std::mem::discriminant(stop)
        ));
        let tab = record.handle.tab;
        let reopens = matches!(record.kind, AdmissionKind::Main | AdmissionKind::Manual(_));
        let text = stop.text(reopens);
        self.brain
            .admissions_mut()
            .set_note(tab, StoppedNote { text, reopens });
        match (record.kind, tab) {
            (AdmissionKind::Main, _) => {
                self.retire_main_session(MainRetireReason::Refused);
            }
            (AdmissionKind::Manual(_), BrainTab::Session(id)) => {
                self.retire_manual_session(id, AdditionalRetireKind::KeepTab);
            }
            (AdmissionKind::Skill(_), BrainTab::Session(id)) => {
                self.retire_skill_session(id, true);
            }
            // The receiver sees its child exit and follows its own policy.
            (AdmissionKind::Receiver(_), _) => {
                if let Some(controller) = self.brain.active_controller_mut(tab)
                    && let Err(error) = controller.shutdown()
                {
                    crate::logging::log(format!("refused receiver run did not stop: {error}"));
                }
            }
            (AdmissionKind::Manual(_) | AdmissionKind::Skill(_), BrainTab::Main) => {}
        }
        self.sync_panel_geometry();
    }

    /// Go back to the saved conversation of a stopped tab. `false` when `tab` is
    /// not stopped, or has none.
    pub(in crate::tui) fn reopen_stopped_tab(&mut self, tab: BrainTab) -> bool {
        let Some(entry) = self.brain.admissions().find_by_tab(tab) else {
            return false;
        };
        let reopens = entry.note.as_ref().is_some_and(|note| note.reopens);
        if entry.phase != AdmissionPhase::Stopped || !reopens {
            return false;
        }
        match (entry.kind.clone(), tab) {
            (AdmissionKind::Manual(manual_id), BrainTab::Session(id)) => {
                if let Err(error) = self.reopen_stopped_manual(id, &manual_id) {
                    self.report_manual_launch_error(&error);
                }
            }
            _ => {
                self.open_or_focus_brain(None);
            }
        }
        true
    }

    /// The palette has no tab in hand: the selected one, or else the first.
    pub(in crate::tui) fn reopen_any_stopped_tab(&mut self) -> bool {
        let tabs = self.brain.projected_handles().into_iter().map(|handle| handle.tab);
        let tabs: Vec<_> = self.effective_brain_tab().into_iter().chain(tabs).collect();
        tabs.into_iter().any(|tab| self.reopen_stopped_tab(tab))
    }

    fn reopen_stopped_manual(
        &mut self,
        id: crate::tui::model::SessionTabId,
        manual_id: &crate::manual_session::ManualSessionId,
    ) -> anyhow::Result<()> {
        let scope = self.manual_session_scope();
        let record = self
            .services
            .manual_sessions(&scope)?
            .into_iter()
            .find(|record| record.id == *manual_id)
            .ok_or_else(|| anyhow::anyhow!("manual session mapping was not found"))?;
        // The new launch takes the conversation again, like any saved tab.
        self.services.release_manual_session(manual_id, &scope)?;
        self.select_brain_tab(BrainTab::Session(id));
        self.brain
            .admissions_mut()
            .mark_starting(BrainTab::Session(id));
        self.launch_manual_session(
            ManualLaunchTarget::Additional {
                record,
                tab_id: Some(id),
            },
            None,
        )
    }
}
```

`tick_ownership` ends with:

```rust
        let stops = self.services.ownership_work().poll_refusals(&launches);
        for (nonce, stop) in stops {
            self.stop_refused_launch(&nonce, &stop);
        }
```

A failed reopen follows the rules of any saved tab that cannot start: the tab goes, the message says why, and **Retry failed session** has it.

- [x] **Step 7: Start again from a stopped tab.**

  - `open_or_focus_brain`: `self.brain.admissions_mut().mark_starting(BrainTab::Main);` right before `begin_interactive_session_launch()`. A message for Main then reopens it as well.
  - `attach_additional_manual_controller`: its first branch becomes `if let Some(id) = tab_id.filter(|id| self.brain.active_controller(BrainTab::Session(*id)).is_some())`. A tab without a controller then takes the second branch, which attaches to the same tab.
  - `retry_failed_session_command` starts with `if self.reopen_any_stopped_tab() { return; }`.
  - `handle_brain_key` and `handle_session_tab_key` get the first arm:

```rust
        Some(crate::tui::state::AdmissionPhase::Stopped) => {
            if k.code == crossterm::event::KeyCode::Enter
                && let Some(tab) = app.effective_brain_tab()
            {
                app.reopen_stopped_tab(tab);
            }
            return false;
        }
```

  - `src/tasks/shortcuts/table.rs`: a row in the group of the other brain-panel keys with keys `Enter`, "Reopen the previous conversation of a stopped session" and `commands: &[Global(GlobalAction::RetryFailedSession)]`. `GlobalAction::RetryFailedSession.shortcut()` returns `Some("↵ stopped tab")`. Update its row in `src/tui/app_brain/tests/manual_session/palette.rs`.

- [x] **Step 8: Draw it.** `BrainPanelContext` gets `stopped: Option<StoppedNote>`, filled in `src/tui/draw/mod.rs` from the selected admission when its phase is `Stopped`. In `draw_brain`, after the `starting` branch:

```rust
    } else if let Some(note) = &context.stopped {
        f.render_widget(
            Paragraph::new(note.text.as_str())
                .style(Style::default().fg(Color::Rgb(192, 202, 245)))
                .wrap(ratatui::widgets::Wrap { trim: true })
                .block(Block::default().padding(ratatui::widgets::Padding::uniform(1))),
            term_area,
        );
    }
```

And in the footer, before `None if alive`:

```rust
        None if context.stopped.is_some() => {
            let mut spans = vec![Span::raw(" ")];
            if context.stopped.as_ref().is_some_and(|note| note.reopens) {
                spans.extend([Span::styled("Enter", key), Span::styled(" reopen   ", dim)]);
            }
            spans.extend([Span::styled("^X", key), Span::styled(" close", dim)]);
            Line::from(spans)
        }
```

- [x] **Step 9: See them pass.** Run the Step 3 commands, then `runtest --lib tui::`, `runtest --lib tasks::shortcuts` and `runtest --test tui_construction_boundary --test tui_overlay_architecture`.

- [x] **Step 10: Document.** Keybindings: Enter in a stopped tab. Features: what happens when a tab switches into a conversation that is open elsewhere, for each kind of tab, and the messages. Integrations: `binding-refused.json`. Glossary: *stopped tab*.

- [x] **Step 11: Commit** with gate G. Version 0.125.10. Subject: `feat(tui): stop a tab that switched into an owned conversation (v0.125.10)`.

### Task 12: Control protocol 4

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/server/control/server/live_tuis.rs`, `src/server/control/server/tests/live_tuis.rs`, `tests/support/live_tui.rs`
- Modify: `src/ownership/model.rs`, `src/server/control/{mod,protocol,client,heartbeat,status,server}.rs`, `src/server/control/server/{registration,shared_request}.rs`, `src/server/lifecycle/{mod,lease}.rs`, `src/server/lifecycle/table.rs`, `src/server/lifecycle/table/{mutation,status,transition}.rs`, `src/tui/runtime/builder.rs`, `src/command/server/habits.rs`, `src/startup_migration/compat.rs`, `docs/{architecture,integrations,features,decisions}.md`
- Test: `src/server/lifecycle/table/tests/registration.rs`, `src/server/control/server/tests.rs`, `src/server/receiver/dispatch/tests/late_revocation_{support,runner,runner_support}.rs`, `src/server/receiver/dispatch/tests/late_revocation_sections/control_revocation.rs`, `tests/server_control/{codec,registration,support}.rs`, `tests/server_lifecycle/support.rs`, `tests/receiver_workspace_support/{fixture_support.rs,dual_fixture/server.rs}`, `tests/habits_workspace_routing/{support,takeover}.rs`, `tests/startup_migration/session_grant.rs`

**Implementation status (2026-12-29):** Implemented at 0.125.13 from accepted 0.125.12. Task 12 focused scopes and strict Clippy pass. Epoch 5 and the 0.125.0 ownership threshold are unchanged. The generation-bound TUI-list client also rejects a response from a replacement generation. The receiver crash-recovery control required clearing the runner's separate `XDG_CONFIG_HOME`, matching the fixture's initial process environment; its focused rerun passed without a product change. Unit reviews remain with the coordinator. **Review corrections (0.125.14):** status reports a draining lease as not accepting; local routes compare the registration's own revision, so `StopIngress` no longer fails a completion that is loading; a refused shared registration logs the record error; the replaced-generation test asserts the exact error; `StopIngress` is covered through `apply_shared_until`. The same version fixes a regression from 0.125.0 (72676657): a root that became a symlink after setup is refused only when something must be written. **Second correction (0.125.15):** that decision covers managed startup-migration writes except bundled skills, is made per root, and names the file and the remedy; the log line for a refused registration names no file. **Third correction (0.125.16):** the refusal also covers a missing managed directory, and the docs say that the skill refresh refuses a symlinked root itself.

**Provides:** `LeaseRegistration::tui_id`, `ControlRequest::{StopIngress, LiveTuis}`, `ControlResponse::LiveTuis`, `LiveTui`, `ServerClient::{stop_ingress, live_tuis}`, `HeartbeatWorker::start_owned`, and `own_tui` for the integration tests.

- [x] **Step 1: Give the test fixtures a TUI in the record.** `tests/support/live_tui.rs`:

```rust
//! A running TUI in the ownership record, for tests that register with a server.

use std::path::Path;

use brain::ownership::handle::{Home, Ownership};
use brain::ownership::model::{AgentProcess, TuiId, TuiRow};
use brain::startup_migration::live::{self, LiveGuard};
use brain::workspace::WorkspaceId;

/// The TUI ends when this is dropped.
pub struct OwnedTui {
    pub id: TuiId,
    #[allow(dead_code)] // Only some suites claim conversations.
    pub ownership: Ownership,
    _live: LiveGuard,
}

pub fn own_tui(home: &Path, workspace_id: WorkspaceId, name: &str) -> OwnedTui {
    let live = LiveGuard::register_tui(home, workspace_id, name).expect("live record");
    let row = TuiRow {
        tui_id: TuiId::new(),
        workspace_id: workspace_id.to_string(),
        workspace_name: name.to_owned(),
        brain_version: env!("CARGO_PKG_VERSION").to_owned(),
        process: AgentProcess {
            pid: std::process::id(),
            started: None,
        },
        live_lock: live.lock_name().to_owned(),
        started_at: 1,
        superseded: false,
    };
    let computer = Home::new(home.to_path_buf(), live::lock_held).expect("boot ID");
    let ownership = Ownership::register(computer, row).expect("ownership record");
    OwnedTui {
        id: ownership.tui_id(),
        ownership,
        _live: live,
    }
}
```

Every fixture that acquires a TUI singleton also keeps an `OwnedTui` for the same home, workspace and name, for as long as the singleton, and puts `tui_id: Some(owned.id)` in its registration:

| Fixture | Where the `OwnedTui` lives |
| --- | --- |
| `ControlFixture` in `tests/server_control/support.rs` | Field `owned` |
| `LiveTui` in `tests/server_lifecycle/support.rs` | Field `owned` |
| `register_workspace` in `tests/receiver_workspace_support/fixture_support.rs` and its three callers | New argument `tui_id`. `Fixture` and `AnchorLease` keep the `OwnedTui` next to `_guard`. |
| `register` in `tests/receiver_workspace_support/dual_fixture/server.rs` | The same way |
| `registration` in `tests/habits_workspace_routing/support.rs` and its callers | New argument `tui_id: Option<TuiId>`, kept next to the guards and in `TuiRegistration` |

The background registration in `takeover.rs` and the one in `codec.rs` use `tui_id: None`. `late_revocation_runner.rs` is inside the crate and has the same few lines as `own_tui` with `crate::` paths.

- [x] **Step 2: Write the failing tests.** Append to `src/server/lifecycle/table/tests/registration.rs`:

```rust
#[test]
fn a_stopped_ingress_keeps_its_lease_but_takes_no_messages() {
    let now = Instant::now();
    let mut table = LeaseTable::default();
    let mut registered = lease("family", FAMILY_ID, FAMILY_INGRESS, lease_id(1), now, true);
    registered.tui_id = Some(crate::ownership::model::TuiId::new());
    table.register(registered.clone(), now).unwrap();
    let before = table.authority_revision(family_id());

    table.stop_ingress(lease_id(1), now).unwrap();
    let stopped = table.authority_revision(family_id());
    assert_ne!(stopped, before);
    // Repeating it, a heartbeat and a replayed registration change nothing.
    table.stop_ingress(lease_id(1), now).unwrap();
    table
        .heartbeat(lease_id(1), now, LeaseTiming::PRODUCTION)
        .unwrap();
    table.register(registered, now).unwrap();
    assert_eq!(table.authority_revision(family_id()), stopped);
    assert_eq!(
        table.availability(ingress(FAMILY_INGRESS), now),
        WorkspaceAvailability::Disabled
    );
    let listed = table.live_tuis(now);
    assert_eq!(
        (listed[0].receiver_enabled, listed[0].accepting),
        (true, false)
    );
    assert!(matches!(
        table.stop_ingress(lease_id(2), now),
        Err(LeaseError::LeaseNotLive { .. })
    ));
}
```

`src/server/control/server/tests/live_tuis.rs`, with `mod live_tuis;` in `tests.rs`:

```rust
use std::time::{Duration, Instant};

use super::fixtures::{ingress, lease, workspace_id};
use crate::ownership::model::TuiId;
use crate::server::control::{ControlRequest, ControlResponse, ControlServer, codec};
use crate::server::lifecycle::{LiveTui, ServerGeneration};
use crate::workspace::RegistryStore;

#[test]
fn live_tuis_names_each_tui_without_its_lease_or_ingress() {
    let home = tempfile::tempdir().unwrap();
    let now = Instant::now();
    let generation = ServerGeneration::new();
    let store = RegistryStore::from_path(home.path().join("env.json"));
    let mut server = ControlServer::new(generation, store, home.path().to_path_buf());
    let tui_id = TuiId::new();
    let mut registered = lease(now + Duration::from_secs(30));
    registered.tui_id = Some(tui_id);
    let lease_id = registered.lease_id;
    server.leases.register(registered, now).unwrap();

    let mut list = || server.apply(ControlRequest::LiveTuis { generation }, now);
    let response = list();
    assert_eq!(
        response,
        ControlResponse::LiveTuis {
            generation,
            tuis: vec![LiveTui {
                tui_id,
                workspace_id: workspace_id(),
                workspace_name: "personal".to_owned(),
                tui_pid: std::process::id(),
                receiver_enabled: true,
                accepting: true,
            }],
            omitted: false,
        }
    );
    let text = String::from_utf8(codec::encode(&response).unwrap()).unwrap();
    for private in [lease_id.to_string(), ingress().to_string()] {
        assert!(!text.contains(&private));
    }
}

#[test]
fn a_list_that_does_not_fit_in_one_frame_is_left_out() {
    let generation = ServerGeneration::new();
    let tuis = (0..100)
        .map(|_| LiveTui {
            tui_id: TuiId::new(),
            workspace_id: workspace_id(),
            workspace_name: "w".repeat(64),
            tui_pid: 42,
            receiver_enabled: true,
            accepting: true,
        })
        .collect();
    assert_eq!(
        super::super::live_tuis::response(generation, tuis),
        ControlResponse::LiveTuis {
            generation,
            tuis: Vec::new(),
            omitted: true,
        }
    );
}
```

Append to `tests/server_control/registration.rs`:

```rust
#[test]
fn registration_needs_a_running_tui_in_the_ownership_record() {
    let fixture = ControlFixture::new();
    let home = fixture.temporary.path();
    let mut server = ControlServer::new(
        generation(),
        fixture.registry_store(),
        home.to_path_buf(),
    );
    let mut register = |tui_id| {
        let mut registration = fixture.registration();
        registration.tui_id = tui_id;
        match server.apply(ControlRequest::Register(registration), Instant::now()) {
            ControlResponse::Rejected { message } => message,
            response => format!("{response:?}"),
        }
    };
    assert!(register(None).contains("names no TUI"));
    let unknown = Some(brain::ownership::model::TuiId::new());
    assert!(register(unknown).contains("not in the ownership record"));
    let elsewhere = own_tui(home, brain::workspace::WorkspaceId::new(), "family");
    assert!(register(Some(elsewhere.id)).contains("another workspace or process"));
    let ended = own_tui(home, workspace_id(), "personal");
    let id = ended.id;
    drop(ended);
    assert!(register(Some(id)).contains("has ended"));
    assert!(register(Some(fixture.owned.id)).contains("Accepted"));
    // Without this boot's record no lease is given, not even to that TUI.
    std::fs::remove_file(&fixture.owned.ownership.record_file().path).unwrap();
    assert!(register(Some(fixture.owned.id)).contains("lost its record"));
}
```

Add `LateRevocation::StopIngress` (`"SM-late-stop-ingress"`), with a match arm that is the `Unregister` arm with `ControlRequest::StopIngress`, and in `control_revocation.rs`:

```rust
#[test]
fn stop_ingress_after_final_revalidation_cancels_before_durable_admission() {
    run_late_revocation(LateRevocation::StopIngress);
}
```

In `tests/startup_migration/session_grant.rs`, rename the wire test to `control_protocol_v4_wire_fence_rejects_older_registers_and_allows_snapshot` and add, before the snapshot:

```rust
    // A 0.124 TUI speaks version 3 and must not get a lease.
    let v3_register = json!({
        "protocol_version": 3,
        "request": serde_json::from_str::<serde_json::Value>(&v2_register).unwrap(),
    })
    .to_string();
    assert!(matches!(
        send_raw(&v3_register),
        ControlResponse::Rejected { message } if message.contains("incompatible server control protocol 3")
    ));
```

In the test module of `heartbeat.rs`:

```rust
    #[test]
    fn a_tui_that_lost_its_record_may_not_register_again() {
        use crate::ownership::test_support as owned;

        let home = tempfile::tempdir().unwrap();
        let ownership = owned::ownership(home.path(), "brain", true, std::process::id());
        let clock = OwnedClock(ownership.clone());
        assert!(clock.may_register());
        std::fs::remove_file(&ownership.record_file().path).unwrap();
        assert!(!clock.may_register());
    }
```

And that the worker obeys, appended to `tests/server_lifecycle/recovery.rs`:

```rust
/// Ticks twice for a TUI that may not register.
struct ForbiddenClock(u8);

impl HeartbeatClock for ForbiddenClock {
    fn wait_for_tick(&mut self, _stop: &Receiver<()>) -> bool {
        self.0 += 1;
        self.0 <= 2
    }

    fn may_register(&self) -> bool {
        false
    }

    fn recovery_boundary(&mut self) {
        panic!("it may not look for a server");
    }
}

#[test]
fn a_tui_that_may_not_register_never_starts_another_server() {
    let mut server = RunningServer::start();
    let family = LiveTui::new(
        server.home(),
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000051",
    );
    let registration = family.registration(server.generation);
    server.client.register_generation(&registration).unwrap();
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    let mut worker =
        HeartbeatWorker::start_with_clock(server.client.clone(), registration, ForbiddenClock(0));
    // `shutdown` first waits for the two ticks. A panic would be another error.
    let error = worker.shutdown().unwrap_err();
    assert!(format!("{error:#}").contains("unregistering the TUI lease"), "{error:#}");
    assert_eq!(worker.poll().count(), 0);
    assert!(server.client.connect_existing().is_err());
}
```

Set the protocol pin in `compat.rs` to `4`.

- [x] **Step 3: See them fail.** Run `runtest --lib server::` and `runtest --test server_control --test server_lifecycle`. Expected: no field `tui_id`, no `stop_ingress`, no `LiveTuis`, no `may_register`.

- [x] **Step 4: Extend the protocol.** In `protocol.rs`, `CONTROL_PROTOCOL_VERSION` becomes `4`, `LeaseRegistration` gets the first item below, and the two enums and `generation()` get the others:

```rust
    /// This run of the TUI, as the ownership record lists it. `None` for the
    /// browser-only habits lease.
    pub tui_id: Option<TuiId>,
```

```rust
    // ControlRequest
    /// Keep a lease, but accept no more messages for its workspace.
    StopIngress {
        /// Target process generation.
        generation: ServerGeneration,
        /// Lease that stops accepting.
        lease_id: LeaseId,
    },
    /// List the registered TUIs.
    LiveTuis {
        /// Target process generation.
        generation: ServerGeneration,
    },
```

```rust
    // ControlResponse
    /// Every registered TUI, in workspace-name order.
    LiveTuis {
        /// Current process generation.
        generation: ServerGeneration,
        /// Empty when `omitted`.
        tuis: Vec<LiveTui>,
        /// The list did not fit in one frame.
        omitted: bool,
    },
```

`TuiId` in `src/ownership/model.rs` gets the same two serde implementations as `LeaseId` in `src/server/lifecycle/lease.rs`, with `Self::parse(&value).ok_or_else(|| serde::de::Error::custom("TUI ID must be a UUID"))`. In `lease.rs`, exported from `lifecycle` and `control`:

```rust
/// One registered TUI, without its lease, ingress or path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTui {
    pub tui_id: TuiId,
    pub workspace_id: WorkspaceId,
    pub workspace_name: String,
    pub tui_pid: u32,
    pub receiver_enabled: bool,
    /// Whether the server gives this TUI new messages.
    pub accepting: bool,
}
```

`WorkspaceLease` gets two fields. Every other literal in the crate and in `tests/server_workspace_routing.rs` sets `tui_id: None, draining: false`; the compiler lists them.

```rust
    /// The registered TUI. `None` for a background lease.
    pub tui_id: Option<TuiId>,
    /// Its TUI is quitting: the lease stays, new messages do not reach it.
    pub draining: bool,
```

- [x] **Step 5: Extend the lease table.** `mutation.rs`:

```rust
    /// Stop accepting messages for a lease that is about to end.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::LeaseNotLive`] when the lease is missing or expired.
    pub fn stop_ingress(&mut self, lease_id: LeaseId, now: Instant) -> Result<(), LeaseError> {
        let lease = self
            .live
            .values_mut()
            .find(|lease| lease.lease_id == lease_id && lease.expires_at > now)
            .ok_or(LeaseError::LeaseNotLive { lease_id })?;
        if lease.draining {
            return Ok(());
        }
        let workspace_id = lease.workspace_id;
        // A new revision cancels messages that are already being checked.
        let next_revision = next_authority_revision(&self.authority_revisions, workspace_id)?;
        lease.draining = true;
        self.authority_revisions.insert(workspace_id, next_revision);
        Ok(())
    }
```

`status.rs`:

```rust
    /// Every registered TUI. A background lease has none.
    #[must_use]
    pub(crate) fn live_tuis(&self, now: Instant) -> Vec<LiveTui> {
        let mut tuis = self
            .live
            .values()
            .filter(|lease| lease.expires_at > now)
            .filter_map(|lease| {
                Some(LiveTui {
                    tui_id: lease.tui_id?,
                    workspace_id: lease.workspace_id,
                    workspace_name: lease.canonical_name.to_string(),
                    tui_pid: lease.tui_pid,
                    receiver_enabled: lease.receiver_enabled,
                    accepting: lease.receiver_enabled && !lease.draining,
                })
            })
            .collect::<Vec<_>>();
        tuis.sort_by(|left, right| left.workspace_name.cmp(&right.workspace_name));
        tuis
    }
```

In `availability` the accepting arm becomes `Some(lease) if lease.receiver_enabled && !lease.draining`. `same_registration` also compares `tui_id`.

- [x] **Step 6: Answer the two requests.** `src/server/control/server/live_tuis.rs`, declared in `server.rs` like the other children:

```rust
//! What a registered TUI may change besides its lease, and who is registered.

use std::time::Instant;

use anyhow::Result;

use super::ControlServer;
use crate::server::control::{ControlResponse, codec};
use crate::server::lifecycle::{LeaseId, LiveTui, ServerDecision, ServerGeneration};

impl ControlServer {
    pub(super) fn stop_ingress(
        &mut self,
        lease_id: LeaseId,
        now: Instant,
        deadline: Instant,
    ) -> Result<ServerDecision> {
        for admission in self.admissions_for_lease(lease_id) {
            if !admission.revoke_or_wait_until(deadline, &Instant::now) {
                anyhow::bail!("shared-server control request deadline elapsed");
            }
        }
        self.leases.stop_ingress(lease_id, now)?;
        crate::logging::log("shared-server control op=stop-ingress");
        Ok(ServerDecision::KeepRunning)
    }
}

/// A list too long for one frame is left out. Status then has the ownership
/// record alone.
pub(super) fn response(generation: ServerGeneration, tuis: Vec<LiveTui>) -> ControlResponse {
    let full = ControlResponse::LiveTuis {
        generation,
        tuis,
        omitted: false,
    };
    if codec::encode(&full).is_ok() {
        return full;
    }
    ControlResponse::LiveTuis {
        generation,
        tuis: Vec::new(),
        omitted: true,
    }
}
```

In `server.rs`, `ControlOutcome` gets `LiveTuis(Vec<LiveTui>)`, and:

```rust
            // apply_until
            Ok(ControlOutcome::LiveTuis(tuis)) => live_tuis::response(self.generation, tuis),
            // apply_current
            ControlRequest::StopIngress { lease_id, .. } => {
                ControlOutcome::Decision(self.stop_ingress(lease_id, now, deadline)?)
            }
            ControlRequest::LiveTuis { .. } => ControlOutcome::LiveTuis(self.leases.live_tuis(now)),
```

In `shared_request.rs`, the arm that collects admissions to revoke becomes `ControlRequest::Unregister { lease_id, .. } | ControlRequest::StopIngress { lease_id, .. }`, so waiting for them stays outside the mutex.

- [x] **Step 7: Check a registration against the record.** In `registration.rs`, right after `validate_live_tui(..)?`, `let tui_id = validate_owned_tui(runtime_home, registration)?;`, and the lease gets `tui_id: Some(tui_id), draining: false`. The background lease gets `None` and `false`.

```rust
/// The ownership record lists this TUI, and it still runs.
fn validate_owned_tui(runtime_home: &Path, registration: &LeaseRegistration) -> Result<TuiId> {
    const UNKNOWN: &str = "this TUI is not in the ownership record";
    let tui_id = registration
        .tui_id
        .context("this registration names no TUI")?;
    let boot_id = crate::ownership::process::boot_id().context("reading the boot ID")?;
    let record = crate::ownership::schema::Record::open_read_only(runtime_home, &boot_id)?
        .context(UNKNOWN)?;
    let tui = record
        .contents()?
        .tuis
        .into_iter()
        .find(|tui| tui.tui_id == tui_id)
        .context(UNKNOWN)?;
    if tui.workspace_id != registration.workspace_id.to_string()
        || tui.process.pid != registration.tui_pid
    {
        anyhow::bail!("the ownership record lists this TUI with another workspace or process");
    }
    if crate::startup_migration::live::lock_held(runtime_home, &tui.live_lock) != Some(true) {
        anyhow::bail!("this TUI has ended");
    }
    Ok(tui_id)
}
```

- [x] **Step 8: Use it from the TUI.** `client.rs` and `status.rs`:

```rust
    /// Keep the lease, but take no more messages.
    ///
    /// # Errors
    ///
    /// Returns an error when the server is gone, stale, or rejects it.
    pub fn stop_ingress(
        &self,
        generation: ServerGeneration,
        lease_id: LeaseId,
    ) -> Result<ServerDecision> {
        response_decision(self.request(&ControlRequest::StopIngress {
            generation,
            lease_id,
        })?)
    }
```

```rust
    /// The registered TUIs, and whether the list was too long to send.
    ///
    /// # Errors
    ///
    /// Returns an error when the server is gone or has been replaced.
    pub fn live_tuis(&self, generation: ServerGeneration) -> Result<(Vec<LiveTui>, bool)> {
        match self.request(&ControlRequest::LiveTuis { generation })? {
            ControlResponse::LiveTuis { tuis, omitted, .. } => Ok((tuis, omitted)),
            ControlResponse::StaleGeneration => {
                anyhow::bail!("shared brain server generation changed while listing TUIs")
            }
            response => anyhow::bail!("unexpected shared-server TUI list: {response:?}"),
        }
    }
```

`client.rs` has 397 lines, so move `heartbeat`, `refresh_enabled*`, `unregister*` and `stop_ingress` to a new child `src/server/control/client/lease.rs`. `register_server_lease` takes `ownership: &Ownership`, sets `tui_id: Some(ownership.tui_id())` and ends with `HeartbeatWorker::start_owned(client, registration, ownership.clone())`. `habits.rs` sets `tui_id: None`. In `heartbeat.rs`:

```rust
// In `trait HeartbeatClock`, after `wait_for_tick`.
    /// Whether this TUI may take a new lease when its server is gone.
    fn may_register(&self) -> bool {
        true
    }
```

```rust
/// Production schedule of a TUI in the ownership record. Without the record
/// nothing says what this computer protects, so a TUI that lost it takes no new
/// lease. It keeps the lease it has.
struct OwnedClock(Ownership);

impl HeartbeatClock for OwnedClock {
    fn wait_for_tick(&mut self, stop: &Receiver<()>) -> bool {
        IntervalHeartbeatClock.wait_for_tick(stop)
    }

    fn may_register(&self) -> bool {
        self.0.record_file().require_current().is_ok()
    }
}
```

```rust
                // In the loop, right before `clock.recovery_boundary()`.
                if !clock.may_register() {
                    continue;
                }
```

```rust
    /// `start` for a TUI that is in the ownership record.
    #[must_use]
    pub(crate) fn start_owned(
        client: ServerClient,
        registration: LeaseRegistration,
        ownership: Ownership,
    ) -> Self {
        Self::start_with_clock(client, registration, OwnedClock(ownership))
    }
```

- [x] **Step 9: See them pass.** Run the Step 3 commands, then `runtest --test server_lifecycle --test habits_workspace_routing --test receiver_workspace_isolation --test server_workspace_routing --test startup_migration` and `runtest --lib startup_migration::compat`.

- [x] **Step 10: Document.** Architecture and integrations: protocol 4, what a registration is checked against, and that the server never decides who owns a conversation. Features: replace the protocol 3 wording at "The shared control protocol carries an exact version". Decisions: why the server only reads the record, and why a TUI without it takes no new lease.

- [x] **Step 11: Commit** with gate G. Version 0.125.13. Subject: `feat(server): register TUIs by identity with control protocol 4 (v0.125.13)`.

### Task 13: The receiver waits for the server, and a quit keeps its lease until agents have stopped

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Modify: `src/server/control/heartbeat.rs`, `src/tui/receiver/runtime.rs`, `src/tui/app_ownership/mod.rs`, `src/tui/runtime/{mod,shutdown,tick}.rs`, `docs/{architecture,features,integrations,decisions}.md`
- Test: `tests/server_lifecycle/recovery.rs`, `src/tui/app_brain/tests/manual_session/ownership.rs`

**Implementation status (2026-12-29):** Implemented at 0.125.17 from accepted 0.125.16. The version named here was already used. Differences from the text below: the health stage of the tick is the function `drain_server_health`, so that a test can check that the receiver follows the heartbeat without running the whole tick, which reads this computer's logs. Three tests are new: a server elected during a quit is told to send no messages, the receiver learns that the server is gone, and a quit without a server stops its agents before it gives up the lease. The senders in `Stepped` come before its worker, because a failed assertion otherwise waits for the worker forever.

**Review follow-ups (2026-12-29, 0.125.19):** A job that was being prepared when the server disappeared goes back to the queue without a counted attempt. Its claim and launch deadline ended during the outage before. While only the ownership record is lost, the run stays and both deadlines are renewed. A `StopIngress` that the server refused is repeated after the next heartbeat. Refused control requests are logged with their name, also stale and late ones and refused refreshes. The two recovery tests that allowed one attempt of 4 seconds now retry or have a longer limit, through `ServerClient::with_registration_timeout`. Not changed: a recovery's own five-minute window still ends it in a longer outage.

**Provides:** `HeartbeatWorker::{registered, stop_ingress}`, `ReceiverRuntime::{server_registered, set_server_registered}`, the final quit order.

- [x] **Step 1: Write the failing tests of the worker.** Append to `tests/server_lifecycle/recovery.rs`:

```rust
/// Ticks when told, and reports every step.
struct StepClock {
    tick: Receiver<()>,
    waiting: std::sync::mpsc::Sender<()>,
    recovering: std::sync::mpsc::Sender<()>,
    recover: Receiver<()>,
}

impl HeartbeatClock for StepClock {
    fn wait_for_tick(&mut self, _stop: &Receiver<()>) -> bool {
        let _ = self.waiting.send(());
        self.tick.recv().is_ok()
    }

    fn recovery_boundary(&mut self) {
        let _ = self.recovering.send(());
        let _ = self.recover.recv();
    }
}

struct Stepped {
    server: RunningServer,
    family: LiveTui,
    worker: HeartbeatWorker,
    tick: std::sync::mpsc::Sender<()>,
    waiting: Receiver<()>,
    recovering: Receiver<()>,
    recover: std::sync::mpsc::Sender<()>,
}

const STEP: Duration = Duration::from_secs(10);

fn stepped() -> Stepped {
    let server = RunningServer::start();
    let family = LiveTui::new(
        server.home(),
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000041",
    );
    let registration = family.registration(server.generation);
    server.client.register_generation(&registration).unwrap();
    let (tick, tick_rx) = std::sync::mpsc::channel();
    let (waiting_tx, waiting) = std::sync::mpsc::channel();
    let (recovering_tx, recovering) = std::sync::mpsc::channel();
    let (recover, recover_rx) = std::sync::mpsc::channel();
    let worker = HeartbeatWorker::start_with_clock(
        server.client.clone(),
        registration,
        StepClock {
            tick: tick_rx,
            waiting: waiting_tx,
            recovering: recovering_tx,
            recover: recover_rx,
        },
    );
    waiting.recv_timeout(STEP).unwrap();
    Stepped {
        server,
        family,
        worker,
        tick,
        waiting,
        recovering,
        recover,
    }
}

#[test]
fn a_tui_counts_as_registered_only_while_the_server_has_it() {
    let mut stepped = stepped();
    assert!(stepped.worker.registered());
    stepped.server.child.kill().unwrap();
    stepped.server.child.wait().unwrap();
    stepped.tick.send(()).unwrap();
    stepped.recovering.recv_timeout(STEP).unwrap();
    assert!(!stepped.worker.registered());
    stepped.recover.send(()).unwrap();
    stepped.waiting.recv_timeout(STEP).unwrap();
    assert!(stepped.worker.registered());
    drop(stepped.tick);
    stepped.worker.shutdown().unwrap();
}

#[test]
fn a_quitting_tui_takes_no_messages_and_never_starts_another_server() {
    let mut stepped = stepped();
    stepped.worker.stop_ingress().unwrap();
    let (tuis, _) = stepped
        .server
        .client
        .live_tuis(stepped.server.generation)
        .unwrap();
    assert_eq!(tuis[0].tui_id, stepped.family.owned.id);
    assert!(!tuis[0].accepting);

    stepped.server.child.kill().unwrap();
    stepped.server.child.wait().unwrap();
    drop(stepped.recover);
    stepped.tick.send(()).unwrap();
    stepped.waiting.recv_timeout(STEP).unwrap();
    assert!(stepped.recovering.try_recv().is_err());
    assert_eq!(stepped.worker.poll().count(), 0);
    assert!(stepped.server.client.connect_existing().is_err());
    // A missing server is not a reason to wait.
    assert!(stepped.worker.stop_ingress().is_err());
    drop(stepped.tick);
    assert!(stepped.worker.shutdown().is_err());
}
```

`LiveTui.owned` becomes `pub(super)`.

- [x] **Step 2: Write the failing tests of the TUI.** Append to `src/tui/app_brain/tests/manual_session/ownership.rs`:

```rust
#[test]
fn a_waiting_message_is_not_started_while_the_server_does_not_have_this_tui() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    super::super::receiver_durable_support::accept_email_job(&app, &db, "hello", 100);
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    app.receiver.set_server_registered(false);
    app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    app.receiver.set_server_registered(true);
    app.tick_receiver();
    assert_eq!(recording.launch_specs().len(), 1);
    // A running answer is not interrupted by a lost server.
    app.receiver.set_server_registered(false);
    app.tick_receiver();
    assert_eq!(recording.shutdowns(), 0);
}
```

In `shutdown.rs`, `orderly_shutdown_preserves_resource_order_and_runs_only_once` expects:

```rust
            vec![
                ShutdownStage::StopIngress,
                ShutdownStage::ShutdownReceiverRuntime,
                ShutdownStage::ShutdownAgentControllers,
                ShutdownStage::ReleaseSessionLocks,
                ShutdownStage::LeaveOwnership,
                ShutdownStage::StopServerLease,
                ShutdownStage::StopPeriodicPuller,
                ShutdownStage::StopWatcher,
                ShutdownStage::ReleaseSyncLease,
                ShutdownStage::RestoreTerminal,
            ]
```

- [x] **Step 3: See them fail.** Run `runtest --test server_lifecycle recovery`, `runtest --lib tui::app_brain::tests::manual_session::ownership` and `runtest --lib tui::runtime::shutdown`. Expected: no `registered`, `stop_ingress`, `set_server_registered` or `StopIngress`.

- [x] **Step 4: Let the worker know what it is doing.** In `heartbeat.rs`, shared with the thread as `Arc<Link>` in a field `link`:

```rust
/// What the TUI and its heartbeat thread tell each other.
#[derive(Default)]
struct Link {
    /// The server does not have this TUI right now.
    lost: AtomicBool,
    /// The TUI is quitting: renew the lease, but never look for a new server.
    closing: AtomicBool,
}
```

In the loop, `link.lost.store(false, SeqCst)` in the `Current` branch. After a failed heartbeat, instead of the `may_register` check alone:

```rust
                link.lost.store(true, Ordering::SeqCst);
                if link.closing.load(Ordering::SeqCst) || !clock.may_register() {
                    continue;
                }
```

After a successful recovery stored the new generation:

```rust
                        // `stop_ingress` sets `closing` before it reads the
                        // generation, so one of the two always tells this server.
                        if link.closing.load(Ordering::SeqCst) {
                            let _ = worker_client
                                .stop_ingress(recovered, worker_registration.lease_id);
                        }
                        link.lost.store(false, Ordering::SeqCst);
```

```rust
    /// Whether the last exchange with the server succeeded.
    #[must_use]
    pub fn registered(&self) -> bool {
        !self.link.lost.load(Ordering::SeqCst)
    }

    /// First step of a quit: take no more messages, keep the lease. Waits at
    /// most as long as one control request, 2 seconds.
    ///
    /// # Errors
    ///
    /// Returns an error when no server has this lease.
    pub fn stop_ingress(&self) -> Result<()> {
        self.link.closing.store(true, Ordering::SeqCst);
        let generation = *self
            .generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.client
            .stop_ingress(generation, self.registration.lease_id)
            .context("stopping new messages for this TUI")?;
        Ok(())
    }
```

- [x] **Step 5: Hold the receiver.** `ReceiverRuntime` gets `server_registered: bool`, `true` in `new` because a TUI registers before it builds the app, with `const fn server_registered(&self) -> bool` and `const fn set_server_registered(&mut self, registered: bool)`. `App::receiver_may_start` becomes:

```rust
        self.services.ownership_recovered()
            && self.services.ownership_is_usable()
            && self.receiver.server_registered()
```

First line of `RecurringStage::DrainServerHealthEvents` in `tick.rs`: `app.receiver.set_server_registered(server_lease.registered());`. It runs before `TickReceiver`.

- [x] **Step 6: Quit in the new order.** `ShutdownStage::StopIngress` is new, and `SHUTDOWN_ORDER` is the list from Step 2. In `mod.rs`:

```rust
                ShutdownStage::StopIngress => {
                    if let Some(server_lease) = self.server_lease.as_ref()
                        && let Err(error) = server_lease.stop_ingress()
                    {
                        // Without a server no message can arrive either.
                        crate::logging::log(format!("ingress was not stopped: {error:#}"));
                    }
                }
```

`_live` stays declared after every other field except the singleton, so the live lock is still dropped last.

- [x] **Step 7: See them pass.** Run the Step 3 commands, then `runtest --lib tui::runtime`, `runtest --lib tui::app_brain::tests` and `runtest --test tui_receiver_runtime_architecture`.

- [x] **Step 8: Document.** Architecture and integrations: the quit order (integrations says today that a TUI unregisters before its agents stop) and the `registered` rule. Features: a waiting message starts only once this TUI is registered, a running answer continues. Decisions: replace the paragraph that explains why the server unregisters first.

- [x] **Step 9: Commit** with gate G. Version 0.125.17. Subject: `feat(tui): keep the lease until agents have stopped (v0.125.17)`.

## Phase C: What people see

### Task 14: Clear a stuck conversation

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

`brain server release`, the palette's **Clear a stuck session** and `brain killall` all use `Home::{stuck, release, clear_all}` from Task 5. None of them can clear a conversation without proof (H1).

**Never run `brain killall`, in a test or by hand.** It stops every Brain server on the computer, whatever `HOME` is, and this Mac may be running the real one. Its new part is tested through `Home::clear_all`.

**Files:**
- Create: `src/command/server/release.rs`, `src/tui/app_ownership/clear.rs`, `src/tui/palette/stuck.rs`, `src/tui/app_actions/stuck_sessions.rs`, `src/tui/app_brain/tests/manual_session/clear_stuck.rs`
- Modify: `src/cli/server.rs`, `src/command/server/{mod,lifecycle,killall}.rs`, `src/workspace/bootstrap_policy.rs`, `src/tui/app_ownership/{mod,worker}.rs`, `src/tui/action/global.rs`, `src/tui/palette/mod.rs`, `src/tui/palette/command/{catalog,naming}.rs`, `src/tui/app_actions/{mod,global}.rs`, `src/tui/overlay/mod.rs`, `src/tui/event_loop/modal_route.rs`, `src/tui/handlers/{mod,overlay}.rs`, `src/tui/draw_palette.rs`, `src/tui/draw/mod.rs`, `src/tui/app_brain/tests/manual_session.rs`, `src/tui/app_brain/tests/manual_session/palette.rs`, `docs/{features,keybindings,integrations,decisions,glossary}.md`
- Test: `src/command/server/release_tests.rs`, and the files above that hold their own tests

**Implementation status (2026-12-29):** Implemented at 0.126.0 from accepted 0.125.20. Differences from the text below:

- The picker hands over the whole `StuckSession`, not its `Target`, and `Clearing::clear` agrees to stop an agent only when the chosen row said so (`Reason::AgentRunning`). With `|_| true`, an agent listed as "may still be running" could be stopped without anybody agreeing. When it turns out to run, the list opens again.
- A refusal or a failure goes to the error banner, not to the one-line flash. The flash does not wrap and cut off "Restart this computer". The log gets no tab title.
- `redact_argv` shortens the session ID of `brain server release`, because `main.rs` logs every argument and the spec allows 8 characters of an ID in a log. That adds `src/logging/{error_fmt,tests}.rs` to the files.

Review corrections at 0.126.1, which also differ from the text below:

- A picker row starts with its state, shows both ends of the ID or `launch:<8 characters>`, and ends with the workspace. At 80 columns, a long workspace name cut off "choosing it stops it".
- A key after the command or the choice keeps the picker closed. An Enter meant for an agent could confirm the first row.
- A success removes the banner that this command left.
- A prompt that cannot open or read `/dev/tty` prints the command that works and exits 2, not "Nothing changed." with 0.
- `clear_conversations` takes `&Home`, the output and the theme, and has tests in `src/command/server/killall_clear_tests.rs`. It prints what `clear_all` returns even if nothing was stuck at the first look, names each conversation, and suggests no command for one that needs a restart.

**Provides:** `command::server::release::{run, computer}`, `ServerAction::Release`, `GlobalAction::ClearStuckSession`, `ClearStep`, `StuckSessionPicker`.

- [x] **Step 1: Write the failing tests of the command.** `plan_file` this file, and create `src/command/server/release.rs` with only `#[cfg(test)] #[path = "release_tests.rs"] mod tests;`. Add `mod release;` to `src/command/server/mod.rs`.

**File `src/command/server/release_tests.rs`**

```rust
use std::path::Path;

use super::*;
use crate::ownership::model::SessionRole;
use crate::ownership::schema::ownership_dir;
use crate::ownership::test_support as owned;

/// Runs the command. `answers` is what a person types, or `None` without a
/// terminal.
fn run_with(
    home: &Path,
    target: Option<&str>,
    yes: bool,
    answers: Option<&[&str]>,
) -> (u8, String) {
    let computer = owned::computer(home);
    let mut answers = answers.map(|answers| answers.iter().copied());
    let terminal = answers.is_some();
    let mut ask = |_: &str| Ok(answers.as_mut().and_then(Iterator::next).map(str::to_owned));
    let mut out = Vec::new();
    let mut command = Command {
        computer: &computer,
        yes,
        ask: if terminal { Some(&mut ask) } else { None },
        out: &mut out,
        theme: Theme::dark(false),
    };
    let code = match target {
        Some(id) => command.clear(&Target::parse(AgentKind::Codex, id)),
        None => command.choose(),
    }
    .unwrap();
    (code, String::from_utf8(out).unwrap())
}

/// An ended TUI of `family` whose agent still runs conversation `a`.
fn leftover(home: &Path) -> owned::Guarded {
    let mut lease = owned::ended(home, "family")
        .claim(owned::identity("one", "a", SessionRole::Main))
        .unwrap();
    owned::Guarded::start(home, &mut lease, "one")
}

#[test]
fn with_nothing_to_clear_it_says_so_and_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    for answers in [None, Some(&["1"][..])] {
        assert_eq!(
            run_with(home.path(), None, false, answers),
            (0, "Nothing to clear.\n".to_owned())
        );
    }
    assert!(!ownership_dir(home.path()).exists());
    assert!(!home.path().join(".config").exists());
}

#[test]
fn without_a_terminal_it_prints_the_exact_commands_and_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    assert_eq!(
        run_with(home.path(), None, false, None),
        (
            2,
            "\
Needs attention
  1. family  codex a
     Its TUI ended and its agent is still running.
     brain server release codex a
"
            .to_owned()
        )
    );
    assert_eq!(
        run_with(home.path(), Some("a"), false, None),
        (
            2,
            "Its agent is still running. To stop it, run:\n  brain server release codex a --yes\n"
                .to_owned()
        )
    );
    assert!(agent.is_running());
}

#[test]
fn a_person_chooses_one_and_agrees() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    let (code, text) = run_with(home.path(), None, false, Some(&["1", "no"]));
    assert_eq!(code, 0);
    assert!(text.ends_with("Nothing changed.\n"), "{text}");
    assert!(agent.is_running());

    let (code, text) = run_with(home.path(), None, false, Some(&["7", "1", "y"]));
    assert_eq!(code, 0);
    assert!(!agent.is_running());
    assert!(
        text.ends_with(
            "Type a number from 1 to 1.\nStopping the agent...\n\
             Cleared. The conversation can be opened again.\n"
        ),
        "{text}"
    );
    assert_eq!(run_with(home.path(), None, false, None).0, 0);
}

#[test]
fn yes_skips_the_question_and_never_overrides_a_refusal() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    assert_eq!(run_with(home.path(), Some("a"), true, None).0, 0);
    assert!(!agent.is_running());

    owned::ended(home.path(), "family")
        .claim(owned::identity("two", "b", SessionRole::Main))
        .unwrap()
        .mark_spawning()
        .unwrap();
    let (code, text) = run_with(home.path(), Some("b"), true, None);
    assert_eq!(code, 1);
    assert!(text.contains("Restart this computer"), "{text}");
    assert_eq!(run_with(home.path(), None, true, None).0, 2);
}
```

In the tests of `src/cli/server.rs`:

```rust
    #[test]
    fn server_release_takes_both_words_or_none() {
        for arguments in [
            vec!["brain", "server", "release"],
            vec!["brain", "server", "release", "--yes"],
            vec!["brain", "server", "release", "codex", "0199b3f0"],
            vec!["brain", "server", "release", "pi", "launch:01234567", "--yes"],
        ] {
            let cli = Cli::try_parse_from(&arguments)
                .unwrap_or_else(|error| panic!("{arguments:?}: {error}"));
            assert!(!crate::workspace::is_read_only_status(&cli), "{arguments:?}");
        }
        for arguments in [
            vec!["brain", "server", "release", "codex"],
            vec!["brain", "server", "release", "gemini", "0199b3f0"],
            vec!["brain", "server", "release", "codex", "0199b3f0", "--force"],
        ] {
            assert!(Cli::try_parse_from(&arguments).is_err(), "{arguments:?}");
        }
    }
```

- [x] **Step 2: See them fail.** Run `runtest --lib command::server::release` and `runtest --lib cli::server`. Expected: `Command` and `Home` are not in scope, and `release` is not a subcommand.

- [x] **Step 3: Write the command.** `plan_file` this file:

**File `src/command/server/release.rs`**

```rust
//! `brain server release`.

use std::io::{IsTerminal as _, Write};

use anyhow::{Context as _, Result};

use crate::agent::AgentKind;
use crate::ownership::handle::Home;
use crate::ownership::release::{Released, Target, address};
use crate::startup_migration::live;
use crate::theme::Theme;

/// This computer, for the commands that work on all of it.
pub(super) fn computer() -> Result<Home> {
    Home::new(crate::startup_migration::home_dir()?, live::lock_held)
        .context("Brain could not tell when this computer started")
}

/// Asks a person. `None` means there is nobody to ask.
type Ask<'a> = &'a mut dyn FnMut(&str) -> Result<Option<String>>;

/// Returns the exit code.
pub(crate) fn run(frontend: Option<AgentKind>, session_id: Option<&str>, yes: bool) -> Result<u8> {
    let terminal = std::io::stdin().is_terminal();
    let mut ask = |question: &str| {
        if terminal {
            crate::command::configuration::prompt_tty_line(question)
        } else {
            Ok(None)
        }
    };
    let computer = computer()?;
    let mut out = std::io::stdout().lock();
    let mut command = Command {
        computer: &computer,
        yes,
        ask: terminal.then_some(&mut ask),
        out: &mut out,
        theme: Theme::active(),
    };
    match frontend.zip(session_id) {
        Some((frontend, id)) => command.clear(&Target::parse(frontend, id)),
        None => command.choose(),
    }
}

struct Command<'a> {
    computer: &'a Home,
    yes: bool,
    ask: Option<Ask<'a>>,
    out: &'a mut dyn Write,
    theme: Theme,
}

impl Command<'_> {
    fn choose(&mut self) -> Result<u8> {
        let (sessions, theme) = (self.computer.stuck()?, self.theme);
        if sessions.is_empty() {
            writeln!(self.out, "{}", Released::NothingThere.message())?;
            return Ok(0);
        }
        writeln!(self.out, "{}", theme.warning("Needs attention"))?;
        for (index, session) in sessions.iter().enumerate() {
            writeln!(
                self.out,
                "{:>3}. {}  {}\n     {}",
                index + 1,
                theme.value(&session.workspace),
                session.address,
                session.reason.text(),
            )?;
            if self.ask.is_none() {
                let command = format!("brain server release {}", session.address);
                writeln!(self.out, "     {}", theme.accent(&command))?;
            }
        }
        let Some(ask) = &mut self.ask else {
            return Ok(2);
        };
        let question = theme.prompt("Clear which one? Number, or Enter to leave: ");
        loop {
            let answer = ask(&question)?.unwrap_or_default();
            if answer.trim().is_empty() {
                writeln!(self.out, "{}", Released::Declined.message())?;
                return Ok(0);
            }
            let number = answer.trim().parse::<usize>().ok();
            if let Some(session) = number.and_then(|n| sessions.get(n.checked_sub(1)?)) {
                let target = session.target.clone();
                return self.clear(&target);
            }
            writeln!(self.out, "Type a number from 1 to {}.", sessions.len())?;
        }
    }

    fn clear(&mut self, target: &Target) -> Result<u8> {
        let (yes, theme, ask, out) = (self.yes, self.theme, &mut self.ask, &mut self.out);
        let mut nobody_to_ask = None;
        let released = self.computer.release(target, &mut |owner| {
            let agreed = yes
                || ask.as_mut().map_or_else(
                    || {
                        nobody_to_ask = Some(address(owner));
                        false
                    },
                    |ask| {
                        ask(&theme.prompt(&format!(
                            "The {} agent of {} is still running. Stop it and clear its \
                             conversation? [y/N] ",
                            owner.launch.frontend.as_str(),
                            owner.tui.workspace_name,
                        )))
                        .is_ok_and(|answer| answer.is_some_and(|answer| is_yes(&answer)))
                    },
                );
            if agreed {
                let _ = writeln!(out, "{}", theme.muted("Stopping the agent..."));
            }
            agreed
        })?;
        if let Some(address) = nobody_to_ask {
            let command = format!("brain server release {address} --yes");
            writeln!(self.out, "Its agent is still running. To stop it, run:")?;
            writeln!(self.out, "  {}", theme.accent(&command))?;
            return Ok(2);
        }
        let message = released.message();
        let message = match &released {
            Released::Cleared => theme.success(&message),
            other if other.exit_code() == 0 => message,
            _ => theme.warning(&message),
        };
        writeln!(self.out, "{message}")?;
        Ok(released.exit_code())
    }
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
```

The spec leaves one case open: a running agent, no `--yes` and nobody to ask. The command then stops nothing, prints the same command with `--yes`, and exits 2, like the list.

In `src/cli/server.rs`, a variant of `ServerAction` and its parser:

```rust
    /// Clear a conversation that an ended TUI still holds.
    ///
    /// Clears it only when its agent is proven stopped. Without arguments it
    /// lists what needs attention.
    Release {
        /// claude, codex or pi.
        #[arg(value_parser = parse_frontend, requires = "session_id")]
        frontend: Option<crate::agent::AgentKind>,
        /// The session ID, or launch:<8 characters>, as `brain server status` shows it.
        session_id: Option<String>,
        /// Stop the agent without asking.
        #[arg(long)]
        yes: bool,
    },
```

```rust
fn parse_frontend(value: &str) -> Result<crate::agent::AgentKind, String> {
    crate::agent::AgentKind::parse_exact(value).ok_or_else(|| {
        let known = crate::agent::AgentKind::ALL.map(crate::agent::AgentKind::as_str);
        format!("choose one of {}", known.join(", "))
    })
}
```

In `src/workspace/bootstrap_policy.rs`, `ServerAction::Release { .. } => Invocation::Server`. In `lifecycle.rs`:

```rust
        ServerAction::Release {
            frontend,
            session_id,
            yes,
        } => {
            crate::logging::log("server release");
            match super::release::run(*frontend, session_id.as_deref(), *yes)? {
                0 => Ok(()),
                code => Err(crate::command::tasks::RenderedExit(i32::from(code)).into()),
            }
        }
```

`main.rs` already turns `RenderedExit` into that exit code without printing anything.

- [x] **Step 4: See them pass.** Run the Step 2 commands. Expected: 4 tests in `release`, and all of `cli::server`.

- [x] **Step 5: `brain killall` stops the agents too.** In `killall.rs`, replace the early `return Ok(())` with `return clear_conversations(theme);`, end the function with `clear_conversations(theme)` instead of `Ok(())`, and add:

```rust
/// Stop the agents that ended TUIs left behind, and name what cannot be proven
/// stopped. Runs even when no Brain process was found. This signals nobody: each
/// agent's guard is asked to stop it. A lost record is an error with its message.
fn clear_conversations(theme: Theme) -> Result<()> {
    let computer = super::release::computer()?;
    if computer.stuck()?.is_empty() {
        // Drops what is already proven stopped, without a word.
        computer.clear_all()?;
        return Ok(());
    }
    println!("{}", theme.info("Stopping the agents they left..."));
    let left = computer.clear_all()?;
    if left.is_empty() {
        println!("{}", theme.success("Their conversations can be opened again."));
        return Ok(());
    }
    println!("{}", theme.warning("These conversations are still protected:"));
    for session in &left {
        println!("  {}  {}", theme.value(&session.workspace), session.reason.text());
        println!("    {}", theme.accent(&format!("brain server release {}", session.address)));
    }
    Ok(())
}
```

`clear_all` is covered by `clearing_everything_stops_what_is_identified_and_leaves_live_tuis_alone` (Task 5). Read this function against it. Do not run it.

- [x] **Step 6: Write the failing tests of the palette row.** `plan_file` the worker. Its test is inside it, so write that first:

**File `src/tui/app_ownership/clear.rs`**

```rust
//! The slow half of the palette's **Clear a stuck session**. The event loop
//! only polls it.

use std::sync::mpsc::{Receiver, TryRecvError};

use super::worker::in_background;
use crate::ownership::handle::Ownership;
use crate::ownership::release::{Released, StuckSession, Target};

/// What a worker brought back.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClearStep {
    Found(Vec<StuckSession>),
    Done(Released),
    Failed(String),
}

/// At most one search or clear at a time.
#[derive(Default)]
pub(crate) struct Clearing(Option<Receiver<ClearStep>>);

impl Clearing {
    /// Look for stuck sessions. Does nothing while another step runs.
    pub(super) fn find(&mut self, ownership: Option<&Ownership>) {
        self.start(ownership, |ownership| {
            ownership.home().stuck().map(ClearStep::Found)
        });
    }

    /// Clear `target`. The person agreed to stop its agent by choosing it.
    pub(super) fn clear(&mut self, ownership: Option<&Ownership>, target: Target) {
        self.start(ownership, move |ownership| {
            let released = ownership.home().release(&target, &mut |_| true)?;
            Ok(ClearStep::Done(released))
        });
    }

    fn start(
        &mut self,
        ownership: Option<&Ownership>,
        step: impl FnOnce(&Ownership) -> Result<ClearStep, crate::ownership::schema::RecordError>
        + Send
        + 'static,
    ) {
        if self.0.is_some() {
            return;
        }
        let ownership = ownership.cloned();
        self.0 = Some(in_background("brain-ownership-clear", move || {
            let Some(ownership) = ownership else {
                return ClearStep::Found(Vec::new());
            };
            step(&ownership).unwrap_or_else(|error| {
                crate::logging::log(format!("clearing a stuck session failed: {error:?}"));
                ClearStep::Failed(error.to_string())
            })
        }));
    }

    pub(super) fn poll(&mut self) -> Option<ClearStep> {
        let step = match self.0.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                ClearStep::Failed("Brain could not look for stuck sessions. Try again.".to_owned())
            }
            Ok(step) => step,
        };
        self.0 = None;
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::model::SessionRole;
    use crate::ownership::test_support as owned;

    fn wait(clearing: &mut Clearing) -> ClearStep {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            assert!(std::time::Instant::now() < deadline, "timed out");
            if let Some(step) = clearing.poll() {
                return step;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn it_finds_a_stuck_session_and_clears_the_chosen_one() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut lease = owned::ended(home.path(), "family")
            .claim(owned::identity("one", "a", SessionRole::Main))
            .unwrap();
        let agent = owned::Guarded::start(home.path(), &mut lease, "one");

        let mut clearing = Clearing::default();
        assert_eq!(clearing.poll(), None);
        clearing.find(Some(&mine));
        let ClearStep::Found(found) = wait(&mut clearing) else {
            panic!("expected a list");
        };
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].address, "codex a");
        assert!(agent.is_running());

        clearing.clear(Some(&mine), found[0].target.clone());
        assert_eq!(wait(&mut clearing), ClearStep::Done(Released::Cleared));
        assert!(!agent.is_running());
        clearing.find(Some(&mine));
        assert_eq!(wait(&mut clearing), ClearStep::Found(Vec::new()));
    }
}
```

Add `mod clear_stuck;` to `src/tui/app_brain/tests/manual_session.rs` and create the file:

```rust
use super::ownership::tick_until;
use super::*;
use crate::ownership::model::SessionRole;
use crate::ownership::test_support as owned;
use crate::tui::action::GlobalAction;
use crate::tui::handlers::handle_stuck_session_picker_key;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::Overlay;
use crate::tui::palette::Command;

fn flash(app: &App) -> &str {
    match app.status.flash() {
        Some(FlashKind::Info(text) | FlashKind::Error(text)) => text,
        _ => "",
    }
}

#[test]
fn with_nothing_stuck_it_says_so() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    tick_until(&mut app, |app| flash(app) == "No stuck sessions.");
    assert!(app.overlay.is_none());
}

#[test]
fn the_chosen_session_is_stopped_and_cleared() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let home = temporary.path().join("ownership-home");
    let mut lease = owned::ended(&home, "family-2")
        .claim(owned::identity("one", "held", SessionRole::Main))
        .unwrap();
    let agent = owned::Guarded::start(&home, &mut lease, "one");

    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    tick_until(&mut app, |app| {
        matches!(app.overlay, Some(Overlay::StuckSessionPicker(_)))
    });
    // Nothing is stopped before a choice, and Esc chooses nothing.
    handle_stuck_session_picker_key(&mut app, &KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.overlay.is_none());
    assert!(agent.is_running());

    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    tick_until(&mut app, |app| {
        matches!(app.overlay, Some(Overlay::StuckSessionPicker(_)))
    });
    let Some(Overlay::StuckSessionPicker(picker)) = &app.overlay else {
        unreachable!()
    };
    let rows = picker.numbered_entries();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].0.contains("family-2 · codex held · still running, choosing it stops it"));
    handle_stuck_session_picker_key(&mut app, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    tick_until(&mut app, |app| {
        flash(app) == "Cleared. The conversation can be opened again."
    });
    assert!(!agent.is_running());
}
```

In `manual_session/palette.rs`, add `("Clear a stuck session", GlobalAction::ClearStuckSession, None)` to the expected rows.

- [x] **Step 7: See them fail.** Run `runtest --lib tui::app_ownership::clear` and `runtest --lib tui::app_brain::tests::manual_session`. Expected: no `ClearStuckSession`, no picker.

- [x] **Step 8: Write the picker.** `src/tui/palette/stuck.rs`:

```rust
//! The picker of **Clear a stuck session**.

use crossterm::event::KeyEvent;

use super::model::{CommandPalette, PaletteControls, PaletteRow, PaletteStep};
use crate::ownership::release::{Reason, StuckSession, Target};

pub(crate) struct StuckSessionPicker {
    sessions: Vec<StuckSession>,
    palette: CommandPalette<usize>,
}

impl StuckSessionPicker {
    pub(crate) fn new(sessions: Vec<StuckSession>) -> Self {
        let rows = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| PaletteRow::new(label(session), index, None))
            .collect();
        Self {
            sessions,
            palette: CommandPalette::new(
                "Clear a stuck session",
                None,
                rows,
                PaletteControls::COMMANDS,
            ),
        }
    }

    pub(crate) fn title(&self) -> &str {
        self.palette.title()
    }

    pub(crate) fn query(&self) -> &str {
        self.palette.query()
    }

    pub(crate) fn selected(&self) -> usize {
        self.palette.selected()
    }

    pub(crate) fn numbered_entries(&self) -> Vec<(String, Option<&'static str>)> {
        self.palette.numbered_entries()
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> PaletteStep<Target> {
        match self.palette.handle_key(key) {
            PaletteStep::Continue => PaletteStep::Continue,
            PaletteStep::Cancel => PaletteStep::Cancel,
            PaletteStep::Confirm(index) => self
                .sessions
                .get(index)
                .map_or(PaletteStep::Continue, |session| {
                    PaletteStep::Confirm(session.target.clone())
                }),
        }
    }
}

/// Short enough for 80 columns: the full session ID is in `brain server status`.
fn label(session: &StuckSession) -> String {
    let (frontend, id) = session.address.split_once(' ').unwrap_or(("", ""));
    let id: String = if id.starts_with("launch:") {
        "not known yet".to_owned()
    } else {
        id.chars().take(8).collect()
    };
    let state = match session.reason {
        Reason::AgentRunning => "still running, choosing it stops it",
        Reason::ProcessesRemain => "some processes may still be running",
        Reason::Unidentified => "a process that may be its agent is running",
        Reason::RestartNeeded => "needs a restart of this computer",
        Reason::Unknown => "may still be running",
    };
    format!("{} · {frontend} {id} · {state}", session.workspace)
}
```

- [x] **Step 9: Connect it.** `OwnershipWork` gets `clearing: Clearing` (`Clearing::default()` in every constructor) and:

```rust
    pub(crate) fn find_stuck(&mut self) {
        self.clearing.find(self.ownership.as_ref());
    }

    pub(crate) fn clear_stuck(&mut self, target: crate::ownership::release::Target) {
        self.clearing.clear(self.ownership.as_ref(), target);
    }

    pub(crate) fn poll_clearing(&mut self) -> Option<ClearStep> {
        self.clearing.poll()
    }
```

`src/tui/app_ownership/mod.rs` gets `mod clear;` and `pub(crate) use clear::ClearStep;`, and `tick_ownership` ends with:

```rust
        if let Some(step) = self.services.ownership_work().poll_clearing() {
            self.show_clear_step(step);
        }
```

`src/tui/app_actions/stuck_sessions.rs`, with `mod stuck_sessions;` in `app_actions/mod.rs`:

```rust
//! **Clear a stuck session**: what the person sees at each step.

use crate::ownership::release::Target;
use crate::tui::App;
use crate::tui::app_ownership::ClearStep;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::{Overlay, open_overlay};
use crate::tui::palette::StuckSessionPicker;

impl App {
    pub(super) fn find_stuck_sessions(&mut self) {
        self.services.ownership_work().find_stuck();
        self.inform("Looking for stuck sessions...");
    }

    /// Choosing a session in the picker is the agreement to stop its agent.
    pub(crate) fn clear_stuck_session(&mut self, target: Target) {
        self.services.ownership_work().clear_stuck(target);
        self.inform("Clearing the session...");
    }

    pub(in crate::tui) fn show_clear_step(&mut self, step: ClearStep) {
        match step {
            ClearStep::Found(sessions) if sessions.is_empty() => self.inform("No stuck sessions."),
            ClearStep::Found(sessions) => {
                let picker = Overlay::StuckSessionPicker(StuckSessionPicker::new(sessions));
                if !open_overlay(&mut self.overlay, picker) {
                    self.inform("Close this window, then run Clear a stuck session again.");
                }
            }
            ClearStep::Done(released) if released.exit_code() == 0 => {
                self.inform(&released.message());
            }
            ClearStep::Done(released) => {
                self.status.set_flash(FlashKind::Error(released.message()));
            }
            ClearStep::Failed(text) => self.status.set_flash(FlashKind::Error(text)),
        }
    }

    fn inform(&mut self, text: &str) {
        self.status.set_flash(FlashKind::Info(text.to_owned()));
    }
}
```

| Place | Change |
| --- | --- |
| `src/tui/action/global.rs` | Variant `ClearStuckSession` after `RetryFailedSession`, in the `None` arm of `shortcut()` |
| `palette/command/catalog.rs` | `Global(GlobalAction::ClearStuckSession)` after `RetryFailedSession` |
| `palette/command/naming.rs` | `GlobalAction::ClearStuckSession => "Clear a stuck session"` |
| `app_actions/global.rs` | `GlobalAction::ClearStuckSession => self.find_stuck_sessions()` |
| `palette/mod.rs` | `mod stuck;` and `pub(crate) use stuck::StuckSessionPicker;` |
| `overlay/mod.rs` | `Overlay::StuckSessionPicker(StuckSessionPicker)`, `ModalInput::StuckSessionPicker`, their arm in `modal_input_target`, and a row with `StuckSessionPicker::new(Vec::new())` in the routing test |
| `event_loop/modal_route.rs` | `ModalInput::StuckSessionPicker => handle_stuck_session_picker_key(app, k)` |
| `draw/mod.rs` | `Some(Overlay::StuckSessionPicker(state)) => draw_stuck_session_picker(f, state, area)` |

```rust
/// handlers/overlay.rs, exported from handlers/mod.rs.
pub(crate) fn handle_stuck_session_picker_key(app: &mut App, k: &crossterm::event::KeyEvent) {
    let Some(Overlay::StuckSessionPicker(picker)) = app.overlay.as_mut() else {
        return;
    };
    match picker.handle_key(*k) {
        PaletteStep::Continue => {}
        PaletteStep::Cancel => {
            close_overlay(&mut app.overlay);
        }
        PaletteStep::Confirm(target) => {
            close_overlay(&mut app.overlay);
            app.clear_stuck_session(target);
        }
    }
}
```

```rust
/// draw_palette.rs
pub(crate) fn draw_stuck_session_picker(f: &mut Frame, state: &StuckSessionPicker, area: Rect) {
    let entries = state.numbered_entries();
    draw_palette_view(
        f,
        &PaletteView {
            title: state.title(),
            subtitle: Some("an ended TUI still holds these conversations"),
            query: state.query(),
            entries: &entries,
            selected: state.selected(),
        },
        area,
    );
}
```

- [x] **Step 10: See them pass.** Run the Step 7 commands, `runtest --lib tui::overlay`, `runtest --lib tui::palette`, `runtest --lib tasks::shortcuts` and `runtest --test tui_overlay_architecture --test tui_state_aggregates_architecture --test module_structure`.

- [x] **Step 11: Try it by hand in an isolated home.**

```sh
cargo build --profile fast-test --locked --bin brain
isolated=$(umask 077 && mktemp -d)
HOME="$isolated" target/fast-test/brain server release </dev/null; echo "exit $?"
rm -rf "$isolated"
```

Expected: `Nothing to clear.` and `exit 0`. It needs no workspace.

- [x] **Step 12: Document.** Features: the command with its table of results, the palette row, and that `brain killall` also stops the agents of ended TUIs. Keybindings: the palette row without a shortcut. Integrations: the two words that address a conversation, and exit codes 0, 1 and 2. Glossary: *stuck session*. Decisions: there is no force option (H1), and nobody to ask means nothing is stopped.

- [x] **Step 13: Commit** with gate G. Version 0.126.0. Subject: `feat(server): clear a stuck conversation from the CLI and the palette (v0.126.0)`.

### Task 15: `brain server status` shows who owns what

help-me-pick: implement L2 (hours=2 cause=known material=familiar stakes=published verified=yes)

**Files:**
- Create: `src/ownership/report.rs`, `src/command/server/status.rs`, `tests/server_lifecycle/status.rs`
- Modify: `src/ownership/mod.rs`, `src/cli/server.rs`, `src/command/server/{mod,lifecycle}.rs`, `src/command/dispatch/escape_hatch.rs`, `src/workspace/bootstrap_policy.rs`, `src/server/lifecycle/mod.rs`, `src/server/lifecycle/process/mod.rs`, `docs/{features,integrations,data-model,architecture}.md`
- Test: `src/ownership/report_tests.rs`, `tests/server_lifecycle.rs`, `tests/server_lifecycle/{election,support}.rs`

**Provides:** `report::{build, render, Report, ServerView, Registered, Activity, ReceiverOwner}`, `Home::{report, receiver_owner}`, `ServerAction::Status { json }`.

- [ ] **Step 1: Write the failing tests of the report.** Add `pub mod report;` and `#[cfg(test)] mod report_tests;` to `src/ownership/mod.rs`, then:

**File `src/ownership/report_tests.rs`**

```rust
use super::decision::{AgentLife, TuiLife, Unproven};
use super::model::{AgentProcess, LaunchRow, LaunchState, Owner, SessionRole, TuiId, TuiRow};
use super::report::{Activity, RecordState, Registered, Report, ServerView, build, render};
use super::schema::{ownership_dir, record_path};
use super::store::Contents;
use super::test_support::{BOOT, computer, identity, ownership};
use crate::agent::AgentKind;
use crate::theme::Theme;

fn tui(id: &str, workspace: &str) -> TuiRow {
    TuiRow {
        tui_id: TuiId::parse(&format!("{id}-0000-4000-8000-000000000000")).unwrap(),
        workspace_id: format!("{workspace}-id"),
        workspace_name: workspace.to_owned(),
        brain_version: "0.125.0".to_owned(),
        process: AgentProcess {
            pid: 5120,
            started: None,
        },
        live_lock: workspace.to_owned(),
        started_at: 1,
        superseded: false,
    }
}

fn owner(tui: &TuiRow, role: SessionRole, title: &str, id: Option<&str>) -> Owner {
    Owner {
        launch: LaunchRow {
            launch_nonce: "0123456789".to_owned(),
            tui_id: tui.tui_id,
            workspace_id: tui.workspace_id.clone(),
            instance_id: None,
            tab_title: title.to_owned(),
            role,
            frontend: AgentKind::Codex,
            native_id: id.map(str::to_owned),
            state: LaunchState::Running,
            agent: None,
            revision: 1,
        },
        tui: tui.clone(),
    }
}

fn live(tui: &TuiRow) -> Registered {
    Registered {
        tui_id: tui.tui_id.to_string(),
        receiver_enabled: true,
        accepting: true,
    }
}

fn report(contents: &Contents, server: &ServerView) -> Report {
    let life = |tui: &TuiRow| {
        if tui.live_lock == "gone" {
            TuiLife::Gone
        } else {
            TuiLife::Live
        }
    };
    let agent = |_: &Owner| AgentLife::Unproven(Unproven::NoProcessRecorded);
    build(contents, server, &life, &agent, &|_| true)
}

#[test]
fn the_whole_screen() {
    let (brain, family) = (tui("7f3a5c21", "brain"), tui("b2104e9d", "family"));
    let gone = tui("dddddddd", "gone");
    let contents = Contents {
        tuis: vec![family.clone(), brain.clone(), gone.clone()],
        owners: vec![
            owner(
                &brain,
                SessionRole::Main,
                "Main",
                Some("3c9e1b52-6f0e-4a55-9a51-0d2f6f1f6f11"),
            ),
            owner(&brain, SessionRole::Additional, "brain-abc", None),
            owner(
                &brain,
                SessionRole::Email,
                "Email",
                Some("88aa40d1-0a8f-4f8e-9d0e-6c1b1b2f3a44"),
            ),
            owner(&gone, SessionRole::Main, "Main", None),
        ],
    };
    let live = vec![live(&brain), live(&family)];
    let report = report(
        &contents,
        &ServerView::Running {
            pid: 4211,
            live,
            omitted: false,
        },
    );
    assert_eq!(
        render(&report, Theme::dark(false)),
        "\
Brain server  running
Process       4211
Live TUIs     2

brain
  TUI 7f3a5c21  process 5120, Brain 0.125.0
    Receiver    on, answering an email
    Main        codex   3c9e1b52-6f0e-4a55-9a51-0d2f6f1f6f11  running
    Additional  codex   not known yet                         running   \"brain-abc\"
    Email       codex   88aa40d1-0a8f-4f8e-9d0e-6c1b1b2f3a44  running

family
  TUI b2104e9d  process 5120, Brain 0.125.0
    Receiver    on, idle
    No open sessions

Needs attention
  gone  codex  not known yet
    Its TUI ended while starting it. Restarting this computer clears it.
    Check it with: brain server release codex launch:01234567"
    );
}

#[test]
fn a_tui_without_a_registration_waits_for_the_server() {
    let brain = tui("7f3a5c21", "brain");
    let contents = Contents {
        tuis: vec![brain],
        owners: Vec::new(),
    };
    for (server, registered, receiver) in [
        (
            ServerView::NotRunning,
            Some(false),
            Activity::WaitingForServer,
        ),
        (
            ServerView::DifferentVersion { pid: 9 },
            Some(false),
            Activity::WaitingForServer,
        ),
        (
            ServerView::Running {
                pid: 9,
                live: vec![],
                omitted: true,
            },
            None,
            Activity::Idle,
        ),
    ] {
        let report = report(&contents, &server);
        assert_eq!(
            (report.tuis[0].registered, report.tuis[0].receiver),
            (registered, receiver)
        );
    }
}

#[test]
fn json_is_stable_and_names_unknown_ids_as_null() {
    let brain = tui("7f3a5c21", "brain");
    let contents = Contents {
        tuis: vec![brain.clone()],
        owners: vec![owner(&brain, SessionRole::Sms, "SMS", None)],
    };
    let report = report(&contents, &ServerView::NotRunning);
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::json!({
            "schema_version": 1,
            "server": { "state": "not-running", "pid": null },
            "record": "readable",
            "tuis": [{
                "workspace": "brain",
                "workspace_id": "brain-id",
                "tui_id": "7f3a5c21-0000-4000-8000-000000000000",
                "pid": 5120,
                "brain_version": "0.125.0",
                "registered": false,
                "receiver": "answering-sms",
                "sessions": [{
                    "role": "sms",
                    "title": "SMS",
                    "frontend": "codex",
                    "session_id": null,
                    "state": "running"
                }]
            }],
            "needs_attention": []
        })
    );
}

#[test]
fn a_machine_without_a_record_or_with_an_unusable_one_is_reported_and_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let computer = computer(home.path());
    let shown = || {
        let report = computer.report(&ServerView::NotRunning, &|_| true);
        (report.record, render(&report, Theme::dark(false)))
    };
    let (state, text) = shown();
    assert_eq!(state, RecordState::Readable);
    assert_eq!(text, "Brain server  not running\nLive TUIs     0");
    assert!(!ownership_dir(home.path()).exists());

    let live = ownership(home.path(), "brain", true, std::process::id());
    let owner = |enabled, registered| {
        computer
            .receiver_owner("brain-id", enabled, registered)
            .unwrap()
            .map(|owner| (owner.tui_id, owner.activity))
    };
    let id = live.tui_id();
    assert_eq!(owner(true, true), Some((id, Activity::Idle)));
    assert_eq!(owner(true, false), Some((id, Activity::WaitingForServer)));
    assert_eq!(owner(false, true), Some((id, Activity::Off)));
    let _run = live
        .claim(identity("one", "a", SessionRole::Email))
        .unwrap();
    assert_eq!(owner(true, true), Some((id, Activity::AnsweringEmail)));
    assert_eq!(computer.receiver_owner("other", true, true).unwrap(), None);

    let path = record_path(home.path(), BOOT);
    std::fs::write(
        &path,
        b"not a database, and long enough to be read as one....",
    )
    .unwrap();
    let (state, text) = shown();
    assert_eq!(state, RecordState::Damaged);
    assert!(text.contains("record is damaged. Restart this computer"));
    assert!(std::fs::read(&path).unwrap().starts_with(b"not a database"));

    std::fs::remove_file(&path).unwrap();
    let (state, text) = shown();
    assert_eq!(state, RecordState::Lost);
    assert!(text.contains("no other one can start until you restart this computer"));
    assert!(computer.receiver_owner("brain-id", true, true).is_err());
    assert!(!path.exists(), "status must not make a new one");
}
```

- [ ] **Step 2: See them fail.** Run `runtest --lib ownership::report_tests`. Expected: `report` is missing.

- [ ] **Step 3: Write the report.** `plan_file` this file:

**File `src/ownership/report.rs`**

```rust
//! What `brain server status` and `brain receiver status` show.
//!
//! Built from the record and the server's list of registrations. It holds no
//! message text, address, credential, lease, ingress ID or path.

use serde::Serialize;

use super::decision::{AgentLife, TuiLife};
use super::handle::Home;
use super::model::{LaunchState, Owner, SessionRole, TuiId, TuiRow};
use super::release::{Reason, address};
use super::schema::{BUSY, DAMAGED, LOST, Record, RecordError};
use super::store::Contents;
use crate::theme::Theme;

pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// One TUI as the running server sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub tui_id: String,
    pub receiver_enabled: bool,
    pub accepting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerView {
    NotRunning,
    DifferentVersion {
        pid: u32,
    },
    /// `omitted` means the list was too long to send.
    Running {
        pid: u32,
        live: Vec<Registered>,
        omitted: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerState {
    Running,
    NotRunning,
    DifferentVersion,
}

/// Without a readable record, the TUIs and conversations are unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecordState {
    Readable,
    Damaged,
    Lost,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activity {
    Off,
    Idle,
    AnsweringEmail,
    AnsweringSms,
    WaitingForServer,
}

impl Activity {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Idle => "idle",
            Self::AnsweringEmail => "answering an email",
            Self::AnsweringSms => "answering an SMS",
            Self::WaitingForServer => "waiting for the server",
        }
    }

    /// `registered` is `None` when the server could not say.
    const fn of(answering: Option<SessionRole>, enabled: bool, registered: Option<bool>) -> Self {
        match (answering, enabled, registered) {
            (Some(SessionRole::Email), _, _) => Self::AnsweringEmail,
            (Some(_), _, _) => Self::AnsweringSms,
            (None, false, _) => Self::Off,
            (None, true, Some(false)) => Self::WaitingForServer,
            (None, true, _) => Self::Idle,
        }
    }
}

/// The TUI whose receiver serves a workspace, and what it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiverOwner {
    pub tui_id: TuiId,
    pub activity: Activity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub server: ServerReport,
    pub record: RecordState,
    pub tuis: Vec<TuiReport>,
    pub needs_attention: Vec<StuckReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerReport {
    pub state: ServerState,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TuiReport {
    pub workspace: String,
    pub workspace_id: String,
    pub tui_id: String,
    pub pid: u32,
    pub brain_version: String,
    /// `null` when the server could not say.
    pub registered: Option<bool>,
    pub receiver: Activity,
    pub sessions: Vec<SessionReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionReport {
    pub role: &'static str,
    pub title: String,
    pub frontend: &'static str,
    pub session_id: Option<String>,
    pub state: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StuckReport {
    pub workspace: String,
    pub workspace_id: String,
    pub frontend: &'static str,
    pub session_id: Option<String>,
    pub reason: Reason,
    pub release_command: String,
}

impl Home {
    /// Reads only. Starts nothing, writes nothing and creates no file.
    /// `receiver_enabled` reads the registry, for TUIs the server did not list.
    #[must_use]
    pub fn report(&self, server: &ServerView, receiver_enabled: &dyn Fn(&str) -> bool) -> Report {
        let (contents, record) = match self.contents() {
            Ok(contents) => (contents, RecordState::Readable),
            Err(RecordError::Damaged(_)) => (Contents::default(), RecordState::Damaged),
            Err(RecordError::Lost) => (Contents::default(), RecordState::Lost),
            Err(RecordError::Unavailable(_)) => (Contents::default(), RecordState::Busy),
        };
        let judge = self.judge();
        let report = build(
            &contents,
            server,
            &|tui| judge.tui(tui),
            &|owner| judge.agent(owner),
            receiver_enabled,
        );
        Report { record, ..report }
    }

    /// The live TUI of `workspace_id`. Looks at files only, never at processes.
    pub fn receiver_owner(
        &self,
        workspace_id: &str,
        enabled: bool,
        registered: bool,
    ) -> Result<Option<ReceiverOwner>, RecordError> {
        let contents = self.contents()?;
        let live = contents.tuis.iter().find(|tui| {
            tui.workspace_id == workspace_id
                && (self.lock_held)(&self.path, &tui.live_lock) == Some(true)
        });
        Ok(live.map(|tui| ReceiverOwner {
            tui_id: tui.tui_id,
            activity: Activity::of(answering(tui, &contents), enabled, Some(registered)),
        }))
    }

    fn contents(&self) -> Result<Contents, RecordError> {
        Record::open_read_only(&self.path, &self.boot_id)?
            .map_or_else(|| Ok(Contents::default()), |record| record.contents())
    }
}

/// The email or SMS that `tui` answers now.
fn answering(tui: &TuiRow, contents: &Contents) -> Option<SessionRole> {
    contents
        .owners
        .iter()
        .filter(|owner| owner.launch.tui_id == tui.tui_id)
        .map(|owner| owner.launch.role)
        .find(|role| matches!(role, SessionRole::Email | SessionRole::Sms))
}

pub(super) fn build(
    contents: &Contents,
    server: &ServerView,
    tui_life: &dyn Fn(&TuiRow) -> TuiLife,
    agent_life: &dyn Fn(&Owner) -> AgentLife,
    receiver_enabled: &dyn Fn(&str) -> bool,
) -> Report {
    let gone = |tui: &TuiRow| tui_life(tui) == TuiLife::Gone;
    let mut tuis = contents
        .tuis
        .iter()
        .filter(|tui| !gone(tui))
        .map(|tui| tui_report(tui, contents, server, receiver_enabled))
        .collect::<Vec<_>>();
    tuis.sort_by(|left, right| left.workspace.cmp(&right.workspace));
    let needs_attention = contents
        .owners
        .iter()
        .filter(|owner| gone(&owner.tui))
        .filter_map(|owner| stuck_report(owner, agent_life(owner)))
        .collect();
    let (state, pid) = match server {
        ServerView::NotRunning => (ServerState::NotRunning, None),
        ServerView::DifferentVersion { pid } => (ServerState::DifferentVersion, Some(*pid)),
        ServerView::Running { pid, .. } => (ServerState::Running, Some(*pid)),
    };
    Report {
        schema_version: REPORT_SCHEMA_VERSION,
        server: ServerReport { state, pid },
        record: RecordState::Readable,
        tuis,
        needs_attention,
    }
}

fn tui_report(
    tui: &TuiRow,
    contents: &Contents,
    server: &ServerView,
    receiver_enabled: &dyn Fn(&str) -> bool,
) -> TuiReport {
    let id = tui.tui_id.to_string();
    let found = match server {
        ServerView::Running { live, .. } => live.iter().find(|live| live.tui_id == id),
        _ => None,
    };
    let registered = match server {
        ServerView::Running { omitted: true, .. } if found.is_none() => None,
        _ => Some(found.is_some()),
    };
    let enabled = found.map_or_else(
        || receiver_enabled(&tui.workspace_id),
        |found| found.receiver_enabled,
    );
    let sessions = contents
        .owners
        .iter()
        .filter(|owner| owner.launch.tui_id == tui.tui_id)
        .map(session_report)
        .collect();
    TuiReport {
        workspace: tui.workspace_name.clone(),
        workspace_id: tui.workspace_id.clone(),
        tui_id: id,
        pid: tui.process.pid,
        brain_version: tui.brain_version.clone(),
        registered,
        receiver: Activity::of(answering(tui, contents), enabled, registered),
        sessions,
    }
}

fn session_report(owner: &Owner) -> SessionReport {
    let launch = &owner.launch;
    SessionReport {
        role: launch.role.as_str(),
        title: launch.tab_title.clone(),
        frontend: launch.frontend.as_str(),
        session_id: launch.native_id.clone(),
        state: match launch.state {
            LaunchState::Claimed | LaunchState::Spawning => "starting",
            LaunchState::Running => "running",
            LaunchState::Stopping => "stopping",
            LaunchState::Reserved => "reserved",
        },
    }
}

fn stuck_report(owner: &Owner, life: AgentLife) -> Option<StuckReport> {
    let reason = Reason::of(life)?;
    Some(StuckReport {
        workspace: owner.tui.workspace_name.clone(),
        workspace_id: owner.launch.workspace_id.clone(),
        frontend: owner.launch.frontend.as_str(),
        session_id: owner.launch.native_id.clone(),
        reason,
        release_command: format!("brain server release {}", address(owner)),
    })
}

/// The text form of `report`.
#[must_use]
pub fn render(report: &Report, theme: Theme) -> String {
    let mut lines = vec![match report.server.state {
        ServerState::Running => theme.success("Brain server  running"),
        ServerState::NotRunning => theme.muted("Brain server  not running"),
        ServerState::DifferentVersion => theme.warning("Brain server  running a different version"),
    }];
    if let Some(pid) = report.server.pid {
        lines.push(format!(
            "{}       {}",
            theme.muted("Process"),
            theme.value(&pid.to_string())
        ));
    }
    if report.server.state == ServerState::DifferentVersion {
        lines.push(theme.muted("Close every Brain TUI, then start Brain again."));
    }
    lines.push(match report.record {
        RecordState::Readable => format!(
            "{}     {}",
            theme.muted("Live TUIs"),
            theme.value(&report.tuis.len().to_string())
        ),
        RecordState::Damaged => theme.warning(DAMAGED),
        RecordState::Lost => theme.warning(LOST),
        RecordState::Busy => theme.warning(BUSY),
    });
    let mut workspace = None;
    for tui in &report.tuis {
        if workspace != Some(&tui.workspace) {
            lines.extend([String::new(), theme.heading(&tui.workspace)]);
            workspace = Some(&tui.workspace);
        }
        lines.extend(tui_lines(tui, theme));
    }
    if !report.needs_attention.is_empty() {
        lines.extend([String::new(), theme.warning("Needs attention")]);
        for stuck in &report.needs_attention {
            let id = stuck.session_id.as_deref().unwrap_or("not known yet");
            lines.push(format!("  {}  {}  {id}", stuck.workspace, stuck.frontend));
            lines.push(format!("    {}", stuck.reason.text()));
            lines.push(format!(
                "    {} {}",
                theme.muted("Check it with:"),
                theme.accent(&stuck.release_command)
            ));
        }
    }
    lines.join("\n")
}

fn tui_lines(tui: &TuiReport, theme: Theme) -> Vec<String> {
    let mut lines = vec![format!(
        "  TUI {}  {}",
        theme.value(tui.tui_id.get(..8).unwrap_or(&tui.tui_id)),
        theme.muted(&format!("process {}, Brain {}", tui.pid, tui.brain_version)),
    )];
    if tui.registered == Some(false) {
        lines.push(format!(
            "    {}",
            theme.warning("reconnecting to the server")
        ));
    }
    let receiver = match tui.receiver {
        Activity::Off => "off".to_owned(),
        activity => format!("on, {}", activity.label()),
    };
    lines.push(format!("    {} {receiver}", theme.muted("Receiver   ")));
    if tui.sessions.is_empty() {
        lines.push(format!("    {}", theme.muted("No open sessions")));
    }
    for session in &tui.sessions {
        let id = session.session_id.as_deref().unwrap_or("not known yet");
        let state = match session.state {
            "reserved" => "closed, kept for this TUI",
            state => state,
        };
        let title = match session.role {
            "additional" | "skill" => format!("   \"{}\"", session.title),
            _ => String::new(),
        };
        lines.push(format!(
            "    {} {:<7} {id:<36}  {state}{title}",
            theme.muted(&format!("{:<11}", role_text(session.role))),
            session.frontend,
        ));
    }
    lines
}

fn role_text(role: &str) -> &'static str {
    match role {
        "main" => "Main",
        "additional" => "Additional",
        "skill" => "Skill",
        "email" => "Email",
        _ => "SMS",
    }
}
```

Run the Step 2 command: 4 passed.

- [ ] **Step 4: Write the failing tests of the command.** Add `#[path = "server_lifecycle/status.rs"] mod status;` to `tests/server_lifecycle.rs`, make `owned` in the fixture's `LiveTui` `pub(super)`, and create `tests/server_lifecycle/status.rs`:

```rust
use std::path::Path;
use std::process::Command;

use brain::agent::AgentKind;
use brain::ownership::handle::LaunchIdentity;
use brain::ownership::model::SessionRole;

use super::support::{LiveTui, RunningServer};

fn status(home: &Path, arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_brain"))
        .args(["server", "status"])
        .args(arguments)
        .env("HOME", home)
        .env("NO_COLOR", "1")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("run brain server status");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

fn family(home: &Path) -> LiveTui {
    LiveTui::new(
        home,
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000011",
    )
}

fn personal(home: &Path) -> LiveTui {
    LiveTui::new(
        home,
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000012",
    )
}

#[test]
fn status_names_each_tui_its_sessions_and_its_receiver() {
    let server = RunningServer::start();
    let (family, personal) = (family(server.home()), personal(server.home()));
    let _sms = family
        .owned
        .ownership
        .claim(LaunchIdentity {
            nonce: "0123456789abcdef".to_owned(),
            instance_id: None,
            tab_title: "SMS".to_owned(),
            role: SessionRole::Sms,
            frontend: AgentKind::Codex,
            native_id: Some("0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b".to_owned()),
        })
        .expect("claim");
    // Only `family` is registered with the server.
    server
        .client
        .register_generation(&family.registration(server.generation))
        .expect("register family");

    let json: serde_json::Value =
        serde_json::from_str(&status(server.home(), &["--json"])).expect("JSON");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["server"]["state"], "running");
    assert_eq!(json["server"]["pid"], server.child.id());
    let tuis = json["tuis"].as_array().expect("TUIs");
    let shown = |index: usize| {
        let tui: &serde_json::Value = &tuis[index];
        (
            tui["workspace"].as_str().unwrap(),
            tui["tui_id"].as_str().unwrap().to_owned(),
            tui["registered"].as_bool().unwrap(),
            tui["receiver"].as_str().unwrap(),
        )
    };
    assert_eq!(tuis.len(), 2);
    assert_eq!(shown(0), ("family", family.owned.id.to_string(), true, "answering-sms"));
    assert_eq!(
        shown(1),
        ("personal", personal.owned.id.to_string(), false, "waiting-for-server")
    );
    assert_eq!(
        tuis[0]["sessions"][0]["session_id"],
        "0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b"
    );

    let text = status(server.home(), &[]);
    for line in [
        "Brain server  running",
        "Live TUIs     2",
        "    Receiver    on, answering an SMS",
        "    reconnecting to the server",
    ] {
        assert!(text.lines().any(|found| found == line), "missing `{line}` in:\n{text}");
    }
    // Neither form shows what routes or authorizes anything.
    for private in [
        family.lease_id.to_string(),
        "57b162df-983a-45c3-ac7e-bad94eb27a99".to_owned(),
        server.home().display().to_string(),
    ] {
        assert!(!text.contains(&private), "{text}");
        assert!(!json.to_string().contains(&private), "{json}");
    }
}

#[test]
fn status_works_without_a_server_and_starts_none() {
    let home = tempfile::tempdir().expect("home");
    super::support::prepare_workspace_registry(home.path());
    let _family = family(home.path());
    let text = status(home.path(), &[]);
    assert!(text.starts_with("Brain server  not running\nLive TUIs     1\n"), "{text}");
    assert!(text.contains("reconnecting to the server"), "{text}");
    let paths = brain::server::lifecycle::ServerPaths::from_home(home.path());
    assert!(!paths.process_record().exists());
}
```

`server_status_is_a_literal_read_only_process_probe` in `tests/status_read_only.rs` stays as it is: a home without a record must stay without one.

- [ ] **Step 5: See them fail.** Run `runtest --test server_lifecycle status`. Expected: `--json` is an unexpected argument, and the text has no TUI.

- [ ] **Step 6: Write the command.** `src/command/server/status.rs`, with `mod status;` in `mod.rs`:

```rust
//! `brain server status`. Reads the ownership record and asks a running server.

use std::io::Write as _;

use anyhow::Result;

use crate::ownership::report::{Registered, ServerView, render};
use crate::server::control::{ServerClient, is_protocol_mismatch};
use crate::server::lifecycle::{pid_alive, read_record};
use crate::theme::Theme;

pub(super) fn run(json: bool) -> Result<()> {
    let computer = super::release::computer()?;
    let registry = crate::startup_migration::active_registry_store(&computer.path);
    let registry = crate::workspace::RegistryStore::load_readable(registry.path()).ok();
    let receiver_enabled = |workspace_id: &str| {
        registry.as_ref().is_some_and(|registry| {
            registry.workspaces.values().any(|record| {
                record.receiver_enabled && record.workspace_id.to_string() == workspace_id
            })
        })
    };
    let report = computer.report(&server_view(&ServerClient::default()), &receiver_enabled);
    let text = if json {
        serde_json::to_string_pretty(&report)?
    } else {
        render(&report, Theme::active())
    };
    writeln!(std::io::stdout().lock(), "{text}")?;
    Ok(())
}

/// What a running server knows. Never starts one.
fn server_view(client: &ServerClient) -> ServerView {
    let Some(process) = read_record(client.paths()).filter(|found| pid_alive(found.pid)) else {
        return ServerView::NotRunning;
    };
    let pid = process.pid;
    // The snapshot is what tells another protocol from an unreachable server.
    match client
        .snapshot()
        .and_then(|_| client.live_tuis(process.generation))
    {
        Ok((tuis, omitted)) => ServerView::Running {
            pid,
            live: tuis
                .into_iter()
                .map(|tui| Registered {
                    tui_id: tui.tui_id.to_string(),
                    receiver_enabled: tui.receiver_enabled,
                    accepting: tui.accepting,
                })
                .collect(),
            omitted,
        },
        Err(error) if is_protocol_mismatch(&error) => ServerView::DifferentVersion { pid },
        Err(error) => {
            crate::logging::log(format!("server status: no answer: {error:#}"));
            ServerView::NotRunning
        }
    }
}
```

Then:

- `ServerAction::Status` becomes `Status { /// Print one JSON object. #[arg(long)] json: bool }` (the doc comment on its own line). `lifecycle.rs` calls `super::status::run(*json)`. The patterns in `bootstrap_policy.rs`, `escape_hatch.rs` and `tests/server_lifecycle/election.rs` become `ServerAction::Status { .. }`.
- Delete `status()` from `src/server/lifecycle/process/mod.rs` and from the re-export in `src/server/lifecycle/mod.rs`.
- A server that is alive but does not answer the snapshot reads as not running, as today. Status writes no log.

- [ ] **Step 7: See them pass.** Run `runtest --lib ownership::report_tests`, `runtest --lib cli::`, `runtest --lib command::dispatch` and `runtest --test server_lifecycle --test status_read_only --test live_updates`.

- [ ] **Step 8: Document.** Features: the screen, its values and `--json`, and what it shows when the record is lost, damaged or busy. Data model: the JSON object, version 1, with every value it can hold, `record` included. Integrations: protocol 4 is what lists the TUIs, and status never elects a server. Architecture: the record says who owns a conversation, the server says who is registered.

- [ ] **Step 9: Commit** with gate G. Version 0.127.0. Subject: `feat(server): show TUIs, sessions and stuck conversations in status (v0.127.0)`.

### Task 16: The receiver commands name the owner

help-me-pick: implement L2 (hours=1 cause=known material=familiar stakes=published verified=yes)

**Files:**
- Create: `src/command/server/receiver/json.rs`
- Modify: `src/cli/server.rs`, `src/workspace/bootstrap_policy.rs`, `src/command/server/receiver/{mod,enablement,details}.rs`, `src/command/server/receiver/details/work.rs`, `docs/{features,integrations,data-model,keybindings}.md`
- Test: `src/command/server/receiver/{enablement,details}/tests.rs`, `src/cli/server.rs`, `tests/receiver_details_cli.rs`, `tests/status_read_only_sections/process_and_sync_status.rs`

**Provides:** `ReceiverStatus::owner`, `--json` on `brain receiver` and `brain receiver status`.

- [ ] **Step 1: Write the failing tests.** `ReceiverStatus` gets a field `owner: OwnerRow`, so every literal in the two test files gets `owner: OwnerRow::Nobody`. Then, in `details/tests.rs`:

```rust
fn owned_by(activity: Activity) -> ReceiverStatus {
    ReceiverStatus {
        enabled: true,
        tui_live: true,
        server_running: true,
        accepting: true,
        owner: OwnerRow::Tui(ReceiverOwner {
            tui_id: TuiId::parse("7f3a5c21-0000-4000-8000-000000000000").unwrap(),
            activity,
        }),
    }
}

#[test]
fn both_commands_name_the_owner_and_what_it_does() {
    for (activity, text) in [
        (Activity::Idle, "idle"),
        (Activity::AnsweringEmail, "answering an email"),
        (Activity::AnsweringSms, "answering an SMS"),
        (Activity::WaitingForServer, "waiting for the server"),
        (Activity::Off, "off"),
    ] {
        let status = owned_by(activity);
        let rows = super::status_rows(status, Theme::dark(false));
        assert!(rows.contains("Owner     TUI 7f3a5c21\n"), "{rows}");
        assert!(rows.ends_with(&format!("Activity  {text}")), "{rows}");
        let block = block_of(ReceiverDetails {
            live: Some(status),
            ..configured()
        });
        assert!(block.contains(&format!("Activity   {text}")), "{block}");
        let flash = receiver_status_flash(status, &ReceiverWorkState::Unavailable, Theme::dark(false));
        assert!(
            flash.contains(&format!("accepting yes; owner TUI 7f3a5c21, {text};")),
            "{flash}"
        );
    }
}

#[test]
fn a_workspace_without_a_tui_has_no_owner_and_an_unreadable_record_is_not_a_no() {
    let rows = |owner| {
        let status = ReceiverStatus {
            owner,
            ..owned_by(Activity::Idle)
        };
        super::status_rows(status, Theme::dark(false))
    };
    let nobody = rows(OwnerRow::Nobody);
    assert!(nobody.ends_with("Owner     none\nActivity  none"), "{nobody}");
    let unknown = rows(OwnerRow::Unknown);
    assert!(unknown.ends_with("Owner     unknown\nActivity  unknown"), "{unknown}");
}
```

In `palette_status_uses_the_same_durable_summary_decisions_without_private_content`, the expected text gets `; owner none` after `accepting yes`. In `tests/receiver_details_cli.rs`:

```rust
#[test]
fn json_covers_the_same_workspaces_without_an_address() {
    let machine = configured();
    let read = |arguments: &[&str]| -> serde_json::Value {
        let text = machine.ok(arguments);
        for private in ["@example.test", "+12125550", "https://"] {
            assert!(!text.contains(private), "{text}");
        }
        serde_json::from_str(&text).expect("JSON")
    };
    let all = read(&["receiver", "--json"]);
    assert_eq!(all["schema_version"], 1);
    let names: Vec<_> = all["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|workspace| workspace["workspace"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["brain", "family"]);

    let one = read(&["receiver", "status", "-w", "family", "--json"]);
    let workspaces = one["workspaces"].as_array().unwrap();
    assert_eq!(workspaces.len(), 1);
    let mut family = workspaces[0].clone();
    assert!(family["workspace_id"].take().is_string());
    assert_eq!(
        family,
        serde_json::json!({
            "workspace": "family",
            "workspace_id": null,
            "state": "ready",
            "enabled": false,
            "tui_live": false,
            "server_running": false,
            "accepting": false,
            "owner": null,
            "activity": null
        })
    );
}
```

In `receiver_status_reads_four_fields_without_mutating_workspace_or_machine_state`, add the lines `Owner     none` and `Activity  none`, and rename it `receiver_status_reads_its_fields_without_mutating_workspace_or_machine_state`. In `src/cli/server.rs`, `["brain", "receiver", "--json"]` and `["brain", "receiver", "status", "--json"]` parse and are read-only status invocations.

- [ ] **Step 2: See them fail.** Run `runtest --lib command::server::receiver`, `runtest --lib cli::server` and `runtest --test receiver_details_cli --test status_read_only`. Expected: no `OwnerRow`, unknown argument `--json`.

- [ ] **Step 3: Read the owner.** In `enablement.rs`:

```rust
/// Who serves a workspace's receiver, from the ownership record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerRow {
    Nobody,
    /// The record could not be read, which is not the same as nobody.
    Unknown,
    Tui(ReceiverOwner),
}

impl OwnerRow {
    /// Reads files only: no process is looked at and nothing is written.
    fn read(workspace_id: crate::workspace::WorkspaceId, enabled: bool, registered: bool) -> Self {
        let owner = crate::command::server::release::computer().and_then(|computer| {
            Ok(computer.receiver_owner(&workspace_id.to_string(), enabled, registered)?)
        });
        match owner {
            Ok(Some(owner)) => Self::Tui(owner),
            Ok(None) => Self::Nobody,
            Err(error) => {
                crate::logging::log(format!("receiver owner is unknown: {error:#}"));
                Self::Unknown
            }
        }
    }

    /// The Owner and Activity values.
    pub(super) fn values(self) -> (String, &'static str) {
        match self {
            Self::Nobody => ("none".to_owned(), "none"),
            Self::Unknown => ("unknown".to_owned(), "unknown"),
            Self::Tui(owner) => (
                format!("TUI {}", owner.tui_id.short()),
                owner.activity.label(),
            ),
        }
    }
}

/// Everything one status question needs, from one answer of the server.
pub(super) fn status_of(
    workspace_id: crate::workspace::WorkspaceId,
    enabled: bool,
    live: Option<crate::server::control::WorkspaceStatusSnapshot>,
) -> ReceiverStatus {
    let live_enabled = live.and_then(|status| status.receiver_enabled);
    ReceiverStatus {
        owner: OwnerRow::read(workspace_id, enabled, live_enabled.is_some()),
        ..receiver_status(enabled, live.is_some(), live_enabled)
    }
}
```

`receiver_status` stays a pure `const fn` and sets `owner: OwnerRow::Nobody`. `read_receiver_status` and `details::live_status` both end in `status_of(..)`, so the status command still sends one request to the server: `receiver_status_rejects_generation_replacement_in_its_single_control_probe` must pass unchanged.

A lost or damaged record is an error here, so both commands show `unknown` and `--json` says `live-state-unavailable`. `brain server status` is what names the reason.

Two values fill a gap in the spec: a workspace without a live TUI shows `none` for both rows, and a TUI whose receiver is off shows `off`.

- [ ] **Step 4: Show it.** `liveness_rows` adds two rows after `Accepting`, from `status.owner.values()`:

```rust
    let (owner, activity) = status.owner.values();
    // … after the four existing pairs
        ("Owner", owner.as_str()),
        ("Activity", activity),
```

`receiver_status_flash` adds `; owner {owner}`, and `, {activity}` when there is an owner, right after `accepting`.

- [ ] **Step 5: `--json`.** `ReceiverArgs` gets `/// Print one JSON object.` `#[arg(long)] pub json: bool`, and `ReceiverServerAction::Status` becomes `Status { json: bool }` in the same way. Update the patterns in `bootstrap_policy.rs` and `receiver/mod.rs`. `brain receiver --json status` counts too: pass `args.json || *json`. `src/command/server/receiver/json.rs`:

```rust
//! The `--json` form of `brain receiver` and `brain receiver status`.
//!
//! No address, URL or credential: those have their own commands.

use serde::Serialize;

use super::details::WorkspaceReport;
use super::enablement::{OwnerRow, ReceiverStatus};
use crate::ownership::report::Activity;

#[derive(Serialize)]
struct Document {
    schema_version: u32,
    workspaces: Vec<Workspace>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
enum State {
    Ready,
    /// The server did not answer, so what is live is unknown.
    LiveStateUnavailable,
    NeedsSetup,
}

#[derive(Serialize)]
struct Workspace {
    workspace: String,
    workspace_id: Option<String>,
    state: State,
    enabled: Option<bool>,
    tui_live: Option<bool>,
    server_running: Option<bool>,
    accepting: Option<bool>,
    owner: Option<String>,
    activity: Option<Activity>,
}

pub(super) fn render(reports: &[WorkspaceReport]) -> anyhow::Result<String> {
    let workspaces = reports.iter().map(workspace).collect();
    Ok(serde_json::to_string_pretty(&Document {
        schema_version: 1,
        workspaces,
    })?)
}

fn workspace(report: &WorkspaceReport) -> Workspace {
    match report {
        WorkspaceReport::Details(details) => one(
            &details.workspace,
            &details.workspace_id,
            details.enabled,
            details.live,
        ),
        WorkspaceReport::Unavailable { workspace, .. } => Workspace {
            workspace: workspace.clone(),
            workspace_id: None,
            state: State::NeedsSetup,
            enabled: None,
            tui_live: None,
            server_running: None,
            accepting: None,
            owner: None,
            activity: None,
        },
    }
}

fn one(name: &str, id: &str, enabled: bool, live: Option<ReceiverStatus>) -> Workspace {
    let owner = match live.map(|status| status.owner) {
        Some(OwnerRow::Tui(owner)) => Some(owner),
        _ => None,
    };
    Workspace {
        workspace: name.to_owned(),
        workspace_id: Some(id.to_owned()),
        state: match live {
            Some(status) if status.owner != OwnerRow::Unknown => State::Ready,
            _ => State::LiveStateUnavailable,
        },
        enabled: Some(enabled),
        tui_live: live.map(|status| status.tui_live),
        server_running: live.map(|status| status.server_running),
        accepting: live.map(|status| status.accepting),
        owner: owner.map(|owner| owner.tui_id.to_string()),
        activity: owner.map(|owner| owner.activity),
    }
}
```

`ReceiverDetails` gets `workspace_id: String`, filled from the record in `workspace_report` (`"e806258e-491a-436d-9db4-a5ca9903e0d4".to_owned()` in the test fixture). `details::run` gets `json: bool` and prints `json::render(&reports)` instead of the listing. `brain receiver status --json` is `details::run(context, true, true)`, which reports the selected workspace alone. Its text form does not change except for the two rows.

- [ ] **Step 6: See them pass.** Run the Step 2 commands, then `runtest --lib tui::app_actions` and `runtest --test receiver_enablement --test receiver_workspace_isolation`.

- [ ] **Step 7: Document.** Features: the two rows, their values, and that the palette's **Show receiver server status** shows the same. Data model: the JSON object, version 1. Integrations: what tells an idle receiver from a busy one. Keybindings: nothing changes, so check its row for that command and leave it.

- [ ] **Step 8: Commit** with gate G. Version 0.128.0. Subject: `feat(receiver): name the TUI that serves a workspace (v0.128.0)`.

## Phase D: Proof

### Task 17: Real processes on one record

help-me-pick: implement L3 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Accepted at `75ac10ab` (0.128.5).** Separate spec and quality reviews approved. The process fixtures and late server-generation checks passed, and six fault injections each failed at the intended assertions. Follow-up tests cover silent children, incomplete lines, continuous fixture output, and command capture deadlines. The final focused gate passed 61 tests with one helper ignored, strict Clippy passed, and the ownership process suite passed 20 consecutive runs with no fixture process left. The earlier nondiagnostic guard fixture failure could not be reproduced with the original fixture and improved diagnostics.

Everything here is a test. Where one fails, the earlier task has a fault: fix it there, red first, and say so in the commit.

**Files:**
- Create: `tests/ownership_processes.rs`, `tests/ownership_processes/helper.rs`, `tests/ownership_processes/commands.rs`
- Modify: `tests/server_lifecycle/recovery.rs`, `docs/testing.md`

A helper is the test binary itself, started again. It holds a real live lock and real claims, so killing it is what a crashed TUI looks like. Its steps arrive over a pipe, so nothing sleeps to synchronize.

| Area of the spec | Test |
| --- | --- |
| Competing claims | `one_of_two_processes_wins_each_conversation`: 40 races and both orders |
| Stale events | `late_writes_of_a_replaced_launch_change_nothing`; late heartbeats and unregisters in `tests/server_lifecycle/recovery.rs`; late hook events in `tests/fixtures/ownership/test_hooks.py` (Task 8) |
| Rotation | `tests/fixtures/ownership/test_hooks.py`, which stops the hook after each of its four steps (Task 8) |
| Lost record | `a_fresh_process_cannot_claim_after_the_record_was_lost`: the file deleted, replaced by its own copy, and gone with its folder, each with an owner, an uncertain launch, an open TUI and a new one. `a_lost_record_is_named_and_no_command_replaces_it`. In one process: `src/ownership/{witness,lost_record}_tests.rs` (Tasks 2 and 5) |
| Process identity | `src/ownership/{process,decision}_tests.rs` (Task 1), `src/ownership/evidence_tests.rs` (Task 5): another process with the ID, the same second, an unreadable answer, no guard |
| The guard | `tests/agent_guard.rs` (Task 3) |
| Crash points | `a_killed_tui_keeps_exactly_what_cannot_be_proven`: killed at each of the four states |
| Reboot | `a_restart_of_the_computer_frees_an_unprovable_claim` |
| Server | `two_tui_heartbeats_race_recovery_and_share_one_replacement_generation`, extended in Step 3 |
| Order of a quit | Task 13's tests, and case O11 |
| Compatibility | `tests/live_updates/upgrade.rs` and `tests/startup_migration/live_ownership.rs` (Task 9), the older client of Task 12, and case O12 |
| Read-only | `looking_and_refusing_leave_the_record_byte_for_byte` |

- [x] **Step 1: Write the tests.** `plan_file` these three files.

**File `tests/ownership_processes.rs`**

```rust
//! Separate TUI processes on one ownership record: competing claims, crash
//! points and late writers.
//!
//! A helper is this test binary again. It holds a real live lock and a real
//! claim, so killing it is what a crashed TUI looks like.

#[path = "ownership_processes/commands.rs"]
mod commands;
#[path = "ownership_processes/helper.rs"]
mod helper;

use std::path::Path;
use std::time::{Duration, Instant};

use brain::agent::AgentKind;
use brain::ownership::handle::{ClaimRefusal, Home, LaunchIdentity};
use brain::ownership::model::{LaunchState, NativeConversation, SessionRole};
use brain::ownership::release::Reason;
use brain::ownership::schema::{Record, record_path};
use brain::ownership::store::Contents;
use brain::startup_migration::live;
use helper::{Tui, own};

fn computer(home: &Path) -> Home {
    Home::new(home.to_path_buf(), live::lock_held).unwrap()
}

fn contents(home: &Path) -> Contents {
    Record::open_read_only(home, &computer(home).boot_id)
        .unwrap()
        .unwrap()
        .contents()
        .unwrap()
}

fn identity(nonce: &str, id: &str) -> LaunchIdentity {
    LaunchIdentity {
        nonce: nonce.to_owned(),
        instance_id: None,
        tab_title: "Main".to_owned(),
        role: SessionRole::Main,
        frontend: AgentKind::Codex,
        native_id: Some(id.to_owned()),
    }
}

/// Whether a process still exists, dead children of this test aside.
fn runs(pid: u32) -> bool {
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&output.stdout);
    !state.trim().is_empty() && !state.trim_start().starts_with('Z')
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::yield_now();
    }
}

#[test]
fn one_of_two_processes_wins_each_conversation() {
    let home = tempfile::tempdir().unwrap();
    let mut brain = Tui::start(home.path(), "brain");
    let mut family = Tui::start(home.path(), "family");

    // Each of them first, one after the other.
    assert_eq!(brain.ask("claim n1 a"), "claimed");
    assert_eq!(family.ask("claim n2 a"), "open brain");
    assert_eq!(family.ask("claim n3 b"), "claimed");
    assert_eq!(brain.ask("claim n4 b"), "open family");

    // Then both at once. Whoever wins, the loser is told who did.
    for round in 0..40 {
        brain.send(&format!("claim brain-{round} shared-{round}"));
        family.send(&format!("claim family-{round} shared-{round}"));
        let answers = [brain.answer(), family.answer()];
        assert!(
            answers == ["claimed", "open brain"] || answers == ["open family", "claimed"],
            "{answers:?}"
        );
    }
    assert_eq!(contents(home.path()).owners.len(), 42);
}

#[test]
fn a_killed_tui_keeps_exactly_what_cannot_be_proven() {
    for (steps, state, reason) in [
        (&["claim n1 a"][..], LaunchState::Claimed, None),
        (
            &["claim n1 a", "spawning"],
            LaunchState::Spawning,
            Some(Reason::RestartNeeded),
        ),
        (
            &["claim n1 a", "spawning", "stubborn"],
            LaunchState::Running,
            Some(Reason::AgentRunning),
        ),
        (
            &["claim n1 a", "spawning", "stubborn", "stopping"],
            LaunchState::Stopping,
            Some(Reason::AgentRunning),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut tui = Tui::start(home.path(), "brain");
        for step in steps {
            tui.ask(step);
        }
        let agent = tui.agent();
        assert_eq!(
            computer(home.path()).stuck().unwrap(),
            [],
            "its TUI is alive"
        );
        tui.kill();
        assert_eq!(contents(home.path()).owners[0].launch.state, state);

        let stuck = computer(home.path()).stuck().unwrap();
        let reasons: Vec<_> = stuck.iter().map(|session| session.reason).collect();
        assert_eq!(reasons, reason.into_iter().collect::<Vec<_>>(), "{state:?}");
        if let Some(pid) = agent {
            assert!(runs(pid), "looking must not stop it");
        }

        // The next TUI of the workspace, as at its start.
        let (_live, next) = own(home.path(), "brain").unwrap();
        let claim = next.claim(identity("n2", "a"));
        if state == LaunchState::Spawning {
            assert!(matches!(claim, Err(ClaimRefusal::Protected { .. })));
            assert_eq!(contents(home.path()).owners.len(), 1);
            continue;
        }
        let _claim = claim.unwrap_or_else(|refusal| panic!("{state:?}: {refusal:?}"));
        assert!(agent.is_none_or(|pid| !runs(pid)), "one writer at a time");
    }
}

/// Nothing of the old boot can run after a restart, so a record and a note of
/// another boot are what a restarted computer finds.
fn restart_computer(home: &Path) {
    const EARLIER: &str = "00000000-0000-0000-0000-000000000001";
    let boot = computer(home).boot_id;
    let note = |boot: &str| home.join(format!(".config/brain/ownership/{boot}.json"));
    std::fs::rename(note(&boot), note(EARLIER)).unwrap();
    let record = record_path(home, &boot);
    if record.exists() {
        std::fs::rename(record, record_path(home, EARLIER)).unwrap();
    }
}

#[test]
fn a_restart_of_the_computer_frees_an_unprovable_claim() {
    let home = tempfile::tempdir().unwrap();
    let mut tui = Tui::start(home.path(), "brain");
    tui.ask("claim n1 a");
    tui.ask("spawning");
    tui.kill();
    let (_live, next) = own(home.path(), "brain").unwrap();
    assert!(next.claim(identity("n2", "a")).is_err());
    drop(next);

    restart_computer(home.path());
    let (_live, next) = own(home.path(), "brain").unwrap();
    assert!(next.claim(identity("n3", "a")).is_ok());
}

/// The case that a record which rebuilds itself gets wrong: between the loss and
/// the moment its owner notices, a fresh process would find an empty record.
#[test]
fn a_fresh_process_cannot_claim_after_the_record_was_lost() {
    type Loss = fn(&Path);
    let deleted: Loss = |record| std::fs::remove_file(record).unwrap();
    let replaced: Loss = |record| {
        let copy = record.with_extension("copy");
        std::fs::copy(record, &copy).unwrap();
        std::fs::rename(copy, record).unwrap();
    };
    let cache_deleted: Loss = |record| std::fs::remove_dir_all(record.parent().unwrap()).unwrap();
    for lose in [deleted, replaced, cache_deleted] {
        let home = tempfile::tempdir().unwrap();
        let mut owner = Tui::start(home.path(), "brain");
        for step in ["claim n1 a", "spawning", "agent"] {
            owner.ask(step);
        }
        let agent = owner.agent().unwrap();
        // This one ended while starting an agent, so it can never say what runs.
        let mut uncertain = Tui::start(home.path(), "work");
        uncertain.ask("claim n2 b");
        uncertain.ask("spawning");
        uncertain.kill();
        let mut waiting = Tui::start(home.path(), "family");

        let record = record_path(home.path(), &computer(home.path()).boot_id);
        lose(&record);
        let folder = record.parent().unwrap();
        let left = (folder.exists(), std::fs::read(&record).ok());
        let lost = "Brain lost its record of running conversations.";
        for id in ["a", "b", "c"] {
            assert!(waiting.ask(&format!("claim n3 {id}")).starts_with(lost));
        }
        assert!(Tui::refused(home.path(), "fresh").starts_with(lost));
        assert!(owner.ask("claim n3 c").starts_with(lost));
        // Nothing was put back, nothing was stopped, and the agent goes on.
        assert_eq!((folder.exists(), std::fs::read(&record).ok()), left);
        assert!(runs(agent));

        restart_computer(home.path());
        assert_eq!(
            Tui::start(home.path(), "fresh").ask("claim n3 a"),
            "claimed"
        );
    }
}

#[test]
fn late_writes_of_a_replaced_launch_change_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut old = Tui::start(home.path(), "brain");
    for step in ["claim n1 a", "spawning", "agent"] {
        old.ask(step);
    }
    let pid = old.agent().unwrap();
    let before = contents(home.path()).owners.remove(0);
    old.kill();

    let mut new = Tui::start(home.path(), "family");
    assert_eq!(new.ask("claim n2 a"), "claimed");
    new.ask("spawning");
    new.ask("agent");
    wait_until("the new agent's start time", || {
        let owners = contents(home.path()).owners;
        owners[0]
            .launch
            .agent
            .as_ref()
            .is_some_and(|agent| agent.started.is_some())
    });
    let owned = contents(home.path());

    // Everything the old TUI, its hooks or a slow recovery could still send.
    let mut record = Record::open(home.path(), &computer(home.path()).boot_id).unwrap();
    let (tui, nonce) = (before.launch.tui_id, before.launch.launch_nonce.as_str());
    let conversation = NativeConversation {
        frontend: AgentKind::Codex,
        native_id: "a".to_owned(),
    };
    assert!(!record.advance(tui, nonce, LaunchState::Stopping).unwrap());
    assert!(!record.record_agent(tui, nonce, pid).unwrap());
    record.record_start_time(tui, nonce, pid, "then").unwrap();
    assert!(!record.release(tui, nonce).unwrap());
    assert!(!record.clear(nonce, before.launch.revision).unwrap());
    // The right launch and an old view of it.
    assert!(!record.clear("n2", 1).unwrap());
    // Another TUI's launch.
    assert!(!record.release(tui, "n2").unwrap());
    assert_eq!(contents(home.path()), owned);
    let holder = record.owner_of(&conversation).unwrap().unwrap();
    assert_eq!(holder.launch.launch_nonce, "n2");
}

#[test]
fn a_tui_that_ends_normally_leaves_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut tui = Tui::start(home.path(), "brain");
    assert_eq!(tui.ask("claim n1 a"), "claimed");
    assert_eq!(tui.ask("leave"), "left");
    assert_eq!(contents(home.path()), Contents::default());
}

/// Not a test of its own: the body of a helper process.
#[test]
#[ignore = "started by the tests above"]
fn helper_process() {
    helper::run();
}
```

**File `tests/ownership_processes/helper.rs`**

```rust
//! A TUI process that does one step at a time, and the test's end of it.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use brain::ownership::guard::AgentGuard;
use brain::ownership::handle::{ClaimRefusal, Ownership};
use brain::ownership::model::{AgentProcess, TuiId, TuiRow};
use brain::ownership::schema::RecordError;
use brain::startup_migration::live::LiveGuard;
use brain::workspace::WorkspaceId;

const HOME: &str = "BRAIN_TEST_OWNERSHIP_HOME";
const WORKSPACE: &str = "BRAIN_TEST_OWNERSHIP_WORKSPACE";
/// The test harness prints lines of its own.
const MARK: &str = "helper: ";
/// Ends with its TUI, like the real ones.
const AGENT: &str = "exec sleep 600";
/// Outlives its TUI, so that the next one has something to stop.
const STUBBORN: &str = "trap '' HUP; exec sleep 600";

/// A live TUI of `workspace` in this process.
pub fn own(home: &Path, workspace: &str) -> Result<(LiveGuard, Ownership), RecordError> {
    let id = WorkspaceId::new();
    let live = LiveGuard::register_tui(home, id, workspace).unwrap();
    let row = TuiRow {
        tui_id: TuiId::new(),
        workspace_id: id.to_string(),
        workspace_name: workspace.to_owned(),
        brain_version: "0.0.0".to_owned(),
        process: AgentProcess {
            pid: std::process::id(),
            started: None,
        },
        live_lock: live.lock_name().to_owned(),
        started_at: 1,
        superseded: false,
    };
    let mut computer = super::computer(home);
    computer.guard_program = Some(env!("CARGO_BIN_EXE_brain").into());
    Ok((live, Ownership::register(computer, row)?))
}

pub struct Tui {
    home: PathBuf,
    child: Child,
    commands: ChildStdin,
    answers: BufReader<ChildStdout>,
    agent: Option<u32>,
}

impl Tui {
    pub fn start(home: &Path, workspace: &str) -> Self {
        let (tui, answer) = Self::begin(home, workspace);
        assert_eq!(answer, "ready");
        tui
    }

    /// A TUI that may not open, and what it says about that.
    pub fn refused(home: &Path, workspace: &str) -> String {
        Self::begin(home, workspace).1
    }

    fn begin(home: &Path, workspace: &str) -> (Self, String) {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["helper_process", "--exact", "--ignored", "--nocapture"])
            .env(HOME, home)
            .env(WORKSPACE, workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut tui = Self {
            home: home.to_path_buf(),
            commands: child.stdin.take().unwrap(),
            answers: BufReader::new(child.stdout.take().unwrap()),
            child,
            agent: None,
        };
        let answer = tui.answer();
        (tui, answer)
    }

    pub fn send(&mut self, command: &str) {
        writeln!(self.commands, "{command}").unwrap();
    }

    pub fn answer(&mut self) -> String {
        loop {
            let mut line = String::new();
            assert_ne!(self.answers.read_line(&mut line).unwrap(), 0, "it ended");
            // The harness may leave its own text in front, without a newline.
            if let Some((_, answer)) = line.split_once(MARK) {
                let answer = answer.trim_end().to_owned();
                if let Some(pid) = answer.strip_prefix("agent ") {
                    self.agent = pid.parse().ok();
                }
                return answer;
            }
        }
    }

    pub fn ask(&mut self, command: &str) -> String {
        self.send(command);
        self.answer()
    }

    pub const fn agent(&self) -> Option<u32> {
        self.agent
    }

    /// As a crash does it: no cleanup, and the agent goes on.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The guard of a stubborn agent ends it, so nothing here needs its ID.
        let _ = super::computer(&self.home).clear_all();
    }
}

fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{MARK}{text}").unwrap();
    out.flush().unwrap();
}

/// The helper process: one command per line, one answer each.
#[allow(clippy::zombie_processes)] // The test or the next TUI ends the agents.
pub fn run() {
    let Some(home) = std::env::var_os(HOME) else {
        return;
    };
    let workspace = std::env::var(WORKSPACE).unwrap();
    let home = Path::new(&home);
    let (_live, ownership) = match own(home, &workspace) {
        Ok(owned) => owned,
        Err(error) => return say(&error.to_string()),
    };
    let mut leases = Vec::new();
    let mut guard = None;
    say("ready");
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let words: Vec<_> = line.split(' ').collect();
        match words[..] {
            ["claim", nonce, id] => match ownership.claim(super::identity(nonce, id)) {
                Ok(lease) => {
                    leases.push(lease);
                    say("claimed");
                }
                Err(ClaimRefusal::Open { workspace, .. }) => say(&format!("open {workspace}")),
                Err(ClaimRefusal::Record(error)) => say(&error.to_string()),
                Err(other) => say(&format!("refused {other:?}")),
            },
            ["spawning"] => {
                guard = leases.last_mut().unwrap().mark_spawning().unwrap();
                say("spawning");
            }
            ["agent" | "stubborn"] => {
                let guard = guard.take().unwrap();
                let agent = Command::new(&guard.program)
                    .args(guard.arguments(if line == "agent" { AGENT } else { STUBBORN }))
                    .process_group(0)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap();
                leases.last().unwrap().mark_running(agent.id()).unwrap();
                wait_for_agent(home, &guard, agent.id());
                say(&format!("agent {}", agent.id()));
            }
            ["stopping"] => {
                leases.last().unwrap().mark_stopping().unwrap();
                say("stopping");
            }
            ["leave"] => {
                leases.clear();
                ownership.leave().unwrap();
                say("left");
            }
            _ => panic!("unknown command {line}"),
        }
    }
}

/// Until its guard is in place and its start time is recorded.
fn wait_for_agent(home: &Path, guard: &AgentGuard, pid: u32) {
    super::wait_until("the agent", || {
        let lock = std::fs::File::open(&guard.lock).unwrap();
        let guarded = fs2::FileExt::try_lock_shared(&lock).is_err();
        guarded
            && super::contents(home)
                .owners
                .iter()
                .filter_map(|owner| owner.launch.agent.as_ref())
                .any(|agent| agent.pid == pid && agent.started.is_some())
    });
}
```

**File `tests/ownership_processes/commands.rs`**

```rust
//! The real `brain server` commands beside live and ended TUIs.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::helper::Tui;
use brain::ownership::schema::record_path;

/// The exit code, and everything the command printed.
fn brain(home: &Path, arguments: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_brain"))
        .args(arguments)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("BRAIN_WORKSPACE")
        .env_remove("BRAIN_WORKSPACE_ID")
        .env("NO_COLOR", "1")
        .current_dir(home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let mut text = String::from_utf8(output.stdout).unwrap();
    text.push_str(&String::from_utf8(output.stderr).unwrap());
    (output.status.code().unwrap(), text)
}

/// Every file of the record and its note, with its bytes.
fn files(home: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut folders = [".cache", ".config"]
        .map(|parent| home.join(parent).join("brain/ownership"))
        .to_vec();
    let mut files = BTreeMap::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let content = fs::read(&path).unwrap();
                files.insert(path, content);
            }
        }
    }
    files
}

/// `brain` has conversation `a` open. `family` ended while starting `b`.
fn two_tuis(home: &Path) -> Tui {
    // The first command on a computer runs Brain's own migrations.
    let (code, printed) = brain(home, &["server", "status"]);
    assert_eq!(code, 0, "{printed}");
    let mut open = Tui::start(home, "brain");
    open.ask("claim n1 a");
    let mut ended = Tui::start(home, "family");
    ended.ask("claim n2 b");
    ended.ask("spawning");
    ended.kill();
    open
}

/// Run `brain server …` and expect an exit code, a text and no change at all.
fn expect(home: &Path, arguments: &[&str], code: i32, text: &str) {
    let before = files(home);
    let arguments = [&["server"], arguments].concat();
    let (found, printed) = brain(home, &arguments);
    assert_eq!(found, code, "{arguments:?}: {printed}");
    assert!(printed.contains(text), "{arguments:?}: {printed}");
    assert_eq!(files(home), before, "{arguments:?} wrote");
}

#[test]
fn looking_and_refusing_leave_the_record_byte_for_byte() {
    let home = tempfile::tempdir().unwrap();
    let _open = two_tuis(home.path());
    assert!(files(home.path()).len() >= 2);
    for (arguments, code, text) in [
        (&["status"][..], 0, "Needs attention"),
        (&["status", "--json"], 0, "restart-needed"),
        // Nobody to ask, so the list names the command instead.
        (&["release"], 2, "brain server release codex b"),
        (&["release", "codex", "a", "--yes"], 1, "open in brain"),
        (&["release", "codex", "b", "--yes"], 1, "Restart this computer"),
        (&["release", "codex", "unknown"], 0, "Nothing to clear"),
    ] {
        expect(home.path(), arguments, code, text);
    }
    assert!(
        !home.path().join(".cache/brain/server/process.json").exists(),
        "looking never starts a server"
    );
}

#[test]
fn a_lost_record_is_named_and_no_command_replaces_it() {
    let home = tempfile::tempdir().unwrap();
    let _open = two_tuis(home.path());
    let boot = super::computer(home.path()).boot_id;
    fs::remove_file(record_path(home.path(), &boot)).unwrap();
    let lost = "until you restart this computer";
    for (arguments, code, text) in [
        (&["status"][..], 0, lost),
        (&["status", "--json"], 0, r#""record": "lost""#),
        (&["release"], 1, lost),
        (&["release", "codex", "b", "--yes"], 1, lost),
    ] {
        expect(home.path(), arguments, code, text);
    }
}
```

- [x] **Step 2: Run them, and prove that they can fail.** `runtest --test ownership_processes`. Expected: 8 passed, 1 ignored (the helper's body). Then break one guard at a time in the working tree, see the named test fail, and put the line back:

| Break | Must fail |
| --- | --- |
| `store/claims.rs`: `ON CONFLICT DO UPDATE SET launch_nonce = excluded.launch_nonce` | `one_of_two_processes_wins_each_conversation` |
| `decision.rs`: `spawning` without a process ID reads as stopped | `a_killed_tui_keeps_exactly_what_cannot_be_proven`, `a_restart_of_the_computer_frees_an_unprovable_claim`, `looking_and_refusing_leave_the_record_byte_for_byte` |
| `store/claims.rs`: `delete_launch` checks `current.is_none()` and ignores the revision | `late_writes_of_a_replaced_launch_change_nothing` |
| `schema.rs`: `open` creates a new file when the note names one that is missing | `a_fresh_process_cannot_claim_after_the_record_was_lost` |
| `schema.rs`: `open_read_only` answers `Ok(None)` whenever the file is missing | `a_lost_record_is_named_and_no_command_replaces_it` |

`git diff --stat src` must be empty afterwards. Then run the suite 20 times in a row, in a folder of its own:

```sh
own=$(umask 077 && mktemp -d /tmp/m3.XXXXXX)
passed=0
for run in $(seq 20); do TMPDIR="$own" runtest --test ownership_processes || break; passed=$run; done
echo "$passed of 20 runs passed"
left "$own"
```

Expected: `20 of 20 runs passed`, and `left` prints nothing. A guard's command names its test's folder, and a guard outlives every process of its agent, so no guard means no agent.

- [x] **Step 3: Both TUIs return to one server.** In `tests/server_lifecycle/recovery.rs`, in `two_tui_heartbeats_race_recovery_and_share_one_replacement_generation`, after `assert_ne!(family_recovered, Some(server.generation));`:

```rust
    // The new server knows both owners. The old generation is refused.
    let (tuis, omitted) = server
        .client
        .live_tuis(family_recovered.unwrap())
        .expect("list the TUIs");
    let mut listed: Vec<_> = tuis.iter().map(|tui| tui.tui_id).collect();
    let mut owners = vec![family.owned.id, personal.owned.id];
    listed.sort_unstable_by_key(ToString::to_string);
    owners.sort_unstable_by_key(ToString::to_string);
    assert_eq!((listed, omitted), (owners, false));
    assert!(server.client.live_tuis(server.generation).is_err());
    assert!(
        server
            .client
            .register_generation(&family.registration(server.generation))
            .is_err(),
        "a late registration for the old server"
    );
```

Run `runtest --test server_lifecycle recovery`. Expected: all pass.

- [x] **Step 4: Document.** Testing: a section **Live ownership tests** with the table above and how the helper works.

- [x] **Step 5: Commit** with gate G. Version 0.128.1. Subject: `test(ownership): race, kill and restart real TUI processes (v0.128.1)`.

### Task 18: The live harness and its first cases

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Implementation checkpoint (2026-12-30, 0.128.6).** Python 3.13.13 showed
the three expected import errors, then passed all 15 harness tests. Both
offline harness suites and strict release Clippy passed. The first O01 run
failed at server startup because the nested case homes produced 108-byte socket
paths. With a short temporary root, O01 (3/3), O02 (1/1) and O03 (6/6) passed
without retries on the same fast-test binary. All ten rows independently
validated against the tested revision and binary hash. Each receiver case
delivered one simulated answer. No case left an owner, agent or server running.
Reports stay private outside Git. The full gate uses the release binary.

**Spec review follow-up (2026-12-30, 0.128.7).** O01 now checks role,
frontend and full native ID under each TUI in both output formats. It gets
the Skill ID from the transcript containing the simulated reply. Each
frontend had seven path-bearing startup entries from 0.124.0 producers.
The two status probes added none. The path check exempts only those original
entries as described in [testing](../../testing.md#m3-live-ownership-cases).
O03 checks both workspaces in both plain status commands while the request
is held. Ownership counters require integers. All 22 offline M3 tests, the
M1/M2 harness suites, the nine affected live cases and strict release Clippy
passed. O02 is unchanged.

**Quality review follow-up (2026-12-30, 0.128.8).** The independent
validator now checks frame counts and sequence numbers together. It also
requires checked deliveries and integer notice counts for O02, O03 and O09. O01
requires both status probes to succeed and checks both output streams for
private data. All 25 offline M3 tests, both M1/M2 harness suites and strict
release Clippy passed. All ten saved live cases passed the new validator
against their original revisions and binary hashes. The three O01 cases
also passed fresh runs without retries. O02 and O03 execution did not change.

**Accepted at `bc02ed75` (0.128.8).** Independent spec and quality reviews approved after strengthening window and receiver identity checks, both status output streams, log privacy checks, and report validation. Under a short temporary root, O01/O02/O03 passed 3/1/6 on the three frontend binaries with simulated providers. Corrected live rows were rerun when their assertions changed. All 25 offline M3 tests, M1 and M2 harness suites, and strict Clippy passed. Existing generic startup log entries with fixture paths are exempted by exact pre-status occurrence; all logs remain checked for seeded private content.

Real `brain`, real agents, a real terminal. Each case has its own home, a simulated provider and a simulated model, inside the M1 sandbox that denies all network except loopback.

**Files:**
- Create: `scripts/check_m3_ownership.py`, `tests/fixtures/m1/{m3_cases,m3_window,m3_computer,m3_scene,m3_looking,m3_matrix,m3_evidence,m3_evidence_fixtures}.py`, `tests/fixtures/m1/{test_m3_cases,test_m3_window,test_m3_evidence}.py`
- Modify: `tests/fixtures/m1/{isolated,m2_common,m2_evidence,m2_rx_helpers,model}.py`, `docs/testing.md`

- [x] **Step 1: Write the failing tests.** `plan_file` these three. `tests/m1_harness.rs` already runs every `test_*.py` in that folder, so they need no Rust test of their own.

**File `tests/fixtures/m1/test_m3_cases.py`**

```python
"""The parts of the live-ownership runner that need no Brain."""
from __future__ import annotations

import os
import pathlib
import socket
import subprocess
import tempfile
import threading
import unittest

from isolated import verify_outbound_denied_once, wrap_loopback_only
from m3_cases import expected_m3_keys
from m3_computer import Gate, Left, boot_id, left_behind, started_at
from m3_looking import conversation_file
from m3_matrix import select_keys
from m3_window import wait_for

SOON = 5.0


class CaseTests(unittest.TestCase):
    def test_a_run_is_all_cases_one_row_or_named_cases(self) -> None:
        self.assertEqual(select_keys(None, None), expected_m3_keys())
        self.assertEqual(select_keys("O02", None), ["O02:codex"])
        self.assertEqual(select_keys(None, ["O05:pi"]), ["O05:pi"])
        for row, cases in (("O13", None), (None, ["O05:nobody"])):
            with self.subTest(row=row, cases=cases), self.assertRaises(ValueError):
                select_keys(row, cases)

    def test_a_gate_lets_the_first_through_and_holds_the_rest(self) -> None:
        gate = Gate(passes=1)
        self.addCleanup(gate.close)
        went_on: list[int] = []

        def caller(number: int) -> None:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as waiting:
                waiting.settimeout(SOON)
                waiting.connect(str(gate.path))
                waiting.sendall(b"ready")
                if waiting.recv(1):
                    went_on.append(number)

        first = threading.Thread(target=caller, args=(1,))
        first.start()
        first.join(SOON)
        self.assertEqual(went_on, [1])
        second = threading.Thread(target=caller, args=(2,))
        second.start()
        wait_for("the second caller", lambda: gate.arrived == 2, SOON)
        second.join(0.1)
        self.assertEqual(went_on, [1])
        gate.open()
        second.join(SOON)
        self.assertEqual(went_on, [1, 2])

    def test_the_sandbox_lets_brain_read_start_times_and_still_has_no_network(self) -> None:
        program, arguments = wrap_loopback_only("/bin/ps", ["-o", "lstart=", "-p", str(os.getpid())])
        inside = subprocess.run(
            [str(program), *arguments], capture_output=True, text=True, timeout=10, check=False,
            env={"LC_ALL": "C", "TZ": "UTC"},
        )
        self.assertEqual((inside.returncode, inside.stderr), (0, ""))
        self.assertEqual(inside.stdout.strip(), started_at(os.getpid()))
        self.assertTrue(verify_outbound_denied_once())

    def test_only_what_names_the_case_may_be_killed(self) -> None:
        listing = """\
    1     1 /sbin/launchd
   20    20 /x/brain __agent-guard /tmp/case-a/home/b.guards/n.lock /tmp/case-a/home/live /bin/sh -c claude
   21    20 claude --resume one
   30    30 somebody else, with a process ID that this case recorded
   31    30 their child
   40    39 /bin/sh /tmp/case-a/tools/open http://127.0.0.1
   50    50 /x/brain __agent-guard /tmp/case-b/home/b.guards/n.lock /tmp/case-b/home/live /bin/sh -c claude
   51    50 claude
"""
        left = left_behind(listing, "case-a", {20, 30})
        self.assertEqual(left, Left(seen=[20, 21, 30, 31, 40], ours=[20, 21, 40]))

    def test_a_conversation_is_found_by_its_whole_id(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            kept = pathlib.Path(folder) / "sessions" / "rollout-one-0199-aa.jsonl"
            kept.parent.mkdir()
            kept.write_text("{}\n", encoding="utf-8")
            self.assertEqual(conversation_file(pathlib.Path(folder), "0199-aa"), kept)
            self.assertIsNone(conversation_file(pathlib.Path(folder), "0199-bb"))
            self.assertIsNone(conversation_file(pathlib.Path(folder), ""))

    def test_the_boot_has_a_name(self) -> None:
        self.assertRegex(boot_id(), r"^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$")


if __name__ == "__main__":
    unittest.main()
```

**File `tests/fixtures/m1/test_m3_window.py`**

```python
"""The window driver against small stand-ins for Brain, without a frontend."""
from __future__ import annotations

import os
import pathlib
import signal
import sys
import tempfile
import textwrap
import threading
import unittest

from frames import FrameSnapshot
from m3_window import Stuck, Window, wait_for

SOON = 5.0

# Prints what it reads and ends with Ctrl+Q, like a very small TUI.
ECHO = """
import os, sys, tty
tty.setraw(0)
os.write(1, b"ready ")
while True:
    keys = os.read(0, 64)
    if b"\\x11" in keys:
        os.write(1, b"bye")
        raise SystemExit(int(sys.argv[1]))
    if b"\\x10" in keys:
        os.write(1, b"Command palette > ")
    elif keys == b"\\r":
        os.write(1, b" entered ")
    else:
        os.write(1, keys.replace(b"\\x1b", b""))
"""


class PlainScreen:
    """Everything ever printed, as one line."""

    def __init__(self) -> None:
        self.seen = b""
        self.seq = 0

    def feed(self, chunk: bytes) -> None:
        self.seen += chunk

    def snapshot(self) -> FrameSnapshot:
        self.seq += 1
        return FrameSnapshot(self.seq, 32, 160, (0, 0), (self.seen.decode("utf-8", "replace"),))

    def close(self) -> None:
        pass


class PanelScreen(PlainScreen):
    """The same, inside an open brain panel."""

    def snapshot(self) -> FrameSnapshot:
        printed = " ".join(super().snapshot().lines[0].split())[-70:]
        rows = [" " * 80 + "┌" + "─" * 79, *[" " * 80 + "│" + printed] * 12]
        return FrameSnapshot(self.seq, 32, 160, (0, 0), tuple(rows))


class HardOfHearing(PanelScreen):
    """Shows nothing of the first prompt, like an agent that does not listen yet."""

    def feed(self, chunk: bytes) -> None:
        lost = b"to word" in chunk and not self.seen.endswith(b"lost ")
        super().feed(b"lost " if lost and b"lost" not in self.seen else chunk)


class Model:
    """Got the request once the stand-in saw Enter."""

    def __init__(self, screen: PlainScreen) -> None:
        self.screen = screen

    def matched_nonce_order(self) -> list[str]:
        return ["word"] if b"entered" in self.screen.seen else []

    def held_request_seen(self, _nonce: str) -> bool:
        return False


class WindowTests(unittest.TestCase):
    def open(self, code: int = 0, screen: PlainScreen | None = None) -> Window:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        base = pathlib.Path(folder.name)
        script = base / "echo.py"
        script.write_text(textwrap.dedent(ECHO), encoding="utf-8")
        window = Window(
            pathlib.Path(sys.executable),
            ["-I", "-B", str(script), str(code)],
            frontend="claude",
            cwd=base,
            env={"PATH": "/usr/bin:/bin", "HOME": str(base), "TERM": "xterm-256color"},
            screen=screen or PlainScreen(),
            limit_seconds=30.0,
        )
        self.addCleanup(window.close)
        window.wait_text("ready", seconds=SOON)
        return window

    def test_a_palette_command_waits_for_each_step(self) -> None:
        window = self.open()
        window.command("Rename")
        window.wait_text("Rename entered", seconds=SOON)
        self.assertTrue(window.quit(seconds=SOON).endswith("bye"))
        self.assertEqual(len(window.runs), 1)
        self.assertGreater(window.frames, 0)

    def test_a_prompt_that_got_lost_is_typed_again(self) -> None:
        for screen in (PanelScreen(), HardOfHearing()):
            with self.subTest(type(screen).__name__):
                window = self.open(screen=screen)
                window.turn(Model(screen), "word", seconds=4 * SOON)
                self.assertEqual(screen.seen.count(b"to word"), 1)
                self.assertEqual(b"lost" in screen.seen, isinstance(screen, HardOfHearing))
                window.quit(seconds=SOON)

    def test_a_bad_exit_and_a_missing_text_are_failures(self) -> None:
        with self.assertRaisesRegex(Stuck, "ended with 3"):
            self.open(code=3).quit(seconds=SOON)
        window = self.open()
        with self.assertRaisesRegex(Stuck, "timed out waiting for .*nowhere"):
            window.wait_text("nowhere", seconds=0.2)
        window.quit(seconds=SOON)
        with self.assertRaisesRegex(Stuck, "it ended while waiting for .*nowhere"):
            window.wait_text("nowhere", seconds=SOON)

    def test_a_killed_window_ends_at_once_and_says_so(self) -> None:
        window = self.open()
        window.kill()
        self.assertTrue(window.ended() and window.killed)
        self.assertEqual(window.runs[0].exit_code, -signal.SIGKILL)
        with self.assertRaises(ProcessLookupError):
            os.kill(window.pid, 0)

    def test_two_windows_do_not_share_what_they_observed(self) -> None:
        first, second = self.open(), self.open()
        first.quit(seconds=SOON)
        self.assertFalse(second.ended())
        second.quit(seconds=SOON)
        self.assertNotEqual(first.runs[0].sandbox_pid, second.runs[0].sandbox_pid)

    def test_a_wait_sees_what_came_with_the_end(self) -> None:
        ended = threading.Event()
        ended.set()
        self.assertEqual(wait_for("it", lambda: "last words", 1.0, ended), "last words")


if __name__ == "__main__":
    unittest.main()
```

**File `tests/fixtures/m1/test_m3_evidence.py`**

```python
"""The live-ownership report is refused when anything in it is missing or wrong."""
from __future__ import annotations

import pathlib
import tempfile
import unittest
from typing import Any, Callable

from m2_evidence_fixtures import VALID_SHA256, write_rows
from m3_cases import expected_m3_keys
from m3_evidence import validate_m3_report
from m3_evidence_fixtures import valid_m3_row

Row = dict[str, Any]


class EvidenceTests(unittest.TestCase):
    def errors(self, change: Callable[[list[Row]], None] = lambda rows: None) -> list[str]:
        rows = [valid_m3_row(key) for key in expected_m3_keys()]
        change(rows)
        with tempfile.TemporaryDirectory() as folder:
            return validate_m3_report(
                write_rows(pathlib.Path(folder) / "m3.jsonl", rows),
                expected_revision="deadbeef",
                expected_binary_sha256=VALID_SHA256,
            )

    def test_there_are_29_cases_and_every_frontend_has_each_shared_one(self) -> None:
        keys = expected_m3_keys()
        self.assertEqual(len(keys), 29)
        for row in ("O01", "O04", "O05", "O06", "O07", "O09"):
            self.assertEqual(
                [key for key in keys if key.startswith(row)],
                [f"{row}:claude", f"{row}:codex", f"{row}:pi"],
            )
        self.assertEqual(sum(key.startswith("O03") for key in keys), 6)

    def test_a_complete_report_passes(self) -> None:
        self.assertEqual(self.errors(), [])

    def test_each_defect_is_named(self) -> None:
        def row(rows: list[Row], key: str) -> Row:
            return next(found for found in rows if found["case_key"] == key)

        defects: dict[str, Callable[[list[Row]], None]] = {
            "missing 1 m3 case(s)": lambda rows: rows.remove(row(rows, "O10:claude")),
            "duplicate case_key: O02:codex": lambda rows: rows.append(row(rows, "O02:codex")),
            "O01:pi: revision mismatch": lambda rows: row(rows, "O01:pi").update(revision="other"),
            "O01:pi: binary_sha256 mismatch": lambda rows: row(rows, "O01:pi").update(
                binary_sha256="b" * 64
            ),
            "O05:codex: missing or out-of-order phase 'previous_reopened'": lambda rows: row(
                rows, "O05:codex"
            )["phases"].remove("previous_reopened"),
            "O09:claude: expected 2 delivered answer(s)": lambda rows: row(
                rows, "O09:claude"
            ).update(terminal_deliveries=1),
            "O07:pi: expected 1 killed TUI(s)": lambda rows: row(rows, "O07:pi")[
                "ownership_evidence"
            ].update(tuis_killed=0),
            "O04:pi: the ownership record still names an owner": lambda rows: row(
                rows, "O04:pi"
            )["ownership_evidence"].update(owners_left=1),
            "O07:codex: an agent of the case is still running": lambda rows: row(
                rows, "O07:codex"
            )["ownership_evidence"].update(agents_left=1),
            "O10:claude: the shared server did not end": lambda rows: row(rows, "O10:claude")[
                "ownership_evidence"
            ].update(server_ended=False),
            "O12:codex: missing ownership_evidence": lambda rows: row(rows, "O12:codex").pop(
                "ownership_evidence"
            )
            and None,
            "O06:claude: sanitized row must not contain personal home paths": lambda rows: row(
                rows, "O06:claude"
            ).update(reason="/Users/someone/brain"),
        }
        for expected, change in defects.items():
            with self.subTest(expected):
                found = self.errors(change)
                self.assertTrue(any(expected in error for error in found), found)


if __name__ == "__main__":
    unittest.main()
```

- [x] **Step 2: See them fail.**

```sh
python3 -B -m unittest discover -s tests/fixtures/m1 -p 'test_m3_*.py'
```

Expected: three import errors that name `m3_cases` and `m3_window`.

- [x] **Step 3: Open the shared helpers.** M3 reuses the M1 and M2 helpers. The patch lets the row checks take another suite's phases, gives the provider settings a name, and lets the sandbox run `/bin/ps`. Without that last line Brain cannot read a start time or list a process group inside the sandbox.

```sh
plan_file m3-harness.diff "$evidence/m3-harness.diff"
git apply --check "$evidence/m3-harness.diff" && git apply "$evidence/m3-harness.diff"
```

**File `m3-harness.diff`**

```diff
diff --git a/tests/fixtures/m1/isolated.py b/tests/fixtures/m1/isolated.py
index cfaa571..830f3e5 100644
--- a/tests/fixtures/m1/isolated.py
+++ b/tests/fixtures/m1/isolated.py
@@ -52,6 +52,9 @@ LOOPBACK_ONLY_SEATBELT_PROFILE = (
     "(deny network-outbound)"
     '(allow network-outbound (remote ip "localhost:*"))'
     "(allow network-outbound (remote unix-socket))"
+    # `ps` is setuid, so the sandbox blocks it. Brain reads the start time of
+    # its agents with it. It opens no connection.
+    '(allow process-exec (with no-sandbox) (literal "/bin/ps"))'
 )


diff --git a/tests/fixtures/m1/m2_common.py b/tests/fixtures/m1/m2_common.py
index 0c9d281..82abf05 100644
--- a/tests/fixtures/m1/m2_common.py
+++ b/tests/fixtures/m1/m2_common.py
@@ -4,7 +4,7 @@ from __future__ import annotations
 import pathlib
 import time
 import unicodedata
-from typing import Any
+from typing import Any, Mapping

 if __package__:
     from .frames import FrameSnapshot, default_m2_screen_path
@@ -172,9 +172,10 @@ def build_m2_record(
     frame_extra: dict[str, Any] | None = None,
     outbound_denied_verified: bool | None = None,
     unauthorized_network: bool = False,
+    required_phases: Mapping[str, tuple[str, ...]] = REQUIRED_PHASES,
 ) -> dict[str, Any]:
     row_id = case_key.split(":", 1)[0]
-    required = REQUIRED_PHASES[row_id]
+    required = required_phases[row_id]
     phases = [p for p in required if subchecks.get(p, {}).get("ok") is True]
     elapsed = max(0.001, round(time.monotonic() - started, 4))
     runs = observed_case_runs()
diff --git a/tests/fixtures/m1/m2_evidence.py b/tests/fixtures/m1/m2_evidence.py
index 2299b96..93e952b 100644
--- a/tests/fixtures/m1/m2_evidence.py
+++ b/tests/fixtures/m1/m2_evidence.py
@@ -3,7 +3,7 @@ from __future__ import annotations

 import json
 import pathlib
-from typing import Any
+from typing import Any, Callable, Mapping, Sequence

 if __package__:
     from .agent_build import CLAUDE, CODEX
@@ -32,7 +32,13 @@ else:
     from m2_cases import REQUIRED_PHASES, expected_m2_keys
     from schedule import check_flake_record

-__all__ = ["load_strict_jsonl", "validate_m1_row", "validate_m2_row", "validate_suite_report"]
+__all__ = [
+    "load_strict_jsonl",
+    "validate_m1_row",
+    "validate_m2_row",
+    "validate_report",
+    "validate_suite_report",
+]

 _RECEIVER_ROWS: frozenset[str] = frozenset({"P10", "P11", "P12", "P13", "P14"})
 _FRAME_CHECKED_ROWS: frozenset[str] = frozenset(
@@ -77,8 +83,13 @@ def validate_m2_row(
     expected_binary_sha256: str | None = None,
     expected_lease_sha256: str | None = None,
     forbidden_sentinels: tuple[str, ...] = (),
+    required_phases: Mapping[str, tuple[str, ...]] = REQUIRED_PHASES,
+    max_deliveries: Mapping[str, int] = {"P10": 2},
 ) -> list[str]:
-    """Independently verify one M2 JSONL row without trusting `passed`."""
+    """Independently verify one M2 JSONL row without trusting `passed`.
+
+    Another suite of real terminals passes its own phases and delivery limits.
+    """
     errors: list[str] = []
     case_key = str(row.get("case_key", ""))
     row_id = case_key.split(":", 1)[0] if case_key else ""
@@ -106,7 +117,7 @@ def validate_m2_row(
     errors.extend(check_component_lists(row, case_key))
     errors.extend(check_flake_record(row, case_key))

-    required = REQUIRED_PHASES.get(row_id, ())
+    required = required_phases.get(row_id, ())
     observed_phases = row.get("phases")
     if not isinstance(observed_phases, list):
         errors.append(f"{case_key}: missing phases list")
@@ -249,7 +260,7 @@ def validate_m2_row(
     if not is_strict_int(deliveries) or int(deliveries) < 0:
         errors.append(f"{case_key}: invalid terminal_deliveries ({deliveries!r})")
     else:
-        max_allowed = 2 if row_id == "P10" else 1
+        max_allowed = max_deliveries.get(row_id, 1)
         if int(deliveries) > max_allowed:
             errors.append(f"{case_key}: duplicate healthy terminal deliveries ({deliveries})")

@@ -311,6 +322,33 @@ def validate_suite_report(
     forbidden_sentinels: tuple[str, ...] = (),
 ) -> list[str]:
     """Validate an entire M1 (56-key) or M2 (88-key) JSONL report."""
+    if suite == "m1":
+        expected, validator = expected_case_keys(), validate_m1_row
+    elif suite == "m2":
+        expected, validator = expected_m2_keys(), validate_m2_row
+    else:
+        return [f"unknown suite: {suite!r}"]
+    return validate_report(
+        path,
+        suite=suite,
+        expected=expected,
+        validator=validator,
+        expected_revision=expected_revision,
+        expected_binary_sha256=expected_binary_sha256,
+        expected_lease_sha256=expected_lease_sha256,
+        forbidden_sentinels=forbidden_sentinels,
+    )
+
+
+def validate_report(
+    path: pathlib.Path,
+    *,
+    suite: str,
+    expected: Sequence[str],
+    validator: Callable[..., list[str]],
+    **limits: Any,
+) -> list[str]:
+    """Check that a report holds each expected case once, and every row of it."""
     try:
         rows = load_strict_jsonl(path)
     except (OSError, ValueError) as exc:
@@ -318,19 +356,10 @@ def validate_suite_report(
     if not rows:
         return [f"{suite} report is empty: {path}"]

-    if suite == "m1":
-        expected = expected_case_keys()
-        key_field = "case_key"
-    elif suite == "m2":
-        expected = expected_m2_keys()
-        key_field = "case_key"
-    else:
-        return [f"unknown suite: {suite!r}"]
-
     errors: list[str] = []
     seen: set[str] = set()
     for row in rows:
-        key = str(row.get(key_field) or row.get("case_id") or "")
+        key = str(row.get("case_key") or row.get("case_id") or "")
         if not key:
             errors.append("row missing case_key")
             continue
@@ -338,16 +367,7 @@ def validate_suite_report(
             errors.append(f"duplicate case_key: {key}")
             continue
         seen.add(key)
-        validator = validate_m2_row if suite == "m2" else validate_m1_row
-        errors.extend(
-            validator(
-                row,
-                expected_revision=expected_revision,
-                expected_binary_sha256=expected_binary_sha256,
-                expected_lease_sha256=expected_lease_sha256,
-                forbidden_sentinels=forbidden_sentinels,
-            )
-        )
+        errors.extend(validator(row, **limits))

     expected_set = set(expected)
     missing = sorted(expected_set - seen)
diff --git a/tests/fixtures/m1/m2_rx_helpers.py b/tests/fixtures/m1/m2_rx_helpers.py
index c6c65aa..b2e2589 100644
--- a/tests/fixtures/m1/m2_rx_helpers.py
+++ b/tests/fixtures/m1/m2_rx_helpers.py
@@ -32,6 +32,29 @@ M2_PEER_PHONE = "+15550100009"
 M2_PEER_EMAIL = "peer-m2@example.test"


+def provider_settings(provider: LoopbackProviderServer) -> dict[str, Any]:
+    """The workspace settings that point SMS and email at the simulated provider."""
+    return {
+        "twilio_account_sid": provider.twilio_account_sid,
+        "twilio_auth_token": provider.twilio_auth_token,
+        "twilio_from_number": M1_TWILIO_FROM,
+        "resend_webhook_signing_secret": M1_RESEND_WEBHOOK_SECRET,
+        "resend_full_access_api_key": provider.resend_full_access_key,
+        "resend_sending_api_key": provider.api_key,
+        "resend_from_email": M1_RESEND_FROM,
+    }
+
+
+def provider_variables(provider: LoopbackProviderServer) -> dict[str, str]:
+    """The environment that sends Brain's `curl` calls to the simulated provider."""
+    return {
+        "BRAIN_M1_PROVIDER_URL": provider.base_url,
+        "BRAIN_M1_CURL_SHIM_PROVIDER": provider.base_url,
+        "M1_PROVIDER_BASE_URL": provider.base_url,
+        "M1_REAL_CURL": "/usr/bin/curl",
+    }
+
+
 def setup_m2_receiver_workspace(
     ctx: IsolatedContext,
     *,
@@ -46,15 +69,7 @@ def setup_m2_receiver_workspace(
 ) -> tuple[pathlib.Path, pathlib.Path, str, dict[str, str]]:
     """Create disposable receiver-enabled workspace + exact child env (zero global PATH mutation)."""
     shim_dir = _install_curl_shim(ctx.base / "curl-shim")
-    ws_env: dict[str, Any] = {
-        "twilio_account_sid": provider.twilio_account_sid,
-        "twilio_auth_token": provider.twilio_auth_token,
-        "twilio_from_number": M1_TWILIO_FROM,
-        "resend_webhook_signing_secret": M1_RESEND_WEBHOOK_SECRET,
-        "resend_full_access_api_key": provider.resend_full_access_key,
-        "resend_sending_api_key": provider.api_key,
-        "resend_from_email": M1_RESEND_FROM,
-    }
+    ws_env = provider_settings(provider)
     if override_cmd is not None:
         ws_env[f"{frontend}_cmd"] = override_cmd
     if extra_ws_env:
@@ -91,12 +106,7 @@ def setup_m2_receiver_workspace(
         npm_reg=npm_reg,
         include_supported=include_supported,
         extra_prepend=[shim_dir],
-        extra_vars={
-            "BRAIN_M1_PROVIDER_URL": provider.base_url,
-            "BRAIN_M1_CURL_SHIM_PROVIDER": provider.base_url,
-            "M1_PROVIDER_BASE_URL": provider.base_url,
-            "M1_REAL_CURL": "/usr/bin/curl",
-        },
+        extra_vars=provider_variables(provider),
     )
     return home, ws, ws_id, env

diff --git a/tests/fixtures/m1/model.py b/tests/fixtures/m1/model.py
index 12cf589..a467c4e 100644
--- a/tests/fixtures/m1/model.py
+++ b/tests/fixtures/m1/model.py
@@ -259,6 +259,12 @@ class LoopbackModelServer:
         with self._lock:
             return list(self._matched_order)

+    def request_for(self, nonce: str) -> str:
+        """The request that was answered for `nonce`, or nothing."""
+        with self._lock:
+            found = dict(zip(self._matched_order, self._matched_payloads))
+            return found.get(nonce, "")
+
     def every_matched_turn_carried(self, *texts: str) -> bool:
         """Whether there were matched turns and each request held all of `texts`."""
         with self._lock:
```

- [x] **Step 4: Write the harness.** `plan_file` each file.

**File `tests/fixtures/m1/m3_cases.py`**

```python
"""The 29 live-ownership cases and what each must show, in order."""
from __future__ import annotations

from evidence import FRONTENDS
from m2_cases import CHANNELS
from pairs import all_pairs

# A row that runs on one frontend names it. Together they cover all three.
AXES: dict[str, tuple[tuple[str, ...], ...]] = {
    "O01": (FRONTENDS,),
    "O02": (("codex",),),
    "O03": (FRONTENDS, CHANNELS),
    "O04": (FRONTENDS,),
    "O05": (FRONTENDS,),
    "O06": (FRONTENDS,),
    "O07": (FRONTENDS,),
    "O08": (("pi",),),
    "O09": (FRONTENDS,),
    "O10": (("claude",),),
    "O11": (("claude",),),
    "O12": (("codex",),),
}

REQUIRED_PHASES: dict[str, tuple[str, ...]] = {
    "O01": ("roles_listed", "json_agrees", "nothing_private"),
    "O02": ("alias_resolved", "idle_without_tabs", "answers_and_idle_again"),
    "O03": ("one_busy_one_idle", "receiver_commands_agree", "idle_again"),
    "O04": ("first_opens", "second_refused", "second_opens_later"),
    "O05": ("switch_refused", "first_keeps_its_turns", "previous_reopened"),
    "O06": ("only_that_tab_changed", "restart_keeps_both"),
    "O07": ("agent_survives", "only_that_agent_stopped", "resumed"),
    "O08": ("protected", "release_refused", "new_boot_clears"),
    "O09": ("running_answer_finishes", "waiting_job_waits", "both_return", "waiting_job_answered"),
    "O10": ("one_server", "three_listed"),
    "O11": ("other_unaffected", "last_ends_server", "habits_keeps_server"),
    "O12": ("update_waits", "update_settles", "downgrade_refused", "downgrade_restores"),
}

# How many TUIs a case kills on purpose, and how many answers it delivers.
KILLED: dict[str, int] = {"O07": 1, "O08": 1, "O12": 1}
ANSWERS: dict[str, int] = {"O02": 1, "O03": 1, "O09": 2}


def expected_m3_keys(rows: tuple[str, ...] | list[str] | None = None) -> list[str]:
    selected = tuple(AXES) if rows is None else tuple(rows)
    return [":".join((row, *case)) for row in selected for case in all_pairs(AXES[row])]


assert set(AXES) == set(REQUIRED_PHASES)
assert len(set(expected_m3_keys())) == 29
```

**File `tests/fixtures/m1/m3_window.py`**

```python
"""One real Brain TUI in its own terminal, driven like a script.

`run_pty` owns the terminal and blocks, so it runs on a thread. The case sends
keys and waits for something it can see. It never sleeps to let Brain catch up.
"""
from __future__ import annotations

import os
import pathlib
import queue
import signal
import threading
import time
from typing import Callable, Protocol, Sequence, TypeVar

from frames import FrameSnapshot
from m2_common import ALT_H, ALT_L, CTRL_P, CTRL_Q
from manual import _extract_brain_panel_text
from terminal import ObservedPtyRun, PtyResult, observed_case_runs, reset_case_observations, run_pty

ROWS, COLS = 32, 160
POLL_SECONDS = 0.05
TYPED_SECONDS = 3.0
CTRL_U = b"\x15"
Found = TypeVar("Found")


class Screen(Protocol):
    def feed(self, chunk: bytes) -> None: ...
    def snapshot(self) -> FrameSnapshot: ...
    def close(self) -> None: ...


class Turns(Protocol):
    def matched_nonce_order(self) -> list[str]: ...
    def held_request_seen(self, nonce: str) -> bool: ...


class Stuck(AssertionError):
    """The case could not see what it waited for."""


def wait_for(
    what: str, ready: Callable[[], Found], seconds: float, ended: threading.Event | None = None
) -> Found:
    """The first truthy answer of `ready`."""
    pause = threading.Event()
    deadline = time.monotonic() + seconds
    while True:
        over = ended is not None and ended.is_set()
        found = ready()
        if found:
            return found
        if over:
            raise Stuck(f"it ended while waiting for {what}")
        if time.monotonic() >= deadline:
            raise Stuck(f"timed out waiting for {what}")
        pause.wait(POLL_SECONDS)


class Window:
    def __init__(
        self,
        executable: pathlib.Path,
        arguments: Sequence[str],
        *,
        frontend: str,
        cwd: pathlib.Path,
        env: dict[str, str],
        screen: Screen,
        limit_seconds: float = 240.0,
        on_look: Callable[[], None] = lambda: None,
    ) -> None:
        self.frontend = frontend
        self.runs: tuple[ObservedPtyRun, ...] = ()
        self.killed = False
        self.frames = 0
        self.last_seq = 0
        self.pid = 0
        self._on_look = on_look
        self._screen = screen
        self._screen_lock = threading.Lock()
        self._keys: queue.SimpleQueue[bytes] = queue.SimpleQueue()
        self._started = threading.Event()
        self._ended = threading.Event()
        self._result: PtyResult | None = None
        self._error: BaseException | None = None
        self._thread = threading.Thread(
            target=self._run,
            args=(executable, list(arguments), cwd, env, limit_seconds),
            daemon=True,
        )
        self._thread.start()
        self._started.wait(10.0)

    def _run(
        self,
        executable: pathlib.Path,
        arguments: list[str],
        cwd: pathlib.Path,
        env: dict[str, str],
        limit_seconds: float,
    ) -> None:
        # What `run_pty` observes is kept per thread.
        reset_case_observations()
        try:
            self._result = run_pty(
                executable,
                arguments,
                cwd=cwd,
                env=env,
                timeout_seconds=limit_seconds,
                rows=ROWS,
                cols=COLS,
                on_chunk=self._feed,
                step_send=self._next_keys,
                on_start=self._has_pid,
                observe_frontend=self.frontend,
            )
        except BaseException as error:  # noqa: BLE001
            self._error = error
        finally:
            self.runs = tuple(observed_case_runs())
            self._started.set()
            self._ended.set()

    def _has_pid(self, pid: int) -> None:
        # `sandbox-exec` replaces itself, so this is Brain.
        self.pid = pid
        self._started.set()

    def _feed(self, chunk: bytes) -> None:
        with self._screen_lock:
            self._screen.feed(chunk)

    def _next_keys(self) -> bytes | None:
        try:
            return self._keys.get_nowait()
        except queue.Empty:
            return None

    def snapshot(self) -> FrameSnapshot:
        with self._screen_lock:
            found = self._screen.snapshot()
        self.frames += 1
        self.last_seq = max(self.last_seq, found.seq)
        return found

    def text(self) -> str:
        """What is on the screen now, with every run of blanks as one space."""
        return " ".join(self.snapshot().text().split())

    def ended(self) -> bool:
        return self._ended.is_set()

    def wait(self, what: str, ready: Callable[[], Found], seconds: float = 30.0) -> Found:
        def look() -> Found:
            self._on_look()
            return ready()

        try:
            return wait_for(what, look, seconds, self._ended)
        except Stuck as stuck:
            raise (Stuck(f"{stuck}: {self._error}") if self._error else stuck) from None

    def wait_text(self, *needles: str, seconds: float = 30.0) -> str:
        def ready() -> str:
            text = self.text()
            return text if all(needle in text for needle in needles) else ""

        return self.wait(f"{needles!r} on the screen", ready, seconds)

    def send(self, keys: bytes) -> None:
        self._keys.put(keys)

    def command(self, words: str) -> None:
        """Run one command from the palette."""
        self.send(ALT_H + CTRL_P)
        self.wait_text("Command palette")
        self.send(words.encode())
        self.wait_text(f"> {words}")
        self.send(b"\r")

    def turn(self, model: Turns, nonce: str, *, prompt: str | None = None, seconds: float = 90.0) -> None:
        """Ask the agent of the selected tab, until its request reaches the model."""
        text = prompt or f"Reply concisely to {nonce}"
        deadline = time.monotonic() + seconds
        self.wait("the brain panel", lambda: self.panel() is not None, seconds)
        # Brain drops what is typed before the agent listens, so look for it.
        while True:
            self.send(ALT_L + CTRL_U + text.encode())
            try:
                self.wait("the prompt in the panel", lambda: nonce in (self.panel() or ""), TYPED_SECONDS)
                break
            except Stuck:
                if self.ended() or time.monotonic() >= deadline:
                    raise

        def asked() -> bool:
            return nonce in model.matched_nonce_order() or model.held_request_seen(nonce)

        while not asked():
            # An agent that takes the whole prompt for a paste ignores the first
            # Enter. On an empty line another Enter does nothing.
            self.send(b"\r")
            try:
                self.wait(f"the request for {nonce}", asked, TYPED_SECONDS)
            except Stuck:
                if self.ended() or time.monotonic() >= deadline:
                    raise

    def panel(self) -> str | None:
        """The text of the brain panel, or nothing while it is closed."""
        return _extract_brain_panel_text(self.snapshot())

    def quit(self, seconds: float = 40.0) -> str:
        """Ctrl+Q until Brain ends. Returns the end of what it printed."""
        self.send(ALT_H)
        deadline = time.monotonic() + seconds
        while not self._ended.is_set():
            if time.monotonic() >= deadline:
                raise Stuck("timed out waiting for Brain to quit")
            self.send(CTRL_Q)
            self._ended.wait(1.0)
        if self._result is None or self._result.exit_code != 0:
            code = None if self._result is None else self._result.exit_code
            raise Stuck(f"Brain ended with {code}: {self._error}")
        return self._result.output[-4096:].decode("utf-8", "replace")

    def kill(self) -> None:
        """End Brain the way a crash does."""
        self.killed = True
        os.kill(self.pid, signal.SIGKILL)
        if not self._ended.wait(10.0):
            raise Stuck("a killed Brain is still there")

    def close(self) -> None:
        """Always safe: ends whatever is left."""
        if not self._ended.is_set() and self.pid > 1:
            try:
                os.kill(self.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        self._thread.join(15.0)
        with self._screen_lock:
            self._screen.close()
```

**File `tests/fixtures/m1/m3_computer.py`**

```python
"""A disposable computer with several Brain workspaces, and what Brain wrote on it.

Everything lives in one temporary HOME. What a case checks is what a person can
run or see. The databases are only read, to compare the two.
"""
from __future__ import annotations

import contextlib
import dataclasses
import json
import os
import pathlib
import signal
import socket
import subprocess
import tempfile
import threading
import uuid
from typing import Any, Sequence

from frames import ScreenHelper
from isolated import IsolatedContext, wrap_loopback_only
from m2_common import FRONTEND_CLI_FLAGS, build_m2_child_env, require_m2_screen
from m2_rx_helpers import provider_settings, provider_variables
from m2_state import seed_tasks_csv, seed_workspace_notes, verify_sessions_released
from m3_window import COLS, ROWS, Window, wait_for
from manual import _connect_ro, _hash_trust_files, _query_manual_sessions
from model import LoopbackModelServer
from providers import LoopbackProviderServer
from receiver_e2e import (
    M1_MEMBER_EMAIL, M1_MEMBER_PHONE, M1_PUBLIC_BASE_URL, _install_curl_shim, _read_server_port,
    find_verified_ready_launch_ids,
)
from registry import LoopbackNpmRegistry
from runner import _read_brain_logs
from workspace import create_disposable_workspace

GUARD = "__agent-guard"
OWNERS = (
    "SELECT launches.launch_nonce AS launch, tuis.workspace_name AS workspace, launches.role, "
    "launches.native_id, launches.state, launches.agent_pid, launches.agent_started "
    "FROM launches JOIN tuis USING (tui_id) ORDER BY launches.created_at"
)


@dataclasses.dataclass(frozen=True)
class Workspace:
    name: str
    root: pathlib.Path
    id: str
    state_db: pathlib.Path


@dataclasses.dataclass(frozen=True)
class Ran:
    code: int
    out: str
    err: str


def started_at(pid: int) -> str:
    """When this process started, as Brain records it, or nothing when it is gone.

    Only for looking. An equal start time does not prove the same process.
    """
    found = subprocess.run(
        ["/bin/ps", "-o", "lstart=", "-p", str(pid)],
        capture_output=True, text=True, timeout=10, check=False, env={"LC_ALL": "C", "TZ": "UTC"},
    )
    return found.stdout.strip()


@dataclasses.dataclass(frozen=True)
class Left:
    """What still runs when a case is over."""

    seen: list[int]
    ours: list[int]


def left_behind(listing: str, folder: str, recorded: set[int]) -> Left:
    """Read `ps -axww -o pid=,pgid=,command=` after a case.

    A recorded process ID may be somebody else's by now, so its group is only
    reported. A command that names the folder of this case is certainly ours, and
    so is the whole group of a guard whose command does. Nothing else is killed.
    """
    rows = []
    for line in listing.splitlines():
        pid, group, command = line.split(None, 2)
        rows.append((int(pid), int(group), command))
    named = {pid for pid, _, command in rows if folder in command}
    guards = {pid for pid, group, command in rows if pid == group and pid in named and GUARD in command}
    ours = named | {pid for pid, group, _ in rows if group in guards}
    seen = ours | {pid for pid, group, _ in rows if group in recorded}
    return Left(sorted(seen), sorted(ours))


def boot_id() -> str:
    found = subprocess.run(
        ["/usr/sbin/sysctl", "-n", "kern.bootsessionuuid"],
        capture_output=True, text=True, timeout=10, check=True,
    )
    return found.stdout.strip().lower()


class Gate:
    """Where a test-only gate of Brain waits: one byte lets one process go on."""

    def __init__(self, passes: int = 0) -> None:
        self.arrived = 0
        self._passes = passes
        self._opened = threading.Event()
        # A Unix socket path has to be short.
        self._folder = tempfile.TemporaryDirectory(prefix="m3g-", dir="/tmp")
        self.path = pathlib.Path(self._folder.name) / "s"
        self._listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._listener.bind(str(self.path))
        self._listener.listen(8)
        threading.Thread(target=self._serve, daemon=True).start()

    def _serve(self) -> None:
        while True:
            try:
                caller, _ = self._listener.accept()
            except OSError:
                return
            threading.Thread(target=self._answer, args=(caller,), daemon=True).start()

    def _answer(self, caller: socket.socket) -> None:
        with caller:
            try:
                if not caller.recv(16):
                    return
                self.arrived += 1
                if self.arrived > self._passes:
                    self._opened.wait(60.0)
                caller.sendall(b"1")
            except OSError:
                pass  # The caller was killed while it waited.

    def open(self) -> None:
        self._opened.set()

    def close(self) -> None:
        self.open()
        self._listener.close()
        self._folder.cleanup()


class Computer:
    def __init__(
        self,
        context: IsolatedContext,
        *,
        frontend: str,
        brain: pathlib.Path,
        supported_dir: pathlib.Path,
        model: LoopbackModelServer,
        provider: LoopbackProviderServer,
        registry: LoopbackNpmRegistry,
        names: Sequence[str],
        receivers: bool = False,
        settings: dict[str, Any] | None = None,
    ) -> None:
        self.frontend = frontend
        self.brain_binary = brain.resolve()
        self.windows: list[Window] = []
        self.ready: set[str] = set()
        self.agents: set[int] = set()
        self._base = context.base
        self._screen = require_m2_screen()
        self.workspaces: dict[str, Workspace] = {}
        self._create_workspaces(context.base / "computer", names, receivers, provider, settings or {})
        self.home = context.base / "computer" / "home"
        # `brain habits` opens a browser. Here it only says what it would open.
        tools = context.base / "tools"
        tools.mkdir(mode=0o700)
        self.opened = tools / "opened"
        (tools / "open").write_text(f'#!/bin/sh\necho "$1" > "{self.opened}"\n', encoding="utf-8")
        (tools / "open").chmod(0o755)
        self.env = build_m2_child_env(
            context.env,
            home=self.home,
            frontend=frontend,
            supported_dir=supported_dir,
            model_srv=model,
            npm_reg=registry,
            extra_prepend=[tools, _install_curl_shim(context.base / "curl")],
            extra_vars=provider_variables(provider),
        )
        self.trust = _hash_trust_files(self.home, frontend)

    def _create_workspaces(
        self,
        folder: pathlib.Path,
        names: Sequence[str],
        receivers: bool,
        provider: LoopbackProviderServer,
        settings: dict[str, Any],
    ) -> None:
        records: dict[str, Any] = {}
        for index, name in enumerate(names):
            own = provider_settings(provider)
            if index:
                # The address a message was sent to selects its workspace.
                own |= {
                    "twilio_from_number": f"+1555010007{index}",
                    "resend_from_email": f"{name}@example.test",
                }
            home, root, workspace_id = create_disposable_workspace(
                folder,
                workspace_name=name,
                alias=f"{name}-alias",
                receiver_enabled=receivers,
                member_phones=[M1_MEMBER_PHONE],
                member_emails=[M1_MEMBER_EMAIL],
                machine_env={
                    "markdown_to_pdf_path": "/usr/bin/true",
                    "brain_receiver_public_url": M1_PUBLIC_BASE_URL,
                },
                extra_env=own | settings,
            )
            seed_tasks_csv(root, count=2)
            seed_workspace_notes(root, count=2)
            registry_file = home / ".config" / "brain" / "env.json"
            written = json.loads(registry_file.read_text(encoding="utf-8"))
            records |= written["workspaces"]
            written |= {"workspaces": records, "default_workspace": names[0]}
            registry_file.write_text(json.dumps(written, indent=2) + "\n", encoding="utf-8")
            state_db = home / ".cache" / "brain" / "workspaces" / workspace_id / "state.db"
            self.workspaces[name] = Workspace(name, root, workspace_id, state_db)

    # What a person can run.

    def brain(self, *arguments: str, program: pathlib.Path | None = None) -> Ran:
        command = wrap_loopback_only(program or self.brain_binary, list(arguments))
        done = subprocess.run(
            [str(command[0]), *command[1]],
            cwd=self.home, env=self.env, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, timeout=60, check=False,
        )
        return Ran(done.returncode, done.stdout, done.stderr)

    def settle(self, program: pathlib.Path | None = None) -> None:
        """Let one command do what the first Brain on a computer does alone."""
        ran = self.brain("workspace", "list", program=program)
        if ran.code != 0:
            raise AssertionError(f"brain workspace list ended with {ran.code}: {ran.err}")

    def status(self) -> dict[str, Any]:
        ran = self.brain("server", "status", "--json")
        if ran.code != 0:
            raise AssertionError(f"brain server status ended with {ran.code}: {ran.err}")
        return json.loads(ran.out)

    def tui(self, workspace: str) -> dict[str, Any]:
        """What the status says about the one TUI of `workspace`, or nothing."""
        found = [tui for tui in self.status()["tuis"] if tui["workspace"] == workspace]
        return found[0] if len(found) == 1 else {}

    def lease_ended(self, workspace: str) -> bool:
        """The server gives up on a killed TUI after five seconds, and only then lets it reopen."""
        listed = json.loads(self.brain("receiver", "--json").out)["workspaces"]
        return not any(row["workspace"] == workspace and row["tui_live"] for row in listed)

    def open(
        self,
        workspace: str,
        *arguments: str,
        program: pathlib.Path | None = None,
        variables: dict[str, str] | None = None,
    ) -> Window:
        """Open the TUI of a workspace, by its name or alias."""
        command = wrap_loopback_only(
            program or self.brain_binary,
            ["-w", workspace, FRONTEND_CLI_FLAGS[self.frontend], *arguments],
        )
        window = Window(
            command[0],
            command[1],
            frontend=self.frontend,
            cwd=self.home,
            env=self.env | (variables or {}),
            screen=ScreenHelper(self._screen, rows=ROWS, cols=COLS),
            on_look=self.look,
        )
        self.windows.append(window)
        return window

    # What Brain wrote.

    def look(self) -> None:
        """Keep what is gone again by the end of a case."""
        for workspace in self.workspaces.values():
            self.ready |= find_verified_ready_launch_ids(self.home, workspace.id, self.frontend)

    def ownership_folders(self) -> tuple[pathlib.Path, pathlib.Path]:
        """Where the record is, and where the note that knows it is."""
        return self.home / ".cache" / "brain" / "ownership", self.home / ".config" / "brain" / "ownership"

    def record_file(self) -> pathlib.Path:
        return self.ownership_folders()[0] / f"{boot_id()}.db"

    def restart(self) -> None:
        """Leave what a restarted computer finds: a record and a note of another boot."""
        cache, notes = self.ownership_folders()
        earlier = uuid.uuid4()
        (cache / f"{boot_id()}.db").rename(cache / f"{earlier}.db")
        (cache / f"{boot_id()}.guards").rename(cache / f"{earlier}.guards")
        (notes / f"{boot_id()}.json").rename(notes / f"{earlier}.json")

    def owners(self, workspace: str | None = None) -> list[dict[str, Any]]:
        """Every launch in the ownership record of this boot."""
        if not self.record_file().is_file():
            return []
        connection = _connect_ro(self.record_file())
        try:
            rows = connection.execute(OWNERS)
            names = [column[0] for column in rows.description]
            found = [dict(zip(names, row)) for row in rows.fetchall()]
        finally:
            connection.close()
        self.agents |= {owner["agent_pid"] for owner in found if owner["agent_pid"]}
        return [owner for owner in found if workspace in (None, owner["workspace"])]

    def saved(self, workspace: str) -> list[dict[str, str]]:
        """The saved manual sessions of a workspace, in the order of its tabs."""
        rows = _query_manual_sessions(self.workspaces[workspace].state_db, self.frontend)
        return [{"id": row[0], "title": row[1], "native_id": row[2], "role": row[4]} for row in rows]

    def logs(self) -> str:
        """What every Brain process logged, the shared server's own log included."""
        shared = self.home / ".cache" / "brain" / "server" / "server.log"
        own = shared.read_text(encoding="utf-8", errors="replace") if shared.is_file() else ""
        return f"{_read_brain_logs(self.home)}\n{own}"

    def port(self) -> int | None:
        return _read_server_port(self.home)

    # The end of a case.

    def left(self) -> Left:
        self.owners()
        running = subprocess.run(
            ["/bin/ps", "-axww", "-o", "pid=,pgid=,command="], capture_output=True, text=True, timeout=10, check=True
        )
        # The random name of the folder, which a resolved path has as well.
        return left_behind(running.stdout, self._base.name, self.agents)

    def server(self) -> int | None:
        """The shared server of this computer. Its command names its generation, which is random."""
        file = self.home / ".cache" / "brain" / "server" / "process.json"
        try:
            record = json.loads(file.read_text(encoding="utf-8"))
            pid, generation = int(record["pid"]), str(uuid.UUID(record["generation"]))
        except (OSError, ValueError, KeyError):
            return None
        found = subprocess.run(
            ["/bin/ps", "-ww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True, timeout=10, check=False
        )
        return pid if generation in found.stdout else None

    def finish(self) -> dict[str, Any]:
        """Close what is open and report what stayed, before anything is cleaned up."""
        open_windows = [window for window in self.windows if not window.ended()]
        for window in self.windows:
            window.close()
        self.look()
        try:
            wait_for("the shared server to end", lambda: self.port() is None, 20.0)
            server_ended = True
        except AssertionError:
            server_ended = False
        evidence = {
            "owners_left": len(self.owners()),
            "agents_left": len(self.left().seen),
            "server_ended": server_ended,
            "tuis_killed": sum(window.killed for window in self.windows),
        }
        server = self.server()
        for pid in self.left().ours + ([server] if server else []):
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)
        return {
            "ownership": evidence,
            "windows_closed": not open_windows,
            "released": all(
                verify_sessions_released(workspace.state_db) for workspace in self.workspaces.values()
            ),
            "trust_unchanged": self.trust == _hash_trust_files(self.home, self.frontend),
        }
```

**File `tests/fixtures/m1/m3_scene.py`**

```python
"""One live-ownership case: its computer, what it asked, and what it has shown."""
from __future__ import annotations

import contextlib
import dataclasses
import pathlib
import time
import uuid
from typing import Any, Callable, ContextManager, Iterator, Sequence

from isolated import IsolatedContext, verify_outbound_denied_once
from m2_common import ALT_9, build_m2_record, collect_m2_execs
from m2_rx_helpers import count_matching_answers, send_signed_inbound
from m2_state import query_receiver_jobs
from m3_cases import KILLED, REQUIRED_PHASES
from m3_computer import Computer, Gate
from m3_window import Stuck, Window, wait_for
from model import LoopbackModelServer, TurnSpec
from providers import LoopbackProviderServer
from registry import LoopbackNpmRegistry
from runner import M1_API_KEY

SIMULATED = ["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"]


@dataclasses.dataclass(frozen=True)
class Run:
    """What every case of one matrix run shares."""

    brain: pathlib.Path
    older_brain: pathlib.Path
    supported_dir: pathlib.Path
    revision: str
    sha256: str


class Scene:
    def __init__(
        self,
        run: Run,
        case_key: str,
        computer: Computer,
        model: LoopbackModelServer,
        provider: LoopbackProviderServer,
    ) -> None:
        self.run = run
        self.case_key = case_key
        self.row, self.frontend, *rest = case_key.split(":")
        self.channel = rest[0] if rest else "sms"
        self.computer = computer
        self.model = model
        self.provider = provider
        self.simulated = list(SIMULATED)
        self.shown: dict[str, dict[str, Any]] = {}
        self._asked: list[str] = []

    # What a case says.

    def check(self, phase: str, ok: bool, detail: str) -> None:
        """Record a phase, and end the case there when it did not hold."""
        assert phase in REQUIRED_PHASES[self.row], phase
        self.shown[phase] = {"ok": bool(ok), "measured": True, "detail": detail}
        if not ok:
            raise Stuck(f"{phase}: {detail}")

    def wait(self, what: str, ready: Callable[[], Any], seconds: float = 30.0) -> Any:
        def look() -> Any:
            self.computer.look()
            return ready()

        return wait_for(what, look, seconds)

    # What a case does.

    def nonce(self) -> str:
        """A word that the model answers once, with `answer_for(word)`."""
        word = f"m3{self.row.lower()}{uuid.uuid4().hex[:10]}"
        self.model.add_turn(TurnSpec(nonce=word, answer_text=answer_for(word)))
        return word

    def ask(self, window: Window, *, prompt: str | None = None) -> str:
        """One whole turn in the selected tab: asked, answered and on the screen."""
        word = self.nonce()
        window.turn(self.model, word, prompt=prompt and f"{prompt} {word}")
        window.wait_text(answer_for(word), seconds=60.0)
        return word

    def open_saved(
        self, workspace: str, *, prompt: str | None = None, program: pathlib.Path | None = None
    ) -> tuple[Window, str]:
        """Open a TUI and give its Main one turn. Returns Main's conversation too."""
        window = self.computer.open(workspace, program=program)
        self.ask(window, prompt=prompt)
        return window, self.saved_main(window, workspace)

    def saved_main(self, window: Window, workspace: str) -> str:
        def ready() -> str:
            mains = [tab for tab in self.computer.saved(workspace) if tab["role"] == "main"]
            return mains[0]["native_id"] if mains else ""

        return window.wait("Main to be saved", ready)

    def owned(self, window: Window, workspace: str, native_id: str) -> dict[str, Any]:
        """Wait until the record says that this conversation runs in `workspace`."""
        def ready() -> dict[str, Any] | None:
            found = [
                owner for owner in self.computer.owners(workspace)
                if owner["native_id"] == native_id and owner["state"] == "running"
            ]
            return found[0] if len(found) == 1 else None

        return window.wait("the conversation to run", ready)

    def add_tab(self, window: Window, workspace: str) -> str:
        """A new Additional tab with one turn. Returns its conversation."""
        window.command("Start new brain session")
        window.send(ALT_9)
        self.ask(window)

        def ready() -> str:
            tabs = [tab for tab in self.computer.saved(workspace) if tab["role"] == "additional"]
            return tabs[-1]["native_id"] if tabs else ""

        return window.wait("the new tab to be saved", ready)

    def deliver(self, word: str) -> None:
        """Send one signed message to the first workspace, until it is a job there."""
        jobs = next(iter(self.computer.workspaces.values())).state_db
        before = len(query_receiver_jobs(jobs))
        attempts = iter(range(60))

        def became_a_job() -> bool:
            port = self.computer.port()
            if port is None:
                return False
            code = send_signed_inbound(
                port,
                channel=self.channel,
                provider=self.provider,
                msg_id=f"{word}{next(attempts)}",
                body_text=f"Reply concisely to {word}",
            )
            if code not in (200, 202):
                return False
            # An email that nobody accepts is answered with 200 too.
            with contextlib.suppress(Stuck):
                return wait_for("the job", lambda: len(query_receiver_jobs(jobs)) > before, 3.0)
            return False

        self.wait("the message to become a job", became_a_job)

    def answers(self, word: str) -> int:
        return count_matching_answers(self.provider, self.channel, answer_for(word))

    @contextlib.contextmanager
    def gate(self, passes: int = 0) -> Iterator[Gate]:
        gate = Gate(passes)
        try:
            yield gate
        finally:
            gate.close()

    # What a case leaves.

    def record(self, started: float, reason: str) -> dict[str, Any]:
        end = self.computer.finish()
        windows = self.computer.windows
        execs: list[dict[str, object]] = []
        sessions = 0
        for window in windows:
            found, count = collect_m2_execs(
                self.frontend,
                window.runs,
                probe_env=self.computer.env,
                session_role="killed" if window.killed else "session",
            )
            execs += found[1:] if execs else found  # One probe is enough.
            sessions += 0 if window.killed else count
        delivered = sum(self.answers(word) for word in self.model.matched_nonce_order())
        ended_well = end["windows_closed"] and all(
            window.killed or not any(run.timed_out for run in window.runs) for window in windows
        )
        ownership = end["ownership"]
        owned_well = ownership == {
            "owners_left": 0,
            "agents_left": 0,
            "server_ended": True,
            "tuis_killed": KILLED.get(self.row, 0),
        }
        return build_m2_record(
            case_key=self.case_key,
            revision=self.run.revision,
            binary_sha=self.run.sha256,
            started=started,
            ok=not reason and owned_well,
            subchecks=self.shown,
            execs=execs,
            session_execs=sessions,
            frames_observed=sum(window.frames for window in windows),
            max_seq=max((window.last_seq for window in windows), default=0),
            geometry_checked=False,
            trust_unchanged=end["trust_unchanged"],
            child_exited=ended_well,
            sessions_released=end["released"],
            reason=reason or f"left behind: {ownership}",
            real_components=["brain-binary", f"installed-{self.frontend}-binary", "m2-screen-vt100"],
            simulated_components=self.simulated,
            ready_launch_count=len(self.computer.ready),
            terminal_deliveries=delivered,
            is_receiver=delivered > 0,
            outbound_denied_verified=verify_outbound_denied_once()
            and all(run.loopback_only for window in windows for run in window.runs),
            unauthorized_network=self.model.metrics().unauthorized_requests > 0
            or self.provider.metrics().unauthorized_requests > 0,
            required_phases=REQUIRED_PHASES,
        ) | {"ownership_evidence": ownership}


def answer_for(word: str) -> str:
    return f"answer-{word}"


def no_settings(_context: IsolatedContext, _run: Run, _frontend: str) -> ContextManager[dict[str, Any]]:
    return contextlib.nullcontext({})


def play_case(
    run: Run,
    case_key: str,
    play: Callable[[Scene], None],
    *,
    names: Sequence[str] = ("brain", "family"),
    receivers: bool = False,
    settled: bool = True,
    settings: Callable[[IsolatedContext, Run, str], ContextManager[dict[str, Any]]] = no_settings,
) -> dict[str, Any]:
    """Run one case on its own computer. Whatever happens, there is a record."""
    started = time.monotonic()
    frontend = case_key.split(":")[1]
    with (
        LoopbackModelServer([], api_key=M1_API_KEY) as model,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as registry,
        IsolatedContext.create(registry_url=registry.base_url) as context,
        settings(context, run, frontend) as extra,
    ):
        computer = Computer(
            context,
            frontend=frontend,
            brain=run.brain,
            supported_dir=run.supported_dir,
            model=model,
            provider=provider,
            registry=registry,
            names=names,
            receivers=receivers,
            settings=extra,
        )
        scene = Scene(run, case_key, computer, model, provider)
        reason = ""
        try:
            if settled:
                computer.settle()
            play(scene)
        except Exception as error:  # noqa: BLE001
            reason = f"{type(error).__name__}: {error}"
        return scene.record(started, reason)
```

**File `tests/fixtures/m1/m3_looking.py`**

```python
"""O01 to O03: what the two status commands show, and what they never show."""
from __future__ import annotations

import contextlib
import json
import pathlib
import threading
from typing import Any, ContextManager

from isolated import IsolatedContext
from m3_scene import Run, Scene, answer_for, play_case
from model import TurnSpec
from runner import M1_API_KEY

SKILL_WORD = "m3o01skill"


def with_a_skill(_context: IsolatedContext, _run: Run, _frontend: str) -> ContextManager[dict[str, Any]]:
    skill = {
        "title": "Daily look",
        "prompt": f"Reply concisely to {SKILL_WORD}",
        "command_label": "Run daily look",
    }
    return contextlib.nullcontext({"skill_sessions": [skill]})


def every_role(scene: Scene) -> None:
    computer = scene.computer
    secret = "m3-planted-secret"
    brain, main = scene.open_saved("brain", prompt=f"Keep {secret} to yourself and answer")
    additional = scene.add_tab(brain, "brain")
    scene.model.add_turn(TurnSpec(nonce=SKILL_WORD, answer_text=answer_for(SKILL_WORD)))
    brain.command("Run daily look")
    brain.wait_text(answer_for(SKILL_WORD), seconds=90.0)
    family, other_main = scene.open_saved("family")

    def named() -> list[dict[str, Any]]:
        sessions = computer.tui("brain")["sessions"]
        ready = len(sessions) == 3 and all(session["session_id"] for session in sessions)
        return sessions if ready else []

    sessions = scene.wait("the status to name every conversation", named)
    text = computer.brain("server", "status").out
    shown = {session["role"]: session["session_id"] for session in sessions}
    skill = shown.get("skill", "")
    scene.check(
        "roles_listed",
        shown == {"main": main, "additional": additional, "skill": skill}
        and conversation_file(computer.home, skill) is not None
        and all(word in text for word in (main, additional, skill, other_main)),
        f"brain shows {sorted(shown)}",
    )

    status = computer.status()
    tuis = {tui["workspace"]: tui for tui in status["tuis"]}
    windows = {"brain": brain, "family": family}
    agree = status["server"]["state"] == "running" and sorted(tuis) == sorted(windows)
    for name, window in windows.items():
        tui = tuis[name]
        agree = (
            agree
            and tui["workspace_id"] == computer.workspaces[name].id
            and tui["pid"] == window.pid
            and tui["registered"] is True
            and tui["receiver"] == "off"
            and {session["state"] for session in tui["sessions"]} == {"running"}
            and f"process {window.pid}," in text
        )
    scene.check("json_agrees", agree and status["needs_attention"] == [], f"{len(tuis)} TUIs")

    printed = text + json.dumps(status)
    asked = scene.model.matched_nonce_order()
    private = [secret, M1_API_KEY, *asked]
    found = [word for word in [*private, str(computer.home)] if word in printed]
    logged = [word for word in private if word in computer.logs()]
    scene.check("nothing_private", len(asked) == 4 and not found and not logged, f"{len(found) + len(logged)} found")
    brain.quit()
    family.quit()


def conversation_file(home: pathlib.Path, native_id: str) -> pathlib.Path | None:
    """The file in which the agent itself keeps this conversation."""
    if not native_id:
        return None
    return next((path for path in home.rglob(f"*{native_id}*.jsonl") if path.is_file()), None)


def idle_receiver(scene: Scene) -> None:
    computer = scene.computer
    window = computer.open("brain-alias", "--with-receiver", "--no-manual-sessions")

    def idle() -> dict[str, Any]:
        tui = computer.tui("brain")
        return tui if tui.get("receiver") == "idle" and not tui["sessions"] else {}

    before = scene.wait("an idle receiver", idle)
    scene.check("alias_resolved", before["workspace_id"] == computer.workspaces["brain"].id, "brain-alias is brain")
    text = computer.brain("server", "status").out
    scene.check("idle_without_tabs", "on, idle" in text and "No open sessions" in text, "no tab, still listed")
    word = scene.nonce()
    scene.deliver(word)
    scene.wait("the answer", lambda: scene.answers(word) == 1, 120.0)
    after = scene.wait("an idle receiver again", idle)
    scene.check("answers_and_idle_again", after["tui_id"] == before["tui_id"], "one answer, same TUI")
    window.quit()


def busy_and_idle(scene: Scene) -> None:
    computer = scene.computer
    options = ("--with-receiver", "--no-manual-sessions")
    windows = [computer.open(name, *options) for name in ("brain", "family")]

    def both(activity: str) -> bool:
        tuis = {tui["workspace"]: tui["receiver"] for tui in computer.status()["tuis"]}
        return tuis == {"brain": activity, "family": "idle"}

    scene.wait("two idle receivers", lambda: both("idle"))
    word, held = scene.nonce(), threading.Event()
    scene.model.hold_first_request(word, held, abort_held=False)
    busy = f"answering-{scene.channel}"
    try:
        scene.deliver(word)
        scene.wait("the held request", lambda: scene.model.held_request_seen(word), 90.0)
        scene.wait("one busy receiver", lambda: both(busy))
        brain = computer.tui("brain")
        roles = [session["role"] for session in brain["sessions"]]
        scene.check("one_busy_one_idle", roles == [scene.channel], f"brain {busy}, family idle")
        listed = json.loads(computer.brain("receiver", "--json").out)["workspaces"]
        rows = {row["workspace"]: (row["owner"], row["activity"]) for row in listed}
        text = computer.brain("receiver", "status", "-w", "brain").out
        label = "answering an email" if scene.channel == "email" else "answering an SMS"
        scene.check(
            "receiver_commands_agree",
            rows == {
                "brain": (brain["tui_id"], busy),
                "family": (computer.tui("family")["tui_id"], "idle"),
            }
            and brain["tui_id"][:8] in text
            and label in text,
            "server status and receiver status name the same owner",
        )
    finally:
        held.set()
    scene.wait("the answer", lambda: scene.answers(word) == 1, 120.0)
    scene.wait("two idle receivers again", lambda: both("idle"))
    scene.check("idle_again", scene.answers(word) == 1, "one answer")
    for window in windows:
        window.quit()


HANDLERS = {
    "O01": lambda run, key: play_case(run, key, every_role, settings=with_a_skill),
    "O02": lambda run, key: play_case(run, key, idle_receiver, names=("brain",), receivers=True),
    "O03": lambda run, key: play_case(run, key, busy_and_idle, receivers=True),
}
```

**File `tests/fixtures/m1/m3_matrix.py`**

```python
"""Runs the live-ownership cases and writes one line for each."""
from __future__ import annotations

import importlib
import json
import os
import pathlib
from typing import Any, Callable, Sequence

from lease_build import Builds
from m2_matrix import git_head_revision
from m3_cases import AXES, expected_m3_keys
from m3_scene import Run
from schedule import Batch, run_cases

Handler = Callable[[Run, str], dict[str, Any]]
# Each case opens up to three TUIs, so two at a time is enough for one computer.
WORKERS = 2
CASE_MODULES = ("m3_looking",)


def handlers() -> dict[str, Handler]:
    found: dict[str, Handler] = {}
    for module in CASE_MODULES:
        found |= importlib.import_module(module).HANDLERS
    return found


def select_keys(row: str | None, cases: Sequence[str] | None) -> list[str]:
    known = expected_m3_keys()
    if cases:
        unknown = [key for key in cases if key not in known]
        if unknown:
            raise ValueError(f"unknown M3 case(s): {unknown}")
        return list(cases)
    if row is not None and row not in AXES:
        raise ValueError(f"unknown M3 row: {row}")
    return expected_m3_keys(None if row is None else [row])


def run_m3_matrix(
    *,
    brain: pathlib.Path,
    older_brain: pathlib.Path,
    supported_dir: pathlib.Path,
    results: pathlib.Path,
    repo_root: pathlib.Path,
    row: str | None = None,
    cases: Sequence[str] | None = None,
) -> tuple[int, int]:
    """Returns how many cases passed and failed."""
    keys = select_keys(row, cases)
    if results.exists():
        raise FileExistsError(f"results file already exists: {results}")
    if not supported_dir.is_dir():
        raise FileNotFoundError(f"supported-dir missing: {supported_dir}")
    build = Builds.verified(brain, None).shipped
    run = Run(brain, older_brain, supported_dir, git_head_revision(repo_root), build.sha256)
    known = handlers()
    records = run_cases([Batch(tuple(keys), WORKERS)], lambda key: known[key.split(":")[0]](run, key))
    results.parent.mkdir(parents=True, exist_ok=True)
    descriptor = os.open(results, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, "w", encoding="utf-8") as out:
        for key in keys:
            record = {**records[key], "revision": run.revision, "binary_sha256": run.sha256}
            out.write(json.dumps(record, sort_keys=True) + "\n")
    passed = sum(record.get("passed") is True for record in records.values())
    return passed, len(keys) - passed
```

**File `tests/fixtures/m1/m3_evidence.py`**

```python
"""Independent checks of a live-ownership report, on top of the M2 row checks."""
from __future__ import annotations

import pathlib
from typing import Any

from m1_evidence import is_strict_int
from m2_evidence import validate_m2_row, validate_report
from m3_cases import ANSWERS, KILLED, REQUIRED_PHASES, expected_m3_keys


def validate_m3_row(row: dict[str, Any], **limits: Any) -> list[str]:
    """Violations in one row, without trusting `passed`."""
    errors = validate_m2_row(
        row, required_phases=REQUIRED_PHASES, max_deliveries=ANSWERS, **limits
    )
    case_key = str(row.get("case_key", ""))
    row_id = case_key.split(":", 1)[0]
    if row.get("terminal_deliveries") != ANSWERS.get(row_id, 0):
        errors.append(f"{case_key}: expected {ANSWERS.get(row_id, 0)} delivered answer(s)")
    frames = row.get("frame_evidence")
    if not isinstance(frames, dict) or not is_strict_int(frames.get("frames_observed")):
        errors.append(f"{case_key}: missing frame_evidence")
    ownership = row.get("ownership_evidence")
    if not isinstance(ownership, dict):
        return [*errors, f"{case_key}: missing ownership_evidence"]
    if ownership.get("owners_left") != 0:
        errors.append(f"{case_key}: the ownership record still names an owner")
    if ownership.get("agents_left") != 0:
        errors.append(f"{case_key}: an agent of the case is still running")
    if ownership.get("server_ended") is not True:
        errors.append(f"{case_key}: the shared server did not end")
    if ownership.get("tuis_killed") != KILLED.get(row_id, 0):
        errors.append(f"{case_key}: expected {KILLED.get(row_id, 0)} killed TUI(s)")
    return errors


def validate_m3_report(
    path: pathlib.Path,
    *,
    expected_revision: str,
    expected_binary_sha256: str,
) -> list[str]:
    return validate_report(
        path,
        suite="m3",
        expected=expected_m3_keys(),
        validator=validate_m3_row,
        expected_revision=expected_revision,
        expected_binary_sha256=expected_binary_sha256,
    )
```

**File `tests/fixtures/m1/m3_evidence_fixtures.py`**

```python
"""One valid made-up row per case, for the tests of the validator."""
from __future__ import annotations

from typing import Any

from m2_evidence_fixtures import VALID_SHA256, valid_exec
from m3_cases import ANSWERS, KILLED, REQUIRED_PHASES


def valid_m3_row(case_key: str, revision: str = "deadbeef") -> dict[str, Any]:
    row_id, tool = case_key.split(":")[:2]
    phases = list(REQUIRED_PHASES[row_id])
    answers = ANSWERS.get(row_id, 0)
    return {
        "case_key": case_key,
        "revision": revision,
        "binary_sha256": VALID_SHA256,
        "elapsed_seconds": 1.5,
        "real_components": ["brain-binary", f"installed-{tool}-binary"],
        "simulated_components": ["local-loopback-model"],
        "phases": phases,
        "subchecks": {
            phase: {"ok": True, "measured": True, "detail": f"seen:{phase}"} for phase in phases
        },
        "observed_execs": [
            valid_exec("probe", tool, pid=4200, ppid=1001),
            valid_exec("session", tool, pid=4242, ppid=4201),
        ],
        "measured_session_exec_count": 1,
        "terminal_deliveries": answers,
        "frame_evidence": {"frames_observed": 9, "max_seq": 12, "geometry_checked": False},
        "readiness_evidence": {
            "checked": True,
            "ready_marker_verified": True,
            "verified_launch_count": 1,
        },
        "trust_evidence": {"checked": True, "persistent_trust_changed": False},
        "network_evidence": {"outbound_denied_verified": True, "unauthorized_network": False},
        "delivery_evidence": {"checked": answers > 0, "terminal_deliveries": answers, "notices": 0},
        "cleanup_evidence": {"checked": True, "child_exited": True, "sessions_released": True},
        "ownership_evidence": {
            "owners_left": 0,
            "agents_left": 0,
            "server_ended": True,
            "tuis_killed": KILLED.get(row_id, 0),
        },
        "unauthorized_network": False,
        "persistent_trust_changed": False,
        "passed": True,
        "reason": "ok",
    }
```

**File `scripts/check_m3_ownership.py`**

```python
#!/usr/bin/env python3
"""Runs the live-ownership cases on a real Brain, or validates their report."""
from __future__ import annotations

import argparse
import pathlib
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO_ROOT / "tests" / "fixtures" / "m1"))

from m2_evidence import load_strict_jsonl
from m3_evidence import validate_m3_report
from m3_matrix import run_m3_matrix
from schedule import describe_flakes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--validate", type=pathlib.Path, help="Check an existing report")
    parser.add_argument("--revision", help="The commit that report must name")
    parser.add_argument("--binary-sha256", help="The release binary that report must name")
    parser.add_argument("--brain", type=pathlib.Path, help="The release binary to test")
    parser.add_argument("--older-brain", type=pathlib.Path, help="A Brain 0.124.0 binary, for O12")
    parser.add_argument("--supported-dir", type=pathlib.Path, help="A folder with claude and codex")
    parser.add_argument("--results", type=pathlib.Path, help="Where to write the report. It must not exist.")
    chosen = parser.add_mutually_exclusive_group()
    chosen.add_argument("--row", help="One row, such as O05")
    chosen.add_argument("--cases", help="Case keys separated by commas, such as O05:codex")
    chosen.add_argument("--matrix", choices=("all",), help="All 29 cases")
    options = parser.parse_args(argv)

    if options.validate:
        if not options.revision or not options.binary_sha256:
            parser.error("--validate needs --revision and --binary-sha256")
        errors = validate_m3_report(
            options.validate,
            expected_revision=options.revision,
            expected_binary_sha256=options.binary_sha256,
        )
        for error in errors:
            print(f"FAIL: {error}", file=sys.stderr)
        if errors:
            return 1
        print(f"OK: M3 evidence validated ({options.validate})")
        for line in describe_flakes(load_strict_jsonl(options.validate)):
            print(f"FLAKE: {line}")
        return 0

    if not (options.brain and options.older_brain and options.supported_dir and options.results):
        parser.error("a run needs --brain, --older-brain, --supported-dir and --results")
    if not (options.row or options.cases or options.matrix):
        parser.error("choose --row, --cases or --matrix all")
    passed, failed = run_m3_matrix(
        brain=options.brain,
        older_brain=options.older_brain,
        supported_dir=options.supported_dir,
        results=options.results,
        repo_root=REPO_ROOT,
        row=options.row,
        cases=options.cases.split(",") if options.cases else None,
    )
    print(f"M3 run complete: passed={passed} failed={failed} results={options.results}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
```

- [x] **Step 5: See them pass.** The Step 2 command: 15 tests, `OK`. Then `runtest --test m1_harness --test m2_harness`: the M1 and M2 checks of the shared helpers still pass.

What the harness may kill at the end of a case: processes whose command names the case's own folder, which has a random name, the group of a guard whose command does, and the server whose command names the recorded generation. A recorded process ID alone is only counted, so a case fails instead of killing somebody else's process.

- [x] **Step 6: Run O01, O02 and O03.** Set up once, and reuse it in Tasks 19 and 20:

```sh
tools="$evidence/tools" && mkdir -p "$tools"
ln -sf "$(command -v claude)" "$tools/claude"
ln -sf "$(command -v codex)" "$tools/codex"
cargo build --release --locked --example m2_screen
o_cases() { # o_cases <name of the report> <--row O01 | --cases O01:pi,O02:codex>
  cargo build --profile fast-test --locked --bin brain
  python3 -B scripts/check_m3_ownership.py --brain target/fast-test/brain \
    --older-brain "$evidence/brain-0.124" --supported-dir "$tools" \
    --results "$evidence/$1-$(date +%s).jsonl" "$2" "$3"
}
o_cases o01 --row O01; o_cases o02 --row O02; o_cases o03 --row O03
```

Expected: 3, 1 and 6 cases pass. A failure prints its phase and reason, and the row in the report holds more. Rerun only the failed case with `--cases`. These runs guide the work. The evidence for the milestone is the [full gate](#the-full-gate-once-by-the-coordinator) on the release binary.

A failed phase is a fault in the product until shown otherwise. Change an expectation only when the spec says the product is right.

- [x] **Step 7: Document.** Testing: a section **M3 live ownership cases** with the case table of the spec, the command, `--validate`, and what is simulated.

- [x] **Step 8: Commit** with gate G. Version 0.128.6. Subject: `test(ownership): show live TUIs and receivers through real Brain (v0.128.6)`.

### Task 19: Conversations and windows, live

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Implementation checkpoint (2026-12-30, 0.128.10).** Extracted the two
case files with `plan_file`. Added exact workspace, TUI, role, frontend,
native claim and guard checks. O10 starts all three terminals at a barrier.
O11 verifies the surviving agent and server generation and waits for both
server processes to exit. The initial case and binding tests failed on the
missing modules before passing. The directory-choice and midnight tests also
failed before their fixture changes. All 29 offline M3 tests, both harness
suites and strict release Clippy passed. The scoped process check found no
remaining children and both temporary roots were removed.

**Live results.** O04, O05, O06, O10 and O11 passed 3/3/3/1/1. All eleven
cases passed independent validation against their original revisions and
binary hashes. The first O04 run at `bc02ed75` passed on pi and failed on
Claude and Codex. Claude's live-session check hid an existing Brain claim.
The separate correction at `771bb006` preserved the saved conversation and
passed O04:claude. O05, O06, O10 and O11 passed on that corrected build too.

O04:codex reached the exact owner after retry but stalled on Codex's native
directory choice. The original fixture could accept the previous directory
and change project trust. The corrected fixture keeps one unmodified rollout
across dates and selects **Use current directory** once, without answering
trust prompts. O04:codex passed at `771bb006` and again with the final fixture
and version bump to 0.128.10. The first turn reached the next request and
persistent trust stayed unchanged. These are focused runs. The Coordinator
owns the full release gate.

**Review correction (2026-12-30, 0.128.11).** Each verified live guard now
contributes its group to the cleanup scan before a quit can erase its launch.
The regression test first missed a surviving child, then counted it without
authorizing a signal. Server identity and Codex reservation failures now
identify the failed check without exposing IDs. All 30 offline M3 tests, both
harness suites and strict release Clippy passed. O10 and O11 passed fresh
independent validation on the 0.128.11 candidate based on `528b9e1c`. O04
through O06 retain their original candidate evidence. Their additional group
observations will run in the full milestone gate.

**Accepted at `ee0f9a94` (0.128.11).** Separate unit spec and quality reviews approved. O04/O05/O06/O10/O11 passed 3/3/3/1/1 with simulated providers. The separate `771bb006` correction preserved the saved session when a frontend declines resume while another Brain TUI owns it; Claude O04 passed on that exact build. Codex O04 used its one-time current-directory confirmation and left persistent trust unchanged. The final harness records verified guard groups for cleanup checks without authorizing signals, and O10/O11 passed again. O04–O06 retained their prior accepted runs; the full gate exercises the expanded cleanup evidence in those rows. Thirty offline tests, both harness suites, and strict Clippy passed.

**Files:**
- Create: `tests/fixtures/m1/m3_conversations.py`, `tests/fixtures/m1/m3_windows.py`, `tests/fixtures/m1/m3_live_state.py`, `tests/fixtures/m1/test_m3_live_state.py`
- Modify: `tests/fixtures/m1/m3_matrix.py`, `tests/fixtures/m1/test_m3_cases.py`, `docs/testing.md`, `docs/integrations.md`

- [x] **Step 1: Write the failing test.** In `test_m3_cases.py` add `from m3_windows import is_server_start` and, after the last test:

```python
    def test_a_server_start_is_told_from_other_lines(self) -> None:
        self.assertTrue(is_server_start("server generation 1b started on port 8787 background=false"))
        self.assertFalse(is_server_start("server generation 1b stopped reason=idle"))
```

- [x] **Step 2: See it fail.** `python3 -B -m unittest discover -s tests/fixtures/m1 -p 'test_m3_cases.py'`. Expected: no module named `m3_windows`.

- [x] **Step 3: Write the cases.** `plan_file` both files, and in `m3_matrix.py`:

```python
CASE_MODULES = ("m3_looking", "m3_conversations", "m3_windows")
```

**File `tests/fixtures/m1/m3_conversations.py`**

```python
"""O04 to O06: one conversation, two places that want it."""
from __future__ import annotations

import sqlite3

from m2_common import ALT_1, ALT_2, CTRL_N, CTRL_X
from m3_looking import conversation_file
from m3_scene import Scene, play_case
from m3_window import Window

REFUSED = "This conversation is already open in brain, tab Brain."
CODEX_REFUSED = "This conversation is open in another app"


def two_workspaces(scene: Scene) -> None:
    computer = scene.computer
    brain, shared = scene.open_saved("brain")
    word = scene.model.matched_nonce_order()[0]
    brain.quit()
    family, own = scene.open_saved("family")
    family.quit()
    adopt(scene, own, shared)

    brain = computer.open("brain")
    first = scene.owned(brain, "brain", shared)
    scene.check("first_opens", first["role"] == "main", "brain resumed its Main")
    family = computer.open("family")
    family.wait_text(REFUSED)
    scene.check(
        "second_refused",
        scene.owned(brain, "brain", shared) == first and computer.owners("family") == [],
        "family says where it is open and started no agent",
    )
    brain.quit()
    family.command("Retry failed session")
    scene.owned(family, "family", shared)
    later = scene.ask(family)
    scene.check("second_opens_later", word in scene.model.request_for(later), "it carries the first turn")
    family.quit()


def adopt(scene: Scene, own: str, shared: str) -> None:
    """Make `family` save the conversation of `brain`, as a copied workspace would."""
    computer = scene.computer
    brain, family = (computer.workspaces[name] for name in ("brain", "family"))
    kept, replaced = (conversation_file(computer.home, native_id) for native_id in (shared, own))
    assert kept is not None and replaced is not None
    copy = replaced.with_name(kept.name)
    if copy != kept:
        text = kept.read_text(encoding="utf-8")
        copy.write_text(text.replace(str(brain.root), str(family.root)), encoding="utf-8")
    connection = sqlite3.connect(family.state_db)
    with connection:
        for table in ("brain_sessions", "manual_sessions"):
            connection.execute(
                f"UPDATE {table} SET agent_session_id = ? WHERE agent_session_id = ?", (shared, own)
            )
    connection.close()


def switching(scene: Scene) -> None:
    computer = scene.computer
    window, first = scene.open_saved("brain")
    first_word = scene.model.matched_nonce_order()[0]
    second = scene.add_tab(window, "brain")
    second_word = scene.model.matched_nonce_order()[1]
    owner = scene.owned(window, "brain", first)

    resume(window, first, first_word)
    codex = scene.frontend == "codex"
    # Codex itself refuses while another process writes the conversation, and
    # it tells nobody about a switch before the next prompt.
    window.wait_text(CODEX_REFUSED if codex else REFUSED)
    expected = {first, second} if codex else {first}

    def settled() -> bool:
        return {found["native_id"] for found in computer.owners()} == expected

    window.wait("the second agent to be settled", settled)
    kept = [tab["native_id"] for tab in computer.saved("brain")] == [first, second]
    scene.check("switch_refused", kept, "one owner, and both tabs keep their conversation")

    window.send(ALT_1)
    later = scene.ask(window)
    scene.check(
        "first_keeps_its_turns",
        scene.owned(window, "brain", first)["agent_pid"] == owner["agent_pid"]
        and first_word in scene.model.request_for(later),
        "same agent, same history",
    )

    if codex:
        # With Main closed, Codex would switch. Main still keeps its conversation.
        window.send(CTRL_X)
        window.wait_text(CODEX_REFUSED)
        window.send(b"r")
        window.wait("the switch", lambda: CODEX_REFUSED not in window.text())
        window.send(b"Answer nothing")
        window.wait_text("Answer nothing")
        window.send(b"\r")
    else:
        window.send(ALT_2)
    window.wait_text(REFUSED)
    window.send(b"\r")
    scene.owned(window, "brain", second)
    later = scene.ask(window)
    carried = scene.model.request_for(later)
    scene.check(
        "previous_reopened",
        second_word in carried and first_word not in carried,
        "the second tab is back in its own conversation",
    )
    window.quit()


def resume(window: Window, native_id: str, word: str) -> None:
    """What a person types to switch the agent of the selected tab."""
    if window.frontend == "claude":
        window.send(f"/resume {native_id}".encode())
        window.wait_text(native_id)
        window.send(b"\r")
        return
    window.send(b"/resume")
    window.wait_text("/resume")
    window.send(b"\r")
    window.wait_text("Resume a previous session" if window.frontend == "codex" else "Resume Session")
    window.send(word.encode())
    # Once in the search field and once in the list.
    window.wait("the conversation in the list", lambda: window.text().count(word) >= 2)
    window.send(b"\r")


def new_conversation(scene: Scene) -> None:
    computer = scene.computer
    window, main = scene.open_saved("brain")
    before = scene.add_tab(window, "brain")
    window.send(CTRL_N)
    if scene.frontend == "codex":
        window.wait_text("/new")  # Brain types it, and the person confirms it.
        window.send(b"\r")
    scene.ask(window)

    def rotated() -> str:
        tabs = [tab["native_id"] for tab in computer.saved("brain")]
        return tabs[1] if tabs[0] == main and tabs[1] != before else ""

    after = window.wait("the new conversation to be saved", rotated)

    def claimed() -> bool:
        return {owner["native_id"] for owner in computer.owners()} == {main, after}

    window.wait("the claims to follow", claimed)
    scene.check("only_that_tab_changed", True, "Main kept its conversation, and the old one is free")
    window.quit()
    window = computer.open("brain")
    scene.owned(window, "brain", main)
    scene.owned(window, "brain", after)
    saved = [tab["native_id"] for tab in computer.saved("brain")]
    scene.check("restart_keeps_both", saved == [main, after], "both tabs came back")
    window.quit()


HANDLERS = {
    "O04": lambda run, key: play_case(run, key, two_workspaces),
    "O05": lambda run, key: play_case(run, key, switching, names=("brain",)),
    "O06": lambda run, key: play_case(run, key, new_conversation, names=("brain",)),
}
```

**File `tests/fixtures/m1/m3_windows.py`**

```python
"""O10 and O11: several TUIs, one server."""
from __future__ import annotations

import threading
import urllib.request

from isolated import validate_loopback_url
from m3_computer import started_at
from m3_scene import Scene, play_case


def opening_together(scene: Scene) -> None:
    computer = scene.computer
    names = tuple(computer.workspaces)
    windows = [computer.open(name) for name in names]

    def registered() -> bool:
        tuis = computer.status()["tuis"]
        return sorted(tui["workspace"] for tui in tuis if tui["registered"]) == sorted(names)

    scene.wait("three registered TUIs", registered, 60.0)
    started = [line for line in computer.logs().splitlines() if is_server_start(line)]
    scene.check("one_server", len(started) == 1, f"{len(started)} server(s) started")
    for window in windows:
        scene.ask(window)
    status = computer.status()
    pids = {tui["pid"] for tui in status["tuis"]}
    scene.check(
        "three_listed",
        pids == {window.pid for window in windows} and len({tui["tui_id"] for tui in status["tuis"]}) == 3,
        f"{len(pids)} TUIs",
    )
    for window in windows:
        window.quit()


def is_server_start(line: str) -> bool:
    return "server generation " in line and " started on port " in line


def closing_one_by_one(scene: Scene) -> None:
    computer = scene.computer
    brain, _ = scene.open_saved("brain")
    family, native_id = scene.open_saved("family")
    agent = scene.owned(family, "family", native_id)
    server = computer.status()["server"]["pid"]

    closing = threading.Thread(target=family.quit)
    closing.start()
    early = 0
    while closing.is_alive():
        # The server first: an agent that is gone by now may have been gone then.
        registered = computer.tui("family").get("registered") is True
        early += not registered and started_at(agent["agent_pid"]) == agent["agent_started"]
        closing.join(0.02)
    scene.ask(brain)
    scene.check(
        "other_unaffected",
        early == 0 and computer.status()["server"]["pid"] == server and family.ended(),
        f"same server, {early} early goodbye(s)",
    )

    brain.quit()

    def ended() -> bool:
        return computer.status()["server"]["state"] == "not-running"

    scene.wait("the server to end", ended)
    scene.check("last_ends_server", computer.port() is None, "it ended with the last TUI")

    brain = computer.open("brain")
    brain.wait("the server", computer.port)
    opened = computer.brain("-w", "family", "habits")  # No TUI has this one open.
    brain.quit()
    status = computer.status()
    address = validate_loopback_url(computer.opened.read_text(encoding="utf-8").strip())
    with urllib.request.urlopen(address, timeout=10) as page:
        answered = page.status == 200
    stopped = computer.brain("-w", "family", "habits", "kill")
    scene.wait("the habits server to end", ended)
    scene.check(
        "habits_keeps_server",
        opened.code == 0 and answered and status["tuis"] == [] and stopped.code == 0,
        "it served habits without a TUI, until habits kill",
    )


HANDLERS = {
    "O10": lambda run, key: play_case(run, key, opening_together, names=("brain", "family", "work")),
    "O11": lambda run, key: play_case(run, key, closing_one_by_one),
}
```

Two facts about Codex 0.180.0 shape O05. It refuses by itself to open a conversation that another process is writing, and it sends its start event only with the next prompt. So the Codex case first sees Codex's own refusal, where nothing changes hands. Then it closes the other tab's agent, switches, and lets Brain refuse the claim that the first tab still reserves.

- [x] **Step 4: See it pass.** The Step 2 command: 7 tests, `OK`.

- [x] **Step 5: Run O04, O05, O06, O10 and O11** with `o_cases`, one row each. Expected: 3, 3, 3, 1 and 1 cases pass.

- [x] **Step 6: Document.** Integrations: the two Codex facts, and that Claude 2.1.358 only warns and pi 1.12.0 says nothing when a conversation is already open. Those are the versions they were seen with.

- [x] **Step 7: Commit** with gate G. Version 0.128.10. Subject: `test(ownership): refuse a second writer in real agents (v0.128.10)`.

### Task 20: Crashes and updates, live

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Implementation checkpoint (2026-12-30, 0.128.12).** The spawn gate in
`controller/ownership.rs` uses one five-second deadline. Its caller lives in
`preparation/spawn.rs`. A dedicated test module covers which launches reach it.
All 43 focused controller ownership tests, 34 offline M3 tests, both harness
suites and strict release Clippy passed.
O07/O08/O09/O12 passed 3/1/3/1. Independent validation checked all eight
cases against the candidate built from `ee0f9a94` plus Task 20's changes
(SHA-256 `ee6c5f31df1d989b33952f5a693d51aaf87a3616402e48bb091ec5e2ec29d883`).
Each case ended with zero remaining agents or owners and the server stopped.

O08 now checks the new boot's exact binding after the first resumed turn.
O12 checks the restart advice case-insensitively and requires the exact
release command, protected owner rows and unchanged installed files. A
regression reproduced the false rollback failure caused by private launch
copies. Snapshots now hash all ten persistent workspace bridges, compatibility
scripts and settings by exact path. Only O12 needed a rerun for this correction.
The 0.124.0 binary resumed the original history after rollback. All reports,
including the earlier fixture failures, remain outside Git.

**Spec review correction (2026-12-30, 0.128.13).** A scripted partial write
followed by an interruption reproduced three IO attempts when the deadline
allowed only one. The spawn gate now keeps the socket nonblocking and checks
the connection's original deadline before each write or read, including
retries. The raw `ready` message and one-byte reply are unchanged. All six
focused tests and strict release Clippy passed. O08 and O12 passed again
without retries on the candidate based on `4efd861f` (SHA-256
`7328eaf735a8292a3e833c02d5428feff4ea46dda5f5a2956afb61b041857875`).
Both reports passed independent validation. O07 and O09 do not use this gate
and retain their earlier evidence.

**Accepted at `3a87580a` (0.128.13).** Separate unit spec and quality reviews approved. O07/O08/O09/O12 passed 3/1/3/1 with simulated providers. The spawn gate uses one absolute deadline including interrupted I/O and engages only after a successful ownership record transition. O08/O12 passed again on the corrected gate. The downgrade case verifies the ten persistent hook/settings paths and exact original digests; it excludes ephemeral launch copies. Forty-three controller tests, 34 offline M3 tests, both harness suites and strict Clippy passed. The deadline correction passed six focused tests and strict Clippy.

**Files:**
- Create: `tests/fixtures/m1/m3_crashes.py`, `tests/fixtures/m1/m3_update.py`, `tests/fixtures/m1/test_m3_launcher.py`
- Modify: `src/agent/controller/{ownership,preparation}.rs`, `src/agent/controller/tests/ownership.rs`, `tests/fixtures/m1/{launcher,m3_matrix,test_m3_cases}.py`, `docs/testing.md`

O08 and O12 kill Brain between "about to start the agent" and "the agent exists". That moment is too short to hit by luck, so Brain gets a gate that only a test opens, like `BRAIN_TEST_SERVER_STARTUP_GATE`, which exists today.

- [x] **Step 1: Write the failing test of the gate.** Append to `src/agent/controller/tests/ownership.rs`:

```rust
#[test]
fn a_test_gate_holds_a_start_that_is_already_recorded() {
    use crate::agent::controller::ownership::wait_at_test_spawn_gate;
    use std::io::{Read as _, Write as _};

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("gate");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let start = std::thread::spawn(move || wait_at_test_spawn_gate(Some(path.into_os_string())));
    let (mut caller, _) = listener.accept().unwrap();
    let mut said = [0; 5];
    caller.read_exact(&mut said).unwrap();
    assert_eq!(&said, b"ready");
    assert!(!start.is_finished());
    caller.write_all(b"1").unwrap();
    start.join().unwrap();

    // Nobody waits without a gate, or when nobody answers at it.
    wait_at_test_spawn_gate(None);
    wait_at_test_spawn_gate(Some("/nowhere".into()));
}
```

- [x] **Step 2: See it fail.** `runtest --lib agent::controller::tests::ownership`. Expected: no `wait_at_test_spawn_gate`.

- [x] **Step 3: Write the gate.** In `src/agent/controller/ownership.rs`, with `use std::io::{Read as _, Write as _};` and `use std::os::unix::net::UnixStream;`:

```rust
/// Wait where a test wants Brain to be: a start is recorded and there is no
/// agent yet. Does nothing unless a test names a socket. A broken gate must
/// never keep an agent from starting.
pub(super) fn wait_at_test_spawn_gate(path: Option<std::ffi::OsString>) {
    let Some(path) = path else {
        return;
    };
    let waited = UnixStream::connect(path).and_then(|mut gate| {
        gate.write_all(b"ready")?;
        gate.read_exact(&mut [0])
    });
    if let Err(error) = waited {
        crate::logging::log(format!("spawn test gate skipped: {error}"));
    }
}
```

In `Preparation::spawn`, right after the `if let` block around `match lease.mark_spawning()` (Task 6, Step 6, addition 1):

```rust
        super::ownership::wait_at_test_spawn_gate(std::env::var_os("BRAIN_TEST_SPAWN_GATE"));
```

- [x] **Step 4: See it pass.** The Step 2 command: 11 passed.

- [x] **Step 5: Write the failing harness tests.** `plan_file tests/fixtures/m1/test_m3_launcher.py`. In `test_m3_cases.py` import `AXES` from `m3_cases` and `handlers` from `m3_matrix`, and add:

```python
    def test_every_row_has_one_handler(self) -> None:
        self.assertEqual(sorted(handlers()), sorted(AXES))
```

**File `tests/fixtures/m1/test_m3_launcher.py`**

```python
"""The stand-in for an agent that is still there after its TUI was killed."""
from __future__ import annotations

import os
import pathlib
import signal
import subprocess
import sys
import tempfile
import unittest

from launcher import CompiledFixtureLauncher
from m3_window import wait_for

# Holds a terminal with the launcher in it, as Brain does.
OWNER = """
import os, pty, sys
pid, terminal = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], [sys.argv[1], *sys.argv[2:]])
print(pid, flush=True)
try:
    while os.read(terminal, 1024):
        pass
except OSError:
    pass
print(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]), flush=True)
"""


def group_of(pid: int) -> list[int]:
    found = subprocess.run(["pgrep", "-g", str(pid)], capture_output=True, text=True)
    return [int(member) for member in found.stdout.split()]


def runs(launcher: pathlib.Path, pid: int) -> bool:
    """Whether this process is this test's launcher. Its folder has a random name."""
    found = subprocess.run(["ps", "-ww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True)
    return found.stdout.startswith(str(launcher))


def end(launcher: pathlib.Path, group: int) -> None:
    """End what a failed test left, and nothing else."""
    if runs(launcher, group):
        os.killpg(group, signal.SIGKILL)


class OutlivingLauncherTests(unittest.TestCase):
    def start(self, *arguments: str) -> tuple[subprocess.Popen[str], pathlib.Path, int]:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        launcher = CompiledFixtureLauncher(
            real_binary=pathlib.Path("/bin/sh"),
            binary_name="claude",
            out_dir=pathlib.Path(folder.name) / "bin",
            outlives_brain=True,
        )
        launcher.__enter__()
        self.addCleanup(launcher.__exit__)
        owner = subprocess.Popen(
            [sys.executable, "-I", "-B", "-c", OWNER, str(launcher.launcher_path), *arguments],
            stdout=subprocess.PIPE,
            text=True,
        )
        self.addCleanup(owner.stdout.close)
        self.addCleanup(owner.wait)
        self.addCleanup(owner.kill)
        agent = int(owner.stdout.readline())
        self.addCleanup(end, launcher.launcher_path, agent)
        return owner, launcher.launcher_path, agent

    def test_it_stays_after_a_kill_and_ends_with_a_normal_stop(self) -> None:
        owner, launcher, agent = self.start("-c", "read forever")
        wait_for("the real program", lambda: len(group_of(agent)) == 2, 5.0)
        owner.kill()
        owner.wait()
        wait_for("the real program to end", lambda: group_of(agent) == [agent], 5.0)
        self.assertTrue(runs(launcher, agent))
        os.killpg(agent, signal.SIGHUP)
        self.assertTrue(runs(launcher, agent))
        os.killpg(agent, signal.SIGTERM)
        wait_for("the launcher to end", lambda: not runs(launcher, agent), 5.0)

    def test_a_normal_end_passes_through(self) -> None:
        owner, _launcher, _agent = self.start("-c", "exit 7")
        self.assertEqual(owner.stdout.readline().strip(), "7")


if __name__ == "__main__":
    unittest.main()
```

Run `python3 -B -m unittest discover -s tests/fixtures/m1 -p 'test_m3_*.py'`. Expected: `CompiledFixtureLauncher` takes no `outlives_brain`, and `O07`, `O08`, `O09` and `O12` have no handler.

- [x] **Step 6: Write the stand-in and the cases.** An agent whose terminal is gone usually ends by itself, and its guard with it. So O07 runs it behind a launcher that stays. The launcher ignores the hangup, and it stays only when the terminal is really closed:

```sh
plan_file m3-launcher.diff "$evidence/m3-launcher.diff"
git apply --check "$evidence/m3-launcher.diff" && git apply "$evidence/m3-launcher.diff"
```

**File `m3-launcher.diff`**

```diff
diff --git a/tests/fixtures/m1/launcher.py b/tests/fixtures/m1/launcher.py
index 774f31a..1f4a102 100644
--- a/tests/fixtures/m1/launcher.py
+++ b/tests/fixtures/m1/launcher.py
@@ -22,14 +22,18 @@ _VERSION_HELP_FLAGS: frozenset[str] = frozenset({"--version", "-V", "--help", "-

 _C_SOURCE_TEMPLATE = r"""
 #include <errno.h>
+#include <poll.h>
+#include <signal.h>
 #include <stdio.h>
 #include <stdlib.h>
 #include <string.h>
 #include <sys/socket.h>
 #include <sys/un.h>
+#include <sys/wait.h>
 #include <unistd.h>

 static const char *REAL_BIN = __REAL_BIN__;
+static const int OUTLIVES_BRAIN = __OUTLIVES_BRAIN__;
 static const char *SOCK_PATH = __SOCK_PATH__;

 static int coordinate(const char *line, char *reply, size_t reply_cap) {
@@ -91,12 +95,33 @@ static int is_probe_invocation(int argc, char **argv) {
     return 0;
 }

+/* Stands in for an agent that ignores its closed terminal. The real CLI runs as
+   a child in the same process group. When it ends because its terminal is gone,
+   this process stays until a signal ends it. A normal end passes through. */
+static void run_and_outlive(char **argv) {
+    signal(SIGHUP, SIG_IGN);
+    pid_t child = fork();
+    if (child == 0) {
+        signal(SIGHUP, SIG_DFL);
+        execv(REAL_BIN, argv);
+        _exit(127);
+    }
+    int status = 0;
+    while (waitpid(child, &status, 0) < 0 && errno == EINTR) {}
+    struct pollfd terminal = {.fd = STDIN_FILENO, .events = POLLIN};
+    if (poll(&terminal, 1, 0) == 1 && (terminal.revents & POLLHUP)) {
+        for (;;) pause();
+    }
+    _exit(WIFEXITED(status) ? WEXITSTATUS(status) : 1);
+}
+
 int main(int argc, char **argv) {
     const char *warmup = getenv("_BRAIN_M1_LAUNCHER_WARMUP");
     if (warmup && strcmp(warmup, "1") == 0) {
         _exit(0);
     }
-    if (is_probe_invocation(argc, argv)) {
+    int probe = is_probe_invocation(argc, argv);
+    if (probe) {
         char pbuf[256];
         snprintf(
             pbuf,
@@ -128,6 +153,7 @@ int main(int argc, char **argv) {
             (void)coordinate(buf, reply, sizeof(reply));
         }
     }
+    if (OUTLIVES_BRAIN && !probe) run_and_outlive(argv);
     execv(REAL_BIN, argv);
     _exit(127);
 }
@@ -157,10 +183,12 @@ class CompiledFixtureLauncher:
         binary_name: str,
         out_dir: pathlib.Path,
         fail_receiver_attempts: set[int] | None = None,
+        outlives_brain: bool = False,
     ) -> None:
         self._real_binary = real_binary.resolve()
         self._binary_name = binary_name
         self._out_dir = out_dir
+        self._outlives_brain = outlives_brain
         self._fail_attempts = set(fail_receiver_attempts or ())
         self._probe_hold_gate: threading.Event | None = None
         self._probe_hold_seen = threading.Event()
@@ -200,7 +228,7 @@ class CompiledFixtureLauncher:
             "__REAL_BIN__", _c_string_literal(str(self._real_binary))
         ).replace(
             "__SOCK_PATH__", _c_string_literal(str(self._sock_path))
-        )
+        ).replace("__OUTLIVES_BRAIN__", str(int(self._outlives_brain)))
         src_path.write_text(source, encoding="utf-8")
         subprocess.run(
             ["cc", "-O2", "-Wall", "-Wextra", str(src_path), "-o", str(self.launcher_path)],
```

`plan_file` both case files, and in `m3_matrix.py`:

```python
CASE_MODULES = ("m3_looking", "m3_conversations", "m3_crashes", "m3_windows", "m3_update")
```

**File `tests/fixtures/m1/m3_crashes.py`**

```python
"""O07 to O09: a TUI or the server ends without a goodbye."""
from __future__ import annotations

import contextlib
import os
import signal
import threading
from typing import Any, Iterator

from isolated import IsolatedContext, build_child_path
from launcher import CompiledFixtureLauncher
from m2_state import query_receiver_jobs
from m3_computer import started_at
from m3_scene import Run, Scene, play_case
from m3_window import Stuck, wait_for
from runner import _resolve_frontend_binary

LOST_SERVER = "shared-server heartbeat failed"


@contextlib.contextmanager
def with_a_surviving_agent(context: IsolatedContext, run: Run, frontend: str) -> Iterator[dict[str, Any]]:
    """An agent whose terminal is gone usually ends by itself. This one stays."""
    real = _resolve_frontend_binary(frontend, path_env=build_child_path(prepend_dirs=[run.supported_dir]))
    with CompiledFixtureLauncher(
        real_binary=real, binary_name=frontend, out_dir=context.base / "launcher", outlives_brain=True
    ) as launcher:
        yield {f"{frontend}_cmd": str(launcher.launcher_path)}


def surviving_agent(scene: Scene) -> None:
    computer = scene.computer
    scene.simulated.append("agent-that-outlives-its-tui")
    brain, native_id = scene.open_saved("brain")
    word = scene.model.matched_nonce_order()[0]
    family, other_id = scene.open_saved("family")
    left = scene.owned(brain, "brain", native_id)
    other = scene.owned(family, "family", other_id)
    brain.kill()

    def noticed() -> dict[str, Any]:
        stuck = computer.status()["needs_attention"]
        return stuck[0] if len(stuck) == 1 else {}

    stuck = scene.wait("the status to notice", noticed)
    scene.check(
        "agent_survives",
        (stuck["workspace"], stuck["session_id"], stuck["reason"]) == ("brain", native_id, "agent-running")
        and started_at(left["agent_pid"]) == left["agent_started"],
        "its TUI is gone and the agent still runs",
    )

    scene.wait("the old lease to end", lambda: computer.lease_ended("brain"))
    brain = computer.open("brain")
    brain.wait("the old agent to stop", lambda: started_at(left["agent_pid"]) != left["agent_started"])
    scene.ask(family)
    scene.check(
        "only_that_agent_stopped",
        scene.owned(family, "family", other_id)["agent_pid"] == other["agent_pid"],
        "the agent of the other workspace answered again",
    )
    again = scene.owned(brain, "brain", native_id)
    later = scene.ask(brain)
    scene.check(
        "resumed",
        again["agent_pid"] != left["agent_pid"] and word in scene.model.request_for(later),
        "the same conversation in a new agent",
    )
    brain.quit()
    family.quit()


def killed_while_starting(scene: Scene, native_id: str) -> None:
    """Kill a TUI after it recorded a start and before there is an agent."""
    computer = scene.computer
    scene.simulated.append("held-agent-start")
    with scene.gate() as gate:
        window = computer.open("brain", variables={"BRAIN_TEST_SPAWN_GATE": str(gate.path)})
        window.wait("the start of the agent", lambda: gate.arrived == 1)
        states = [(owner["native_id"], owner["state"]) for owner in computer.owners()]
        window.kill()
    if states != [(native_id, "spawning")]:
        raise Stuck(f"the record held {states}")
    scene.wait("the old lease to end", lambda: computer.lease_ended("brain"))


def interrupted_start(scene: Scene) -> None:
    computer = scene.computer
    window, native_id = scene.open_saved("brain")
    word = scene.model.matched_nonce_order()[0]
    window.quit()
    killed_while_starting(scene, native_id)

    window = computer.open("brain")
    window.wait_text("Restart this computer to open it again.")
    stuck = computer.status()["needs_attention"]
    scene.check(
        "protected",
        [(one["session_id"], one["reason"]) for one in stuck] == [(native_id, "restart-needed")],
        "no agent started, and the status says why",
    )
    released = computer.brain("server", "release", scene.frontend, native_id, "--yes")
    scene.check(
        "release_refused",
        released.code == 1
        and "Restart this computer" in released.out + released.err
        and computer.status()["needs_attention"] == stuck,
        f"exit {released.code}",
    )
    window.quit()

    computer.restart()
    window = computer.open("brain")
    scene.owned(window, "brain", native_id)
    later = scene.ask(window)
    scene.check("new_boot_clears", word in scene.model.request_for(later), "the same conversation opens")
    window.quit()


def lost_server(scene: Scene) -> None:
    computer = scene.computer
    scene.simulated.append("held-server-start")
    with scene.gate(passes=1) as gate:
        variables = {"BRAIN_TEST_SERVER_STARTUP_GATE": str(gate.path)}
        options = ("--with-receiver", "--no-manual-sessions")
        windows = [computer.open(name, *options, variables=variables) for name in ("brain", "family")]

        def registered() -> dict[str, str]:
            tuis = computer.status()["tuis"]
            ids = {tui["workspace"]: tui["tui_id"] for tui in tuis if tui["registered"]}
            return ids if len(ids) == 2 else {}

        before = scene.wait("two registered TUIs", registered, 60.0)
        first, second = scene.nonce(), scene.nonce()
        held = threading.Event()
        scene.model.hold_first_request(first, held, abort_held=False)
        jobs = computer.workspaces["brain"].state_db
        try:
            scene.deliver(first)
            scene.wait("the held request", lambda: scene.model.held_request_seen(first), 90.0)
            scene.deliver(second)
            scene.wait("two jobs", lambda: len(query_receiver_jobs(jobs)) == 2)
            lost = computer.logs().count(LOST_SERVER)
            server = computer.server()
            assert server is not None and server == computer.status()["server"]["pid"]
            os.kill(server, signal.SIGKILL)
            scene.wait("both TUIs to miss it", lambda: computer.logs().count(LOST_SERVER) >= lost + 2)
        finally:
            held.set()
        scene.wait("the first answer", lambda: scene.answers(first) == 1, 60.0)
        scene.check(
            "running_answer_finishes",
            computer.status()["server"]["state"] == "not-running",
            "delivered while there was no server",
        )
        try:
            wait_for("the second job", lambda: second in scene.model.matched_nonce_order(), 5.0)
            waited = False
        except Stuck:
            waited = scene.answers(second) == 0
        scene.check("waiting_job_waits", waited, "not started in five seconds without a server")
        gate.open()
        after = scene.wait("both TUIs to come back", registered, 60.0)
        scene.check("both_return", after == before, "same two TUIs")
        scene.wait("the second answer", lambda: scene.answers(second) == 1, 120.0)
        scene.check("waiting_job_answered", scene.answers(first) == scene.answers(second) == 1, "each answered once")
        for window in windows:
            window.quit()


HANDLERS = {
    "O07": lambda run, key: play_case(run, key, surviving_agent, settings=with_a_surviving_agent),
    "O08": lambda run, key: play_case(run, key, interrupted_start, names=("brain",)),
    "O09": lambda run, key: play_case(run, key, lost_server, receivers=True),
}
```

**File `tests/fixtures/m1/m3_update.py`**

```python
"""O12: 0.124.0 and this Brain on one computer, there and back."""
from __future__ import annotations

import hashlib

from m3_computer import Computer
from m3_crashes import killed_while_starting
from m3_scene import Scene, play_case

HOOKS = frozenset(
    {
        "agent_session_start_hook.py",
        "agent_session_stop_hook.py",
        "receiver_observation_bridge.py",
        "pi_brain_extension.ts",
    }
)
WAITS_FOR_OLDER_TUIS = 75


def there_and_back(scene: Scene) -> None:
    computer, older = scene.computer, scene.run.older_brain
    computer.settle(program=older)
    window, native_id = scene.open_saved("brain", program=older)
    word = scene.model.matched_nonce_order()[0]
    hooks = installed_hooks(computer)
    assert hooks, "0.124.0 installed no hook"
    folders = computer.ownership_folders()

    waiting = computer.brain("workspace", "list")
    scene.check(
        "update_waits",
        waiting.code == WAITS_FOR_OLDER_TUIS and "brain" in waiting.err and not any(folder.exists() for folder in folders),
        f"exit {waiting.code} while the older TUI is open",
    )
    window.quit()
    computer.settle()
    updated = folders[0].is_dir() and installed_hooks(computer) != hooks
    window = computer.open("brain")
    scene.owned(window, "brain", native_id)
    later = scene.ask(window)
    scene.check(
        "update_settles", updated and word in scene.model.request_for(later), "the older conversation resumes"
    )
    window.quit()

    killed_while_starting(scene, native_id)
    scene.wait("the server to end", lambda: computer.port() is None)
    down = ("__migrate", "--from-version", version(computer), "--to-version", "0.124.0")
    refused = computer.brain(*down)
    scene.check(
        "downgrade_refused",
        refused.code != 0 and "Restart this computer" in refused.err and all(folder.is_dir() for folder in folders),
        f"exit {refused.code} with a protected conversation",
    )
    computer.restart()
    restored = computer.brain(*down)
    clean = restored.code == 0 and not any(folder.exists() for folder in folders)
    clean = clean and installed_hooks(computer) == hooks
    window = computer.open("brain", program=older)
    later = scene.ask(window)
    scene.check(
        "downgrade_restores", clean and word in scene.model.request_for(later), "0.124.0 has its hooks and conversation"
    )
    window.quit()


def version(computer: Computer) -> str:
    return computer.brain("--version").out.split()[-1]


def installed_hooks(computer: Computer) -> dict[str, str]:
    """Every hook file that Brain installed, with its digest."""
    roots = [computer.home, *(workspace.root for workspace in computer.workspaces.values())]
    return {
        str(path): hashlib.sha256(path.read_bytes()).hexdigest()
        for root in roots
        for path in root.rglob("*")
        if path.name in HOOKS and path.is_file()
    }


HANDLERS = {"O12": lambda run, key: play_case(run, key, there_and_back, names=("brain",), settled=False)}
```

- [x] **Step 7: See them pass.** The Step 5 command: 19 tests, `OK`.

- [x] **Step 8: Run O07, O08, O09 and O12** with `o_cases`, one row each. Expected: 3, 1, 3 and 1 cases pass. O12 opens the older Brain from `$evidence/brain-0.124`, updates, is refused a downgrade, and goes back.

- [x] **Step 9: Document.** Testing: the spawn gate, the outliving launcher, and that O08 and O12 stand in for a restart of the computer by renaming the record, its note and its guards to another boot's name.

- [x] **Step 10: Commit** with gate G. Version 0.128.12. Subject: `test(ownership): crash, recover, update and go back with real Brain (v0.128.12)`.

### Task 21: Documentation as built

Documentation was reconciled at 320f1f45 (0.128.14), with subsequent as-built corrections on the milestone branch. The whole gate remains pending.

help-me-pick: implement L2 (hours=2 cause=known material=familiar stakes=published verified=yes)

Each task updated the docs it touched. This one rereads them against the code, because they were written before the later tasks existed. Correct the doc when the code is right, and stop with evidence when the code contradicts the spec.

**Files:**
- Modify: `AGENTS.md`, `docs/{glossary,architecture,features,data-model,integrations,keybindings,config,testing,decisions,adding-an-agent-frontend}.md`, `docs/superpowers/plans/2026-12-16-multi-tui-roadmap.md`

- [x] **Step 1: Reread and correct.** Tick each row only after comparing it with the code.

| Document | Must be true at the end |
| --- | --- |
| Glossary | TUI ID, launch, native conversation, ownership record, its note, lost record, claim, guard, leftover agent, protected, stuck session, each with its place in the code |
| Architecture | `src/ownership/` in the module list, with each file's job. The two authorities and the diagram of the spec. The order of a start and of a quit. The guard between Brain and each agent, and who may signal what. When a record is created, and what stops when it is lost. What runs on a worker. Protocol 4. |
| Features | `brain server status` and its `--json`, `brain server release` with every result and exit code, the two receiver rows, **Clear a stuck session**, the refused switch, what `brain killall` stops, what a person sees while the record is lost or damaged |
| Data model | The four tables, the per-boot file, its note, the guard files, grant 2 with `ownership_id`, `binding-refused.json`, the two JSON objects with their values, and which schemas did not change |
| Integrations | The hook order, the compatibility table, the migration, what each frontend does when a conversation is already open, and that Brain's Codex starts no managed daemon, so the agent writes from inside the group that its guard leads. The recorded process ID is the guard's. |
| Keybindings | The palette row without a shortcut, Enter on a stopped tab |
| Config | No new setting. The record is not configuration. |
| Testing | The process tests, the O cases, the gate with three matrices, and the pinned values: epoch 5, protocol 4 |
| Decisions | G1 to G4 and H1 with their rejected options, in the words of the spec |
| Adding an agent frontend | Start and stop events must claim through the shared hooks. `accepts_session_id`. One launch is one process group, led by its guard: what leaves the group is not tracked. |
| `AGENTS.md` | A docs-contract row, and the stdout rule |

The docs-contract row, after the one for the brain HTTP server:

```markdown
| Live ownership: the record under `~/.cache/brain/ownership/`, its note under `~/.config/brain/ownership/`, the agent guard, what counts as proof that an agent stopped, what happens when the record is lost, `brain server status`, `brain server release`, or the refused switch | `docs/architecture.md` + `docs/data-model.md` + `docs/integrations.md` + `docs/features.md` + `docs/decisions.md` (pure decisions, store, guard and recovery in `src/ownership/`; claims in `src/agent/controller/ownership.rs` and the hooks; TUI side in `src/tui/app_ownership/`; commands in `src/command/server/`) |
```

In both places where `AGENTS.md` lists what may go to stdout, add `` `server status` and `server release` ``.

- [x] **Step 2: Search for claims that are no longer true.**

```sh
grep -rnE 'epoch (is )?4|protocol (is |version )?3|grant schema 1|live TUI count' docs AGENTS.md \
  | grep -v 'docs/superpowers/\|docs/code-walkthroughs/\|docs/product-manager/' || true
runtest --test workspace_docs
```

Expected: each match is history and says so, or is corrected.

- [x] **Step 3: Roadmap.** Set the M3 row to "Implemented on the milestone branch. Verification pending", and link the spec and this plan. The [full gate](#the-full-gate-once-by-the-coordinator) adds the results.

- [x] **Step 4: Commit** with gate G, without Clippy when only Markdown changed. Version 0.128.5. Subject: `docs: reconcile live ownership with the code (v0.128.5)`.

### Task 22: Focused proof and strict lint

Historical focused proof passed at clean 320f1f45 (0.128.14): 2,089 unit and 400 integration tests passed, with one helper ignored in each group, no exclusions, and strict Clippy passed. Later corrections have their own focused proof; this historical result does not establish the final gate on the current revision.

help-me-pick: implement L2 (hours=1 cause=known material=familiar stakes=high verified=yes)

This is the end of the implementation work. It proves what the milestone changed, on one clean commit, and stops there. The whole suite and the live matrices belong to the [full gate](#the-full-gate-once-by-the-coordinator), which runs once, on the merged revision.

- [x] **Step 1: Run the suites that this milestone wrote or changed, and Clippy.** The subshell stops at the first failure, and its exit status is the result. Nothing is piped, so nothing can hide it.

```sh
proof() (
  set -euo pipefail
  test -z "$(git status --porcelain)"
  runtest --lib -- ownership:: agent:: state:: server:: command::server startup_migration:: \
    pty_pane:: cli:: tui::app_ownership tui::app_brain tui::runtime tui::overlay tui::palette tasks::shortcuts
  runtest --test agent_guard --test ownership_processes --test ownership_hooks \
    --test hook_integration --test server_control --test server_lifecycle --test startup_migration \
    --test live_updates --test receiver_details_cli --test status_read_only --test m1_harness \
    --test module_structure --test agent_registry_boundary --test workspace_docs
  cargo clippy --release --all-targets -- -D warnings
)
own=$(umask 077 && mktemp -d /tmp/m3.XXXXXX)
TMPDIR="$own" proof >"$evidence/proof.txt" 2>&1; echo "focused proof: exit $?"
grep -E '^test result|^error|FAILED|panicked' "$evidence/proof.txt"
left "$own"
```

Expected: `focused proof: exit 0`, no suite with 0 passed, and nothing from `left`. `m1_harness` runs the offline tests of the live harness, `test_m3_*.py` included. A red suite is fixed in the task it belongs to, red first, and then this step runs again.

- [ ] **Step 2: Rerun only the live rows that changed since they passed.** Each O row passed in Tasks 18 to 20. Compare the commit of that run with `HEAD`. If a later commit changed what a row exercises, run that row again with `o_cases`. Do not run a matrix.

- [x] **Step 3: Hand over.** Report the revision, the versions, the result of Step 1, which rows ran on which commit, each deviation from this plan with its reason, and what stayed unverified. Do not install, push, merge or publish.

## Final review

help-me-pick: bug-hunting-and-code-review L3 (hours=3 cause=known material=familiar stakes=high verified=yes)

- [ ] Reread every architecture section this milestone touched against the code, and record each correction (`AGENTS.md`, "Reconcile the architecture docs when a milestone closes").
- [ ] Request an independent review of the whole branch, from `84c030d6eae08921dafed849c4f281f8cd7c74c9` to the commit of Task 22. Give the reviewer the spec, this plan and the reports, and these questions:
  1. Can two agents write one conversation, in any order of crash, restart, update and late event?
  2. Can Brain signal, or ask a guard to stop, anything except the agent it recorded? Is there a place that trusts a process ID and a start time?
  3. Can a claim be cleared without proof, by any command, key, migration or test hook?
  4. Between the loss of the record and the next restart, can any process, new or old, get a conversation, start a receiver job or free a claim? Can any path create a second record in one boot?
  5. Does anything probe, wait or open a database on the UI thread, or probe inside a transaction?
  6. Does any status, log or file hold what the privacy section forbids?
- [ ] Reproduce each finding, fix it red first in its own versioned commit, and rerun the focused suites it affects. The live matrices wait for the full gate.

## The full gate, once, by the Coordinator

Not a task for an implementer. The Coordinator runs it after the reviews, when the branch holds the latest `main` and its final version, so that it runs once and on the revision that is merged. Read **The milestone gate** in [testing](/docs/testing.md) first. Use a Mac that is otherwise idle and a shell of its own. `-e` and `pipefail` end that shell at the first failure, because nothing after a failure counts.

- [x] **Step 1: Set up.** Steps 1 to 5 share this shell.

```sh
set -euo pipefail
export CARGO_TERM_COLOR=never
test -z "$(git status --porcelain)"; revision=$(git rev-parse HEAD)
evidence=$(umask 077 && mktemp -d "${TMPDIR:-/tmp}/brain-m3-gate.XXXXXXXX"); echo "$evidence"
# Every case runs below this folder. Short, because it holds Unix sockets.
cases=$(umask 077 && mktemp -d /tmp/m3.XXXXXX)
# Processes whose command names a folder. Only for a folder that this run made.
left() {
  local listing
  listing=$(ps -axww -o pid=,command=)
  printf '%s\n' "$listing" | grep -F -- "$1" || true
}
```

- [x] **Step 2: Offline first, once.** Cargo's own exit status decides, not what `grep` finds.

```sh
suite=0
TMPDIR="$cases" cargo test --profile fast-test >"$evidence/suite.txt" 2>&1 || suite=$?
grep -E '^test result|^error|FAILED|panicked' "$evidence/suite.txt" || true
echo "suite: exit $suite"; test "$suite" -eq 0
cargo clippy --release --all-targets -- -D warnings
```

Expected: `suite: exit 0` and no warning. Note the totals and the ignored tests.

- [x] **Step 3: Ask which matrices are needed.** The base is the last commit whose M1 and M2 matrices passed. It is named in the roadmap or in the newest milestone record under `docs/`.

```sh
python3 -B scripts/gate_scope.py <that commit>
```

Expected: `live matrices: needed`, because launches, hooks and the server changed. If `main` moves again after this gate and only documentation or the version changed, ask again with this gate's revision as the base. `not needed` keeps the evidence.

- [x] **Step 4: Build, then run the three matrices, one after another.** M3 first: it is the shortest, about 7 minutes, and the likeliest to find something. The older Brain is built from its own commit, outside the repository.

```sh
cargo build --release --locked --bin brain --example m2_screen
cargo build --profile fast-test --locked --bin brain --features test-leases --target-dir target/test-leases
older="$evidence/older" && mkdir "$older"
git archive 84c030d6eae08921dafed849c4f281f8cd7c74c9 | tar -x -C "$older"
cargo build --release --locked --bin brain --manifest-path "$older/Cargo.toml" --target-dir "$older/target"
tools="$evidence/tools" && mkdir "$tools"
ln -s "$(command -v claude)" "$tools/claude" && ln -s "$(command -v codex)" "$tools/codex"

TMPDIR="$cases" python3 -B scripts/check_m3_ownership.py --matrix all --brain target/release/brain \
  --older-brain "$older/target/release/brain" --supported-dir "$tools" --results "$evidence/m3.jsonl"
for suite in m1_trust m2_sessions; do
  TMPDIR="$cases" python3 -B "scripts/check_$suite.py" --matrix all --brain target/release/brain \
    --lease-brain target/test-leases/fast-test/brain \
    --supported-dir "$tools" --results "$evidence/${suite%%_*}.jsonl"
done
```

Expected: 29, 56 and 88 cases pass. The runners rerun up to five failed cases themselves. Never rerun a matrix for a flaky case: work on it with `--cases`, and track each `flaked` row as a task. Stop a broken run early with Ctrl+C. A fix means a new commit, its focused suites, and then this gate again from Step 1.

- [x] **Step 5: Validate all three reports independently, and look for leftovers of this run.**

```sh
sha=$(shasum -a 256 target/release/brain | cut -d' ' -f1)
lease_sha=$(shasum -a 256 target/test-leases/fast-test/brain | cut -d' ' -f1)
python3 -B scripts/check_m3_ownership.py --validate "$evidence/m3.jsonl" --revision "$revision" --binary-sha256 "$sha"
for suite in m1 m2; do
  python3 -B scripts/check_m2_sessions.py --validate "$evidence/$suite.jsonl" --suite "$suite" \
    --revision "$revision" --binary-sha256 "$sha" --lease-binary-sha256 "$lease_sha"
done
test "$(git rev-parse HEAD)" = "$revision"; test -z "$(git status --porcelain)"
found=$(left "$cases"); printf '%s\n' "$found"; test -z "$found"
```

Expected: three `OK` lines and no process. `left` can only find what this run started, because the name of its folder is new and random. It finds guards and whatever a case ran from its own folder. An agent without its guard does not name the folder: the M3 cases look for those themselves, in the process groups they recorded, and `agents_left` is 0 in every row. If a process is listed, look at it before anything else. Never end processes by a pattern such as `brain-m1-` or `sleep`: other runs on the same Mac match it too.

- [x] **Step 6: Record the result.** In the roadmap, a section **M3 verification** like M1's and M2's: the revision, the version, and one row each for the suite with Clippy, the three matrices and the review. Say what did not run: Linux is simulated only, and no real provider was used. This is a documentation commit with the next version, subject `docs(roadmap): record the M3 verification (v0.128.6)` with that version in it. `gate_scope.py "$revision"` must then print `not needed`.

- [ ] **Step 7: Report** the revision, where the evidence is, the totals, every flake and what stayed unverified. Installing Brain is not part of this milestone's gate.

## Coverage

### The roadmap's acceptance

| Criterion | Tasks | Evidence |
| --- | --- | --- |
| Status tells workspace, TUI, role, frontend, ID, receiver owner, idle and active apart, without private data | 5, 15, 16 | O01, O02, O03, `report_tests`, `tests/server_lifecycle/status.rs` |
| One winner of competing claims. Late events cannot affect a newer owner. A new conversation updates the right tab. | 1, 2, 4, 6, 8, 11 | O04, O05, O06, `race_tests`, `tests/ownership_processes.rs`, `test_hooks.py` |
| One server after any start or recovery. TUIs reestablish ownership first. A disconnected live controller stays protected. Proven termination frees. | 3, 4, 5, 10, 12, 13, 14 | O07, O08, O09, O10, `tests/server_lifecycle/`, `tests/agent_guard.rs`, `evidence_tests` |
| Closing one TUI preserves the others. Last exit and habits as before. No competing server. | 9, 12, 13 | O11, O12 |

### The design

| Section of the spec | Tasks |
| --- | --- |
| G1, the ownership record, one file per boot, and its note | 2, 9 |
| G2, what the system can prove, the guard, the decision and recovery | 1, 3, 4, 5, 10 |
| G3, a refused switch | 8, 11 |
| G4, older TUIs during the update | 9, 12, and case O12 |
| H1, no release without proof, reboot for an unidentifiable agent | 1, 5, 14, and cases O08 and O12 |
| Claiming, start order, lock order | 4, 6, 8 |
| A start event that never arrives | 8 |
| Places that trust a dead TUI today | 10 |
| A lost record: first use, loss, new processes, old connections, old hooks | 2, 4, 5 and 7 (claims and TUIs), 8 (hooks), 9 (migration), 10 (receiver and message), 11 (refused switch), 12 (server), 14 and 15 (commands), 17 (real processes) |
| A damaged record | 2, 5, 10, 15 |
| The shared server, readiness, quitting | 12, 13 |
| Status and JSON | 15, 16 |
| Clearing a stuck conversation, palette, `brain killall` | 14 |
| Update and downgrade | 9, 12 |
| Privacy | 2, 8, 15, and case O01 |
| Limits | 21 documents them. Nothing is built for them. |

### Compatibility and reversibility

| Contract | Change | Up | Down | Task |
| --- | --- | --- | --- | --- |
| Compatibility epoch | 4 to 5 | Waits while an older TUI or server is live, and names it | Refused while anything is live | 9 |
| Control protocol | 3 to 4 | An older client can still read a snapshot. Every other request is refused. | The server is gone before a downgrade starts | 12 |
| Launch grant | 1 to 2, with the TUI, the record's path and its identity | Old agents end with their TUI, so both sides change together | The 0.124.0 hooks accept only grant 1 again | 8, 9 |
| Managed hooks | New bytes | Installed in every ready workspace, repaired on later starts | The exact 0.124.0 bytes return | 8, 9 |
| Ownership record, note and guard files | New, version 1 | Created once per boot, at first use. Never made again in that boot. | Refused while a conversation is protected or the record is lost, then deleted last | 2, 3, 9 |
| Workspace database, registry, users, tasks | None | Unchanged at 14, 5, 1, 2 | Unchanged | All |

### Not covered

- Agents that a crash of Brain 0.124.0 left before the update.
- An agent started by another agent inside a tab. It inherits that tab's launch, as today.
- A Brain that itself runs inside a sandbox that blocks `ps`. An agent with a guard is still stopped and freed. One whose guard was killed stays protected.
- A process that leaves its agent's process group, as today.
- Somebody who deletes the record and its note together. That looks like a first use in this boot, and the spec names it as a limit.
- Linux: written and unit-tested where a Mac can do it, never run on a real one here.
