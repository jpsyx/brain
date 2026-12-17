# Multi-TUI M1 Prompt-Free Workspace and Hook Trust Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Open authenticated, supported Claude, Codex, OpenCode and pi sessions through Brain without workspace or lifecycle consent keystrokes and require attributable, bounded outcomes for unattended turns.

**Architecture:** One registry-backed `AgentController` preparation owns the validated command, deadline, verified private files and spawn authority. Adapters resolve effective policy and native evidence, while the TUI polls bounded work and retains ownership of claims and tabs. Switch generated files only after every consumer supports the target layout.

**Tech Stack:** Rust 2024, existing nix/fs2/serde_json/rusqlite/portable-pty, Python 3, Bun/Node, JavaScript and TypeScript. Use a real TOML parser for Codex data.

---

## Starting point and invariants

Read [the approved design](../specs/2026-12-17-multi-tui-m1-prompt-free-trust-design.md), [M1 and cross-cutting constraints](2026-12-16-multi-tui-roadmap.md), [vocabulary](../../glossary.md), [testing](../../testing.md) and [repository rules](../../../AGENTS.md). Source baseline `289658868b042457706f1438316fd82da51d4b00` has Brain `0.120.2`. Confirm the design digest and check for any intervening plan-only bump.

```sh
git status --short --branch
shasum -a 256 docs/superpowers/specs/2026-12-17-multi-tui-m1-prompt-free-trust-design.md
cargo metadata --offline --locked --no-deps --format-version 1
cargo test --release --lib agent::direct_command::
```

Expect `feat/multi-tui-m1`, digest `83eda7f396d8cf26ee8fc4e79c72e20605949aa4fb73f46bf79a92dbfd4ee988` and passing baseline. Record pre-existing failures separately. Keep tests isolated from real homes, accounts and network providers. M1 leaves the single-TUI limit, panel semantics, authentication, onboarding, server and delivery protocols, DB schema, sync semantics and permission choices intact. No new preference, synthetic trust input, global trust write or tool bypass.

### File and ownership map

| Existing boundary | New responsibility |
| --- | --- |
| `src/agent/direct_command.rs`, `src/agent/registry.rs`, `src/agent/registry/contract.rs` | Literal argv, positive build evidence, shared event and installation descriptions. One installation ID per file, all four consume all three Python bridges. |
| `src/agent/command_probe.rs`, `src/agent/controller/mod.rs`, `src/agent/frontend.rs` | Bounded direct processes, owned preparation and one rollback path. Keep `LaunchSpec` a transport DTO. |
| `src/agent/claude.rs`, `src/agent/codex.rs`, `src/agent/opencode.rs`, `src/agent/pi.rs` | Effective configuration, native identity and syntax in separate adapter submodules. No concrete frontend types in callers. |
| `src/command/server/receiver/hooks.rs`, `src/startup_migration/mod.rs` | Exact recognition, atomic reconciliation, epoch fence and reversible cutover. |
| `src/tui/state/brain.rs`, `src/tui/receiver/run.rs`, `src/tui/runtime/tick.rs` | Pending launch handles and continuations. Keep borrowed service guards and SQLite connections off worker messages. |
| `tests/fixtures/m1/` and `scripts/check_m1_trust.py` (new) | Disposable PTYs, simulated services, real native controls and public matrix. Keep fixtures separate from shipped bridges. |

### Execution and commit contract

Each task's cases are **successive** red/green cycles. Start with the first named failing assertion, run its focused command, record the expected failure, implement only that branch and rerun green before adding the next row. A compile error, missing binary, zero matching tests or broken fixture is not a behavioral red. Use injected clocks, gates and captures in unit tests, real processes for process bounds. Split multi-purpose files along the listed seams near 400 lines, including tests. Wire new modules through their parent in the same change. Use safe Rust, no lint suppressions or production test switches.

Each numbered task through 25 ends with one locally reviewable commit. Update the listed docs with the behavior as it lands, including `docs/architecture.md` for module changes, `docs/integrations.md` for every launch change and `docs/testing.md` for strategy. For each commit bump only the Brain package version in `Cargo.toml`, refresh `Cargo.lock` with `cargo check --release -p brain` and inspect the Brain entry. Use **actual current patch + 1** through Task 22 (nominal `0.120.3` through `0.120.24` from the source baseline, shift by one if the controller committed this plan as `0.120.3`). These are test, internal and compatibility fixes. Task 23 ships the additive behavior at **0.121.0**. Tasks 24 and 25 are patches `0.121.1` and `0.121.2`. Extra fix commits take their own next patch. Never reuse a version or advance through 0.121.0 early.

Use this gate **serially for each commit**, after focused green. Stage only the task paths and applicable docs with `git add -p` and explicitly add named new files. Use the task's quoted commit subject for `subject`.

```sh
set -e
cargo check --release -p brain &&
cargo fmt --all -- --check &&
cargo test --release &&
cargo clippy --release --all-targets -- -D warnings &&
git diff --check || exit 1
git add Cargo.toml Cargo.lock
git diff --cached --check
git diff --cached --stat
git commit -m "${subject:?set the task commit subject}"
```

Stop on any failure. Never commit a failing characterization. Retain the unmodified historical installer inputs until Task 23. Compile new layout readers against explicit fixtures via internal layout parameters, keeping production writers on the legacy selection. For a staged unit with no caller yet, link the whole new module under `#[cfg(test)]` in its parent and lift that gate when its first production consumer lands. Exercise the same source in release tests. No branch that silently falls back after failed trust validation. No merge, push or publication in these tasks.

### Keep intermediate revisions buildable

- **Freeze the writer contract.** In Task 6 separate installed legacy bytes from the in-development `scripts/` sources using the frozen assets. In Tasks 7–22 test the target layout using an explicit fixture installer and compile both readers. Route the existing layout to the incumbent runtime while the target path is being assembled. Move adapter changes that depend on private templates behind the target reader until activation. Never trust a layout switch supplied by an environment variable or a workspace. In Task 23 enable new launches only after successful reconciliation, reject unexpected legacy layouts at launch and keep old templates solely for recognition and downgrade.
- **Move tests with their interfaces.** As each new guard lands, update `src/agent/adapter_tests/instructions.rs`, `src/agent/controller/instructions_tests.rs`, `tests/agent_access_adapter.rs`, `tests/agent_characterization.rs`, `tests/workspace_capabilities/support.rs` and `src/tui/app_brain/tests/fixtures.rs` as affected. Replace positional `configured-prefix` sentinels with valid literal option/value pairs. Fixtures must install exact source bytes before exercising the real facade. Use injected runners in unit tests and compiled disposable frontend fixtures in process tests when an opaque shell fixture would now be rejected. Keep all negative cases. Never exempt test paths in production.
- **Keep process checks green.** Task 4 changes the runner contract. Move callers in `src/agent/claude/instructions.rs`, `src/agent/codex/instructions.rs`, `src/agent/opencode/instructions.rs`, `src/agent/opencode/probe/runner.rs` and `src/agent/pi/probe.rs` in that commit, including their environment and cwd arguments. Move the overflow expectation in `src/agent/opencode/probe/tests.rs` then. Preserve their capability semantics until the relevant adapter task.

## Implementation

### Task 1: Build a hermetic PTY and model fixture

**Create** `scripts/check_m1_trust.py`, `tests/fixtures/m1/isolated.py`, `tests/fixtures/m1/terminal.py`, `tests/fixtures/m1/model.py`, `tests/fixtures/m1/test_fixture.py`. **Read** `tests/support/workspace_startup_support.rs`, `tests/opencode_smoke.rs`, `tests/pi_acceptance.rs`.

- [ ] Add a unittest named `test_no_input_or_ambient_secrets`. Start a canary child with a test secret in the parent, check that stdin is a controlling terminal, poll for input and emit the secret if leaked. Start with inherited environment to witness failure under `python3 -B -m unittest discover -s tests/fixtures/m1`.
- [ ] Implement the child context with `tempfile.TemporaryDirectory`, isolated HOME, XDG roots, tmp, synthetic registry, random ports and an explicit tool PATH. Use `pty.fork()`, `os.execve`, `select` and monotonic timeouts. Set terminal geometry, drain both streams, bound the screen buffer and reap process groups in `finally`. Keep raw bytes only in disposable memory. A terminal query may receive a protocol response, never an approval or newline. Reject non-loopback endpoints and run under a network deny rule allowing loopback only. Test denied outbound access before starting any frontend.

```python
# terminal.py, child after pty.fork()
os.chdir(root)
os.umask(0o077)
os.execve(str(executable), [str(executable), *args], child_env)
# test_fixture.py, after decoding only the canary's synthetic report
self.assertEqual(report, {"tty": True, "input_bytes": 0, "secret": False})
```

- [ ] Red then green `test_exact_turn_only`. Serve deterministic Anthropic Messages, OpenAI Responses and chat-completions streams on loopback using `ThreadingHTTPServer`. Match a fresh synthetic nonce, count only the matching turn, return the matching answer once, reject unrelated requests by default. Exercise tool-call and final-text frames separately. Keep counters, elapsed time and equality booleans only. Require test-only credentials and frontend-native fixture configuration. Never copy a host profile. Re-run unittest discovery and commit `test: isolate M1 frontend PTYs and model streams`.

### Task 2: Capture both OpenCode failures before changing the adapter

**Create** `tests/fixtures/m1/opencode_native.py`, `tests/fixtures/m1/registry.py`. **Modify** `scripts/check_m1_trust.py`. **Read** `scripts/opencode_brain_plugin.js`, `tests/fixtures/opencode/plugin_harness.js`, `tests/opencode_plugin.rs`.

- [ ] Resolve `opencode` with `shutil.which` on the supplied PATH. Run `python3 -B scripts/check_m1_trust.py --native-controls opencode` on 1.19.5. Create a real conversation against the fixture, save its exact root ID privately, close, then resume with a new terminal marker. Use separate seeded sessions for full and mini. Capture the failing positive assertions independently.

```python
# Each result contains only facts from this attempt.
assert full["new_requests"] == 1           # RED on 1.19.5, observed zero
assert mini["accepted_before_stop"]        # RED even with one answer
```

- [ ] Record counts and event order using a fixture-only event recorder in this **native control**. Require history loaded, no trust banner and no new request in full mode, and user message plus marker before `session.updated` with revision-one completion lacking acceptance in mini. Validate the loopback model with a successful fresh turn first. Keep the two failures as named negative controls and sanitized replay inputs, never success criteria for Brain. Preserve a frozen pre-change plugin for reproduction using the historical asset from Task 6 once available.
- [ ] Red then green a cold/warm control. Simulate a hanging npm request and a fast 404 for `@opencode-ai/plugin` on a disposable loopback registry. Record dependency requests separately from trust screens. Compare pure discovery against non-pure explicit loading. The control command exits zero only for the two characterized failures and working positive control. Rerun and commit `test: characterize ignored OpenCode resumes and missed acceptance`.

### Task 3: Parse once before running any configured command

**Modify** `src/agent/direct_command.rs`, `src/agent/direct_command/tests.rs`, `src/agent/registry.rs`, `src/agent/mod.rs`, `src/session/mod.rs`, `src/session/tests.rs`. **Create** `src/agent/direct_command/options.rs`, `src/agent/direct_command/prefix.rs` and `src/agent/direct_command/options/tests.rs`.

- [ ] Red `cargo test --release --lib direct_command::` with literal data that resembles a flag, then invalid commands whose executable writes a canary. Exercise both split and attached forms and single/double quoted values. Introduce `parse_launch(kind, raw) -> Result<LiteralCommand, AgentError>` over `parse_words`.

```rust
assert!(parse_launch(AgentKind::Pi, "pi --model '--approve' -na").is_ok());
for raw in ["pi --", "pi -a", "pi --model", "pi x", "sh -c 'pi'",
            "BRAIN_LIFECYCLE_DIR=x pi", "BRAIN_OPENCODE_RESUME_ID=x pi",
            "env BRAIN_LIFECYCLE_DIR=x pi", "pi $(touch sentinel)"] {
    assert!(parse_launch(AgentKind::Pi, raw).is_err());
}
struct LiteralCommand {
    assignments: Vec<(String, String)>,
    executable: std::path::PathBuf,
    args: Vec<String>,
}
```

- [ ] Give each registration a grammar of aliases, arity, attached-value rules, repeatability and ownership. Consume values before examining another option. Normalize equivalent singletons, preserve ordered repeatables and original literal data. Reject unknown arity, missing values, duplicate conflicts, positional prompts/subcommands, root/session overrides, early delimiter, expansion, shell/interpreter/eval wrappers, launcher indirection and assignment smuggling. Reject raw control bytes before trimming. Reject options that change the config after inspection.
- [ ] Permit only characterized non-authority prefix assignments. Reject loader/interpreter injection, PATH/HOME changes, all `BRAIN_*`, `OPENCODE_CONFIG_CONTENT` and conflicting selectors including aliases through `env`. Resolve trusted executable paths once, accept quoted absolute paths and verified literal argument-forwarders. For shell forwarders allow only a parsed single `exec` of a pinned native target with literal fixed options and terminal `"$@"`, expand statically and run the resulting contract in isolation. Reject conditional, dropping or reordering wrappers. Preserve advisory evidence for wrappers. Keep test doubles in injected runners or real isolated test executables, never production filename exemptions.
- [ ] Route the compatibility builder `build_llm_command` through the same parser and `shell_quote` once for data. It stays pure and cannot confer trust. Test `cargo test --release --lib session::tests` and repeat the focused command. Commit `refactor: classify literal frontend commands before execution`.

### Task 4: Bound probes, stdio and cancellation under one clock

**Modify** `src/agent/command_probe.rs`, `src/agent/command_probe/tests.rs`. **Create** `src/agent/command_probe/budget.rs`, `src/agent/command_probe/io.rs`, `src/agent/command_probe/process_tests.rs`.

- [ ] Red `cargo test --release --lib command_probe::` with valid JSON followed by excess bytes, then a direct child exiting while a descendant holds a pipe. Existing capture discards overflow. Require rejection, group termination, closed descriptors and a reaped direct child.
- [ ] Add a copyable `Budget` with an immutable absolute end and cancellation handle passed separately. Compute one remaining-authority instant from a fresh trusted wall-clock sample and monotonic now. On reauthorization shorten only. Reject zero time before starting a process.

```rust
fn stage_end(now: Instant, end: Instant, authority: Instant, cap: Duration) -> Option<Instant> {
    let stop = end.min(authority).min(now.checked_add(cap)?);
    (stop > now).then_some(stop)
}
assert_eq!(stage_end(now, now, later, Duration::from_secs(2)), None);
```

| Execution | Time cap | Maximum **each** stream |
| --- | --- | --- |
| Version, help, simple availability | 2 s | 32 KiB |
| Auth status | 5 s | 32 KiB |
| Inventory, model list, session discovery, other instruction inspection | 5 s | 1 MiB |
| OpenCode config or isolated execution | 15 s | 1 MiB |
| Entire preparation starting before first check | 30 s or remaining authority, whichever is smaller | No truncation |

- [ ] Replace shell interpolation in `ShellProbeRunner::run_probe_inner` with `Command::new` on resolved argv, `env_clear`, selected cwd, null stdin and `process_group(0)`. Only finite Codex RPC gets piped stdin. Use safe nonblocking nix polling with deadline and cancellation, count cumulative bytes including notifications, stop on invalid UTF-8, read/write error or cap+1. Bound writes, EOF, exit and cleanup even after leader exit. Kill the owned group on all exceptional paths and at RPC close, reap without blocking the event loop. Never log output. Reproduce hung stdin, trickle, flood either stream, unclosed pipe, cancellation and successive 15 s stages with a fake clock. Rerun green and commit `fix: bound frontend probes and process cleanup`.

### Task 5: Separate safe probes from effective launch settings

**Create** `src/agent/preflight.rs`, `src/agent/preflight/layers.rs`, `src/agent/preflight/cache.rs`, `src/agent/preflight/tests.rs`. **Modify** `src/agent/mod.rs`, `src/agent/registry.rs`, `src/agent/claude/probe.rs`, `src/agent/opencode/probe.rs`, `src/agent/pi/probe.rs`, `src/command/tasks.rs`, `src/tasks/doctor/mod.rs`, `tests/doctor_integration.rs`.

- [ ] Red `cargo test --release --lib preflight::` and `cargo test --release --test doctor_integration`. Install sentinel writers as a project hook, ancestor plugin, MCP server, settings helper, explicit extension and catalog command. Test version/help, model, history, instructions, doctor and launch separately. Assert zero sentinel invocations even on a later rejected request.
- [ ] Define `Preflight` holding `LiteralCommand`, canonical root and UUID, executable identity, `Budget`, cancellation, validated policy layers and positive build facts. Give registry compatibility callbacks the context. Version/help use a fresh empty cwd **and** HOME/XDG, no project inputs. Project-sensitive reads use validated home/profile/root and the adapter's isolated projection. Strip launch identity, response paths, skill tokens, loader env, arbitrary hooks and credentials before all probes. Never run unvalidated settings just to discover effective settings.

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission { Preserve, Isolate, Refuse }
fn admission(denied: bool, grants_code: bool, safely_excludable: bool) -> Admission {
    match (denied, grants_code, safely_excludable) {
        (true, _, _) | (false, true, false) => Admission::Refuse,
        (false, true, true) => Admission::Isolate,
        _ => Admission::Preserve,
    }
}
assert!(matches!(admission(true, false, true), Admission::Refuse));
```

- [ ] Build the static layer inventory before any context-sensitive process. Include user, managed, repo/worktree/ancestor, project, local, profile, env and CLI overrides, relative paths resolved against the correct source. Reject duplicate JSON keys recursively with a serde visitor, malformed/unknown active code sources, unresolved includes, unsafe substitutions, disabled lifecycle, explicit distrust, policy conflicts and newly activated executable content. Isolation must retain every restriction. Compare the effective projection with the planned one. Unsupported source precedence means refusal. Recheck the full input set including formerly absent files.
- [ ] Cache only successful executable capability reports keyed by normalized argv including prefix, resolved file identity (device/inode, metadata and digest), forwarder target chain and exact version. Use per-key single-flight coordination with cancellable, budgeted waits. Never hold a process-wide cache mutex during IO. No cache of policy, models/auth, hooks, history, claims or errors. Test replacement at the same path, failure then repair, profile change and same binary with changed settings. Repeat both commands and commit `fix: isolate compatibility checks from project execution`.

### Task 6: Share exact installation and health contracts

**Modify** `src/agent/registry/contract.rs`, `src/agent/registry.rs`, `src/agent/mod.rs`, `src/command/server/receiver/hooks.rs`, `src/tasks/doctor/frontend.rs`, `tests/hook_integration/contracts.rs`, `tests/doctor_integration.rs`. **Create** `src/agent/registry/events.rs`, `src/agent/registry/events/tests.rs` and historical files below.

- [ ] Red `cargo test --release --test doctor_integration` with a shell prefix ending in the correct filename, then matcher, async mode, wrong event, wrong source, disabled, duplicate and extra-handler cases. Health must agree with launch. Preserve independently authorized separate entries.
- [ ] Move canonical rendering from `claude_project_dir_command` and `portable_root_command` into shared builders with `Layout::{Legacy,Private}`. Use one table for exact source, group structure, type, arguments, timing, matcher, multiplicity and enabled checks. Keep the old direct-use guard and legacy fallback only for old launches. New Brain launches always bind a nonempty absolute private directory.

```text
SessionStart     agent_session_start_hook.py
Stop             agent_session_stop_hook.py
UserPromptSubmit receiver_observation_bridge.py
PostToolUse      receiver_observation_bridge.py
Legacy Claude base  ${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks
Legacy Codex base   ${BRAIN_ROOT}/.brain/hooks
Private Codex example
test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/agent_session_start_hook.py"
```

- [ ] Define the three static bridge installations once, combine them with adapter-specific installations in `lifecycle_installations` and keep unique IDs for setup rollback. Replace `HealthCheckExpectation::Hook` suffix logic, including `primary_session_check`. Use a closed allowlist of exact historical templates for repair only. Freeze the baseline assets **before any script edits** for downgrade and identification.

```sh
mkdir -p src/startup_migration/assets/m1
for file in agent_session_start_hook.py agent_session_stop_hook.py receiver_observation_bridge.py opencode_brain_plugin.js pi_brain_extension.ts
do
  git show "289658868b042457706f1438316fd82da51d4b00:scripts/$file" > "src/startup_migration/assets/m1/$file" || exit 1
done
cargo test --release --test hook_integration
cargo test --release --test agent_registry_boundary
```

- [ ] Point native negative controls to the frozen plugin. Check idempotence, unchanged unrelated settings and inert direct use, rerun doctor green and commit `refactor: share exact managed event contracts and freeze prior assets`.

### Task 7: Pin lifecycle files to opened workspace objects

**Create** `src/agent/preflight/files.rs`, `src/agent/preflight/files/tests.rs`. **Modify** `src/agent/preflight.rs`, `src/tasks/doctor/frontend.rs`. **Read** `src/agent/observation/snapshot/file.rs`, `src/access/artifact.rs`.

- [ ] Red `cargo test --release --lib preflight::files::` with swapped ancestors, symlinks inside and outside the root, a hard link, FIFO, directory, replacement during read, in-place mutation and a path replaced following a successful launch. Assert no blocking and no outside writes.
- [ ] Canonicalize the workspace anchor once, verify its manifest UUID and opened directory identity, then walk relative normal components using safe `nix::fcntl::openat` and descriptor guards following the snapshot reader. Reject writable untrusted ancestors, unexpected owners, nonregular or multiply linked leaves, escapes and ambiguous aliases. Compare opened facts before and after bounded reading plus a fresh anchored lookup. Compare actual bytes to `LifecyclePayload::StaticFile`. Save identities and bytes in `VerifiedInputs` for the final recheck.

```rust
let directory_flags = OFlag::O_DIRECTORY | OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
let file_flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
assert_eq!(actual.as_slice(), bundled.as_bytes()); // test oracle, reject mismatch in production
```

- [ ] Cover alias of an approved root versus alias of a child, same-size replacement, workspace UUID rebound and non-Unix inability to establish confinement. Use the same check in doctor. Rerun focused tests and `cargo test --release --test doctor_integration`. Commit `fix: verify managed inputs through confined descriptors`.

### Task 8: Own private snapshots and reap conservatively

**Create** `src/agent/controller/bundle.rs`, `src/agent/controller/bundle/owner.rs`, `src/agent/controller/bundle/tests.rs`. **Modify** `src/agent/controller/mod.rs`, `src/pty_pane.rs`, `src/workspace/paths.rs`. **Read** `src/startup_migration/live/scan.rs`.

- [ ] Red `cargo test --release --lib controller::bundle::`. Prepare two launches for one UUID, replace a source after reading, fail one spawn, keep the other live. Verify distinct private bytes, mode and cleanup without following injected links.
- [ ] Add `LaunchBundle` under `WorkspacePaths::cache_dir().join("launches").join(random_uuid)`, outside the synced root. Use confined exclusive creation, 0700 directories and 0600 files. Copy verified bytes, including Stop's sibling and only the selected adapter. Never persist credentials. Hold an owner lock and record process start identity and launch nonce before spawn. Expose the PTY child PID through a neutral optional `AgentTransport` method, capture its exact birth identity and track the process group. Write ownership atomically. Treat an interrupted spawn window as uncertain.

```rust
#[derive(PartialEq, Eq)]
enum Life { Gone, Live, Unknown }
fn may_reap(locked: bool, owner: Life, child: Life) -> bool {
    !locked && owner == Life::Gone && child == Life::Gone
}
assert!(!may_reap(false, Life::Gone, Life::Unknown));
```

- [ ] Test normal confirmed exit, cancellation before spawn, shutdown error then success, PID reuse, malformed owner, a live peer with expired heartbeat, dead parent with live child and both gone. Traverse only recognized entries by descriptor. Unlink validated data mappings as links, never descend into native stores. Keep uncertain bundles and ownership pending. Rerun focused green. Commit `refactor: give launch snapshots explicit process ownership`.

### Task 9: Introduce one controller preparation and spawn path

**Create** `src/agent/controller/preparation.rs`, `src/agent/controller/preparation/tests.rs`. **Modify** `src/agent/controller/mod.rs`, `src/agent/controller/test_support.rs`, `src/agent/controller/tests.rs`, `src/agent/frontend.rs`, `src/agent/hooks.rs`, `src/agent/session.rs`, `src/session/mod.rs`, `src/access/mcp/runtime.rs`, `src/agent/adapter_tests/contract.rs`, `src/pty_pane.rs`.

- [ ] Red `cargo test --release --lib agent::controller::`. Construct the same UUID with a different root, foreign actor/channel, invalid plan, injected hook metadata or capability context and expect `AgentError::ContextMismatch` with no probe or spawn. Count availability calls during input, screen, resize, observe, liveness and shutdown. Require zero external processes on those paths.
- [ ] Add a single-use `Preparation` owned by `AgentController`. Start it before availability or resume lookup and pass its `Preflight` through adapter checks, `LaunchRequest::prepare_instructions`, capability materialization and `launch_spec`. Carry `VerifiedInputs`, `LaunchBundle`, request and `LaunchSpec` in an owned `PreparedLaunch`. Keep synchronous `launch` for facade callers by driving these same stages. Use immutable workspace, actor, channel, frontend, role, instance and exact native ID, revalidate prior to claim and spawn. Reject foreign or duplicate metadata keys. Keep `env_for_skill_session` free of DB authority.

```text
begin -> check context/command/layers -> capabilities and native resume evidence
      -> verify files -> prepare private adapter settings -> compose LaunchSpec
      -> revalidate authority, identities, effective inputs and 96 KiB budget
      -> transport.spawn -> revalidate -> retain bundle until confirmed exit
failure before spawn -> rollback exact generated artifacts once
failure after spawn  -> stop exact child -> confirmed cleanup or pending ownership
```

- [ ] Strip both reserved bindings from ambient input. Set `BRAIN_LIFECYCLE_DIR` only from a bundle and `BRAIN_OPENCODE_RESUME_ID` only from the validated resume branch in Task 17. Never supply these to probes or unrelated subprocesses. Check the canonical cwd and ordered argv. Reject changed executables, configs and directory membership at the final barrier. Require pinned sources, excluded mutable discovery or native hash binding across spawn. Refuse if a late swap could still execute unverified project content.
- [ ] Red `cargo test --release --test workspace_capabilities` with two controller launches sharing a UUID. Fail the second after materialization and check the first can still read its selected skills and MCP input. Existing `cleanup_workspace_capabilities` removes the entire workspace capability directory. Replace launch rollback's broad deletion with ownership of only newly created generations and per-launch MCP inputs. Keep unrelated workspace repair separate. Compare the original `EnforcementEvidence` from `src/access/enforcement.rs` with the delivered plan, including advisory wrappers and missing capabilities.
- [ ] Use test-only barriers before and after transport spawn. Assert one rollback for oversize, adapter failure, transport failure or authority loss, no rollback of another instance and no cleanup after uncertain shutdown. Remove prompt byte samples from `queue_after_active_turn` logs. Update `tests/agent_and_tui_logging.rs` and run `cargo test --release --test agent_and_tui_logging`, `cargo test --release --test agent_characterization` and focused green. Commit `refactor: bind launch preflight and rollback to AgentController`.

### Task 10: Resolve Claude settings without increasing permissions

**Create** `src/agent/claude/settings.rs`, `src/agent/claude/settings/tests.rs`. **Modify** `src/agent/claude.rs`, `src/agent/claude/instructions.rs`, `src/agent/claude/probe.rs`, `src/agent/registry.rs`, `src/agent/adapter_tests/claude_instructions.rs`, `tests/fixtures/claude/fake_claude.sh`, `tests/fixtures/claude/claude`.

- [ ] Red `cargo test --release --lib claude`. Separate minimum `2.1.196` for `prompt_id` from the exact `2.1.345 (Claude Code)` private-profile build gate. Reject missing snapshot-off help, multiline and unknown versions with a supported-build remedy. Update registry tests that currently accept arbitrary newer builds.
- [ ] Resolve `--settings` JSON or files relative to the root and `--setting-sources` using original precedence and exclusions. Carry restrictions, user-selected MCP settings, previously authorized options and append content. Select one explicit verified hook set, suppress project discovery via user-only sources when safe, omit any previously excluded user source. Block disabled hooks, managed-only conflicts, newly admitted MCP/helper/plugin content, `--bare`, `--safe-mode` or loss of a denial. Fail when a required secret-bearing settings source cannot remain at its native source. No secret in an overlay or command diagnostic.
- [ ] Test and apply the bypass decision separately from folder trust. Keep `--system-prompt-snapshot off`, `--append-system-prompt`, `--strict-mcp-config` and policy composition once.

```rust
fn acknowledge_bypass(selected: bool, forbidden: bool) -> Result<bool, &'static str> {
    if selected && forbidden { return Err("permission mode denied"); }
    Ok(selected)
}
assert_eq!(acknowledge_bypass(false, false), Ok(false));
assert!(acknowledge_bypass(true, true).is_err());
```

- [ ] Plain `claude` and allow-only mode omit the acknowledgement. Only the already selected default `--dangerously-skip-permissions` or effective `--permission-mode bypassPermissions` may set `skipDangerousModePermissionPrompt: true`. Test conflicting sources, duplicate aliases, plain and default PTY screens independently. Repeat green and commit `fix: preserve Claude settings and permission intent`.

### Task 11: Bind Claude trust to its native store and history

**Create** `src/agent/claude/profile.rs`, `src/agent/claude/auth.rs`, `src/agent/claude/profile/tests.rs`. **Modify** `src/agent/registry.rs`, `src/agent/claude.rs`, `src/agent/claude/session_registry.rs`, `src/agent/claude/transcript.rs`, `src/agent/adapter_tests/claude_resume.rs`, `tests/workspace_capabilities/frontend_claude.rs`.

- [ ] Red `cargo test --release --lib claude::profile::`. Create two roots with aliases, a refused record and a default store fixture whose nonempty override selects a different identity. Assert private profiles contain only one canonical project, fresh non-secret onboarding/theme allowlist and no account metadata. Refuse a home-root workspace, forbidden profile selector, logged-out or unfinished onboarding.
- [ ] Resolve native config **before** overlay. Point the registry constructor and Claude's transcript/claim readers at its validated `projects` and `sessions`. Map only those data directories into private `CLAUDE_CONFIG_DIR`, verifying source and target identity. Never link the profile or settings file. Use the platform's observed default selector only for the default macOS native store on the characterized build. Preserve an explicit authorized selector byte for byte, including empty versus absent. Reject unproved alternatives.

```rust
let profile = serde_json::json!({
    "projects": { (canonical_root): {"hasTrustDialogAccepted": true} }
});
assert_eq!(profile["projects"].as_object().unwrap().len(), 1);
// Child only, when the native default macOS selector has been proved.
let selector = ("CLAUDE_SECURESTORAGE_CONFIG_DIR".to_owned(), String::new());
```

- [ ] Run bounded read-only `claude auth status --json` in native and prepared contexts without project code, output logging, model calls or source writes. Compare signed-in state, auth method, provider and comparable identity fields. The host probe proved status parity only. Require the same authorized native store independently. Enforce organization restrictions from all effective sources, reject mismatch, ambiguous store or unverifiable required organization even when status matches. Missing optional account fields alone cannot establish account equality. Never copy identity metadata to satisfy the check.
- [ ] Test both profiles see the same live claim and history, with separate trust, source hashes unchanged after cleanup and no credential files. Rerun focused tests plus `cargo test --release --test workspace_capabilities`. Commit `fix: isolate Claude workspace trust with native identity checks`.

### Task 12: Characterize Codex inventory and policy layers

**Create** `src/agent/codex/probe.rs`, `src/agent/codex/inventory.rs`, `src/agent/codex/inventory/tests.rs`, `tests/fixtures/codex/inventory.py`. **Modify** `src/agent/codex.rs`, `src/agent/codex/instructions.rs`, `src/agent/registry.rs`, `src/agent/mod.rs`, `tests/fixtures/codex/fake_codex.sh`, `tests/doctor_integration.rs`, `docs/architecture.md`, `Cargo.toml` and `Cargo.lock`.

- [ ] Red `cargo test --release --lib codex::inventory::` and the registry test currently asserting no Codex probe. Add one exact successful `codex-cli 0.178.0` fixture and a failing unknown build. Capture the exact response shapes from an isolated installed binary before writing decoders. Strip paths, keys and hashes from retained evidence, substitute deterministic fixture values.
- [ ] Plan for `toml_edit` 0.22 with parse/display support for lossless key handling and inline table serialization. Verify the selected release supports the repository toolchain and document why hand-parsing quoted keys and mixed profile tables would be unsafe. Parse CLI `-c` / `--config` overrides as data. Inspect effective `CODEX_HOME`, selected profile, user/managed policy, repository ancestors, worktree and cwd before granting any root trust. Reject distrust, disabled hooks, hidden policy loss, inherited trust that would enable an unrelated layer, new MCP/app/plugin/shell helpers or ambiguous configuration.
- [ ] Implement bounded newline-delimited local `codex app-server` stdio. Send the next frame only after validating the preceding correlated reply. Use the tested build's `hooks/list` request shape and check the returned cwd selection against the canonical root.

```rust
let initialize = serde_json::json!({"id":1,"method":"initialize","params":{
    "clientInfo":{"name":"brain","version":env!("CARGO_PKG_VERSION")},
    "capabilities":{"experimentalApi":true}}});
let initialized = serde_json::json!({"method":"initialized"});
let inventory = serde_json::json!({"id":2,"method":"hooks/list","params":{"cwds":[root]}});
assert_eq!(inventory["params"]["cwds"][0], root);
```

- [ ] Validate effective config readback and hook provenance. Refuse unexpected RPC requests, duplicate or missing IDs, unknown result shapes, relevant warnings/errors, ambiguous sources, disabled handlers or missing hashes. Terminate all probe descendants before returning. Require `mcp list --json` and tagged `debug prompt-input` even for compatibility, with existing MCP and integration suppression on the instruction probe. Keep the same safe prefix, profile and cwd. Update the three-entry `compatible_frontends` fixture in `tests/doctor_integration.rs` to four and replace the negative registry expectation for Codex. Test executable overrides, denied helpers never invoked, hung writes, mixed notifications and redaction. Rerun `cargo test --release --lib agent::registry::` and `cargo test --release --test doctor_integration`. Commit `fix: verify Codex compatibility and effective hook inventory`.

### Task 13: Replace Codex blanket bypass with four scoped hashes

**Create** `src/agent/codex/trust.rs`, `src/agent/codex/trust/tests.rs`. **Modify** `src/agent/codex.rs`, `src/agent/codex/sessions.rs`, `src/agent/adapter_tests.rs`, `src/agent/adapter_tests/contract.rs`, `src/agent/adapter_tests/codex_instructions.rs`, `src/session/tests.rs`, `tests/workspace_capabilities/frontends.rs`, `docs/config.md`.

- [ ] Red `cargo test --release --lib codex` on the unconditional `HOOK_TRUST_FLAG`, then foreign pending, mismatched event source, conditional matcher, altered handler, disabled event, extra registration and missing hash. A trusted hash for changed script bytes still fails. Exercise already trusted approved user hooks without changing them.
- [ ] Serialize one merged `projects` inline table, preserving all fields and projects. Skip an already effective entry. Never use a dotted quoted root. Read back effective trust then inventory. Match only the four exact registry rows, source, key, synchronous timing and opened files. Merge only needed returned `currentHash` values into `hooks.state`. Re-inventory under all final overrides, confirm enabled and trusted, compare all non-Brain state and restriction fields before/after. Any extra trust or changed input fails.

```text
-c 'projects={"/fixture/a.b"={trust_level="trusted"}}'
-c 'hooks.state={"fixture-key"={trusted_hash="fixture-current-hash"}}'
resume 'fixture-session' -- 'fixture prompt'
```

- [ ] Remove unconditional bypass in both builder and launch. Consume a configured bypass only after proving equivalence for every enabled hook, otherwise refuse with removal/review guidance. Keep trust overrides before `resume`, existing sandbox/approval, developer instructions and capability overrides, exact rollout under the selected home and independent response ID. Test spaces, quotes, punctuation, duplicate table merges, changed second inventory and actual fresh/resumed isolated launches. Repeat green plus `cargo test --release --test workspace_capabilities`. Commit `fix: scope Codex trust to the exact project and verified hooks`.

### Task 14: Make pi decline discovery and load one private extension

**Modify** `src/agent/pi.rs`, `src/agent/pi/frontend_tests.rs`, `src/agent/pi/probe.rs`, `src/agent/pi/probe/tests.rs`, `src/agent/pi/sessions.rs`, `scripts/pi_brain_extension.ts`, `tests/fixtures/pi/extension_harness.js`, `tests/fixtures/pi/fake_pi.sh`, `tests/pi_acceptance.rs`, `tests/pi_extension.rs`.

- [ ] Red `cargo test --release --test pi_acceptance` on `-na --no-approve` and an equivalent `-e`, plus forbidden `-a`/`--approve`. Assert the exact extension runs once with discovery disabled and an unverified project extension never runs during a probe.
- [ ] Keep floor 0.84.1, all six help flags in `REQUIRED_FLAGS` and nonempty offline `PI_OFFLINE=1` model catalog under the 5 s bound. Exclude extensions from probe execution, use the same selected native model/history paths. Carry validated `PI_CODING_AGENT_DIR` and `PI_CODING_AGENT_SESSION_DIR` through the narrow environment. Do not export API keys. Verify the existing offline catalog environment is projected without exposing model credentials to the PTY. Replace equivalent managed paths with one private copy, keep independently authorized explicit extensions and literal values ordered, reject conflicting copies or unverified executable inputs.

```javascript
// In hookPath, after validating the absolute controller-owned binding.
const bundle = process.env.BRAIN_LIFECYCLE_DIR;
if (bundle !== undefined) return path.isAbsolute(bundle) ? path.join(bundle, name) : undefined;
// Continue with the existing guarded workspace lookup only when absent.
```

- [ ] Preserve `--session-id` fresh and resume, `--skill` paths, `--no-skills` where required, appended instructions and honest enforcement. Confirm the first-use creation warning is informational. Test the extension's minimal child environment, session switch, acceptance, eligible tool progress and settlement. Rerun focused and `cargo test --release --lib agent::pi::`, `cargo test --release --test pi_extension`. Commit `fix: deduplicate pi trust options and pin the lifecycle extension`.

### Task 15: Bound OpenCode discovery and prove explicit plugin execution

**Modify** `src/agent/opencode.rs`, `src/agent/opencode/session.rs`, `src/agent/opencode/config.rs`, `src/agent/opencode/instructions.rs`, `src/agent/opencode/probe.rs`, `src/agent/opencode/probe/runner.rs`, `src/agent/opencode/probe/tests.rs`, `scripts/check_opencode_compatibility.sh`, `scripts/opencode_brain_plugin.js`, `tests/fixtures/opencode/fake_opencode.sh`, `tests/opencode_compatibility_script.rs`. **Create** `src/agent/opencode/plugin.rs`, `src/agent/opencode/probe/fixture.rs`.

- [ ] Red `cargo test --release --test opencode_compatibility_script` with a fake returning valid JSON but no initialization marker. Red separately on session listing contacting npm, wrong effective schema, malformed version, missing help switches and stalled registry. Keep Task 4's overflow rejection under the larger config cap.
- [ ] Require version, `--agent`, `--session`, `--prompt`, JSON session-list and pure config/discovery capability. Run `session list --format json --pure` only after checking support. Preserve exact canonical non-child, non-archived, non-deleted matches, reject conflicting duplicate IDs. Keep `discover_once` scoped to one preparation. Use `debug config --pure` for instruction reads. Neither operation proves plugin execution.
- [ ] Merge an RFC 8089 absolute file URI, percent-encoding each non-unreserved path byte except separators. Normalize equivalent file paths and URIs once, retain unrelated authorized order/options, prompt, `--agent brain`, skill permissions, MCP entries and other compatible config. Reject conflicting plugin settings, foreign discovery that cannot be excluded, prefix overrides and launch-time `--pure` / `OPENCODE_PURE`. Preserve inherited `OPENCODE_DISABLE_PROJECT_CONFIG=1`. Never add `--auto`.

```javascript
// At verified plugin initialization, use the unique private directory only.
const dir = process.env.BRAIN_LIFECYCLE_DIR;
if (dir && path.isAbsolute(dir)) {
  fs.writeFileSync(path.join(dir, "ready"), "opencode\n", {flag: "wx", mode: 0o600});
}
```

- [ ] Resolve `hookPath` from the bundle with guarded legacy fallback, as in the pi contract. In an isolated compatibility fixture with disposable HOME, XDG, cwd and bundle, direct npm **only there** to a time-bounded 127.0.0.1 server returning fast 404, suppress nonessential downloads and require a real non-pure plugin initialization. Test `debug config` for execution, use an isolated non-pure PTY startup with no model turn if config inspection alone fails to initialize. Verify effective schema and canonical URI separately. Bound total fixture lifetime by remaining budget. Mirror checks in the shell script using literal argv without `sh -c` interpolation. Leave actual registry/provider settings intact. Classify dependency timeout separately from trust and load failure.
- [ ] Repeat green with `cargo test --release --lib agent::opencode::` and `sh scripts/check_opencode_compatibility.sh opencode` using PATH. Commit `fix: bound OpenCode discovery and verify explicit plugin startup`.

### Task 16: Reproduce and fix marker-before-update acceptance

**Modify** `tests/opencode_plugin.rs`, `tests/fixtures/opencode/plugin_harness.js`, `scripts/opencode_brain_plugin.js`, `scripts/receiver_observation_bridge.py`, `scripts/agent_session_stop_hook.py`, `tests/receiver_observation_bridge/producer_boundaries.rs`, `tests/stop_hook_actor/ordering.rs`. **Create** `tests/fixtures/opencode/early_marker.js`.

- [ ] Red `cargo test --release --test opencode_plugin early_marker`. Add `assert_harness_succeeds("early_marker")` and delegate a separate scenario using the existing SDK, helpers and real Python producer. Supply only the exact validated synthetic resume ID in the launch environment before `BrainPlugin` initializes. Unlike `resumedObservationScenario`, send the user and text first.

```javascript
await dispatch(plugin, messageUpdated({role:"user", id:"u", sessionID:"s"}));
await dispatch(plugin, partUpdated({type:"text", messageID:"u", sessionID:"s", text:marker}));
const facts = JSON.parse(fs.readFileSync(observationPath, "utf8"));
assert.equal(facts.phase, "accepted");
assert.equal(facts.session_id, "s");
await dispatch(plugin, updated({id:"s"}));
await dispatch(plugin, messageUpdated({role:"user", id:"u", sessionID:"s"}));
await dispatch(plugin, messageUpdated({role:"assistant", id:"a", parentID:"u", sessionID:"s"}));
await dispatch(plugin, idle("s"));
```

- [ ] Seed only `rootSessions` with `BRAIN_OPENCODE_RESUME_ID` when present. No artificial SessionStart. Reject wrong-session receiver traffic, invalidate a contradicted seed, retain bounded maps and child exclusion. Use per-session promise chains for event and tool handlers, keying from nested message/part session IDs as needed. Never evict an in-flight chain to allow overtaking. Clear current acceptance only on a genuinely new user turn or contradiction. Dedupe user/part events and ignore replay of superseded IDs.
- [ ] Red then green failed producer writes. `receiver_observation_bridge.py` currently reports process success on rejection unless `--require-write` is supplied. Pass that argument for receiver acceptance and progress, require successful durable snapshot and authorization before setting the accepted ID. Require exact token, instance, session and accepted turn under the producer lock for current OpenCode receiver Stop. Pass the correlated turn ID through `publish_completed_observation`. Retain the guarded historical behavior for old producers and nonreceiver completion.
- [ ] Red then green stale idle, prior assistant, wrong SDK session/directory, duplicate idle, child contradiction, missing marker, failed/unfinished assistant, tool before approval and idle racing a delayed write. Validate `client.session.get` and `messages`, require a completed eligible assistant matching the current accepted parent and observed assistant ID. Never scan history to infer acceptance. Publish exactly once, preserve manual turns and progress for the accepted parent only. Run `cargo test --release --test opencode_plugin`, `cargo test --release --test receiver_observation_bridge` and `cargo test --release --test stop_hook_actor`. Commit `fix: serialize OpenCode receiver acceptance before Stop`.

### Task 17: Select mini only for characterized prompted resumes

**Modify** `src/agent/opencode.rs`, `src/agent/opencode/probe.rs`, `src/agent/adapter_tests/contract.rs`, `src/agent/controller/preparation.rs`, `tests/opencode_acceptance.rs`, `tests/fixtures/opencode/fake_opencode.sh`, `tests/fixtures/opencode/capture_opencode.sh`, `tests/fixtures/m1/opencode_native.py`.

- [ ] Use `facade_passes_a_validated_resume_session_as_one_argument` as the literal argv control, with fake version 1.19.5 for prompted cases. Keep an uncharacterized feature-compatible version for the idle case.
- [ ] Repeat the native full-mode failure from Task 2, then red `cargo test --release --test opencode_acceptance` asserting one delivered prompt on a validated 1.19.5 resume. Require no seed on fresh, no mode change on idle resume and no seed derived from ambient state. Test uncharacterized versions even when help lists mini.

```rust
fn add_mini(version: &str, resume: bool, prompt: Option<&str>) -> Result<bool, &'static str> {
    if !resume || prompt.is_none_or(|text| text.trim().is_empty()) { return Ok(false); }
    match version {
        "1.19.5" => Ok(true),
        _ => Err("use OpenCode 1.19.5 for prompted resume"),
    }
}
assert_eq!(add_mini("1.19.5", true, Some("turn")), Ok(true));
assert_eq!(add_mini("1.19.5", true, None), Ok(false));
```

- [ ] Require actual mini support for that case. Normalize a compatible explicit mini once, preserve normal full UI otherwise. Set `BRAIN_OPENCODE_RESUME_ID` only from the authenticated scope's validated exact resume plan. Emit one `--session` and one `--prompt` as literal data, never `run`, recency, post-spawn injection or a screen-triggered resend.
- [ ] Repeat the real mini positive control with the current plugin in a private fixture alongside both frozen negatives. Require one new model request, accepted snapshot **before** Stop and one answer. Rerun focused green and `cargo test --release --test opencode_smoke`. Commit `fix: route validated OpenCode prompted resumes through mini`.

### Task 18: Gate current receiver answers on attempt evidence

**Modify** `src/tui/app_brain/receiver/active.rs`, `src/tui/app_brain/receiver/active/terminal.rs`, `src/tui/state/services.rs`, `src/state/receiver/store/completion/mod.rs`, `src/state/receiver/store/completion/lifecycle.rs`, `src/state/receiver/store/completion/transaction.rs`, `src/tui/app_brain/tests/receiver_durable_observation_composed.rs`, `src/tui/app_brain/tests/receiver_durable_answer_commit.rs`, `src/state/receiver/tests/completion_answer/transaction_integrity.rs`. **Read** `src/agent/observation/snapshot.rs` and `src/state/receiver/model/observation.rs`.

- [ ] Red `cargo test --release --lib receiver_durable_observation_composed`. Extend `one_app_poll_rebuilds_the_durable_cursor_and_commits_only_missed_boundaries_atomically` with a new case **without seeding prior acceptance**. Present an exact response and revision-one completion with absent acceptance. Assert no committed answer, binding or outbox. Then a terminal snapshot containing the original acceptance must commit it even on first poll.
- [ ] Add a neutral current-attempt requirement to the active completion path through `AppServices::complete_receiver_job_with_observation` in `src/tui/state/services.rs`. Preserve legacy APIs and already committed duplicate lookup. In `transaction::complete` after `merge_completion_evidence` and before binding or answer writes, demand current attempt acceptance from stored or atomically merged facts. Lifetime acceptance alone cannot authorize recovery. Require the exact observation session and producer completion for current launches. Add a separate current-attempt entry on `Db` and pass `require_current_attempt: bool` into `transaction::complete` from that entry. Leave `Db::complete_receiver_job_with_binding` and historical replay behavior on the legacy path. Do not route a rejected current attempt back to that path. Never infer it from local time, a missing poll or a response file alone.

```rust
if require_current_attempt {
    anyhow::ensure!(merged.attempt_accepted.is_some(), "receiver acceptance missing");
}
```

```sh
rg -n 'fn complete_receiver_job_with_observation' src/tui/state
cargo test --release --lib completion_answer
cargo test --release --test agent_registry_boundary
```

- [ ] Keep raw provider names, revision and timestamp fields out of receiver dispatch. On missing evidence continue polling or bounded exit/reconciliation, never loop on a rejected artifact ahead of expiry. Preserve attempt and lifetime timestamps, lost-owner rejection, rollback on binding failure, FIFO and single delivery. Update `src/tui/app_brain/tests/receiver_durable_support.rs`, `src/tui/app_brain/tests/receiver_durable_producer_support.rs` and `src/tui/app_brain/tests/receiver_durable_producer_matrix.rs` so synthetic successes emit real acceptance. Keep explicit completion-only negatives. Run focused green and commit `fix: require current receiver acceptance before answer commitment`.

### Task 19: Poll manual and skill preparation without blocking the TUI

**Create** `src/agent/controller/pending.rs`, `src/tui/state/brain/pending.rs`, `src/tui/app_manual_session/pending.rs`. **Modify** `src/agent/controller/mod.rs`, `src/tui/state/brain.rs`, `src/tui/app_manual_session/mod.rs`, `src/tui/app_manual_session/launch.rs`, `src/tui/app_manual_session/lifecycle.rs`, `src/tui/app_manual_session/restore.rs`, `src/tui/app_brain/launch/session.rs`, `src/tui/app_brain/lifecycle.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/tui/runtime/tick.rs`, `src/tui/runtime/shutdown.rs`. **Test** `src/tui/app_brain/tests/manual_session/restoration.rs`, `src/tui/app_brain/tests/manual_session/failure_feedback.rs`, `src/tui/app_brain/tests/skill_session.rs`.

- [ ] Red `cargo test --release --lib manual_session::restoration`. Hold a probe behind a channel barrier with a bounded test timeout. Exercise tick, resize, focus, quit, close during preparation, restore order, repeated launch and stale arrival. Require a tick to return before releasing the barrier.
- [ ] Move slow controller-only work into a bounded, cancellable `PendingLaunch` with one owned result. Store it by generation and target in `BrainPanelState`. Split discovery and preparation where the TUI must authorize the next step. Use nonblocking polling and stage acknowledgements. No worker can authorize itself. Check synchronously only cheap already-validated evidence at spawn.

```rust
match result.try_recv() {
    Ok(prepared) => Some(prepared),
    Err(std::sync::mpsc::TryRecvError::Empty) => None,
    Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(AgentError::ContextMismatch)),
}
```

- [ ] Replace `launch_manual_session`'s immediate tab expectation with scheduled intent and a continuation for selection/error. Order restored Additional records by position, preserve Main fallback and current instance. Revalidate context, native locks and target before claiming. Perform current `spawn_manual_launch` registration and rollback only for this prepared request. Preserve an existing saved mapping on failed replacement. Never submit the pending initial prompt twice.
- [ ] Preserve skill sync gating, ephemeral environment, one-time signal and retirement on failure or close. Cancel and drain pending launches during shutdown without blocking heartbeats. Use deterministic test executors for existing synchronous fixtures and real blocked workers for responsiveness. Rerun focused, `cargo test --release --lib skill_session` and `cargo test --release --test tui_state_aggregates_architecture`. Commit `refactor: poll manual and skill launch preparation`.

### Task 20: Maintain receiver authority through asynchronous preparation

**Create** `src/tui/app_brain/receiver/preparation.rs`. **Modify** `src/tui/receiver/run.rs`, `src/tui/receiver/runtime.rs`, `src/tui/receiver/session.rs`, `src/tui/app_brain/receiver/mod.rs`, `src/tui/app_brain/receiver/dispatch.rs`, `src/tui/app_brain/receiver/launch.rs`, `src/tui/app_brain/receiver/resume.rs`, `src/tui/app_brain/receiver/launch_effects.rs`, `src/tui/app_brain/receiver/recovery_launch.rs`, `src/tui/app_brain/receiver/recovery_launch/effects.rs`, `src/tui/app_brain/receiver/recovery_launch/effects/activation.rs`, `src/tui/app_brain/receiver/shutdown.rs`. **Test** `src/tui/app_brain/tests/receiver_durable_slow_boundaries.rs`, `src/tui/app_brain/tests/receiver_recovery_spawn_authority.rs`, `src/tui/app_brain/tests/receiver_recovery_frontend_matrix.rs`.

- [ ] Red `cargo test --release --lib receiver_durable_slow_boundaries`. Use `ReceiverClock` and `install_launch_boundary_hook` for ordinary and recovery runs. Inject expiry, disabled intent, actor/root change, shutdown or store error at availability, native validation, materialization, claim, registration, prepare, spawn and activation. Check the failed stage never advances under stale authority.
- [ ] Add `DurableReceiverRun::Preparing` carrying the owned claim, identity, attachment guard, attempt kind, stage and pending handle. Renew the existing 30 s claim on ticks, keeping the original preparation end fixed. Gate each slow stage with fresh `authorize_receiver_owner_now` plus intent, generation and deadlines. Keep ingress, heartbeat and delivery ticking. Never move `ReceiverSessionRegistration<'_, AppServices>` across ticks. Complete slow work before obtaining the borrowed registration, then recheck and register in the same continuation. Lost registration invalidates the prepared plan. A policy/probe error in `resume::decide` cannot be downgraded to missing history.

```rust
// In the existing expired-claim fixture after advancing past authority.
assert!(app.brain.receiver_run_observations().is_empty());
assert!(transport.launch_specs().is_empty());
let job = db.receiver_job(accepted.job_id()).unwrap().unwrap();
assert_eq!(job.retry_count(), 0);
```

- [ ] Keep `prepare_receiver_launch`, registration, spawn, post-spawn ownership and durable commit in order. Capture time at actual spawn for the 90 s acceptance expiry, reauthorize at commit with a fresh timestamp. Do not reset the clock at allocation or readiness. Test launch-time versus post-spawn authorization time separately in `src/state/receiver/tests/launch.rs`. Preserve `RecoveryPreSpawnCleanup` and `RecoverySpawned` on ambiguity. Extend ordinary cleanup to retain controller, registration and bundle until termination is confirmed. A stale result cannot retry, release a peer or select a tab.
- [ ] Advance test clocks through 120 s launch, 90 s acceptance, five-minute progress and 30-minute absolute work boundaries in `src/state/receiver/tests/recovery_policy.rs`. Use `src/state/receiver/recovery_policy.rs` unchanged as authority for three ordinary attempts and one exact recovery. Exercise unavailable recovery history, delayed duplicate provider IDs and unrelated FIFO jobs. Run `cargo test --release --lib receiver_recovery`, `cargo test --release --test tui_receiver_dispatch_architecture`, `cargo test --release --test tui_receiver_runtime_architecture` and focused green. Commit `fix: retain exact receiver authority across pending launch stages`.

### Task 21: Bound initialization and classify failures

**Create** `src/agent/controller/readiness.rs`, `src/agent/controller/readiness/tests.rs`. **Modify** `src/agent/controller/mod.rs`, `scripts/agent_session_start_hook.py`, `scripts/pi_brain_extension.ts`, `scripts/opencode_brain_plugin.js`, `src/tui/app_manual_session/lifecycle.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/tui/app_brain/receiver/diagnostic.rs`, `src/tasks/doctor/frontend.rs`, `tests/hook_integration/lifecycle.rs`, `tests/receiver_observation_privacy.rs`.

- [ ] Red `cargo test --release --lib controller::readiness::`. Spawn with no signal, progress through 89,999 ms then 90,000 ms. Test an idle initialized OpenCode panel with no session, a skill without state DB authority, stale marker, foreign file, child exit, late success and duplicate initialization. No readiness marker accepts a job or closes a skill.
- [ ] Produce launch-local `ready` exclusively from the verified component. In Python validate a root event and launch binding before the skill's missing-store early return, keep normal attribution guarded. In pi signal after extension registration, in OpenCode after plugin initialization. Use one designated writer per frontend. For native resumed sessions that do not emit Start, require independently verified initialization, never fabricate a rotation. Validate marker owner, mode, directory, type and content on the controller. A previous session row alone is insufficient.

```rust
fn expired(started: Instant, now: Instant, ready: bool) -> bool {
    !ready && now.saturating_duration_since(started) >= Duration::from_secs(90)
}
assert!(!expired(started, started + Duration::from_secs(600), true));
```

- [ ] On timeout close only that child, show an actionable banner and retain ownership on uncertainty. Never time out an idle manual turn. Receivers use only their existing acceptance lease. Map closed error categories to frontend, phase, supported build or option and corrective action through doctor, themed UI and content-free logs. Distinguish missing auth, policy, changed bytes, dependency startup, unsupported version and absent event. Scan canary values across failures, debug output and logs. Rerun focused, `cargo test --release --test hook_integration`, `cargo test --release --test receiver_observation_privacy` and `cargo test --release --test doctor_integration`. Commit `fix: bound launch readiness and redact trust diagnostics`.

### Task 22: Prove reversible installation before registration

**Create** `src/startup_migration/prompt_free.rs`, `src/startup_migration/prompt_free/transition.rs`, `src/startup_migration/prompt_free/tests.rs`. **Modify** `src/startup_migration/mod.rs` (test-only module declaration), `src/command/server/receiver/hooks.rs`, `src/command/server/receiver/hooks/artifact.rs`, `src/command/server/receiver/hooks/json.rs`, `src/command/server/receiver/setup/transaction.rs`, `src/command/server/receiver/setup/transaction/tests.rs`, `src/command/server/receiver/hooks/tests_sections/atomic_installation.rs`.

- [ ] Red `cargo test --release --lib prompt_free::` on an exact baseline installation followed by up/up/down/down. Add mixed migration state, edited file, symlink, lock contention, simultaneous settings edit, interruption after each replacement and a conflicting second workspace. No mutation is allowed before all targeted inputs pass ownership checks.
- [ ] Implement `up(home: &Path) -> anyhow::Result<()>` over `lifecycle::ready_workspace_roots` and `down` over all affected registered roots. Stage under existing locks in deterministic order, recheck opened objects under lock, use same-directory exclusive temporary files, fsync and atomic publication. Include both plugin paths in setup rollback. Preserve unrelated JSON and plugin files. Validate exact frozen/current content and exact historical managed commands. Missing managed files may be created. Never rewrite arbitrary stale bytes. Ambiguity returns repair guidance before deletion.

```text
up    verify all -> stage private sources -> publish .brain/hooks/opencode_brain_plugin.js
      -> replace only managed event definitions -> retire exact .opencode/plugins/brain.js
down  verify all -> restore prior bridges, extension and .opencode/plugins/brain.js
      -> restore exact prior event definitions -> remove only owned new plugin
both  verify target -> release locks -> allow version stamp
```

- [ ] Test a crash between steps by reopening mixed recognized states. Resume idempotently with no duplicate effective registration. Preserve required shims, first-contact exclusions, history, state DB, pending jobs and unrelated settings. Refuse downgrade when a required root is unavailable or a live/uncertain launch depends on the layout. Exercise each adapter, doctor and rollback on staged target fixtures. Run `cargo test --release --lib atomic_installation` plus focused green. **No registration, epoch change or target-writing startup yet.** Commit `refactor: stage reversible managed lifecycle transition`.

### Task 23: Activate the 0.121.0 migration behind compatibility epoch 2

**Modify** `src/startup_migration/mod.rs`, `src/startup_migration/compat.rs`, `src/startup_migration/runner/mod.rs`, `src/startup_migration/runner/settle.rs`, `src/startup_migration/lifecycle.rs`, `src/startup_migration/receiver_lifecycle_observation.rs`, `src/startup_migration/skill_refresh.rs`, `src/main.rs`, `src/agent/registry/contract.rs`, `src/agent/controller/preparation.rs`, `src/startup_migration/prompt_free.rs`, `src/tui/runtime/builder.rs`, `src/tui/app_actions/triage.rs`, `src/command/server/receiver/hooks.rs`, `src/sync/v2/contact.rs`, `src/sync/args.rs`. **Create** `tests/startup_migration/prompt_free.rs`. **Update** `tests/startup_migration.rs`, `tests/live_updates/upgrade.rs`, `tests/live_updates/downgrade.rs`, `tests/doctor_integration.rs`, `tests/hook_integration/installer.rs`, `tests/sync_engine/fresh_join_startup.rs` and `tests/sync_engine/rehearsal/categorize_file.rs`.

- [ ] Red `cargo test --release --test startup_migration prompt_free` using `Fixture::new`, `Fixture::run` and `acknowledged_down("0.120.2")`. Test direct source invocation, upgrade across older versions, same-version reconciliation, patch upgrade, missing artifact self-heal, new workspace, first contact, target downgrade and deeper historical downgrade. Check both generated JSON files, all four commands and five assets. Pin absence of writes on help/version. Run old live guard tests **before** changing the epoch.
- [ ] After Tasks 1–22 pass, remove staging gates and register exactly the twentieth migration after `LIVE_UPDATES_VERSION`. Bump both version files to **0.121.0 in this commit**, update the runtime pin and its test, leave previous migration epochs and schema pins unchanged.

```rust
const PROMPT_FREE_VERSION: Version = Version::new(0, 121, 0);
// Append inside MIGRATIONS: [Migration; 20]
Migration {
    introduced: PROMPT_FREE_VERSION,
    compat_epoch: 2,
    up: prompt_free::up,
    down: prompt_free::down,
},
// compat.rs
pub const RUNTIME_COMPAT_EPOCH: u32 = 2;
```

- [ ] Fence **before** `run_with_refresh` can run the earlier `lifecycle::up` and `receiver_lifecycle_observation::up`. Use `live::scan_live_instances` and existing invocation/pending mechanisms on installer, source startup, explicit runs and settlement. Close the race under the startup lock, dropping the ordinary shared guard before acquiring exclusive for a transition, then re-read state and reacquire shared as in `settle_pending_at`. Block epoch 0/1 or unknown live consumers. Installer defers with pending state, ordinary blocked work reports exit 75 with close/retry instructions. Refuse live or pending downgrade before mutation. Same-epoch peers retain their files. Test direct source startup without pending metadata too.
- [ ] Ensure historical reconciliation, setup, missing-only joins, triage, doctor and TUI refresh cannot overwrite ambiguity, recreate auto-discovery or publish the new layout early. Route current target reconciliation through the exact transition once even on later patch upgrades where `runs_on_upgrade` skips its entry. Keep historical down paths pinned to frozen assets. Remove the staged test-only entry points, assert the same target implementation is linked in the release binary, and confirm the historical plugin is never implicitly discovered alongside the explicit URI. No new global cleanup. Reap abandoned launch bundles using Task 8's ownership checks. Keep sync transport behavior unchanged.
- [ ] Run `cargo test --release --test startup_migration`, `cargo test --release --test live_updates`, `cargo test --release --test install_script`, `cargo test --release --test hook_integration` and `cargo test --release --test sync_engine fresh_join_startup`. In live-update fixtures distinguish a true epoch-2 peer from simulated legacy epoch 1. Verify old binary retained on failed downgrade, no changes to saved sessions or jobs, pending settlement exactly once and no duplicate discovery. Commit `feat: activate scoped frontend trust and reversible lifecycle installation`.

### Task 24: Automate public Brain entry and simulated delivery

**Modify** `scripts/check_m1_trust.py`, `tests/fixtures/m1/test_fixture.py`, `docs/testing.md`. **Create** `tests/fixtures/m1/workspace.py`, `tests/fixtures/m1/profiles.py`, `tests/fixtures/m1/providers.py`, `tests/fixtures/m1/curl_stub.py`, `tests/fixtures/m1/evidence.py`, `tests/fixtures/m1/manual.py`, `tests/fixtures/m1/receiver.py`, `tests/fixtures/m1/negatives.py` and `tests/m1_harness.rs`. **Read** `tests/receiver_workspace_support/provider_request.rs`, `tests/receiver_workspace_isolation/durable_ingress.rs`, `src/server/provider.rs`, `src/skill_session/prompt.rs`, `src/cli/global.rs`.

- [ ] Red `python3 -B -m unittest discover -s tests/fixtures/m1` with a forged passing row containing no actual frontend turn, a leaked sentinel, a duplicate delivery and a completion-only snapshot. Reject all four. Register a regular release test in `tests/m1_harness.rs` running the offline unittest suite with null stdin. No real providers or installed frontend dependencies in default Cargo tests.
- [ ] Build a fresh disposable home per case with workspace schema 4, matching manifest, portable member, alias, disposable credentials, complete setup, daily triage off and sync disabled. Use registered workspace config or CLI, never a test-only production bypass. For each native build, generate its documented local model configuration in the fixture profile. Configure Claude's test provider at its native source, Codex's loopback model provider, OpenCode's compatible local endpoint and pi's offline model catalog. Use no login automation or host credential export. Resolve all real binaries from PATH before prepending the isolated curl stub. Validate the model stream without any production egress. If the build cannot use the fixture, report blocked with build and phase.
- [ ] Run the release executable under the controlling PTY with the argument vectors below. Wait for readiness before sending a manual prompt. Use Alt+L to focus the default right panel, Alt+H to return, Ctrl+P and **Start new brain session** for Additional, Ctrl+N for rotation, Ctrl+Q for orderly quit followed by relaunch (and separately exercise the actual **Restart brain** palette action using a controlled isolated executable in the fixture, never a host installation), and the configured skill palette label for a one-shot run. Send only ordinary user actions after readiness, abort on a trust prompt. For the skill, have the simulated model issue the permitted local completion tool call via the real one-time route. Test wrong token, correct token and replay.
- [ ] For receivers launch with `--with-receiver`, supply **zero keyboard input** from webhook through terminal outcome. Use loopback server status and signed `POST /sms` and `POST /email` with synthetic sender, destination and unique provider ID. Use Twilio HMAC-SHA1 over configured URL plus sorted fields and Resend HMAC-SHA256 over ID, timestamp and raw body per the existing fixture. Emulate email retrieval and delivery by intercepting `curl --config -` on fixture PATH, parse stdin privately, return valid response/status, count final answer, interim and failure notices separately. Allow only the exact fixture-local skill callback through to loopback. Never forward a provider request or retain its raw configuration.
- [ ] Hold model output until a read-only SQLite poll observes the current acceptance, then release a deterministic final answer. Interrupt before acceptance once via a controlled startup failure, then after durable acceptance by stopping only the measured fixture child, keeping its conversation. Let real recovery deadlines elapse, use fake clocks only in release tests. Check retries by original token and new instance, same native recovery, dedupe on replay, unrelated queued work and one committed transcript answer. Never edit a DB row to simulate public success.

```python
selectors = ("--claude", "--codex", "--open-code", "--pi")
args = [str(brain), "--workspace", selector, frontend_flag]
if receiver:
    args.append("--with-receiver")
# db is a read-only sqlite3 connection to the disposable workspace.
accepted, completed, answers = db.execute("""
    SELECT attempt_accepted_at_unix_ms, completed_at_unix_ms,
           (SELECT count(*) FROM receiver_deliveries d
            WHERE d.job_id=j.job_id AND d.response_kind='final-answer')
    FROM receiver_jobs j WHERE j.job_id=?
""", (job_id,)).fetchone()
assert accepted is not None and accepted <= completed and answers == 1
```

- [ ] Use a single expected-case generator shared by execution and coverage validation. Implement `--brain`, `--matrix all`, `--row` and `--results`, validate expected cases before success, reject skips and raw evidence, exit nonzero for any missing case. Write sanitized JSONL with exclusive creation and mode 0600 outside the repo. Rerun unittest discovery, `cargo test --release --test m1_harness` and a real smoke row using the command in Task 26 with `--row A02` instead of `--matrix all`. Commit `test: drive public Brain trust and delivery across four real frontends`.

### Task 25: Reconcile the nine living documents against the built code

**Modify** all nine paths below. Read `docs/README.md`, review the actual changed module graph and inspect diagrams, examples and claims beyond status tables. Make this final pass after the earlier same-commit updates.

- [ ] Run the following audit. Classify each hit as current behavior, explicit historical context or a stale claim. Check doc links and examples against the CLI and the tested adapters.

```sh
rg -n 'bypass-hook-trust|\.opencode/plugins/brain\.js|session list --format json|suffix|no-approve|prompt_id|compatibility epoch|AgentController' docs/{architecture,integrations,config,data-model,features,decisions,glossary,testing,adding-an-agent-frontend}.md
git diff --stat 289658868b042457706f1438316fd82da51d4b00 -- src scripts tests docs
```

| File | Reconcile and verify |
| --- | --- |
| `docs/architecture.md` | Controller flow, new submodules, async ownership, probe isolation/cache, lifecycle lock and epoch, TOML dependency and a dated change log of corrections. |
| `docs/integrations.md` | All four actual commands, supported versions, explicit loading, event order, runtime-only bindings, private source paths and old-client behavior. |
| `docs/config.md` | Defaults, compatible options, refusals, profile and store selection, no new durable knobs. |
| `docs/data-model.md` | UUID cache, cleanup proof, launch/response identity, attempt versus lifetime acceptance, unchanged DB and receiver schemas. |
| `docs/features.md` | Manual, skill and unattended behavior, honest access limits, deadlines, failure messages and remedies. |
| `docs/decisions.md` | Narrow trust rationale, rejected broader permissions, auth evidence limits, OpenCode regressions, migration ordering and rollback. |
| `docs/glossary.md` | Workspace trust, verified lifecycle, readiness, launch, acceptance, progress, completion and delivery as distinct terms. |
| `docs/testing.md` | Pinned matrix, PATH prerequisites, sanitized rerun commands, cold timing and explicit real versus simulated evidence. |
| `docs/adding-an-agent-frontend.md` | Registry, command grammar, compatibility, inventory, evidence, readiness, migration and negative-test obligations. |

- [ ] Repeat the audit and run `cargo test --release --test workspace_docs` plus `cargo test --release --test agent_registry_boundary`. No current assertion of broad hook bypass, mutable managed discovery, version-only trust or suffix-only verification may remain. Commit `docs: reconcile M1 launch contracts and acceptance procedure`.

### Task 26: Verify every acceptance row from the public entry point

**Run only.** Use `scripts/check_m1_trust.py`, `scripts/check_opencode_compatibility.sh` and the tests named below. Keep sanitized results outside the worktree. Repeat on integrated HEAD using the same procedure and a fresh results directory. This task makes no commit or version change.

- [ ] Confirm the actual PATH resolves Claude 2.1.345, Codex 0.178.0, OpenCode 1.19.5 and pi 1.10.0 inside the isolated controls. An optional caller-provided `M1_OPENCODE_BIN_DIR` names a run-local directory, never a repository constant. Require Python 3, Bun, Node, PTYs, loopback and a working egress guard. Run serially from the project root, stopping at a failure. The harness must resolve the relative Brain binary to its absolute executable before changing the child cwd and reject a real HOME or a results file inside the repo.

```sh
set -eu
if [ -n "${M1_OPENCODE_BIN_DIR:-}" ]; then
  export PATH="$M1_OPENCODE_BIN_DIR:$PATH"
fi
for tool in claude codex opencode pi python3 bun node; do command -v "$tool" >/dev/null; done
umask 077
results=$(mktemp -d "${TMPDIR:-/tmp}/brain-m1.XXXXXXXX")
git rev-parse HEAD > "$results/revision"
cargo build --release -p brain
cargo test --release --lib agent::
cargo test --release --lib receiver_durable
cargo test --release --test startup_migration
cargo test --release --test live_updates
cargo test --release
cargo clippy --release --all-targets -- -D warnings
python3 -B -m unittest discover -s tests/fixtures/m1
sh scripts/check_opencode_compatibility.sh opencode
python3 -B scripts/check_m1_trust.py --native-controls opencode --results "$results/controls.jsonl"
python3 -B scripts/check_m1_trust.py --brain target/release/brain --matrix all --results "$results/public.jsonl"
git diff --check
git status --short
```

- [ ] Require a row per applicable build, role, mode, selector, trust state, command variant, channel and fault. Each row includes case ID, revision, frontend/version, real or simulated component labels, elapsed phase times, counts, ordering and identity-match booleans, pass/fail and sanitized reason. Compare secret values and paths in memory only. Never retain raw argv, PTY captures, profile contents, logs, prompts, responses, IDs, addresses, tokens or account data. Use real frontend runs through Brain for positive outcomes. Record deterministic injected boundary tests separately for races and deadline arithmetic.

| ID | Exercise and required evidence |
| --- | --- |
| A01 | Every frontend × fresh or trusted root × canonical or alias × default or compatible custom command. Main and Additional open, restart, exact resume and rotate. One deterministic turn per operation, matching UUID/actor/channel/instance/native mapping, one completion, unchanged source trust and no consent input. |
| A02 | Each frontend's skill runs once, initialization observed, invalid signal ignored, valid signal closes once, no durable manual/receiver binding. |
| A03 | Every frontend × SMS and email × fresh, follow-up, pre-acceptance retry and interrupted accepted recovery. Observe current marker, acceptance, native binding, completed observation, committed answer, simulated final delivery exactly once and no keyboard input. Confirm duplicate provider events and the next unrelated job. |
| A04 | Claude project hook sources excluded, Codex per-hook hashes only, OpenCode project discovery on and off, pi discovery declined. Verify actual selected private integration, one Start or validated resume, acceptance, eligible tool progress and one Stop. |
| A05 | Frozen full-mode zero-turn and early-marker mini failures both reproduced. Fixed real prompted resume accepts before one answer. Compare ordinary full startup and child, stale parent, repeated, failed, reordered and wrong-session replays. |
| A06 | Each frontend × unrestricted/workspace-only × allowed, denied and missing capability. Exercise literal options, aliases, paths, punctuation, settings files, forwarding wrappers and duplicate equivalents. Assert instruction, sandbox, permission and enforcement parity with `tests/agent_access_adapter.rs` and `tests/workspace_capabilities.rs`. |
| A07 | Malformed command, opaque shell, reserved prefix, unsupported build/help/inventory, disabled or pending foreign hook, distrust and policy restrictions across layers. Zero sentinel executions including probes. Verify bounded receiver failure and at most one terminal failure notice. |
| A08 | Replace each script, registration, matcher, executable, adapter and ancestor after success and at the pre-spawn barrier. Include symlinks, duplicates, concurrent profiles and a late discovery file. Require safe refusal or only pinned code executed. |
| A09 | Claude status/method/provider parity with exact store and org policy, logged-out, mismatch and unonboarded controls. No account identity inference. Verify hashes of unchanged settings, history continuity, live exclusion, no credential copy, rollback, exit, crash, PID reuse and peer survival. |
| A10 | Hung child/descendant, pipe flood, cancellation, lost claim, cold npm stall then warm retry, UI input and lease progress. Compare measured times with Task 4 and 21 caps, record dependency versus trust diagnosis, clock tests and Task 23's upgrade/reconcile/downgrade/older-client outcomes. |

- [ ] Reconcile expected versus emitted case keys, reject duplicate or missing keys, verify all ten rows and test failures explicitly. A previous answer, a green fake, a PTY, a readiness file or a completed-only snapshot cannot satisfy acceptance. Retain failure evidence and rerun affected rows plus the full gate after fixes. Report separate real frontend, simulated model/provider and injected coverage to the coordinator. Leave branch review and integration to the owning workflow.
