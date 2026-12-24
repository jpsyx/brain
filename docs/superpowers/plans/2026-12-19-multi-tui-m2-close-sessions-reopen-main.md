# Multi-TUI M2 Close Every Session and Reopen Main Implementation Plan

> **2026-12-23 scope change:** OpenCode was dropped from testing (BR-44). Its test
> files and compatibility script are gone, M1 is 68 cases and M2 is 115; the
> OpenCode steps and the 92/151 counts below are historical.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep Brain usable at zero tabs, reopen the right Main conversation on demand, submit each request once and let an intentional receiver close cancel only its unanswered job.

**Architecture:** The registry supplies one bounded compatibility decision to doctor and every controller launch. The App projects admitted generations into a single tab order and executes pure lifecycle decisions through existing controller and store owners. A closed Main retains its exact native lock, private launch and skill grants fence late publications, and the first valid SQLite terminal transaction decides between an answer and cancellation.

**Tech Stack:** Rust 2024, clap, crossterm, ratatui, portable-pty, vt100, rusqlite, fs2, existing nix and UUID support, Python 3, Node and the installed four frontends. No new runtime dependency.

---

## Inputs and boundaries

Read [repository rules](/AGENTS.md), [glossary](/docs/glossary.md), [architecture](/docs/architecture.md), [testing](/docs/testing.md), [roadmap](/docs/superpowers/plans/2026-12-16-multi-tui-roadmap.md), [approved D34 through D42 design](/docs/superpowers/specs/2026-12-19-multi-tui-m2-close-sessions-reopen-main-design.md) and [M1 launch plan](/docs/superpowers/plans/2026-12-17-multi-tui-m1-prompt-free-trust.md). D43 requires the independent early correction gate, full public evidence and explicit receiver race handling. Obtain plan approval before implementation. Work on `feat/multi-tui-m2`. Source baseline `dfa862d4d1db8d7f20846f7cb2ad50fc8e0d947d`, Brain `0.121.30`. The committed spec digest is `ae90d1bd409224fa9c805e841c584c309b29c7919ef916d14235916081830515`. Adding one trailing LF reproduces the pre-commit approval digest `2aff6830b82d213aa0899227e5f7d41825b6191381207678edb1ea671a3a829c`. Allow a separately authorized plan-only version bump. Record any other drift before proceeding.

Keep the UUID/alias workspace singleton, actor, channel and capability checks, heartbeat, lease and habits exception, receiver intent, sync, triage, task-save guard and live-update behavior at zero tabs. No M3 ownership service, M4 concurrency, saved sets or transfer, M5 takeover, visibility switch, changed rename rights, new addresses or real provider traffic. No global trust writes or expanded supported versions. Preserve schema 14, registry 4, control protocol 2 and epoch 2. **Stop and return evidence and options for approval** if equivalent isolation requires a schema, persisted setting, response kind, compatibility/eligibility rule, epoch or server protocol change, or a cleanup tuple cannot represent the exact owner. No publication, push, merge, journal or roadmap edits. Artifact Viewer disabled.

### File and responsibility map

| Current owners | Change boundary |
| --- | --- |
| `src/agent/registry.rs`, `src/agent/preflight.rs`, `src/agent/controller/preparation.rs`, `src/tasks/doctor/` | Typed facts, command identity, launch authorization and mode-specific diagnostics. Keep provider policy inside adapters. |
| `src/startup_migration/`, `src/command/server/receiver/hooks.rs`, `scripts/`, `src/agent/controller/bundle.rs` | Verified predecessor bytes, reversible transition and launch-scoped bridge authority. |
| `src/state/manual_session/`, `src/state/database.rs`, `src/tui/state/services/manual_sessions.rs` | Scoped conditional transitions and rollback. Keep transactions free of process waits, model, history and provider IO. |
| `src/tui/state/brain.rs`, `src/tui/state/brain/`, `src/tui/state/shell.rs`, `src/tui/receiver/run.rs` | Generation and controller ownership, projection, optional selection and focus. Never copy controllers into UI rows. |
| `src/tui/app_manual_session/`, `src/tui/app_brain/`, `src/tui/app_skill_session/`, `src/tui/runtime/` | Admission, effects, FIFO requests, cleanup and shutdown. Keep one receiver consumer. |
| `src/skill_session/signal.rs`, `src/server/routes/session/`, `src/state/receiver/store/` | Serialized first signal, retirement, exact terminal winner and delivery fence. |
| `src/cli/`, `src/command/`, `src/tui/{action,app_actions,palette,event_loop,draw}/` | Shared manual-set intent, key and palette parity, full-width geometry. |
| `tests/fixtures/m1/`, `scripts/check_m1_trust.py`, new `scripts/check_m2_sessions.py` | Real process observations, frame parsing, deterministic coverage and two independent reports. |

Measured physical lines at the baseline include inline tests. `forwarder.rs` 753, controller `mod.rs` 494, `preparation.rs` 369, `brain.rs` 606, `shell.rs` 849, `services.rs` 581, manual `launch.rs` 424, skill `lifecycle.rs` 401, `handlers/overlay.rs` 494, `event_loop/run.rs` 374, manual `store.rs` 350. Split touched responsibilities into the children below before widening these files. Keep production and tests individually cohesive near 400 lines. Avoid growing `runner.py` (1,589), `receiver_recovery.py` (1,302), `test_fixture.py` (930), `manual.py` (843) or `matrix.py` (520) beyond small imports and calls. Wire each child in its parent, including test modules. Keep architecture guards meaningful, extend their source sets and mutation tests when moving a boundary.

### Execution and evidence contract

Use the coordinator's private run directory as `R`. Commands below run from repository root in the same shell. Never export a modified PATH. `base` is the existing test path with run-local tools, `positive` adds the verified selection only to positive subprocesses. Keep a baseline binary outside the repo before edits to exercise real predecessor behavior. Use new private output names for each run.

```sh
set -eu
git status --short --branch
git rev-parse HEAD
shasum -a 256 docs/superpowers/specs/2026-12-19-multi-tui-m2-close-sessions-reopen-main-design.md
cargo metadata --offline --locked --no-deps --format-version 1
tools="${R:?set R to the coordinator run directory}/test-tools"
base="$tools/node_modules/opencode-darwin-arm64/bin:$tools/python/bin:$PATH"
positive="$tools/codex/bin:$base"
py="$tools/python/bin/python3"
evidence=$(umask 077 && mktemp -d "$R/M2/verification.XXXXXXXX")
"$py" -B -c 'import os,sys; print(sys.version); assert all(hasattr(os,k) for k in ("waitid","P_PID","WEXITED","WNOWAIT"))'
test -L "$tools/codex/bin/codex"
env PATH="$base" "$py" -B -c 'import subprocess; subprocess.run(["codex","--version"],timeout=2,check=True)'
env PATH="$positive" "$py" -B -c 'import subprocess; subprocess.run(["codex","--version"],timeout=2,check=True)'
runrust() (umask 022 && env PATH="$positive" cargo "$@")
runfixture() (umask 077 && env PATH="$base" "$py" -B "$@")
runpositive() (umask 077 && env PATH="$positive" "$py" -B "$@")
runrust build --release --locked
cp target/release/brain "$evidence/brain-m1"
runrust test --release --lib agent::direct_command::
```

Expect ambient `codex-cli 0.179.0` and positive `codex-cli 0.178.0`. Require Python with those four wait APIs (3.14.8 verified on this host), OpenCode 1.19.5, Claude 2.1.345 and pi 1.10.0. Bound actual fixture queries with the probe limits below. Run negative subprocesses with `base` even if a parent tool is positive. Do not change shell profiles, installations or symlinks in test-tools. Use disposable HOME, XDG, tmp, workspace and profiles, loopback-only network denial with an outbound canary, synthetic credentials, signed synthetic ingress, local model and delivery services and restricted curl shim. Never use production accounts, raw PTY dumps or real sends. Keep 0700 evidence directories and exclusive 0600 files outside Git. Only private evidence may contain absolute executable paths. Omit prompts, replies, personal data, phone numbers, addresses, credentials, tokens and routing details from diagnostics and reports.

Each checkbox with multiple cases is a series of small cycles. Write one assertion, run the named command, record the actual behavioral RED and count, make only that branch green, rerun, refactor and repeat before the next assertion. Missing tools, compile errors and zero matched tests are setup failures. Use working baseline paths first or a compiling pure seam returning the old decision. Preserve red output by task, command, revision, failure and expected reason. No production bypasses, unsafe Rust, sleeps as synchronization, broad lint exemptions or disabled tests. Keep test-only injection on the existing fixture side. The code blocks specify critical assertions and decisions inside the named owners. New names are local additions. Move callers and existing tests in the same change. Stage disconnected pure modules under `#[cfg(test)]` only until their first consumer. Do not ship a partial CLI/command pair or change managed bytes before the reversible writer is ready.

**Commit gate G.** For every proposed commit, update affected product docs in the same change, including architecture for module moves, integrations for controller/bridge changes, features and keybindings for commands, testing for test strategy, decisions for new invariants. Rerun focused tests, independent unit spec then quality review, high-risk whole-task review and the serial gate below. Track focused counts, ignored tests and failures. No overlapping builds/tests in this worktree. Reproduce findings red, fix, re-review and reverify. Do not commit RED or create empty commits. Use the quoted subject in each task. Task 1 stays uncommitted through Task 2. Run-only gates have no commit. If a green boundary needs splitting, each separate commit gets the same gate.

Bump **both** `Cargo.toml` and `Cargo.lock` for every commit, including plans, docs, tests and fixes. Use the actual next patch for internal, compatibility and corrective changes, the next minor for additive user-facing releases. Reserve `0.122.0` for the first M2 cutover in Task 9, including the managed migration, then take a new minor for each separately shipped additive feature and patch for follow-up fixes. If the version moved, retarget the migration constant and boundary tests to the actual introducing version before committing. Never reset a version. Edit only the Brain package version in the manifest, then run the following with `subject` set and task files and docs explicitly staged.

```sh
runrust check --release -p brain
git diff -- Cargo.toml Cargo.lock
git add Cargo.toml Cargo.lock
git diff --cached --check
git diff --cached --stat
git diff --check
runrust test --release
runrust clippy --release --all-targets -- -D warnings
git commit -m "${subject:?set the task subject}"
```

Inspect both package entries, staged scope and whitespace before committing. Format touched Rust modules without unrelated churn. Keep all release checks at default concurrency. A plan is permission to implement only after the coordinator confirms approval.

For expected RED runs, place each command in a shell conditional and capture its exit status and failed assertion separately so `set -e` does not end the evidence session. An unexpected pass requires checking the reproducer before changing production code. Keep green and release runs fail-fast.

## D42 and M1-F18 correction

### Task 1: Demonstrate all three discrepancies on unchanged production code

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Tests only.** Extend `tests/m1_release_launch_wiring.rs` via new `tests/m1_release_launch_wiring/compatibility.rs`, `tests/doctor_integration.rs`, `src/agent/registry.rs` tests, `src/tui/app_brain/tests/fixtures.rs` and new `src/tui/app_brain/tests/launch_compatibility.rs`. Create `tests/fixtures/m1/d42.py` and `tests/fixtures/m1/provenance.py`. Read `tests/support/{compiled_fixture_repo,fixture_bin}.rs` and `src/agent/compiled_fixture.rs`.

- [ ] Run the unchanged release binary from the private copy. Add a `d42.py` entry with `--brain`, `--results` and `--supported-dir`. Use `create_disposable_workspace`, `run_brain_cli` for `tasks doctor` and `run_pty` for `--codex` on the **same** isolated settings. Probe the real ambient executable with `--version`, timeout 2 s, successful single line, then show doctor rejects its Codex row. Launch fresh automatically, then repeat with a genuine supported saved conversation. Stop at the first forbidden phase or bounded refusal. Capture real version, resolved path, elapsed time, hook inventory/app-server invocation, trust/profile changes, process tree, registration, turn and answer counts independently.
- [ ] Use a native recording forwarder in the private fixture for stage counts, delegating to the absolute real tool. Repeat without it using observed process images and launch evidence. Separate version and help probes from inventory and session children. Calibrate by requiring a real supported turn and a deliberate missing-executable failure. An unrelated doctor error, a missing account, a trust refusal, a timeout or a fake transport alone cannot establish this RED.

```python
assert observed_version == "codex-cli 0.179.0" and doctor_rejected_codex
assert (inventory_calls, trust_writes, session_execs, new_bindings, turns, answers) == (0, 0, 0, 0, 0, 0)
```

```sh
runfixture tests/fixtures/m1/d42.py --brain "$evidence/brain-m1" --supported-dir "$tools/codex/bin" --results "$evidence/d42-red.jsonl"
```

- [ ] Expect the second assertion to fail on unchanged code. In the release wiring fixture copy the successful Codex launch setup, change only the compiled fixture's version response to 0.179.0, keep functional inventory, and verify `controller.ensure_available().is_err()` and separately `controller.launch(&request).is_err()` with `assert!(transport.0.lock().unwrap().is_empty())`. Keep the negative parser in `src/agent/codex/inventory/tests.rs`. Use `test_app_with_agent_command`, `TransportRecording`, production ticks and a supported history seed for fresh/resumed Main, Additional, skill, email and SMS ordinary and recovery. Set the recovery command through the disposable workspace's actual frontend setting. Assert zero registration, spawn and prompt after rejection.
- [ ] Add `d42_claude_private_readiness` in the registry tests with `fake_claude_command("2.1.196 (Claude Code)")` and `assert!(claude_compatibility(&command).is_err())`. Repeat with 3.4.5, assert floor success separately and compare to private profile refusal. For OpenCode use a functioning interactive fixture without mini, then wrong version with mini. Assert doctor describes both modes, interactive and fresh prompted launch work, prompted resume fails **before** private preparation and 1.19.5 with mini succeeds. The current adapter already rejects the unsupported combination late. The missing diagnostic and late stage are the RED. Add pi help and empty-catalog controls.
- [ ] Run each separately and save baseline failures. Confirm no production diffs. Keep test changes for Task 2, no standalone red commit.

```sh
runrust test --release --test m1_release_launch_wiring d42
runrust test --release --lib d42
runrust test --release --test doctor_integration
runrust test --release --lib codex::inventory::
```

### Task 2: Make effective compatibility one registry decision

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/agent/{mod,registry,frontend,claude,codex,opencode,pi}.rs`, `src/agent/{claude,codex,opencode,pi}/probe.rs`, `src/agent/claude/launch_trust.rs`, `src/agent/controller/{mod,preparation}.rs`, `src/tasks/doctor/{mod,frontend,render,tests}.rs`, `src/command/tasks.rs`. **Create** `src/agent/registry/compatibility.rs` and `src/agent/controller/compatibility.rs`.

- [ ] Reproduce Task 1's Codex failures first. Replace `CompatibilityProbe`'s lossy version-only result with facts from the registered adapter. Require every real frontend to supply its actual configured literal command to controller preflight. Remove the successful trait default as a production way around the gate. Keep test doubles explicit in `src/agent/controller/{test_support,preparation/tests}.rs`. Keep public controller signatures and route unbounded conveniences into bounded versions.

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchMode { Interactive, PromptedResume }

fn mode(plan: &SessionPlan, prompt: Option<&str>) -> LaunchMode {
    if matches!(plan, SessionPlan::Resume(_)) && prompt.is_some_and(|p| !p.trim().is_empty()) {
        LaunchMode::PromptedResume
    } else {
        LaunchMode::Interactive
    }
}

struct Compatibility {
    version: Option<String>,
    prompted_resume: Result<(), AgentError>,
}
```

- [ ] Add `FrontendRegistration::decide(&Preflight, LaunchMode) -> Result<Compatibility, AgentError>`. Failed baseline compatibility returns an error. Interactive success carries the prompted limitation for reporting, prompted resume propagates it. Use `Preflight::for_command` with selected root, UUID, home, original budget and token. Apply in `AgentController::ensure_available_with`, before resume lookup and in `Preparation::begin` after context/static checks and before any mutable instructions, private profile, inventory, trust, bundle or launch spec. Validate the exact mode before receiver registration when a resumed prompt is selected. Do not gate selector parsing or App construction. No eager launch from zero.
- [ ] Use `verify_codex_build` for exact 0.178.0, preserve configuration, inventory and scoped hook checks. Share Claude's `verify_private_profile_build` on actual probe output before caching readiness. Keep 2.1.196 as the observation floor and move both now-incorrect registry success tests to the lower-level floor suite. Require exact 2.1.345 for readiness. Preserve malformed/noisy/absent distinctions.
- [ ] Keep `CompatibilityReport::supports_mini` through OpenCode registry conversion. Share `should_use_mini`'s exact rule with launch, use one mini flag only on characterized prompted resume, retain exact-root discovery. Keep pi 0.84.1 floor, all help flags including `--no-approve` and fresh offline catalog per attempt even on cached build success, explicit extension and skills. Keep doctor read-only, show both OpenCode modes, render through Theme. Show safe unsupported build and remedy through `src/tui/app_manual_session/launch.rs`, `src/tui/app_skill_session/lifecycle.rs` and both receiver launch failure paths. Keep receiver failure accounting.
- [ ] Run Task 1 commands and the same PTY driver with `target/release/brain` after `runrust build --release` and a fresh green output. Expect all refusal counters zero and controls still functional. Update compiled fixture responses, including custom commands in `tests/agent_access_adapter.rs`, `tests/agent_characterization.rs` and TUI fixtures, without bypassing real probes. Apply G with `fix: share effective frontend readiness between doctor and launch`.

### Task 3: Bind every operation to the checked executable and remaining time

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/agent/direct_command/prefix/forwarder.rs`, `src/agent/preflight{.rs,/cache.rs,/context.rs}`, `src/agent/command_probe/budget.rs`, `src/agent/controller/{compatibility,preparation}.rs`, `src/agent/frontend.rs`, `src/agent/{claude,codex}/launch_trust.rs`, `src/agent/{claude,codex,opencode,pi}.rs`, `src/agent/opencode/session.rs`, `src/pty_pane.rs`, `src/tui/app_brain/receiver/{launch/mod,launch/probing,recovery_launch,recovery_launch/probing}.rs`. **Create** `src/agent/direct_command/prefix/forwarder/platform.rs`, `src/agent/preflight/binding.rs` and `src/agent/controller/preparation/binding_tests.rs`.

- [ ] RED `runrust test --release --lib binding_tests`. Warm one command, change only its symlink, PATH, supported shell forwarder, Node runtime, package metadata or platform vendor executable. Swap at availability/history, history/prepare, before trust, before receiver registration and after preparing before spawn. Test same-size replacement, changed permission and a sibling alias. Fail where an old cache result or re-resolution lets a replacement reach a sentinel.
- [ ] Carry a private `CheckedCommand` owning the resolved literal, source selector, effective path environment, canonical workspace/home, UUID, mode/facts and execution identities. Extend `ResolvedCommand` and `CapabilityKey` to cover all relevant lookups, link metadata, existing content identities, forwarding order, allowed assignments, Node runtime, package entry and actual native target. For Codex follow the characterized platform package/vendor selection including fallback and verify wrapper and native build agreement. Refuse ambiguous targets. Keep native tools and permitted literal flags working. No shell evaluation of user input or arbitrary package execution to discover a target.
- [ ] Carry one attempt snapshot through controller availability, discovery, preparation and `PreparedLaunch`. Render from the verified normalized absolute argv and bound environment in each adapter, including actual PATH used by `PtyPane::start_shell_command`. Recheck equivalence before each use, before registration, at `Preparation::spawn` beside `VerifiedInputs::recheck` and immediately after spawn. Rehash slow inputs on the worker, retain opened evidence and compare current path/link and file identities at the fast barrier. On mismatch invalidate cache, refuse before the next effect, roll back exact provisional work and stop any child that already exists. Do not accept a newly resolved target in the same attempt.

```rust
assert!(controller.spawn_prepared(prepared).is_err());
assert!(transport.0.lock().unwrap().is_empty());
```

- [ ] RED cancel a cache leader, waiter and slow probe with a second healthy attempt. Keep one monotonic `Budget` from admission through all checks, clipped to remaining authority, one `CancelToken` through workers and spawn. Retain 30 s total, 2 s version/help, 5 s auth, inventory, catalog, history and general inspection, 15 s OpenCode config, 32 KiB small and 1 MiB large streams, 96 KiB shell limit, descendant termination, 90 s readiness and stricter receiver deadlines. Cache only positive immutable build facts. Recheck current mutable policy and catalog, never poison later attempts.
- [ ] Green `runrust test --release --lib preflight::`, `runrust test --release --lib command_probe::`, `runrust test --release --lib agent::controller::`, `runrust test --release --test m1_release_launch_wiring` and the new binding tests. G with `fix: bind discovery trust and spawn to one verified command`.

### Task 4: Close the independent D42 review gate before any M2 lifecycle work

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Gate only.** Use Task 1's driver, `tests/fixtures/m1/{launcher,provenance}.py`, `tests/doctor_integration.rs` and the two launch commits. No status edits.

- [ ] In a disposable directory use a stable configured `codex` symlink, initially pointing to the functional ambient build. After bounded refusal replace it atomically with a link to the verified supported tool, request Main again via the existing Message brain action in the **same TUI**, then submit one fresh nonce. Verify actual new exec and one model turn. Reverse after warming success on another opening. Repeat cold/warm, fresh/saved, default/custom. For unsupported resume ensure no modified mapping. Preserve the 22/22 historical Codex labels in each old M1 report as observations only.
- [ ] Capture the first forbidden stage on RED and zero forbidden effects on green, measured time, safe supported-build remedy and per-exec provenance. Repeat ordinary and recovery controls for both channels, including exhausted ordinary failure notice. Test all four supported adapters. Use existing startup here. The actual empty-panel presentation, new retry picker and full P15 controls run again after cutover.

```sh
runrust build --release --locked
runrust test --release --lib d42
runrust test --release --test doctor_integration
runrust test --release --test m1_release_launch_wiring
runrust test --release --test agent_registry_boundary
runfixture tests/fixtures/m1/d42.py --brain target/release/brain --supported-dir "$tools/codex/bin" --results "$evidence/d42-verified.jsonl"
runrust test --release
runrust clippy --release --all-targets -- -D warnings
```

- [ ] Require an independent reviewer other than implementers to compare the correction range with D11/D42, unchanged-source RED evidence, executable binding, timing and green reports. Record head, reviewer, commands, results and disposition privately. Block Task 5 until all findings have a reproducer, fix, fresh focused and release verification and independent sign-off. No M2 UI work may mask this defect.

## Ownership, compatibility and lifecycle foundations

### Task 5: Freeze predecessor assets and prove mixed-client safety first

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Create** `src/startup_migration/assets/m2/` with the five exact M1 files below, `tests/startup_migration/session_clients.rs`. **Read** `src/startup_migration/{compat,invocation,live/mod,live/scan,runner/mod,runner/settle,prompt_free,prompt_free/transition}.rs`, `src/main.rs`, `src/tui/runtime/builder.rs`, `src/server/{request,router}.rs`, `tests/live_updates/{main,upgrade,downgrade}.rs` and `install.sh`.

- [ ] RED a fixture comparison of the M1 private layout with the pre-M1 bytes under `assets/m1`. Preserve that older set. Generate the separate predecessor input once from the pinned tree, byte-compare each file and pin the hashes in the test. Include the observation bridge, OpenCode plugin and pi extension even if unchanged.

```sh
mkdir -p src/startup_migration/assets/m2
for file in agent_session_start_hook.py agent_session_stop_hook.py receiver_observation_bridge.py opencode_brain_plugin.js pi_brain_extension.ts
do
  git show "dfa862d4d1db8d7f20846f7cb2ad50fc8e0d947d:scripts/$file" > "src/startup_migration/assets/m2/$file"
  cmp "scripts/$file" "src/startup_migration/assets/m2/$file"
done
shasum -a 256 src/startup_migration/assets/m2/*
```

- [ ] Run two real isolated processes using the saved M1 binary, kernel-held `LiveGuard` records and `invocation::Guard`. Hold an ordinary shared startup, then the live TUI handoff, shared server alone, stale/unknown live record and active habits exception. Demonstrate that `instance_compatible_with(2, 2)` alone permits coexistence and a baseline live route can create a signal with no registered slot. Test the reverse order too, including an independently launched old binary after transition. Capture access to installed hooks, lease and skill route, no test-only fake epoch.
- [ ] Prove a safe barrier using the existing startup lock, executable replacement check, live-record versions and transition recognition. For a writer, drop the shared startup guard only to acquire exclusive, then re-read stamp, roots, executable and live records under exclusive before any writes. Preserve the shared-to-live handoff and recheck on reacquisition. Wait out ordinary commands, handle only proven idle servers through existing policy. Refuse unsafe transition with “Close affected Brain TUIs and the old shared server, then retry.” Never stop an active server. A version stamp check alone cannot fence an independently started predecessor.
- [ ] Verify no already-read M1 bridge, old writer or old server can overlap new authority, including during interruption and restart. If existing guards cannot prove this, **stop here** with the reproducing interleaving and alternatives for the coordinator. Do not invent a new version admission rule, rely on optimistic epoch parity, or silently bump the epoch. Run `runrust test --release --test startup_migration session_clients` and `runrust test --release --test live_updates`. G for green characterization and frozen inputs only, `test: pin M1 managed assets and mixed-client boundaries`.

### Task 6: Separate ordered admissions from controller storage

help-me-pick: implement L3 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Create** `src/tui/state/brain/{admission,projection}.rs`, `src/tui/state/shell/selection.rs` and `src/tui/state/brain/projection/tests.rs`. **Modify** `src/tui/model.rs`, `src/tui/state/{mod,brain,shell}.rs`, `src/tui/state/brain/{sessions,exhausted_tab_ids}.rs` and `src/tui/state/brain/sessions/{manual,skill,receiver,tests}.rs`.

- [ ] RED `runrust test --release --lib projection::` with the existing Main-prepending behavior for empty and receiver-only snapshots. Use `BrainTab::{Main,Session(SessionTabId)}` for identity within a generation. Introduce `Handle` below and one checked lifetime counter per App. Keep `SessionTabId(u32)` for non-Main positions, reserve it at admission with checked increment, and attach into that exact reservation. Generation is also the admission order for non-Main rows. Never reuse either counter on rollback or rotation.
- [ ] Model absent, Starting, live, Closing and detached cleanup. Project handles from owned admissions, never infer visibility from `main_manual_session_id`, a saved record, waiting request, queued receiver, lock, retry or detached cleanup. Keep controller ownership in `BrainPanelState.main`, `SessionTabs` or its exact in-flight/cleanup owner. Preserve existing controller metadata access behind methods. Allocate before dispatch and commit counter updates together. Test exhaustion at both maxima, duplicate target and reversed completion.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Handle { tab: BrainTab, generation: u64 }

fn repair(old: &[Handle], new: &[Handle], selected: Option<Handle>) -> Option<Handle> {
    if let Some(h) = selected {
        if new.contains(&h) { return Some(h); }
        if let Some(i) = old.iter().position(|x| *x == h) {
            return old[i + 1..].iter().chain(old[..i].iter().rev())
                .find(|x| new.contains(x)).copied().or_else(|| new.first().copied());
        }
    }
    new.first().copied()
}
```

- [ ] Assert `repair(&[a,b,c], &[main,a,c], Some(b)) == Some(c)`, then only-left, only-inserts, insertion ahead of selection, same Main with a new generation, and empty. Keep Main first **only when admitted**. Capture a whole old order for bulk operations. Store `Option<Handle>` selection, return optional index/title/controller and keep view focus when no selection. Introduce the pure reducer under tests until the actual projection switch in Task 10. G with `refactor: model ordered session admissions and optional selection`.

### Task 7: Fence drained results and observe exact child outcomes

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/agent/controller/{mod,pending,readiness}.rs`, `src/pty_pane.rs`, `src/tui/state/brain{.rs,/pending.rs}`, `src/tui/app_manual_session/{pending,launch}.rs`, `src/tui/app_brain/launch/arrival.rs` and `src/tui/runtime/tick.rs`. **Create** `src/tui/state/brain/pending/retired.rs`, `src/tui/app_brain/tests/manual_session/launch_races.rs` and `src/agent/controller/exit.rs`.

- [ ] RED `runrust test --release --lib launch_races`. Use `use_real_async_workers_for_test`, bounded channels, a recording transport and an injected clock. Collect two ready outcomes, close one between `poll_ready` and dispatch, reopen the same logical target, then apply old success, failure and sync-busy separately. Baseline dispatch ignores `settled.generation`. Also keep a sibling alive while the target exits. Baseline uses a nonempty ID list for Additional and Skill liveness.
- [ ] Replace `saturating_add` and silent supersession in `PendingLaunchTable::schedule` with the checked admission from Task 6. Keep active authorization outside the worker map after drain. Key readiness by handle, keep one original token through all phases. Match exact target, generation, workspace and authority before **each** effect and just after spawn. Coalesce duplicate Main intent. A stale result only disposes its bundle, capabilities and provisional effects. Never clear a newer alert, attach, retry or select.

```rust
let remaining = next_generation.checked_add(1).ok_or("launch generation exhausted")?;
assert_ne!(remaining, next_generation);
assert_eq!(old_handle.tab, reopened.tab);
assert_ne!(old_handle.generation, reopened.generation);
assert_eq!(old_transport.launch_specs().len(), 0);
```

- [ ] Preserve canceled join handles until finished. Fix `PendingLaunch::reap_finished_worker` taking an unfinished join handle. Drain bounded retired work without blocking ticks. Apply backpressure if cleanup is full. Hold exact resources if timeout or shutdown fails. Allow blanket cancellation only at teardown. Test close before scheduling, during probe/history, after preparation, after claim, before/after spawn, before attachment and alongside readiness. For each order assert zero late sends, zero unrelated cancellations and one shutdown for each actual child.
- [ ] Expose `AgentTransport` and controller observation `Running | Exited { success: bool } | Unknown` using the existing waiter status under its mutex. Preserve errors and distinguish absent child from confirmed exit. Keep exact five-second observed-live guard and 90-second initialization bound independent. Test clean early Main exit, failed early resume, dead child first seen late, readiness and exit in one tick, inability to observe and real PTY shutdown. Only independently proven refusal with no submission allows fresh fallback. Do not infer refusal from exit alone. Retain one disposition per handle.
- [ ] Green `runrust test --release --lib pending::`, `runrust test --release --lib readiness::`, `runrust test --release --lib launch_races` and `runrust test --release --lib arrival::`. Wire checked identities into pending owners now, keep visible changes for cutover. G with `fix: fence launch results and retain exact worker and exit evidence`.

### Task 8: Make Main reuse and manual mutations conditional

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/state/manual_session/{mod,store,store/sql,tests}.rs`, `src/state/database.rs`, `src/tui/state/services/manual_sessions.rs`. **Create** `src/state/manual_session/store/{ownership,provisional}.rs` and `src/state/manual_session/tests/{reservation,rollback}.rs`.

- [ ] RED `runrust test --release --lib state::manual_session::`. Open two connections with `Db::open_path_with_legacy_identity`, use `interactive_scope()` and `ManualSessionRecord::main`. Register a locked Main, assert ordinary `claim` still rejects even this PID. Try a guarded reopen against the same row, then substitute workspace, alias of same UUID, actor, channel, frontend, role, manual ID, instance, PID, native ID and generation one by one. Verify all mismatches preserve both rows. Alias of the same UUID succeeds under the same authority.
- [ ] Add a transient `Reservation` holding the exact scoped record, PID and retired generation. Construct only from confirmed stopped and revoked Main. Verify generation in the App and use `immediate_transaction` with `load_mapping` and an exact native join for `reuse_reserved_main`. Read, validate and retain the same lock without any release or restamp. Require one row. This query uses parameters in order UUID, actor, kind, manual ID, native ID and PID.

```sql
SELECT 1 FROM manual_sessions m JOIN brain_sessions b
  ON b.workspace_id=m.workspace_id AND b.actor_id=m.actor_id AND b.channel=m.channel
 AND b.agent_kind=m.agent_kind AND b.agent_session_id=m.agent_session_id
 AND b.brain_instance_id=m.manual_session_id
WHERE m.workspace_id=?1 AND m.actor_id=?2 AND m.channel='interactive'
  AND m.agent_kind=?3 AND m.manual_session_id=?4 AND m.role='main'
  AND m.agent_session_id=?5 AND b.locked_pid=?6 AND ?6>0
```

- [ ] Keep ordinary claim null-lock-only. Atomically verify and claim a saved free mapping or claim and attach an eligible unmapped recency candidate. Recheck exclusion of every mapping and live claim in the transaction. Handle first fresh Main and Additional-only first record via `insert_brain_session` and `insert_mapping`. Enforce expected mapping, lock and scoped role on replacement, individual deletion and release. Remove a dormant pending Additional restore by exact free-row proof without claiming it. Compact later positions in the same transaction and preserve rename uniqueness.
- [ ] Record a generation-local undo receipt with old mapping, lock, source and replacement/claim identity. For fresh replacement keep the prior reserved identity protected until authoritative binding. Stage only the precise new provisional row and defer final mapping swap and superseded unlock to the serialized binding decision in Task 9. Never expose a free old reservation during a failed replacement. On failure compare current mapping, PID, source, rotation and grant before undo. Restore prior state only if still provisional, remove only an owned fresh placeholder, release only newly claimed locks. Resolve uncertain commit by exact read-back before retry. Preserve a later accepted rotation.
- [ ] Test missing history versus inaccessible history, claim races and a second writer trying each step, skipped-record byte/metadata equality, failed replacement before and after binding, missing/foreign lock, compaction and repeated operations. Keep `MainCannotClose` for destructive mapping removal. Green the state tests and `runrust test --release --lib manual_session::restoration`. G with `fix: guard manual binding reuse rollback and release by exact ownership`.

### Task 9: Activate a reversible launch grant and bridge transition together

help-me-pick: implement L3 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Modify** `scripts/{agent_session_start_hook.py,agent_session_stop_hook.py,opencode_brain_plugin.js,pi_brain_extension.ts}`, `src/agent/{hooks,frontend,registry/contract,controller/bundle,controller/preparation,controller/mod}.rs`, `src/session/mod.rs`, `src/command/server/receiver/hooks.rs`, `src/tui/app_manual_session/launch.rs`, `src/startup_migration/{mod,prompt_free,prompt_free/transition,lifecycle,receiver_lifecycle_observation,runner/mod,invocation}.rs` and `install.sh`. **Create** `src/agent/controller/bundle/grant.rs`, `src/startup_migration/session_grant.rs`, `tests/startup_migration/session_grant.rs` and `tests/hook_integration/grant.rs`. Extend `tests/{hook_integration,stop_hook_actor,opencode_plugin,pi_extension,startup_migration,install_script}.rs`.

- [ ] First unit, RED actual bridge processes. Pause a copied private start/stop process immediately before `BEGIN IMMEDIATE` with a competing writer, and inside publication with a fixture-side Python wrapper around SQLite/rename. Exercise both orders against retirement, reopen same PID, manual and native IDs, then release the old process. Assert unchanged mapping, lock, completion status, ready marker, response bytes and new turn. Include unlocked exact start, omitted PID, fork, stale rotation, already-read script, failed bundle deletion and file rollback. No production pause flags.
- [ ] Bind a unique revocable grant using `LaunchBundle::launch_nonce()`, generation, role, scope, PID, instance, expected native lineage and response identity. Create a private exclusive 0600 grant inside the verified bundle under the same immediate DB boundary as pre-spawn authorization. Bind it to the held owner lease and exact lock. Never accept an ambient grant path. Derive from verified lifecycle directory and authenticated metadata. Strip conflicting reserved environment and pass only controller-owned values. Use a private lease/slot for untracked skills, preserving no durable interactive registration. Keep receiver job token, live source, observation and registration checks. Exercise both delegated JS/TS bridge paths and native Python paths.
- [ ] In both hooks open and verify the live grant **inside** the write transaction, rejecting missing, mismatched, symlinked, retired or orphan authority. Validate the exact current lock and mapping or provisional receipt. Require an authorized root start before readiness. Update only that lineage, never free all rows by instance alone. Commit the accepted native binding, rotation and previous release together. Match Stop against the current accepted native and response. Stage text privately, publish with existing backup, rename, sync and guarded rollback while serialized. Keep any subsequent receiver observation and ready publication under matching authority too. For a skill guard readiness without fabricating a native mapping.

```python
conn.execute("BEGIN IMMEDIATE")
if not grant_is_current(conn, launch, session_id):
    conn.rollback()
    return
```

- [ ] Implement `grant_is_current` in each installed standalone bridge using the checks above. Serialize retirement under the same writer lock, revoke by atomic removal from the live namespace, wait out the prior winner, reconcile the accepted mapping and response, then permit cleanup. Keep a private binding receipt for the actual start when a native ID equals its placeholder. Never infer binding merely from the generated ID. Revoke before dropping the bundle or reusing authority. Fail closed and retain the exact cleanup on revocation failure. Crash tests cover filesystem success with DB rollback, stale grants and PID reuse.
- [ ] Second unit, RED `runrust test --release --test startup_migration session_grant` on reviewed M1 bytes. Make `prompt_free::transition` recognize exact pre-M1, M1 and target bytes at the corresponding boundaries. Add `session_grant::up(home: &Path) -> anyhow::Result<()>` and `down` with the same signature. Register entry 21 after `PROMPT_FREE_VERSION` at `Version::new(0, 122, 0)`, epoch 2. Resolve target layout before earlier reconciliation writes. Prevent lifecycle, observation, setup, join, refresh, installer and M1 steps from overwriting unknown files or oscillating M2 back to M1 on each invocation.
- [ ] Validate **all** selected roots before the first write, including JSON commands, path containment, ownership, permissions, symlink/hardlink and ambiguity checks. Respect awaiting-first-contact policy. Refuse unsafe downgrade for unavailable affected roots. Atomically replace recognized assets only, synchronize files and directories, preserve unrelated settings, access and trust. Reconcile missing or stale managed assets even on later patch upgrades. Reverse to exact M1 bytes and private commands before binary replacement, then run the older reverse chain if crossing M1. Retain up/down installer coordinator selection, backup, failure rollback and side-effect-free help/version.
- [ ] Test legacy → M1 → M2 and reverse, up/up/down/down, interruption at every write, stale/missing, unknown edit in last root, foreign assets, failed installer, rollback, simultaneous older clients from Task 5, lease turnover and server-only replay. Re-read all managed files and verify effective commands on success. Do not activate any new bridge bytes without the corresponding grant producer, consumers and migration. Keep the two units in one green cutover commit.
- [ ] Run the following serially. G with `feat: fence launch publications with reversible managed grants` at the migration version.

```sh
runrust test --release --test hook_integration
runrust test --release --test stop_hook_actor
runrust test --release --test opencode_plugin
runrust test --release --test pi_extension
runrust test --release --test receiver_observation_bridge
runrust test --release --test startup_migration
runrust test --release --test live_updates
runrust test --release --test install_script
runrust test --release --test m1_release_launch_wiring
```

## App behavior

### Task 10: Project real tabs and switch the shell to optional selection

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/tui/{model,app_brain_tab,state/brain,state/shell,app_manual_session/pending,app_skill_session/lifecycle,handlers/input,draw/mod,draw/brain_panel,event_loop/run}.rs`, `src/tui/state/brain/{pending,sessions}.rs`, the three session holders in `src/tui/state/brain/sessions/`, `src/tui/app_brain/tests/manual_session.rs` and `src/tui/tests/keymap_sections/{brain_tab_selection,brain_tab_cycles_and_links}.rs`. **Create** `src/tui/app_manual_session/{admit,attach}.rs` and `src/tui/state/brain/selection_tests.rs`.

- [ ] Replace the initial assertion in `main_has_no_close_path_and_stays_visible_without_a_controller`. RED `runrust test --release --lib manual_session::`. Keep the actual close assertion for the shared Close cutover. Check empty rendering, no default title or active index, and sole Additional, skill or receiver at slot one.

```rust
let temporary = tempfile::tempdir().unwrap();
let cli = Cli::parse_from(["tasks"]);
let app = test_app(&temporary, &cli, AgentKind::Claude);
assert!(!app.brain.any_panel_visible());
assert!(app.active_brain_controller().is_none());
assert!(app.active_brain_tab_title().is_none());
```

- [ ] Switch `any_panel_visible`, `tab_titles`, `effective_brain_tab`, `active_brain_tab_index`, `active_brain_controller(_mut)` and shell cycling, slot selection and picker sources to Task 6's one projection. Use `Option<BrainTab>` and `Option<usize>` at App boundaries. No synthesized Main branch on `None`. Sort by Main first then admission generation. Allocate before launching, retain restore order through reversed worker finishes. Attach a controller to the reserved ID once. Existing non-Main test installations go through admission too. Remove stale assumptions from every match and fixture in the same change.
- [ ] Show `Starting…` with kind/title while preparing. Preserve focus on automatic restore, select and focus user requests immediately, and keep valid selection and view focus on background insertion. Save previous selection and focus plus a checked navigation revision. User navigation, focus change or modal entry supersedes deferred focus. On failed explicit launch restore the still-valid previous target if unsuperseded, else use `repair`. Clear focus, hit rect and cursor on final removal even under a modal. One transition per removal, including cleanup detach.
- [ ] Handle premature input with “Session is starting”. No sends before live transport. Do not deadlock Codex's first input on its own ready event. Block Closing input. Test holding probe, attached-but-not-ready, late success after another selection, removal under overlays, concurrent inserts and no-target actions. Green `runrust test --release --lib selection_tests` and `runrust test --release --test tui_state_aggregates_architecture`. G with `feat: derive panel visibility and selection from admitted sessions`.

### Task 11: Preserve geometry, scroll and input across first and last tabs

help-me-pick: implement L3 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/tui/draw/{mod,brain_panel,tasks_panel,error,layout}.rs`, `src/tui/{handlers/input,app_brain/launch,app_state/view,state/tasks,state/shell,keymap,event_loop/run,runtime/mod,search_view,tree_view,logs_view,app_actions/global}.rs`. **Create** `src/tui/draw/geometry.rs` and `src/tui/app_brain/tests/panel_geometry.rs`.

- [ ] RED `runrust test --release --lib panel_geometry` with ratatui `TestBackend`, recording PTY resizes and real application events. Cover Tasks including Habits and filtered subviews, Search list and expanded tree, Logs with source and search. Cross left/right, zero/one/many, active and background removals, modal/error, pending saves, resize 120×32 → 1×1 → 0×0 geometry → 100×30. Check actual occupied cells, cursor, mouse target and recorded child sizes.

```rust
assert_eq!(app.shell.brain_rect(), None);
assert_eq!(app.shell.focus(), Panel::Tasks);
assert_eq!(app.tasks.selected_identity(), selected_before);
assert_eq!(app.shell.selected_search_path(), path_before);
```

- [ ] Compute global error, pending-save and update bands once, then full content or 50/50 on saved side. Derive geometry on transitions, resize and before hit-testing and drawing. Handle `Event::Resize` explicitly. Suppress zero-size PTY calls, measure actual inner area on visible selection and remeasure hidden children when selected. Clear old regions, selection highlight and PTY cursor when absent. Keep global persistent errors visible above every view. Side toggle works when empty and `save_panel_side` failure reports the unsaved preference.
- [ ] Replace Tasks-only branches in `handle_mouse` and `scroll_focused_half_page` with shared main-view routing. Wheel goes to the hovered live pane, PageUp/PageDown and Alt+U/D to focused view or transport. Respect overlays. Route Search list/tree separately, use `ShellState::scroll_logs` for Logs. Never drive Tasks behind them. Preserve query, expansion, selected path, source, search, offsets and task ID across refresh. In `replace_rows` reconcile stable ID and prior viewport after filtering, clamp only when required. Test deleted selection and a reload with reordered rows.
- [ ] Green new buffer tests and `runrust test --release --lib tui::state::`. G with `fix: preserve main view geometry and scroll without a permanent panel`.

### Task 12: Close Main into a reservation and reopen through one owner

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/tui/app_brain/{lifecycle,launch,launch/session,launch/arrival}.rs`, `src/tui/app_manual_session/{launch,lifecycle,pending,restore,attach}.rs`, `src/tui/state/brain.rs`, `src/tui/runtime/{mod,shutdown,tick}.rs`, `src/tui/app_brain/tests/manual_session/{recurring,restoration,failure_feedback}.rs`. **Create** `src/tui/app_manual_session/{history,retire}.rs` and `src/tui/app_brain/tests/manual_session/reopen.rs`.

- [ ] RED `runrust test --release --lib manual_session::`. Replace `main_exit_relaunches_in_place_without_moving_a_selected_additional_tab` and dead-placeholder expectations. Use `test_clock`, record a real accepted binding, rotate, advance six seconds **while alive**, then set dead. Assert one stop, no next launch across ticks, surviving selection unchanged and exact latest lock held. Repeat explicit retirement, early clean exit and close before binding.

```rust
assert_eq!(recording.shutdowns(), 1);
assert!(app.brain.main_controller().is_none());
assert_eq!(app.services.locked_session_for_instance(app.brain.instance(),
    &interactive_scope(&app)), Some(rotated_native.clone()));
assert_eq!(recording.launch_specs().len(), 1);
```

- [ ] Replace broad `stop_main_controller` and relaunch in `close_exited_brain_panel` with target-specific retirement. Model first adoption, saved, closed unbound and reserved as distinct history states. On close block sends and new focus, invalidate exactly that generation, cancel its worker/tracker, serialize revocation and capture the winning rotation, stop/reap, clear response, input, turn and arrival state, retire once. Retain `locked_pid` and mapping for a bound Main. If still stopping show “Main is still closing. Retry when it finishes.” Keep the exact resource retryable on failed shutdown, store or revocation.
- [ ] Route startup, `open_or_focus_brain`, retry and restore through ensure-Main. For first adoption only, list unlocked, compatible, unmapped interactive candidates in recency order under exact scope. Skip refused, active, Additional, skill and receiver IDs. Recheck at claim. Suppression does no lookup. A canceled first opening with no accepted binding rolls back only its provisional state, retains any prior saved/reserved identity, else records closed-unbound for this TUI. Its next explicit open starts fresh with explanation and no recency scan.
- [ ] Validate exact saved native history through the controller. Make missing/refused distinct from inaccessible, malformed, conflicted or uncertain evidence in `src/agent/{frontend,controller/mod,claude,codex,opencode,pi}.rs` and adapter history readers. Preserve exact-root/session checks. Reuse only the retired reservation via Task 8. For definite missing history keep the manual ID, say “Main’s saved conversation could not be reopened. Starting a new conversation.” Preserve that explanation through focus. No alternate candidate. A definitive post-spawn refusal permits one guarded explained fresh attempt only with positive proof of no submission. Ambiguous exit, second failure or unknown delivery stays closed for explicit retry.
- [ ] Separate failure from explicit Additional removal. Preserve a failed saved restore without a dead tab. Individual close of an established Additional, normal established exit and close during saved restore remove exactly that mapping and compact positions. A new pending Additional without a row has nothing to delete. Bulk and teardown preserve existing records and release only exact stopped Additional owners. Reconcile a competing hook rotation before release.
- [ ] Replace `release_manual_session_locks`'s scan over every saved row with confirmed owned releases including reserved closed Main. Propagate unresolved shutdown failure through `TuiRuntime::shutdown`, avoid restart on incomplete settlement, preserve terminal restoration, singleton lifetime and receiver shutdown sequencing. Never convert shutdown into Close. Test lock conflicts, rollback, quit/restart while preparing or closing and pending-save guard. Green `runrust test --release --lib manual_session::` and `runrust test --release --lib runtime::`. G with `feat: reserve closed Main and reopen its exact conversation`.

### Task 13: Submit each Main request at one boundary

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/tui/app_actions/{task_commands,commands,global,targets}.rs`, `src/tui/handlers/{input,overlay}.rs`, `src/tui/app_brain/{launch,launch/session}.rs`, `src/tui/app_manual_session/{admit,attach,pending,retire}.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/tui/runtime/tick.rs`, `src/agent/{controller/mod,input}.rs`, `src/pty_pane.rs`. **Create** `src/tui/state/brain/requests.rs` and `src/tui/app_brain/tests/manual_session/requests.rs`.

- [ ] RED `runrust test --release --lib manual_session::requests` on a blocked Main preparation. Confirm Message brain about a selected task and via picker, Add, Start, Defer, Reassign, generated agenda and pre-launch unavailable-route inline skill fallback individually. Change selection before completion. Assert captured immutable target/text and distinct sequence IDs, even for equal text. Blank, canceled, missing target awaiting picker and focus-only requests submit nothing.
- [ ] Give Main a checked request counter and generation-local FIFO. Use `LaunchRequest::initial_prompt` only for a payload that initiated a closed launch. Keep focus-only opening promptless. Repeated focus while pending or live coalesces. A later payload always uses `queue_after_active_turn` on the same usable Main, never a skill, receiver or Additional. Test OpenCode mini on cold prompted resume and full interactive on focus-only. Use `ControllerEvent::QueueAfterActiveTurn` and inspect launch specs and actual writes.

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
enum Submission { Queued, HandedOff, DefinitelyUnsent, Uncertain }
fn use_initial(opening: bool, payload: Option<&str>) -> bool {
    opening && payload.is_some_and(|text| !text.trim().is_empty())
}
assert!(!use_initial(false, Some("follow-up")));
assert!(!use_initial(true, Some("  ")));
```

- [ ] Remove a payload from the sendable queue **before** crossing spawn or transport. Distinguish proven pre-spawn failure, partial multi-write, enqueue, observed execution and ambiguous delivery. Track each disposition without retaining replayable content. Drain in arrival order when adapter and active-turn evidence permit, including a first Codex submission before its marker. No blind delays. Match generation and active native identity before marking turn and clearing stale completion. Protect a fast new Stop from deletion by prior-turn cleanup. Test two turns with the same response ID and a stale file.
- [ ] Close, failure, teardown and uncertainty discard unsent work and report count. Say “Delivery uncertain. Check the conversation before sending again.” on possible handoff. No prompt in logs, persisted outbox or retry record. Retry, reopen and re-exec never replay. Test enqueue refusal, partial send, readiness loss, old worker completion and explicit fresh resubmission for all four adapters. Green new tests and `runrust test --release --lib agent::controller::`. G with `fix: serialize Main requests without replaying uncertain sends`.

### Task 14: Serialize live skill completion and retirement

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/server/{request,router,routes/session/mod}.rs`, `src/skill_session/{signal,prompt}.rs`, `src/tui/{app_skill_session/lifecycle,state/brain/pending_skills,app_manual_session/pending,runtime/builder}.rs` and `src/tui/app_brain/tests/skill_session.rs`. **Create** `src/skill_session/signal/{slot,slot_tests}.rs`, `src/tui/app_skill_session/{intent,retire}.rs` and `src/tui/app_brain/tests/skill_session/retirement.rs`.

- [ ] RED `runrust test --release --lib skill_session::` and `runrust test --release --lib server::routes::session::`. With a temporary workspace send safe unknown token, publish a valid signal requiring a missing path, replay with empty requirements and resend after clear. Today `record_done` creates the directory and overwrites freely. Exercise competing processes holding the slot across publication and retirement.

```rust
let required = vec![missing_path.clone()];
record_done(&workspace, "run-a", &required).unwrap();
record_done(&workspace, "run-a", &[]).unwrap();
assert_eq!(read_signal(&workspace, "run-a").unwrap().require, required);
clear(&workspace, "run-a");
record_done(&workspace, "run-a", &[]).unwrap();
assert!(!done_path(&workspace, "run-a").unwrap().exists());
```

- [ ] Add TUI-only exclusive slot registration before any child can POST. Bind workspace UUID, run token, generation and live lease capability. Forward the already authorized capability from `Route::SkillSessionDone` without changing URL/body or relaxing ingress checks. Keep private files under UUID cache. Open existing regular slot without following links or creating anything on POST. Lock via fs2, revalidate path/inode, owner and capability under lock. Publish the **first** valid signal with an exclusive temporary file and atomic no-replace operation. Never overwrite even malformed existing evidence. Retire under that same lock by invalidating the slot before unlinking the signal. A waiter with a stale open descriptor must fail revalidation.
- [ ] Retain malformed/missing/unsafe input 400, safe stale/unknown/duplicate harmless 200 without writes, genuine storage error redacted 500. Preserve optional run-provided `require` and empty default. Wait for every path on matching completion, bypass on manual close. Forget both signal diagnostics and unmet-require bookkeeping. Clean abandoned state on singleton-owned startup. Test wrong workspace/capability, concurrent duplicate, pre-opened descriptor, restart, explicit close, natural exit and failed launch. Reapply Task 5's old-route gate.
- [ ] Deduplicate by `SkillSessionKey` across waiting, preparing and live. Give each waiting intent a checked ID but no tab. On sync busy after admission revoke token and retire exactly that attempt before requeuing a still-current request. Cancel waiting by captured ID. Revalidate sync and intent before retry. Explicit retry creates a fresh token and generation. Never fall back inline after a failed spawn. Remove expired work and reload affected data without focus theft. Green `runrust test --release --lib skill_session`, `runrust test --release --test tui_overlay_architecture`. Update all eight skill docs named in Task 25. G with `fix: authorize one skill signal and retire it across processes`.

## Intentional receiver Close

### Task 15: Admit ordinary and recovery receiver generations at the probe boundary

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/tui/receiver/{run,runtime,session,attachments}.rs`, `src/tui/state/brain/{receiver,sessions/receiver}.rs` and, under `src/tui/app_brain/receiver/`, `dispatch.rs`, `preparation.rs`, `ownership.rs`, `launch/{mod,probing,preparing}.rs`, `launch_effects.rs`, `recovery_launch.rs` and `recovery_launch/{probing,preparing,effects,effects/activation}.rs`. **Create** `src/tui/app_brain/receiver/admission.rs` and `src/tui/app_brain/tests/receiver_durable_admission.rs`.

- [ ] RED `runrust test --release --lib receiver_durable_admission`. Use `ReceiverClock`, `accept_email_job`, `receiver_job` with `sms_actor` and `install_launch_boundary_hook` from `receiver_durable_slow_boundaries.rs`. Hold freshness, attachment staging, capability planning, probe and preparation separately, with no manual and with another selection. Assert the first visible row appears at probe entry and the next view keystroke never reaches its transport.
- [ ] Use one checked handle for the local attempt from `Probing` or `RecoveryProbing` through cleanup. Reserve the existing receiver tab ID before launching a worker. Keep claimed-but-waiting hidden. Pass the generation through `PreparationAuthority::begin`, `PendingLaunch::spawn`, all `check` calls and assembled continuations, replacing literal `1` and pretend-valid claims. Match current projection and durable renewal separately. Retain budget and cancellation through both workers.

```rust
assert_eq!(app.shell.focus(), Panel::Tasks);
assert!(app.brain.any_panel_visible());
assert!(recording.launch_specs().is_empty());
assert!(recording.inputs().is_empty());
```

- [ ] Derive “Receiver · Email” and “Receiver · SMS” from the inbound channel. Bind to job/token, ordinary or recovery attempt and unique `ReceiverRunIdentity`. Keep post-spawn ownership even before attachment. In `ReceiverLaunchEffects::spawn_prepared` replace drop-on-error paths including `preserve_successful_spawn` with owned cleanup state for spawned ordinary controllers and staged attachments. Mirror `SpawnedRecoveryStage`'s detached/tabbed ownership. Recheck before and after durable launch and allocation. Preserve original frontend and native session on recovery.
- [ ] Test ID exhaustion, old generation polled after successor, disabled intent, lease expiry, transient renewal failure, close of unrelated Main and attachment cleanup. Keep the 30 s renewable writer lease, 120 s launch, 90 s acceptance, five-minute progress, 30-minute absolute bounds, three ordinary attempts and one same-session recovery. Renew while blocked without extending preparation budget. Green `runrust test --release --lib receiver_durable_slow` and `runrust test --release --test tui_receiver_dispatch_architecture`. G with `fix: bind receiver preparation and cleanup to an admitted generation`.

### Task 16: Decide cancellation and the terminal envelope in one transaction

help-me-pick: implement L3 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Create** `src/state/receiver/model/cancellation.rs`, `src/state/receiver/store/reconciliation/cancel.rs`, `src/state/receiver/store/terminal_intent.rs` and `src/state/receiver/tests/{cancellation,cancellation_conflicts}.rs`. **Modify** `src/state.rs`, `src/state/receiver/{mod,model,store,tests}.rs`, `src/state/receiver/store/{reconciliation,reconciliation/support,reconciliation/terminal,reconciliation/cleanup,completion/transaction,session,response_intent,start_notice}.rs` and `src/tui/state/services/{receiver_recovery,receiver_start_notice}.rs`. **Read** `src/state/receiver/{model/effect,schema/delivery/contract,store/reconciliation/cleanup/fresh_conflict}.rs` and `src/server/reply/receipt.rs`.

- [ ] RED `runrust test --release --lib receiver::tests::cancellation`. Use two file-backed DB connections from `tests/start_notice.rs` under `src/state/receiver/`, `receiver_job_for` with both channels and valid destination fixtures, `register_observation_session`, `launch_observation` and `observation`. Demonstrate a different-kind insert can coexist with a final answer under the schema. Require the new store operation to reject it. Test both writer orders, duplicate cancellation, mismatched ignored insert, no destination, rollback on trigger failure and uncertainty after commit.
- [ ] Define `CancelRequest` containing the exact workspace, job ID/token, conversation, actor, channel, required frontend, attempt kind and ordinal, claim owner, instance, PID, local handle generation, registered and actual native ID when present, observation identity/revision, local spawn proof and trusted time. Validate the runtime generation at the service boundary, persisted parts in SQLite. Keep raw tokens out of Debug and logging. Add `Db::cancel_receiver_run(&self, request: &CancelRequest) -> anyhow::Result<CancelOutcome>` through one AppServices method. Use outcomes `Canceled` with optional cleanup effect, `AnswerWon`, `AlreadyTerminal`, `Stale` and `Reobserve`. No store-layer UI types.
- [ ] Under `rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)` reload `candidate_for_job`, `load_receiver_job`, authorized inbound/sender, registration, exact lock, existing conversation, completion/cleanup and all intent kinds. Match source and token before returning **any** winner. A committed final-answer and transcript outrank cancellation regardless of provider status. Existing terminal outcomes are idempotent. A file, Stop or acceptance alone leaves the race open. Reject corrupt mixed rows. Check a changed observation by resampling only the same authorized attempt. Reject expired claims, deadlines or successor ownership. Test timestamps advancing while waiting for the write lock.
- [ ] Share the cross-kind guard with completion after its duplicate check and with reconciliation before insertion. Treat legitimate fallback as dependent on its original outcome. Never erase control acknowledgements. Verify ignored inserts against the exact token, frozen serialized envelope, kind and expected state. A zero-row CAS or mismatch rolls back the entire transaction. Use the following query scoped through the already verified job and require no competing terminal intent.

```sql
SELECT job_token, response_kind, envelope_json, state, delivery_id
FROM receiver_deliveries WHERE job_id=?1
  AND response_kind IN ('final-answer','unavailable-notice',
                        'control-acknowledgement','fallback-notice')
```

- [ ] Condition the source transition on workspace, job, token, state, owner, attempt and `EXACT_SNAPSHOT_SQL`, plus current time and registration proof. Clear claim, deadline, observation and agent retry eligibility following `terminalize_with_cleanup` without incrementing attempts. Retain historical acceptance, sender identity, immutable input, prior conversation, deduplication and other work. Never fabricate an assistant turn, clear the next message, disable receiver or invoke sender controls. Suppress obsolete unsent SMS progress by deleting only the matching `receiver-start:<job>` and token in the transaction, revalidate queue/start eligibility before IO. Count any already emitted receipt separately.
- [ ] Freeze the original authorized destination and sender via the existing channel renderer and `response_intent::insert_with_state` in this transaction. Exact text, no extra prefix in the response content.

```rust
const CANCELED: &str =
    "This request was canceled in Brain. Please send it again if you still need help.";
let state = if cleanup_required {
    ReceiverDeliveryState::CleanupGated
} else {
    ReceiverDeliveryState::Ready
};
```

- [ ] Use `ReceiverResponseKind::UnavailableNotice`. No outstanding spawned authority and proven pre-spawn registration release yield `answer-ready` and `ready`. Otherwise persist `failed` with exact `recovery_cleanup_instance` and `recovery_cleanup_session_id`, retain registration/lock and `cleanup-gated`. For deterministic render failure record `notice-no-authorized-destination`, no invented destination and preserve required cleanup. Other write errors roll back. Keep `pending_cleanup_effect` readable by the predecessor. Use the existing compatible shutdown reason `recovery-launch-shutdown` for gated termination, with explicit Close a distinct local cause and exact envelope identifying its outcome. Test the M1 reader actually reconstructs it without replay or changing copy. If existing representation cannot safely express it, stop for approval.
- [ ] Check two-connection completion-first, cancellation-first, retry/reconciliation/control-first, stale revision, mismatched native, ignored insert, later same-sender and unrelated job. Verify no provider call inside SQLite, no extra transcript or attempt, exact frozen envelope and stale completion rejected. Green `runrust test --release --lib receiver::tests::`. G with `fix: atomically settle one unanswered receiver job on explicit close`.

### Task 17: Resolve Close against every receiver phase and cleanup owner

help-me-pick: implement L3 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Create** `src/tui/app_brain/receiver/{cancel,cancel/decision,cancel/cleanup}.rs` and `src/tui/app_brain/tests/{receiver_durable_cancel,receiver_durable_cancel_races}.rs`. **Modify** `src/tui/app_brain/receiver/{mod,dispatch,active,active/terminal,answer_cleanup,recovery,cleanup,control,shutdown,launch_effects,recovery_launch/pre_spawn_cleanup,recovery_launch/effects/cleanup}.rs`, `src/tui/receiver/{run,runtime,session}.rs`, `src/tui/state/services.rs` and `src/state/receiver/store/reconciliation/cleanup.rs`.

- [ ] RED `runrust test --release --lib receiver_durable_cancel`. Drive **both** channels via real `tick_receiver` and two SQLite connections. Start with the current ignored receiver close and a held probe, then use each row below in both event orders. Install barriers with `install_after_completion_validation_hook`, `install_after_completion_commit_hook`, `install_after_restart_scan_hook`, `install_launch_boundary_hook` and `inject_cleanup_failure`. Compare pre/post source, registration, locks, transcript, workers, shutdown count, deliveries and visibility, including an already drained result.
- [ ] Exercise the typed App receiver-close method directly here, initially returning the current refusal. Task 19 connects both key and picker to that method and repeats the event tests through the real commands.
- [ ] Implement a pure phase decision using the captured handle and exact attempt snapshot. Only the typed explicit-close input from the shared App action can request cancellation. Hold advancement while the short store decision is unresolved. Move the run out and restore it on every nonterminal path. No provider work, wait or blanket controller drop on the key path. Resolve a commit error by reading the exact source, outbox and cleanup tuple before effects. Do not announce success from an unconfirmed result.

| Race at Close | Required action and assertion |
| --- | --- |
| Idle, queued, Claimed, RecoveryClaimed waiting for sync or staging | No visible handle. Reject stale picker. No claim mutation or cancellation of later work. |
| Probing, RecoveryProbing, blocked or already drained worker | Commit against current claim first. Then invalidate generation, cancel original token, retire owned staged attachments and drain late output without registration or spawn. Unrelated work and lease renewals progress. |
| Preparing, RecoveryPreparing | Recheck exact provisional registration and PID. If provably before spawn, terminalize and release only it atomically. Preserve prior binding. A canceled worker cannot pass the spawn barrier. |
| Ordinary spawn crossed, uncertain launch commit, RecoverySpawned before/after allocation | Resolve actual child and durable launch independently. Retain PostSpawnOwner, PostAllocationOwner, CleanupDetached or CleanupTabbed authority as appropriate. Gate notice, stop the precise child, never treat uncertain spawn as a pre-spawn retry. |
| RecoveryPreSpawnCleanup or failed-launch cleanup | Apply only a still-current admitted intent. If already terminal or detached continue that cleanup only. Never restore the old claim after cancellation. |
| Active launched, accepted or processing | On win revoke publication and observation, retain exact registered placeholder, resumed or rotated identity. Preserve prior-binding conflict. Late progress, completion and recovery cannot mutate the winner. |
| Stop artifact, pending completion, Exited or deadline | Serialize on the source. Respect an already-issued exact close while current. A natural exit uses ordinary recovery. Reconciliation first invalidates stale intent. Never cancel a replacement attempt. |
| AnswerCleanupPending, detached answer controller, delivering or delivered | Preserve answer, transcript, ID, payload, attempts and original cleanup queue. Detach matching presentation only. Never issue a notice, reset IO or release a successor. |
| CleanupPending, repeated Close, shutdown/artifact/ack failure | Retry only unfinished cleanup steps with original effect and retained ownership. Do not spend a launch attempt or create another notice. |
| Lost claim, expired authority, wrong scope or store unavailable | No guessed release, retry, delivery or success. Re-read when possible. Stop only a proved local child if required by owner loss, defer durable disposition to the current owner and retain unresolved cleanup. |
| Disable, shutdown, restart or crash | Before commitment keep recoverable interruption behavior. After commitment never call ordinary requeue, recovery or failure paths, even if shutdown sees the older in-memory phase. Reconstruct the winner and continue its exact cleanup under normal enablement. |

- [ ] Use the existing confirmed-shutdown → checked file removal → attachment release → exact acknowledgement progression. Keep idempotent progress flags across ticks. Match current actual native or exact pending placeholder with `fresh_conflict` checks, never arbitrary prior observation. Acknowledge only after confirmed termination. Retain a Closing row for retryable visible cleanup, remove once or detach with an exact owned continuation. Detached cleanup consumes no space. On crash require `receiver_cleanup_registration_is_stale` and established termination proof, never mere elapsed lease time. Reuse `acknowledge_receiver_recovery_cleanup` for atomic fence removal and promotion to `answer-ready` / `ready`.
- [ ] Test lost acknowledgement after commit and both repeated requests and restart. In the new fixture capture `before` as the transport launch count at commitment, then check after releasing workers and advancing time across retry deadlines.

```rust
app.tick_receiver();
assert_eq!(recording.launch_specs().len(), before);
let job = db.receiver_job(accepted.job_id()).unwrap().unwrap();
assert!(job.recovery_cleanup_instance().is_none());
assert!(job.recovery_cleanup_session_id().is_none());
```

- [ ] Run `runrust test --release --lib receiver_durable`, `runrust test --release --test tui_receiver_runtime_architecture` and `runrust test --release --test tui_receiver_dispatch_architecture`. Preserve a single consumer and zero receiver injection into Main. G with `fix: retain receiver cancellation authority through cleanup and restart`.

### Task 18: Preserve delivery and later work independently of tabs

help-me-pick: implement L3 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Create** `src/tui/app_brain/tests/receiver_durable_cancel_delivery.rs`. **Extend** `src/tui/app_brain/tests/{receiver_durable_process_restart,receiver_durable_shutdown,receiver_durable_answer_handoff,receiver_durable_delivery_no_io,receiver_durable_delivery_post_ack}.rs`. **Inspect** `src/tui/state/services/receiver_delivery.rs`, `src/state/receiver/{delivery_policy,fallback}.rs`, `src/state/receiver/store/delivery/` and `src/tui/app_brain/receiver/dispatch.rs`.

- [ ] Test each terminal winner through ready, claimed, IO started, retry scheduled, acknowledged, terminal failure, frozen fallback and ambiguous acceptance. Exercise duplicate close, result and webhook at each stage. Keep immutable delivery ID, envelope and original attempt evidence. Inject crash before and after provider IO and after store commit before the App observes it. Never manufacture provider success or force another send on uncertainty.

```sql
SELECT response_kind, state, attempt_count, provider_io_started, fallback_decision
FROM receiver_deliveries WHERE job_id=?1 AND job_token=?2 ORDER BY created_at_unix_ms
```

- [ ] Assert exactly one healthy simulated terminal delivery, zero competing outcomes and independent SMS progress receipts. Block provider delivery and prove the next same-sender then unrelated job advances in FIFO order. Check duplicate provider IDs, sender `/new` and `/restart` boundaries, access rules, enablement and no prompt leakage. Use actual receiver clocks and a real reopened DB. Do not impose a new external exactly-once promise.
- [ ] RED on any lost cleanup/delivery or replay before changing a production path. If existing policy passes, keep tests only. Green `runrust test --release --lib receiver_durable_cancel_delivery`, `runrust test --release --lib receiver_durable_process_restart` and `runrust test --release --test receiver_observation_privacy`. G with `test: pin receiver delivery and interruption races after close`.

## Commands and startup

### Task 19: Share Close, focus, rotation and retry across key and palette

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/tui/{action/global,app_actions/global,app_actions/commands,app_brain_tab,app_brain/launch,app_manual_session/lifecycle,handlers/input,handlers/overlay,event_loop/run,event_loop/modal_route,keymap,modal_state,modals,overlay/mod,draw/mod,draw/brain_panel,draw_modals/session_close,draw_modals/session_rename,draw_palette}.rs`, `src/tui/palette/{command/mod,command/catalog,command/naming,command/labels,context,sessions,target,model}.rs`, `src/main_view.rs`, `src/tasks/shortcuts/{table,tests}.rs` and `src/tasks/render/chrome.rs`. **Create** `src/tui/app_actions/sessions.rs`, `src/tui/handlers/overlay/sessions.rs` and `src/tui/state/brain/retry.rs`. **Test** `src/tui/app_brain/tests/manual_session/{close,palette,rename,failure_feedback}.rs`, `src/tui/tests/{brain_keys,render_routing,palette_sections/session_rows,palette_sections/parent_set}.rs`.

- [ ] RED `runrust test --release --lib manual_session::close` replacing disabled and struck-out Close tests with all admitted kinds and a separate waiting skill. Use `press`, `rendered`, `find_text` and production modal routing. Compare direct Ctrl+X from both panes with captured picker Enter on identical fixtures, including Starting, stale and cleanup targets. Keep the separate rename restrictions and annotation tests.
- [ ] Introduce a typed target and a single App command dispatcher for direct invocation and palette continuation. Direct key captures selection without opening a picker. Palette snapshots handles in projected order, preselects active, appends waiting requests without slot numbers. Revalidate the captured handle/generation or waiting ID. Closing repeats only cleanup. On mismatch say “That session has already closed.” Never fall through to the new occupant. Remove the dead-child Esc/q/Ctrl+C close shortcut before enabling receiver Close.

```rust
enum CloseTarget { Tab(Handle), Waiting(u64) }
assert!(ctrl_opens_brain(KeyCode::Char('m'), true, false));
assert!(!ctrl_opens_brain(KeyCode::Enter, true, false));
assert!(!ctrl_opens_brain(KeyCode::Char('m'), true, true));
```

- [ ] Order input as Ctrl+Q and task-save gate, captive modal, Esc error dismissal, unshifted `ctrl_opens_brain` and session chords before PTY dispatch. Keep `ctrl_messages_brain_about_task` distinct. Preserve keyboard enhancement push/pop, legacy Enter/CR in view, modal and PTY, focused PTY Ctrl+P and ordinary forwarding. On legacy terminals document Alt+H then Ctrl+P and Message brain or Reopen Main. Keep picker arrows, Ctrl+K/J, Enter, Esc and Ctrl+C. Test press/repeat and ignored releases.
- [ ] Keep static commands in every applicable workspace context. Use these rows and `GlobalAction::shortcut` / `shortcut_for`. Add runtime slot hints for actual occupied positions through palette context. Keep full labels searchable when elided. Preserve only the existing assignment-capability exception.

| Command or binding | Effect |
| --- | --- |
| Message brain `[^M]`, then Start new brain session | Ctrl+M ensures Main from either pane with no text. Adjacent Start creates a fresh Additional even at zero. |
| Reopen Main / Focus Main | Repurpose `ShowMainBrainSession` as one contextual row. Same ensure path. Closing gives the waiting message. No duplicate Show Main row. |
| Message brain about this task `[^⇧M]` | Preserve named/generic variants and picker-first immutable input. |
| Close a brain session `[^X]` | End Main, remove Additional, retire skill or cancel only selected receiver. Receiver rows say “Cancel this request and notify the sender if unanswered”. Repeat warning in help. No additional direct confirmation. |
| Rename session | Only an existing persistently identified Additional can rename. Keep disabled annotations for other kinds. |
| Retry failed session | Pick a current failed manual including partial restore or an explicit new skill run. Store identity, title and safe cause only. No prior manual payload, no receiver or stale retry. Empty picker gives feedback. |
| Start a new conversation in this session `[^N]` | Rotate selected live Manual or Skill through the controller. Preserve handle. Refuse receiver, Starting, Closing and empty without opening Main. |
| Previous brain tab / Next brain tab | Alt+[ and Alt+] wrap occupied slots only. One selects itself. Focus selection. |
| Show <title> session | Include receivers. Alt+1 through Alt+9 resolve actual ordinal via the same selection action. Show current dimmed slot hint including Main, none beyond nine. Consume deliberate vacant chords, let unmatched printable Option glyphs through. Preserve smart-quote alternatives. |
| Focus the main view / Focus the brain panel | Logical Alt+H / Alt+L on either side. No target keeps view focus and says “No open sessions. Choose Message brain to open Main.” |
| Move brain panel to the left / Move brain panel to the right | Save preference when empty without opening anything. Report failed save. |
| Quit brain `[^Q]` / Restart brain | Preserve update-aware labels and task settlement. Neither invokes intentional Close. |

- [ ] Maintain `commands` on every shortcut row, `compact_footer_line`, visible help, gray hints and parity checks. Exercise missing task/entry pickers, a waiting-only Close picker, digit zero/one/many, first/last slot, user navigation before worker completion and stale retry entries. Persist actionable errors via global status until Esc after overlays, with Reopen Main, Retry failed session or original action and Show brain logs. No dead placeholders or passive launch loops. Green `runrust test --release --lib shortcuts::`, `runrust test --release --lib palette`, `runrust test --release --lib keymap`, `runrust test --release --test tui_overlay_architecture` and close tests. G with `feat: close any session and focus or retry through shared commands`.

### Task 20: Pair one-run suppression with bulk preserve and restore

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Modify** `src/{main,main_view}.rs`, `src/cli/{global,mod}.rs`, `src/command/{dispatch/mod,tasks,tasks/browse}.rs`, `src/tui/{launch,runtime/builder,app_state/construct,state/brain,state/shell,app_manual_session/restore,app_manual_session/launch,action/global,app_actions/global}.rs` and `src/tui/palette/{context,command/mod,command/catalog,command/naming,command/labels}.rs`. **Create** `src/tui/app_manual_session/manual_set.rs`, `src/tui/app_brain/tests/manual_session/manual_set.rs` and `tests/manual_startup.rs`. Update `src/tui/tests/palette_sections/toggles.rs` and `src/tui/app_brain/tests/fixtures.rs`.

- [ ] RED `runrust test --release --test manual_startup` using `brain::cli::try_parse_from` and subprocesses. Cover bare, before/after `tasks`, named views, custom selectors and `tasks search`, aliases `-w/-b/--brain`, frontend overrides, `--with-receiver`, `--` literal boundary, help and version. Reject `--no-tui`, task mutations, doctor and top-level utilities before dispatch side effects or receiver enablement. Keep delegated task values intact.

```rust
for args in [
    vec!["brain", "--no-manual-sessions"],
    vec!["brain", "tasks", "today", "--no-manual-sessions", "-cx"],
    vec!["brain", "--no-manual-sessions", "tasks", "search", "alpha"],
] {
    assert!(brain::cli::try_parse_from(args).unwrap().no_manual_sessions);
}
assert!(!brain::cli::try_parse_from(["brain","tasks","--","--no-manual-sessions"])
    .unwrap().no_manual_sessions);
```

- [ ] Add clap global `no_manual_sessions: bool` with “Start this TUI without opening saved manual sessions. Reopen Main or restore sessions from the command palette.” Normalize only before the terminator, including delegated `--with-receiver`. Classify the rewritten TasksCli once, allow `None` or `TasksCommand::Search` with `!display.no_tui`. Preserve help/version before migration and themed stderr usage guidance. Carry a small startup options value beside triage through both `tasks::launch` calls, `browse::run`, `TuiLaunch`, `RuntimeBuilder` and `AppInit`.
- [ ] RED `runrust test --release --lib manual_set`. Use one `ManualSetIntent::{Preserve,Restore}` field and pure decision taking current scoped records, admissions, reservations and intent. CLI seeds the same transition as `GlobalAction::ToggleManualSessions`. Replace `manual_sessions_to_restore` replay with fresh scoped reads. Startup suppression loads metadata for identity only, with no hidden pending restore, discovery, claim, registration, replacement, release or restamp. No frontend availability dependency. Keep skill, daily triage and enabled receivers eligible.
- [ ] Choose “Close all manual sessions (keep saved)” while any manual remains including Starting or unfinished close, else “Restore manual sessions”. Capture only current manual generations. Preserve all saved names, positions and accepted native identities, reserve Main, release only stopped Additional locks. Report each failed target and retry only survivors. Never cancel a skill, receiver or unrelated launch. Explicit open remains available. Restore Main then every missing Additional in saved order. Reserve positions before workers finish, focus Main on explicit restore, keep independent successes and retry each failure separately.
- [ ] Validate new titles against saved **and pending** titles using `ManualSessionName::parse`, case folding, reserved Main name and canonical workspace plus three lowercase letters. Bound collision retries and deterministically search remaining suffixes before returning exhaustion. Use checked maximum saved/pending position plus one, reconcile pending positions after individual compaction, preserve unique ordering. Test Additional-first without a Main row, partial failure and deletion then restart.
- [ ] Resolve startup with `startup_destination` only once. Unset or tasks gives Tasks when populated and Brain Search when empty. `brain_dir` always gives Search. `brain_llm` uses the same underlying view as tasks and focuses Main only on successful ordinary restore if the navigation revision still matches. Skipped/failed Main keeps view focus, never hands it to receiver. Preserve explicit view and search. Closing last leaves current view including Logs. Test every preference × task population × suppressed/ordinary × delayed navigation.
- [ ] Run real restart and assert `exec_restart` preserves original `args_os().skip(1)`, including suppression. A palette change does not alter argv. An independent plain invocation restores. Test startup failure, pending-save veto, quit/disable and whole restart versus intentional close. Green `runrust test --release --test manual_startup`, `runrust test --release --lib manual_set`, `runrust test --release --lib startup_destination`, `runrust test --release --test tui_construction_boundary` and parity tests. G with `feat: start without manuals and preserve or restore the saved set`.

## Public acceptance and regression

### Task 21: Bind M1 and M2 evidence to actual subprocesses and current frames

help-me-pick: implement L3 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Modify** `tests/fixtures/m1/{terminal,isolated,launcher,workspace,provenance,matrix,evidence,manual,runner,receiver_e2e,receiver_recovery}.py`, `scripts/check_m1_trust.py` and `tests/m1_harness.rs`. **Create** `tests/fixtures/m1/{frames,exec_observer,test_frames,test_provenance}.py`, `tests/fixtures/m1/screen.rs` and a thin harness entry point in `examples/m2_screen.rs`. Include the parser with `#[path = "../tests/fixtures/m1/screen.rs"] mod screen;` in the example and test its behavior via `runrust test --release --example m2_screen`. Reuse the locked `vt100` crate. Keep the parser private to the harness.

- [ ] Test the Python adapter with canned frames so offline tests need no prebuilt example. For real M2 PTYs, resolve `target/release/examples/m2_screen` from the repository root and fail preflight if missing. Keep one helper per PTY. Send length-prefixed byte chunks, resize events and snapshot requests over private pipes, check sequence numbers on replies and reap the helper on every exit. Keep this pipe outside the frontend process tree.

- [ ] RED `runpositive -m unittest discover -s tests/fixtures/m1`. Replay a split screen that was erased, a cursor move overwriting a title, UTF-8 split between chunks, changed side, scrolling and successive resizes. Assert only current cells count. Feed bytes incrementally from `run_pty` before buffer truncation, maintaining parser and monotonic frame sequence. Pass real size changes to both parser and kernel via `TIOCSWINSZ`. Add bounded event predicates for frames, DB, processes and provider gates. Prove focus with controlled next keys and compare before/after cells. Keep raw bytes in disposable memory only.
- [ ] Preserve `_peek_exited` with `os.waitid(os.P_PID, pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)` and hold the process group leader through termination. Abort before the first PTY if unavailable. Keep bounded drains, terminal query replies, cleanup on exception and outbound-denial preflight. Test timeout and descendants without widening cleanup authority.
- [ ] RED give two cases the same runner-wide `probe_installed_versions()` and different effective child paths. Observe default, explicit, alias, PATH, symlink, shell forwarder, Node runtime and compiled coordination launcher. Take the path from each case's actual sanitized environment after all overrides. Probe that exact entry and native target with 2 s bound, compare file identity before and at use. Record process PID/parent, exec role and canonical image path via OS process evidence while held at a model barrier. For Node also observe the runtime, JS entry and actual platform child. Keep filtered metadata only. Sample no raw argv into evidence.
- [ ] For short probe/control processes use the private `CompiledFixtureLauncher` socket to record intended exec and role before forwarding, correlate successful exec through observed child/version response and lifecycle evidence. Separate a fixture deliberately failing before exec from real child runs. Require independent validation for unwrapped defaults. Do not silently replace default controls with wrappers. A rejected attempt records verified probe path/version plus zero session execs, no fabricated ready or response. Missing executables have a separate absence result.
- [ ] Extract per-case provenance in `matrix._execute_case` and the scenario helpers. Keep the old version snapshot for preflight diagnostics only. Validate each actual child, including each re-exec, retry and recovery. Preserve M1 `expected_case_keys`, all existing assertions, failed-launch controls, original trust checks and simulated/real boundaries. Adapt only interactions for changed presentation. Require identity evidence for every stage that ran, including A10's mixed tools. Verify no ambient/global changes.

```python
assert len(expected_case_keys()) == len(set(expected_case_keys())) == 92
assert all(event["executable"] and event["version"] for event in observed_execs)
assert len(session_events) == measured_session_exec_count
```

- [ ] Green unit tests plus `runrust test --release --test m1_harness`. Include intentional stale snapshot, mismatched child, no actual exec, old-history substring, forged turn and leaked secret controls. G with `test: observe executable provenance and current Brain terminal frames`.

### Task 22: Define exact P01 through P16 coverage and a failing evidence validator

help-me-pick: implement L3 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Create** `scripts/check_m2_sessions.py` and `tests/fixtures/m1/{m2_cases,m2_evidence,m2_matrix,test_m2_evidence}.py`. **Reuse** `tests/fixtures/m1/{evidence,provenance,isolated,workspace}.py`. Add `tests/m2_harness.rs` for offline fixture discovery and validator mutation cases.

- [ ] RED an empty report, one omitted frontend/channel and an all-pass row missing a required subcase. Share the following immutable generator with runner and coverage checker. One key per external expansion, mandatory named subchecks within each key. All = Claude, Codex, OpenCode, pi. Both = email and SMS separately. P02 runs both CLI forms inside each key. P11 runs both held stages inside each key. P15 includes paired negative/positive, default/custom and swap phases inside each applicable role. Verify counts independently.

```python
from itertools import product
from evidence import FRONTENDS

CHANNELS = ("email", "sms")
ROLES = ("main", "additional", "skill", "email", "sms", "email-recovery", "sms-recovery")
AXES = {
    "P01": (FRONTENDS, ("tasks","search","logs"), ("left","right")),
    "P02": (FRONTENDS, ("unset","tasks","brain_dir","brain_llm"), ("empty","populated")),
    "P03": (FRONTENDS,),
    "P04": (FRONTENDS, ("close","exit")),
    "P05": (FRONTENDS,),
    "P06": (FRONTENDS,),
    "P07": (FRONTENDS,),
    "P08": (FRONTENDS,),
    "P09": (FRONTENDS, ("close","complete")),
    "P10": (FRONTENDS, CHANNELS),
    "P11": (FRONTENDS, CHANNELS, ("key","picker")),
    "P12": (FRONTENDS, CHANNELS),
    "P13": (FRONTENDS, CHANNELS),
    "P14": (FRONTENDS, CHANNELS),
    "P15": (("codex",), ROLES),
    "P16": (FRONTENDS,),
}
def expected_m2_keys(rows=None):
    selected = tuple(AXES) if rows is None else tuple(rows)
    return [":".join((row, *case)) for row in selected for case in product(*AXES[row])]

assert [len(expected_m2_keys([r])) for r in AXES] == [
    24,32,4,8,4,4,4,4,8,8,16,8,8,8,7,4
]
assert len(set(expected_m2_keys())) == 151
```

- [ ] Require `--brain`, `--supported-dir`, exclusive `--results`, mutually exclusive `--row Pnn` or `--matrix all` and a separate `--validate` path with `--revision` and `--suite m1|m2`. Reject incomplete matrices even if all returned rows say passed. Missing handlers must fail closed. Validate generated and reloaded JSONL. Write one sanitized row per unique case including failed cases. Never count setup or deterministic-only tests as measured public results.
- [ ] Record exact Git SHA, release binary identity, scenario, frontend, effective executable/version chain per probe and launch, elapsed time, transition order, rendered cells/geometry assertions, key destination, ready/bridge markers, matched nonce and delivery counts, real and simulated components, outcome and safe reason. Require named phases from Tasks 23 and 24 with each applicable observation independent. Count new user inputs only, excluding previous transcript, model echoes, retries and auxiliary traffic. Enforce ordered occurrence, not set membership. Reject missing/duplicate/unexpected IDs or fields, wrong SHA, stale evidence, unsupported positive build, sentinel, unauthorized network, invented zeroes or success, invalid timing, missing response and duplicate healthy terminal delivery. Reject duplicate JSON object keys. Cross-check aggregates against captured events rather than trusting `passed`.
- [ ] Mutate one fact at a time, including false positives with correct counts but wrong order or identity. Green `runpositive -m unittest discover -s tests/fixtures/m1` and `runrust test --release --test m2_harness`. G with `test: require exact M2 cases and independently validated evidence`.

### Task 23: Drive P01 through P09 via the public PTY

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Create** `tests/fixtures/m1/{m2_driver,m2_views,m2_manual,m2_requests,m2_skills,test_m2_interactions}.py`. **Modify** `tests/fixtures/m1/{m2_matrix,m2_evidence,model}.py`. Use `manual.py`'s read-only session queries, `LoopbackModelServer.add_turn`, `hold_first_request`, `find_verified_ready_launch_ids` and `CompiledFixtureLauncher.skill_callback`. Use **real release Brain** and installed frontends in every expanded row.

- [ ] RED the scenario validator for each missing observation below, then implement that exact interaction. Use `step_send` and incremental frame predicates, bounded waits and fresh synthetic nonces. Never send trust/approval input. Kitty Ctrl+M is CSI 109;5u, Ctrl+X is byte 24, Ctrl+P byte 16 and legacy CR byte 13. Test both enhanced and legacy routing. Keep one disposable profile per case across its restart phases.

```python
ctrl_m = bytes.fromhex("1b 5b 31 30 39 3b 35 75")
ctrl_x, palette, enter = bytes([24]), bytes([16]), bytes([13])
assert ctrl_m != enter
```

| Key | Required public interactions and independent evidence |
| --- | --- |
| P01 | Start suppressed in each view and side. Verify full width, key open/close, palette reopen/close and split on saved side. Resize, wheel, page and half-page. Prove retained task filter/selection, Search query and expanded tree, Logs source/search and viewport, cursor and next input after each final removal. |
| P02 | Seed Main and two named Additionals with real turns. Snapshot names/positions/locks. Launch suppressed bare and delegated, quit and whole restart. Prove zero manual children and claims, original argv and startup table. Independently launch plain and prove three ordered resumes with history. |
| P03 | Restore from zero, bulk preserve, open Additional first, preserve again, restore and individually delete one. Quit and relaunch. Assert unique names and positions and only the individually removed mapping missing. No automatic Main during Additional-only work. |
| P04 | Rotate via Ctrl+N, complete a real turn and record latest native ID. Close or perform normal frontend exit. Observe ticks, no child replacement, exact Main lock, same-workspace alias singleton refusal while empty. Reopen, verify resumed turn with no overlapping child and unlock only at quit. |
| P05 | Hold before binding, close, seed competing recency. Repeat with missing, definitively refused, inaccessible and conflicted history in disposable profiles. Prove same manual ID, fresh explanation where authorized, no unrelated adoption and no mutation on uncertainty. Distinguish real adapter evidence from a controlled refusal. |
| P06 | Mix Main, Additional, skill and receiver. Close selected, background and last by key and picker. Hold stale selection across replacement. Assert right/left selection, rotation rights, occupied and vacant digits, wrap, both logical focus directions, modals, legacy Enter and Ctrl+M from either pane. Receiver cannot rename or rotate. |
| P07 | Confirm a targeted cold request, queue distinct requests during preparation and live, repeat focus, cancel input, force uncertain handoff then retry. Verify exactly one ordered user nonce per accepted request on the intended native conversation, no stale text or focus turn. Check all producers independently in Task 13. |
| P08 | Fail first launch before spawn, navigate all views with remedy visible, repair and retry. Repeat with a surviving tab. Close during held probe and immediately request reopen. Check bounded cleanup, no stale worker spawn, focus theft, dead placeholder or lost sibling, one healthy repaired turn. |
| P09 | Run skill alone with real local POST and unmet requirements. Test explicit close and completion after creating all required paths. Repeat same skill and replay old/duplicate token. Inspect files before/after, verify no successor closure or durable manual/receiver binding and final full width. |

- [ ] Run fixture unittest discovery and each row after release build. Use a new evidence directory per rerun. Review expected failure reasons before fixes. G with `test: exercise optional panel manual and skill lifecycles through Brain`.

```sh
runrust build --release --locked
runrust build --release --locked --example m2_screen
for row in P01 P02 P03 P04 P05 P06 P07 P08 P09
do
  runfixture scripts/check_m2_sessions.py --brain target/release/brain --supported-dir "$tools/codex/bin" --row "$row" --results "$evidence/$row.jsonl"
done
```

### Task 24: Drive P10 through P16 with held providers and actual builds

help-me-pick: implement L3 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Create** `tests/fixtures/m1/{m2_receiver,m2_recovery,m2_delivery,m2_compatibility,test_m2_receiver}.py`. **Modify** `tests/fixtures/m1/{providers,curl_shim,launcher,m2_matrix,m2_evidence,d42}.py`. Extract reusable setup and signed ingress from `receiver_e2e.py` and `receiver_recovery.py` without copying the monolithic suites.

- [ ] RED unexpected provider success, duplicated terminal response, rejected case claiming a real turn and stale close retargeting a successor. Gate the loopback model before Stop and `LoopbackProviderServer` before acceptance, after simulated acceptance and before returning a response. Distinguish accepted outbound request from successful acknowledgement. Count SMS queue/start receipts separately. Restrict curl shim to the known synthetic destinations and Brain-originated traffic. Use read-only connections and captured process identities to synchronize. A condition too brief to hold externally needs a stale-picker public test and a separately labeled deterministic interleaving in Task 17.

| Key | Required public interactions and independent evidence |
| --- | --- |
| P10 | Suppressed manuals, enabled receiver, signed synthetic inbound then second message with zero keyboard intervention during each turn. Assert sole receiver on saved side, view focus preserved, real acceptance and completion, one answer each, final full width, live lease and enablement. |
| P11 | For each key/picker case independently cancel at held preparation and held generation. Release late worker/model, duplicate ingress, restart after commit, send same-sender and unrelated requests. Check exact cancellation text in one frozen envelope, one healthy successful delivery, no final answer, no post-cancel launch/replay, later FIFO and correct conversation. |
| P12 | Capture Close before Stop, allow committed answer, then confirm Close while provider IO blocked. Release IO and repeat stale action after acknowledgement. Require identical delivery ID, answer, attempt evidence and no notice. Match both transaction orders to deterministic tests. |
| P13 | Interrupt a genuinely accepted run without Close, verify recovery in the same session, then cancel recovery. Separately quit, disable/re-enable and crash just after cancellation commitment. Prove cleanup and notice survive, no replay, later request succeeds. Kill only verified fixture descendants. |
| P14 | For both answer and cancellation exercise definite failure, retry, and unknown acceptance. Check provider events, durable attempt/ID, fallback authority, retry windows and ambiguous state. No invented success, forced second send or replacement notice. |
| P15 | Repeat D42 for Main, Additional, skill, ordinary email/SMS and recovery email/SMS. Compare doctor with real first attempt on ambient 0.179.0, missing tool control and supported 0.178.0. Cover fresh and saved where applicable, cold and warm, custom commands, reverse swap. Measure no trust, inventory, binding, PTY child, model request or answer on rejection and no dead tab. Preserve bounded receiver exhaustion notices. |
| P16 | Run supported doctor and actual fresh and resumed launches per frontend. Record capability negatives, limit-specific OpenCode behavior, exact identity, verified integration, ready marker and correlated turn. Validate all 92 M1 keys independently on the reviewed head. |

- [ ] Use private fixture symlink replacement to change the effective tool behind a fixed configured command. Do not modify the global or worker PATH. Run positive children with the supported directory prepended to their existing Python/OpenCode test PATH. Negative children use the original base PATH or the verified ambient target. Keep the same running TUI for user retry and prove no automatic re-send. Skill retry is a new request. For receiver use only existing bounded retry authority or a distinct synthetic job and newly seeded recovery if exhausted. Never manually replay a terminal job.

```python
positive_env = dict(child_env, PATH=str(supported_dir) + os.pathsep + child_env["PATH"])
replacement = stable.with_name("codex-next")
replacement.symlink_to(supported_dir / "codex")
os.replace(replacement, stable)
assert stable.resolve(strict=True) == (supported_dir / "codex").resolve(strict=True)
```

- [ ] Check observed exec and turn after the swap. Repeat reverse after warming success. Release held workers in `finally`, terminate and reap fixture trees, compare source trust state and validate each focused JSONL. G with `test: cover receiver terminal races and supported frontend retries`.

```sh
runpositive -m unittest discover -s tests/fixtures/m1
runrust build --release --locked
runrust build --release --locked --example m2_screen
for row in P10 P11 P12 P13 P14 P15 P16
do
  runfixture scripts/check_m2_sessions.py --brain target/release/brain --supported-dir "$tools/codex/bin" --row "$row" --results "$evidence/$row.jsonl"
done
```

### Task 25: Reconcile every living document against the built branch

help-me-pick: implement L2 (hours=1 cause=known material=familiar stakes=none verified=yes)

**Review and modify** the following documents, `AGENTS.md` introductory project guidance and `src/cli/global.rs` help where stale. This audit follows the behavior-by-behavior edits and precedes final review. Keep historical M1 reports intact.

- [ ] Capture stale claims and broken references first. Read the final module graph and all affected diagrams, examples, tables, invariants and change logs. Compare live command wording, startup, render, tick, cleanup and restart order against actual code. Check narrow and full-width help. Record corrections in the architecture change log.

```sh
rg -n -i 'permanent|always open|always visible|cannot close|not closeable|relaunch|Alt\+1|Ctrl\+[MX]|brain_llm|0\.17[89]\.0|2\.1\.196|session.done|unavailable.notice' AGENTS.md docs/*.md src/cli/global.rs
runrust test --release --test workspace_docs
runrust test --release --test agent_registry_boundary
```

| Document | Required reconciliation |
| --- | --- |
| [Glossary](/docs/glossary.md) | Optional panel, handle versus native/manual identity, waiting versus Starting, reservation, cleanup and detached work. |
| [Architecture](/docs/architecture.md) | Module map, data flow, singleton, leases, startup/tick/shutdown, launch decision, private grants, completion and receiver winner diagrams. Record each contradiction corrected. |
| [Index](/docs/README.md) | Correct introductory shell and frontend descriptions, reading order and changed module links. |
| [Features](/docs/features.md) | All transitions, views, sides, background focus, failure remedies, scope, labels and restart. |
| [Keybindings](/docs/keybindings.md) | Table, palette and footer parity, logical focus, occupied slots, legacy CR fallback, close warning, picker and retry. |
| [Configuration](/docs/config.md) | One-run flag and original argv precedence, no persisted hidden bit, saved side, default view and enabled receiver. |
| [Data model](/docs/data-model.md) | Unchanged schema, scoped mappings and locks, individual versus preserved Additional, ephemeral grants, cleanup tuples and outbox. |
| [Integrations](/docs/integrations.md) | Four readiness decisions, controller and doctor, bridge publication, lease/token behavior, delivery and uncertainty, installer and downgrade chain. |
| [Adding an agent frontend](/docs/adding-an-agent-frontend.md) | Registry mode facts, command provenance, bounded preparation, lifecycle grant, initial versus queued input, exit evidence and public acceptance. |
| [Decisions](/docs/decisions.md) | Rationale for optional selection, shared manual set, reservation, no replay, exact cancellation, compatible storage and M1-F18 correction. |
| [Testing](/docs/testing.md) | Remove stale disabled-row/permanent-Main expectations. Document Python `os.waitid`, `os.P_PID`, `os.WEXITED` and `os.WNOWAIT`, subprocess PATH setup, 92 and 151 case commands, provenance, real/simulated boundaries, negative controls and measured versus pending results. |

- [ ] Repeat the search and tests. Classify surviving matches as intentional or historical. Verify all project-root links resolve. G with `docs: reconcile optional sessions and launch and delivery contracts`. Leave roadmap and journal status to the coordinator.

### Task 26: Verify the exact candidate revision serially

help-me-pick: implement L3 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Run only.** Require clean worktree, reviewed correction, all unit reviews and documentation reconciliation. Use the setup functions above with a fresh private results directory. Run these commands in order with default Rust test concurrency. Retain sanitized command outcomes, counts including ignored tests, elapsed times and reasons outside Git.

```sh
test -z "$(git status --porcelain)"
revision=$(git rev-parse HEAD)
git diff --check dfa862d4d1db8d7f20846f7cb2ad50fc8e0d947d HEAD
runrust build --release --locked
runrust build --release --locked --example m2_screen
runrust test --release --example m2_screen
brain_bin="$PWD/target/release/brain"
shasum -a 256 "$brain_bin"
runrust test --release --lib agent::controller::
runrust test --release --lib state::manual_session::
runrust test --release --lib receiver_durable
runrust test --release --lib receiver::tests::
runrust test --release --lib skill_session::
runrust test --release --lib tui::
runrust test --release --lib shortcuts::
runrust test --release --lib startup_migration::
for suite in doctor_integration m1_release_launch_wiring agent_registry_boundary manual_startup hook_integration stop_hook_actor opencode_plugin pi_extension receiver_observation_bridge tui_receiver_dispatch_architecture tui_receiver_runtime_architecture tui_state_aggregates_architecture tui_overlay_architecture tui_construction_boundary startup_migration live_updates install_script workspace_docs opencode_compatibility_script opencode_acceptance pi_acceptance m1_harness m2_harness
do
  runrust test --release --test "$suite"
done
runrust test --release
runrust clippy --release --all-targets -- -D warnings
runpositive -m unittest discover -s tests/fixtures/m1
runpositive scripts/check_m1_trust.py --selftest
env PATH="$positive" sh scripts/check_opencode_compatibility.sh opencode
runpositive scripts/check_m1_trust.py --native-controls opencode --results "$evidence/native.jsonl"
runpositive scripts/check_m1_trust.py --brain "$brain_bin" --matrix all --results "$evidence/m1.jsonl"
runfixture scripts/check_m2_sessions.py --brain "$brain_bin" --supported-dir "$tools/codex/bin" --matrix all --results "$evidence/m2.jsonl"
for suite in m1 m2
do
  runfixture scripts/check_m2_sessions.py --validate "$evidence/$suite.jsonl" --suite "$suite" --revision "$revision"
done
test "$(git rev-parse HEAD)" = "$revision"
test -z "$(git status --porcelain)"
```

- [ ] Require no test or lint failures, no skipped public keys, no unaccounted ignored tests and correct native controls including the characterized full-mode negative and mini positive. Check 92 unique M1 cases (36 A01, 4 A02, 32 A03, 4 A04, 2 A05, 12 A06–A08, 1 A09, 1 A10) and 151 unique M2 keys with every mandatory subcheck. No historical report substitutes for this run. Validate executable provenance, denied network, no persistent trust changes, no leftovers and exact terminal counts. Confirm release binary identity again before both matrices.
- [ ] Compare git diff against original roadmap branch base and pinned source baseline. Recheck singleton, alias locks, zero-tab lease, habits, sync, triage, save guard, credentials, remote addresses and unchanged delivery policy. A failed gate remains failed. Record its command and evidence, fix through RED/green and G, and rerun verification on the new head before acceptance.

## Final review

help-me-pick: bug-hunting-and-code-review L3 (hours=3 cause=known material=familiar stakes=high verified=yes)

- [ ] Coordinator requests independent full-branch `avandar-code-review` pinned to Grok `grok-4.7` at `xhigh` after Task 26, from the original pre-M2 base `ae36276be0bace9224e6fba6985dbe30afa3bd9f` through the verified head. Include D42 review evidence, all D34–D43 coverage, reconciled architecture, deterministic race results and both public reports. **Skip `review-prep` per Pablo.**
- [ ] Reproduce every finding, fix in a versioned green commit, repeat independent checks, affected review and full same-head acceptance. Record any unresolved issue as blocking. Return revision, evidence locations, pass/fail and ignored counts, limitations and final review disposition to the coordinator. No integration or publication in this plan.
