# M1 design for prompt-free workspace and hook trust

**Design approved for specification on 2026-12-17.** This document covers
[M1 of the multi-TUI roadmap](../plans/2026-12-16-multi-tui-roadmap.md).
Product acceptance still requires the public-entry tests below.

## Outcome and boundaries

An authenticated, compatible frontend opens in the selected Brain workspace
without asking a person to trust the directory or Brain's lifecycle code.
This holds for Main, Additional, skill, email and SMS tabs, on first use,
restore, restart, retry and same-conversation recovery. A configured command
may omit all trust options. A receiver turn either records its own answer or
takes the existing bounded failure and sender-notice path without keyboard
input.

There are two independent requirements. The frontend must admit this exact
workspace for this invocation. It must also load exactly one verified Brain
integration with the right launch identity. A PTY opening, a session already
present in the database or an assistant message on screen proves neither.

M1 leaves account login, onboarding, administrator policy, tool permissions,
workspace access, sync, server ownership and receiver delivery semantics in
place. It adds no general auto-approval switch or persistent user preference.
No terminal response is synthesized to accept a prompt. Tab closure, multiple
owners, takeover and changes to provider contracts belong to other milestones.

## Evidence and compatibility

The reference runs used real interactive binaries in disposable homes and
workspaces, a loopback model server, the bundled bridges and a minimal SQLite
fixture. No user keystrokes were supplied. The SMS-shaped fixtures exercised
native identity, observation and response publication. They did not exercise
Brain's public entry point, durable job consumer or provider delivery.

| Installed build | Observed behavior | Contract for M1 |
| --- | --- | --- |
| Claude Code 2.1.345 | Plain launch, the current default, `--settings` and `--setting-sources user` still asked for folder trust. `--trust-workspace` was rejected. A private root record worked. The default then presented a separate bypass warning. | Retain the interactive PTY. Scope the root record and any already-selected bypass acknowledgement to the launch. Both discovered and explicit hooks worked. |
| Codex CLI 0.178.0 | Hook bypass alone left the folder question. A dotted quoted project key failed. A TOML inline projects table resolved folder access, then Codex asked to review hooks. Per-hook hashes worked on fresh and resumed turns. | Verify effective project trust and individual hook trust independently. |
| OpenCode 1.19.5 | Discovery and explicit loading worked without a trust dialog. Full-mode `--session ID --prompt TEXT` displayed history without sending the new turn. Mini sent it, but the plugin missed acceptance. | Use the verified explicit URI and the prompted-resume workaround below. Require positive evidence of acceptance before publishing the reply. |
| pi 1.10.0 | Ordinary discovery asked for project trust. `--no-approve` skipped local resources and still loaded an explicit extension. Fresh and resumed turns succeeded. | Keep project discovery declined and supply Brain's own extension and selected skills once. |

Treat the table as a record of tested builds. Keep Claude's 2.1.196 observation floor
and pi's 0.84.1 floor as necessary checks. A floor alone does not establish
trust behavior. Initially allow the tested Claude profile semantics and Codex
inventory/hash semantics on the named builds only. Extend the registry's
tested set after running the same clean-profile contract on another build.
For OpenCode and pi use supported-feature detection, including the existing
schema, session, model and instruction requirements. Select the OpenCode
resume behavior by characterized version. An uncharacterized prompted resume
fails with an upgrade or supported-build hint until its behavior is proven.
Never infer a working resume from help text. Plain interactive launches do
not acquire a new mini-mode requirement.

## One launch boundary (D4)

`src/agent/controller/mod.rs` remains the sole launch boundary.
`src/agent/registry.rs` and `src/agent/registry/contract.rs` describe each
adapter's command, probe, lifecycle inventory and health requirements. The
adapter owns its syntax. TUI callers, receiver planning, doctor and the
compatibility helpers in `src/session/mod.rs` must not grow separate flag
lists or a second way to spawn an agent.

1. Check the immutable workspace UUID, canonical root, actor, channel,
   frontend, session plan and capability context. Preserve existing native
   history and live-lock checks. An alias resolves to the same root. Reject a
   path change or incompatible request before claiming or launching work.
2. Parse the configured base command **before any execution**, including
   version, model, history, instruction and doctor probes. Reuse the literal
   word parser in `src/agent/direct_command.rs`. Interpret options with
   frontend-specific arity, aliases, split and equals values, repeated values
   and option delimiters. Treat option-looking text inside a value as data.
   Keep the original ordering and bytes of compatible arguments. Requote
   literal words exactly once at the shell boundary.
3. Normalize equivalent settings to one effective occurrence. Reject
   conflicting duplicates, missing values, a premature `--`, positional
   prompts, foreign session or root selectors, conflicting subcommands,
   unsafe environment overrides and opaque shell constructs. Accept a
   literal absolute executable, quoted paths and compatible literal options.
   An argument-forwarding wrapper must pass the same isolated contracts and
   preserve policy. Reject one whose behavior cannot be established. Never
   run a shell fragment to discover what it means. Probes must not execute a
   custom extension or hook merely to inspect a version.
4. Resolve compatibility, access and instructions against the same effective
   launch context. Collect the trusted integration inputs, prepare any
   private files, then compose the final `LaunchSpec`. Preserve the 96 KiB
   shell budget, exact workspace cwd, initial prompt boundaries, filtered
   environment and controller rollback. Keep session identifiers and
   prompts out of command diagnostics.
5. Recheck the launch authority and verified inputs immediately before
   spawn. The controller retains any private resources until the child is
   known to have stopped. A rejected or failed request unwinds only its own
   preparation, claims, response identity and pending tab. Existing sessions
   remain usable.

Apply this order to availability and resume checks that currently precede
`launch` too. Keep expensive launch preparation out of input, resize,
liveness and shutdown calls. Cache positive executable capabilities by exact
normalized command, resolved executable identity and version. Invalidate on
replacement. Never cache workspace trust, user policy, lifecycle bytes,
session ownership or a failed result across launches.

### What Brain can trust

Use a shared definition of the four managed events. `SessionStart` invokes
`scripts/agent_session_start_hook.py`, `Stop` invokes
`scripts/agent_session_stop_hook.py`, and `UserPromptSubmit` and
`PostToolUse` invoke `scripts/receiver_observation_bridge.py`. OpenCode and
pi translate native events through their bundled adapters. All four need
the three Python files even where the registry currently lists those
installations under Claude only.

* Derive the expected full commands from the same builders as
  `src/command/server/receiver/hooks.rs`. Match the source, event, matcher,
  command type, arguments, execution mode, enabled state and multiplicity.
  A suffix match, a hash supplied by a project or a plugin with the right
  filename is insufficient. Reject shell prefixes, extra commands, disabled
  entries, conditional matchers, ambiguous JSON and duplicate registrations.
* Resolve the trusted workspace anchor once. Verify confined regular files,
  safe ancestors, canonical targets and exact bundled bytes using opened
  files. Reject escapes, special files, replacement races and ambiguous
  links. Existing installation may reconcile known managed content under its
  normal lock. A mismatch at launch must fail before use. Never bless changed
  bytes or replace an unrelated user entry to get past a check.
* Execute the verified bytes. Keep a private per-launch bundle of the three
  scripts together so Stop finds the matching observation producer. Use a
  controller-owned absolute directory in the launch environment for managed
  commands and event adapters. Resolve it solely from the verified launch,
  never from a project or configured command. Include this binding in the
  registry's expected command templates. Keep the existing guarded behavior
  for direct frontend use and compatible older launches. Never verify a
  workspace script and then reopen a replaceable copy for execution.
* Give explicit plugin and extension loaders the private verified file.
  Suppress duplicate automatic discovery of the managed copy without dropping
  policy. A changed registration after inspection must fail native hash
  binding or be excluded by the explicit source selection. Recheck file and
  configuration identity across preparation. On uncertainty stop the launch.
  Exercise replacement between validation and spawn, including after a
  successful prior launch.
* Keep launch files under a unique owner-only directory in the UUID-scoped
  local cache, outside synced content. Use exclusive creation, 0700
  directories and 0600 data files. Never follow a link during cleanup.
  Release on rollback and confirmed exit. Reap abandoned directories on a
  later startup only when their exact owning process and child are gone.
  Preserve live or uncertain ownership, including a PID reused by a peer.

The effective trust decision must not enable other project code, including
extra hooks, shell helpers, plugins or newly enabled MCP servers. Inspect
applicable project, local, ancestor, user and managed layers before admitting
the root. Preserve existing restrictions, explicit distrust and independently
authorized settings. If an adapter cannot isolate the managed integration
without activating additional code or dropping a restriction, name the
conflict and stop. Do not silently substitute an unrestricted launch.

## Claude Code (D5)

Claude documents [interactive folder trust](https://code.claude.com/docs/en/security)
and [configuration directory selection](https://code.claude.com/docs/en/env-vars).
The project-record layout and secure-storage override below are observed
version-specific behavior. Print mode skips the dialog but cannot provide
the existing interactive shell. Writing the host's trust store would affect
future sessions outside Brain.

**Workspace.** Set `CLAUDE_CONFIG_DIR` only for this child. In its private
`.claude.json`, build a fresh `projects` object with just the canonical
workspace path mapped to `{"hasTrustDialogAccepted":true}`. Never seed a
parent, the user's home, a sibling, aliases or every registered workspace.
Reject an explicitly refused root, an unsupported home-root launch or
policy that forbids this mechanism. Carry only existing, applicable
non-secret state such as completed onboarding, onboarding version and theme.
Never create a completed onboarding record where one was absent.

**Settings and identity.** Resolve the original native profile before
applying the overlay. Preserve trusted user settings, restrictions,
managed settings and compatible command options. Build private inputs from
allowlisted non-secret values. No whole-profile copy, credential export,
writable link to global configuration or writes back to the source settings.
Keep user settings containing secrets at their native source. If required
settings cannot be consumed safely, report the incompatible source. Keep
the native `projects` transcript and `sessions` live-claim directories
available through narrowly validated data-directory mappings. Both launch
and `src/agent/claude` must use the same backing stores. Never remove their
contents during private-profile cleanup. Two simultaneous profiles must see
the same live claims without sharing their trust records.

On the tested macOS host, passing an **empty** child
`CLAUDE_SECURESTORAGE_CONFIG_DIR` selected the original default secure
store. Omitting it or supplying the absolute default directory with the
private config selected a logged-out profile. For an explicitly configured
native store preserve its exact selector only when supported and authorized.
Never fall back to another account. Check `claude auth status --json` using
the permitted native context and the prepared context, bounded and without
logging output. Compare signed-in state, authentication method and provider,
plus identity when supplied by both. A mismatch, policy denial or missing
required credentials stops the launch with a login/configuration remedy.
Use no model request for this check.

A read-only host status probe with network sends and home writes denied
matched signed-in state, method, provider and subscription for the empty
selector. The private profile lacked comparable account and organization
metadata. The only other differences were the private configuration and
project paths. This was a status check only, with no live provider turn.
Use native store selection as the identity boundary. Never copy account
metadata or override organization restrictions to make a comparison pass.

**Hooks and permissions.** Keep the user's compatible `--settings` file or
JSON content and `--setting-sources` semantics. Resolve relative inputs at the
workspace root. Prefer one explicit `--settings` input containing only the
verified Brain hooks and compatible settings. Exclude automatic project
hook discovery with `--setting-sources user` when safe. First carry forward
applicable project and local restrictions and compatible options under
the original precedence. If the command already excludes project sources,
respect that choice. Do not silently re-enable excluded settings. If
the source set cannot be preserved safely, reject the conflict. Never
combine implicit and explicit copies of the four events. Reject `--bare`,
`--safe-mode`, disabled required hooks
and incompatible managed-only policies. Preserve configured system-prompt
append content, `--system-prompt-snapshot off`, selected MCP config and
`--strict-mcp-config` wherever Brain already requires them.

The current default includes `--dangerously-skip-permissions`. A custom
plain `claude` stays plain. Only when the effective launch already selects
bypass, including a compatible explicit `--permission-mode bypassPermissions`,
may the private settings mirror that choice with
`skipDangerousModePermissionPrompt: true`. An option that merely makes bypass
available is insufficient. Never add tool bypass, override a refusal or force
a mode disallowed by policy. Test the folder and bypass prompts separately.

## Codex (D6)

Add the missing registry compatibility probe. Require parseable
`codex-cli` version evidence, supported config overrides, the existing
`mcp list --json` and tagged `debug prompt-input` contract, and the bounded
app-server inventory below. Use the same effective home, profile, project
context and safe prefix for probes and launch. Respect
[Codex's per-hook trust model](https://learn.chatgpt.com/docs/hooks).

1. Inspect effective configuration before adding trust. Preserve existing
   projects, restrictions, selected profile, approved user hooks and
   sandbox/approval settings. Refuse explicit distrust, a disabled lifecycle
   feature or a root that would trust an unrelated repository layer. Resolve
   worktree and ancestor configuration. Never promote a parent to make an
   unmatched hook visible.
2. Supply one `-c` argument whose value is a TOML inline table of the form
   `projects={"<canonical-root>"={trust_level="trusted"}}`. Extend any
   compatible existing table without losing other fields. Serialize paths
   and values as TOML data, then quote the whole argument for transport.
   Re-read the effective result. The dotted quoted path form failed on
   0.178.0. A matching effective entry needs no duplicate.
3. In that context run a short-lived local `codex app-server` over stdio.
   Initialize the client with experimental capability, send `initialized`,
   then request `hooks/list` for the exact cwd. Bound and correlate the
   replies. Require a unique matching inventory with no unresolved errors
   or warnings that invalidate provenance. Independently verify the four
   project entries against the registry, including source path, key, enabled
   state, event, handler, command, matcher, timing and asynchronous behavior.
   Check each referenced file separately. A native hash identifies the
   definition and does not attest to its script contents.
4. For only those entries needing trust, merge their returned keys and
   `currentHash` values into the launch-only override
   `hooks.state={"<key>"={trusted_hash="<currentHash>"}}`. Retain all other
   state and disabled flags. Re-inventory the effective configuration to
   confirm the four are enabled and trusted and no unrelated trust changed.
   Reject pending foreign hooks, changed or ambiguous definitions, missing
   hashes, malformed results and explicit conflicts. Terminate the probe
   and its descendants before handoff.
5. Remove the unconditional `--dangerously-bypass-hook-trust` append in
   `src/agent/codex.rs`. Consume a configured occurrence only if the verified
   scoped result is equivalent for every enabled hook. Otherwise explain
   how to remove the flag and review unrelated hooks. Never pass blanket
   bypass. Keep trusted overrides before `resume ID`, and the initial prompt
   after `--`. Preserve developer instructions, capability overrides,
   rollout validation and the independent response ID.

## OpenCode and pi (D7)

### OpenCode

OpenCode 1.19.5 did not require an approval flag. Never add `--auto`.
Keep `--agent brain`, the existing reserved agent prompt, selected skill
permissions and MCP entries. Merge a single canonical, percent-encoded
`file:` URI for the verified Brain plugin into `OPENCODE_CONFIG_CONTENT`.
Keep compatible inherited configuration and plugin order. Normalize
equivalent paths/URIs once. Reject conflicting copies, incompatible plugin
options, a prefix that overwrites Brain's config, and `--pure` or
`OPENCODE_PURE` on an actual launch. Explicit loading must work when
`OPENCODE_DISABLE_PROJECT_CONFIG=1` is already set.

Avoid a second mutable copy in the auto-discovery directory. Move the
managed installation from `.opencode/plugins/brain.js` to
`.brain/hooks/opencode_brain_plugin.js` for verification, and explicitly
load its launch snapshot. Preserve unrelated plugin files and settings.
Only retire an exact known previous Brain copy. A changed or ambiguous
discovered copy blocks launch with a repair message. Do not disable all
project configuration to hide the duplicate. Update registry, health,
installer and downgrade behavior together. The reference probes showed
that explicit loading works even without discovery. They did not test the
new installation layout.

**Cold startup.** A normal cold session list and one with automatic updates,
model fetching and default plugins disabled both exceeded 80 seconds. A
separate normal cold run exceeded 150 seconds and the warm retry took
2.97 seconds. Removing the project plugin or disabling project discovery
without an explicit plugin took under one second. A disposable loopback npm
registry observed requests for `@opencode-ai/plugin` and a fast 404 allowed
the dependency-free Brain plugin to run. An explicit URI alone still
incurred installation. This is dependency startup time, not a trust dialog.

Use `session list --format json --pure` for read-only discovery when the
build supports it (0.38 seconds here). Retain exact-root, live, non-child
filtering. Use `debug config --pure` to inspect the instruction/config
layer. In an isolated compatibility fixture only, direct npm resolution to
a bounded loopback registry, disable nonessential fetching, load the
bundled plugin without pure mode and assert an execution marker from the
fixture. Validate the effective URI and agent schema as separate checks.
Mirror the contract in `scripts/check_opencode_compatibility.sh`. Neither
JSON output nor a pure probe demonstrates event execution. Never redirect
the real user's registry, disable authentication or alter ordinary provider
settings. Diagnose an actual cold timeout separately and keep it bounded.

**Prompted resume.** For the affected build add `--mini` exactly once only
when both a validated `--session ID` and a nonempty `--prompt TEXT` are
present. Preserve full interactive mode otherwise and respect compatible
user choices. Do not switch to `run`, use recency, inject text after spawn
or retry the prompt because the screen looks idle. Real probes showed that
reordering arguments did not fix full mode and that `run` could exit before
the completion bridge.

**Acceptance ordering.** In the mini probe, the user message and terminal
marker arrived before `session.updated`. The plugin ignored both, then
published a revision-one completion with no acceptance. That result fails
M1 even though the answer file exists.

* Seed the plugin's bounded root map before processing events with only the
  exact native ID validated for this resumed workspace, actor, channel and
  frontend. Pass it in a controller-owned launch-only environment value,
  absent on fresh launches and stripped from inherited input. Never adopt
  another session or synthesize a new SessionStart for a resume.
* Preserve child exclusion, invalidate a contradicted seed, and correlate
  the current user message ID, marker, accepted turn and assistant parent.
  A duplicate update of the same user message must not erase acceptance.
  A later unrelated turn cannot inherit it. Serialize relevant event work
  per session so an idle event cannot outrun the acceptance write.
* For receiver work require the exact current marker to have produced a
  durable accepted snapshot before publishing Stop. Match the completed
  assistant to that accepted user turn. Ignore stale idle events, earlier
  answers, child activity, failures and duplicate completions. Keep the
  existing validated idle lookup. No history rescan to invent acceptance.
  A terminal snapshot read on the first tick must retain the original
  acceptance and persist it before answer commitment. A completion-only
  snapshot does not pass this test. Keep legacy evidence handling separate.

### pi

Retain the version, help and offline model-catalog checks. Normalize
`--no-approve` and `-na` to one occurrence. Reject `--approve` or `-a`.
Load exactly one verified `scripts/pi_brain_extension.ts` snapshot via
`--extension` or `-e`, even with discovery disabled. Preserve compatible
explicit extensions and literal option values. Reject a conflicting Brain
copy. Keep `--session-id` for fresh and resumed sessions, the configured
history location, explicit `--skill` paths, `--no-skills` where required and
the appended policy. The first-use session creation warning is informational.
Do not allow project discovery to replace explicit lifecycle loading.

## Failure timing and recovery (D8)

Use one monotonic deadline for the whole launch preparation, starting before
the first availability or resume probe. Each blocking stage gets the least
of its own cap, the remaining 30 seconds and the remaining durable claim
authority. Do not start a stage after expiry. No internal retry, repeated
controller call, output trickle or slow descendant resets the budget.

| Stage | Maximum per execution | Evidence limit |
| --- | --- | --- |
| Version, help and simple availability | 2 seconds | 32 KiB per stream |
| Effective inventory, auth status, session discovery, instruction inspection other than OpenCode config | 5 seconds | 1 MiB per stream, 32 KiB for status |
| OpenCode config or isolated plugin execution | 15 seconds | 1 MiB per stream |
| All preflight stages together | 30 seconds | Reject truncation, malformed or ambiguous evidence |

Use `src/agent/command_probe.rs` for process-group ownership and bounded
capture. Close stdin except for the finite local inventory protocol. Bound
writes, both output streams, EOF, waits and descendant cleanup. Terminate
and reap on failure, timeout or cancellation. Never wait indefinitely for
an inherited pipe. Run slow preparation away from the event loop, keeping
input, cancellation and lease heartbeats responsive. One pending preparation
per launch owns its result. Revalidate workspace, controller, receiver intent
and exact claim at each slow boundary and immediately before and after spawn.
Discard stale results and shut down any child that lost authority.

Report the frontend, phase, missing feature or conflicting option, and a
specific recovery action through doctor, existing TUI failure feedback and
content-free logs. For example, a disabled Codex hook should identify the
event and suggest reviewing it in Codex or correcting `codex_cmd`. Distinguish
unknown versions, unavailable authentication, policy denial, changed
artifacts, dependency timeout and missing lifecycle evidence. Never print
raw command text, config, status output, message content, account details,
private identifiers, tokens or untrusted child diagnostics.

After spawn, a launch awaiting its first required lifecycle event must not
wait on a hidden dialog indefinitely. Start the existing receiver acceptance
clock at launch, without a second grace interval. For an interactive or
skill launch that expects immediate startup evidence, bound that wait to
90 seconds and report failure through the existing tab or launch error.
Observe integration initialization separately from session creation. An
idle OpenCode panel may have no native session until its first user turn,
and a skill has no durable session row. Use an owner-only launch-local
readiness marker from the verified hook, plugin or extension in those
cases. Readiness never authorizes a job, selects a conversation or counts
as acceptance. Never impose a turn deadline on an idle manual panel.

No claim is successful merely because a process spawned. Keep
`src/state/receiver/recovery_policy.rs` authoritative. Existing launch and
acceptance leases are 120 and 90 seconds, progress is five minutes and
absolute work is 30 minutes. Use the existing bounded failure transitions,
at most three ordinary attempts and one exact same-session recovery after
acceptance. A scheduled new attempt revalidates trust under its remaining
authority. Do not wrap those limits in another retry loop. Never replay an
accepted message as a fresh job. Preserve committed answers, delivery
deduplication, FIFO ordering and one sender notice on terminal failure.
Missing prompt acceptance or a policy refusal must reach that machinery
without typing into a terminal. Keep cleanup pending when termination is
uncertain and never release another run's lock.

## Compatibility and integration

* **Access.** Preserve `src/access/` decisions for unrestricted and
  workspace-only modes, capability materialization, advisory instructions
  and selected MCP/skill configuration. Report strict selection only with
  the existing proof. Normalization cannot upgrade an opaque wrapper. Do
  not add credentials to the general PTY environment or leak a receiver's
  authority to a probe.
* **Attribution.** Retain the launch environment and response identity
  contract in `src/session/mod.rs`. Manual start and rotation update only
  the current instance's native mapping. A receiver uses its registered
  instance, exact job token, observation path and response ID. Fresh
  frontend-chosen IDs replace only the placeholder of that lineage.
  Skill sessions still omit session-store authority and complete through
  their own one-time signal. Never turn them into resumable sessions.
* **Runtime bindings.** Reserve `BRAIN_LIFECYCLE_DIR` for the private
  bundle and `BRAIN_OPENCODE_RESUME_ID` for the validated OpenCode seed.
  Keep readiness evidence inside the private bundle directory.
  Reject prefix attempts to set them. Do not add these to the durable
  workspace registry or propagate them to unrelated children. The event
  adapters use the directory to locate scripts and keep their existing
  minimal bridge environment. Preserve the Stop producer's sibling lookup.
* **Upgrades.** No database, receiver protocol or persistent preference
  change is expected. The managed hook templates and plugin location are
  generated installation changes. Provide small automatic up/down
  operations in `src/startup_migration/` using existing lifecycle locks and
  atomic writes. Up replaces only recognized managed commands and retires
  the known auto-discovered plugin after staging its replacement. Down
  restores the previous exact templates and plugin, removes only owned
  replacements and preserves unrelated entries. Reconcile idempotently.
  Fence incompatible live consumers before switching or downgrading.
  Preserve histories, pending jobs and older sessions' required paths.
  An ambiguous custom file requires an actionable stop before destructive
  replacement. Help and version stay side-effect free.
* **Documentation.** Reconcile `docs/architecture.md`, `docs/integrations.md`,
  `docs/config.md`, `docs/data-model.md`, `docs/features.md`,
  `docs/decisions.md`, `docs/glossary.md`, `docs/testing.md` and
  `docs/adding-an-agent-frontend.md` with the implemented registry, probes,
  permissions, managed paths, lifecycle, recovery and rollback. Replace
  obsolete claims about blanket bypass, discovery and suffix-only checks.

## Acceptance matrix

Use red/green release tests for pure decisions and process boundaries.
Then drive the built Brain executable from clean, isolated workspaces with
the public frontend selectors, actual PTYs and installed binaries. Use
loopback model endpoints and simulated SMS and email providers. Do not
change host trust or send real messages. A fake process matrix is useful
for fault injection. Only actual frontend runs through Brain establish
public-entry acceptance.

| Exercise | Required result |
| --- | --- |
| All four frontends, fresh untrusted and previously trusted roots, direct name and alias, default and compatible custom command | Main and Additional open without a directory or hook answer. Submit one deterministic turn, verify the exact native session, actor, channel, workspace and instance, one authorized completion and no global trust change. Repeat on restart, exact resume and conversation rotation. |
| Skill on every frontend | The verified integration loads, the task runs and only its one-time completion signal closes it. No durable manual or receiver binding is created. |
| Both receiver channels on every frontend | Deliver a fresh simulated request, follow-up, pre-acceptance retry and interrupted accepted recovery. Observe the exact marker, durable acceptance, correct native binding, completion, single committed answer and one simulated delivery without keystrokes. Check same-conversation recovery, duplicate provider events and an unrelated queued job. |
| Explicit integration loading | Exercise Claude with project hook discovery excluded, OpenCode with project discovery disabled and enabled, pi with discovery disabled and Codex with only per-hook hashes. Verify one start or validated resume, one acceptance, eligible tool progress and one Stop publication. Verify the selected plugin/extension actually ran. |
| OpenCode resume regression | Reproduce the ignored full-mode prompt and the mini marker-before-update ordering. With the fix, prove current acceptance in durable evidence before exactly one reply. Replay child, stale, duplicate, out-of-order and wrong-session events. No prior reply can complete the new request. Preserve ordinary full-mode startup. |
| Access and custom commands | Cross both access modes with allowed, denied and missing capabilities. Check quoted paths, spaces, punctuation, attached and split values, aliases, settings files, compatible wrappers, duplicate equivalents and option-looking data. Preserve user instructions, sandbox, permissions and enforcement levels. |
| Unsafe or unsupported launches | Reject malformed commands, conflicting trust, opaque shell input, incorrect version or help, unsupported inventory, explicit distrust, disabled hooks, foreign pending hooks and managed restrictions. Verify no side-effecting command or unverified bridge runs. A failed receiver reaches a recorded bounded result and at most one notice. |
| Changed inputs and isolation | Replace a script, event, matcher, plugin, executable or ancestor after a good launch and between check and spawn. Exercise symlinks, duplicates and concurrent profiles. Prove rejection or continued execution of only the pinned bytes. No unrelated project code is granted trust. |
| Authentication and cleanup | Verify Claude safe status parity, logged-out and unonboarded controls, unchanged native settings, existing history, live-session exclusion and no credential copies. Check cancellation, failed spawn, normal exit, crash recovery and a still-live peer. |
| Timing and compatibility | Hang a child and a pipe-holding descendant, flood output, interrupt a claim, simulate a cold registry and a warm retry, and advance a test clock through the existing leases. Bound elapsed time, prove UI and lease responsiveness, and distinguish dependency errors from trust errors. Test automatic upgrade, repeated reconciliation, downgrade and older live clients. |

Run focused release tests, `cargo test --release` and
`cargo clippy --release --all-targets -- -D warnings` serially. Retain a
reproducible, sanitized public-entry procedure and results per binary
version, distinguishing real frontend execution from simulated model and
delivery services. Record unresolved failures explicitly. In particular,
the pre-design OpenCode mini completion without acceptance is a regression
fixture, never a passing result.
