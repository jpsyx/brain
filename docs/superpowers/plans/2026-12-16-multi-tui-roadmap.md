# Multiple Brain TUIs and Optional Agent Panels Roadmap

- **Repository:** `brain` (base branch: `main`)
- **Goal:** Open any number of TUIs on one machine, including several in the same workspace. Each TUI can run with zero agent sessions, and one shared Brain server tracks session ownership and routes email and SMS.
- **Non-Goals:** Live mirroring or transfer of interactive terminals, an always-on agent host, cross-machine session sharing, a new sync protocol, and changes to provider addresses or webhook contracts.
- **Planning Rule:** Milestones define outcomes, boundaries, dependencies, and acceptance criteria only. Write specs and implementation plans just in time against live `HEAD` when each milestone starts.

## Milestone Overview

| ID | Milestone | Source Issues | Depends On | Parallelizable With | Status |
| --- | --- | --- | --- | --- | --- |
| M1 | Prompt-free workspace and hook trust | - | None | M2, M3, M4 | [Verified on the milestone branch and integrated locally](#m1-verification) |
| M2 | Close every session and reopen Main | - | None | M1, M3 | [Verified on the milestone branch and integrated locally](#m2-verification) |
| M3 | Live ownership on the shared server | - | None | M1, M2 | [Verified on the milestone branch](#m3-verification) |
| M4 | Concurrent TUIs in one workspace | - | M2, M3 | M1 | Pending |
| M5 | Automatic receiver takeover | - | M1, M4 | None | Pending |
| M6 | Live ownership follow-ups | M3 review | M3, M5 | None | Pending |

### M1 verification

On December 18, 2026, local integration advanced to the reviewed M1 revision
`e20b2db9` (Brain 0.121.28). The [design](../specs/2026-12-17-multi-tui-m1-prompt-free-trust-design.md)
and [implementation plan](2026-12-17-multi-tui-m1-prompt-free-trust.md)
cover the launch contract and recovery rules.

| Check on the reviewed revision | Result |
| --- | --- |
| Release suite and strict Clippy | 5,855 passed, 31 ignored, no failures or lint warnings |
| [Public entry tests](../../testing.md#m1-prompt-free-trust-acceptance-harness) | All 92 cases passed with real Claude, Codex, OpenCode and pi processes and local model and delivery simulations |
| [Receiver recovery](../../../tests/fixtures/m1/receiver_recovery.py) | All eight interrupted turns resumed their original conversations. The retry and terminal failure cases used a test launcher to fail selected attempts before frontend startup. |
| Code review | Approved with no outstanding findings |

### M2 verification

On December 24, 2026, local integration advanced to the reviewed M2 revision
`65b43b8c` (Brain 0.122.84). The [design](../specs/2026-12-19-multi-tui-m2-close-sessions-reopen-main-design.md)
and [implementation plan](2026-12-19-multi-tui-m2-close-sessions-reopen-main.md)
cover the close and reopen rules.

| Check on the reviewed revision | Result |
| --- | --- |
| Release suite and strict Clippy | 6,043 passed, 32 ignored, no failures or lint warnings |
| M1 public entry matrix | All 68 cases passed |
| M2 session matrix | All 115 cases passed |
| Code review | Full-branch review found defects; the fixes were approved on re-review |

Both matrices ran on macOS with real Claude Code 2.1.345, Codex 0.178.0 and
pi 1.11.0 processes and local model and delivery simulations. Linux behavior is
simulated only. OpenCode cases were removed from both matrices because OpenCode
is to be dropped as a frontend, so M2 makes no verified claim for it.

### M3 verification

On January 2, 2027, the integrated M3 revision
`c8c0bafda963ff099d6a862b90f132c20a9a8e05` (Brain 0.128.61) passed the
[full milestone gate](2026-12-26-multi-tui-m3-live-ownership.md#the-full-gate-once-by-the-coordinator)
against `62b2ed552e02095581cb9e4ea1d1c61760aabb7c`.

| Check on the verified revision | Result |
| --- | --- |
| Offline suite and strict release all-target Clippy | 6,881 passed, 33 ignored, no failures or lint warnings. Rust and Clippy 1.101.0. |
| M3 live ownership matrix | 29 of 29 passed, including the O04–O06 cleanup checks. |
| M1 public entry matrix | 56 of 56 passed. |
| M2 session matrix | 88 of 88 passed. |
| Code review | Substantive review, conventions, integration rechecks, and the focused timing repair recheck passed. The [M6 follow-ups](#m6-live-ownership-follow-ups) are tracked separately. |

The Mac mini ran the offline suite and built the binaries. The MacBook ran
the live matrices with byte-identical binaries because the Mini's SSH
session could not apply the network sandbox. Each report validated against
the exact revision and binary hashes. No matrix flakes or fixture processes
remained. The live runs used Claude Code 2.1.358, Codex 0.180.0, and pi
1.12.0 with local model and delivery simulations. No real providers or
real Linux executables ran.

## Dependency Flow

```text
M2 ─┐
    ├── M4 ─┐
M3 ─┘       ├── M5
M1 ─────────┘
M3, M5 ─────── M6
```

M1 can ship independently. M2 establishes which sessions a TUI can own,
including an empty set. M3 makes ownership observable and exclusive under
the current launch limit. M4 lifts that limit with one designated receiver
owner per workspace. M5 makes takeover automatic once every supported
frontend can start unattended.

## Cross-Cutting Constraints and External Contracts

- **Ownership.** The server tracks live TUIs and their sessions. Each TUI runs its own agents through `AgentController`. A native frontend conversation has at most one live owner on the machine, including during launch, resume, conversation rotation, release, and crash recovery. An expired heartbeat alone cannot prove an agent has stopped.
- **Scope.** Resume requires compatible workspace identity, actor, channel, frontend, and native history. Aliases resolve to the same workspace. Manual restore never adopts skill runs or receiver conversations. Receiver work retains its own durable job, conversation, and delivery history.
- **Panel visibility.** Each TUI shows the agent panel exactly while it has open session tabs. A reservation, a queued job, or a session in another TUI occupies no screen space. Closing the last tab leaves the TUI registered and eligible to receive work.
- **Compatibility.** Preserve existing saved conversations and receiver work across upgrades. State changes require automatic, reversible migrations and safe handling of older running clients. A downgrade that cannot represent live or saved state must stop with a recovery path before losing data.
- **Verification.** Each milestone includes regression tests, release checks, strict lint, and reconciliation of affected product and architecture documentation. Exercise Claude, Codex, and pi through the public Brain entry points. Use isolated workspaces and simulated providers for failure and delivery tests.

## M1: Prompt-free workspace and hook trust

- **Outcome:** Brain supplies each frontend’s supported noninteractive trust behavior on every launch, even when the configured command omits it.
- **Dependencies:** None.
- **In scope:** Main, Additional, skill, and receiver launches, including resume, retry, and recovery. Cover fresh workspace trust and Brain’s verified lifecycle integrations separately.
- **Out of scope:** Changing global frontend preferences, broadening unrelated tool permissions, or bypassing authentication and administrator policy.
- **Acceptance criteria:**
  - In a workspace with no previous trust decision, each supported frontend starts and runs its required lifecycle integration without a directory or hook confirmation. An unattended receiver request reaches a recorded outcome without keyboard input.
  - Default and custom commands preserve compatible user options. Existing equivalent settings work once. Conflicting options or unsupported versions produce an actionable, bounded failure instead of a stalled receiver.
  - Workspace access rules and capability selection still apply. Prove that both session attribution and completion work, including when a frontend loads Brain’s integration explicitly.
- **Readiness & verification:** Use clean frontend profiles, installed supported versions, and launch-contract tests. Include previously trusted roots, changed hooks, unsupported commands, and receiver recovery. A command-string assertion alone cannot establish prompt-free behavior.
- **Deferred to milestone spec:** Version-specific flags, supported configuration mechanisms, compatibility detection, and failure timing.

## M2: Close every session and reopen Main

- **Outcome:** Brain remains usable with zero sessions. Opening the first session restores the split layout on the saved side.
- **Dependencies:** None.
- **In scope:** Closing Main, Additional, skill, email, and SMS tabs. Cover normal agent exits, automatic completion, failed launches, startup without restored sessions, focus, and commands that need an agent.
- **Out of scope:** A separate panel visibility toggle, changes to rename permissions, and moving live agents between TUIs.
- **Acceptance criteria:**
  - `Ctrl+X` and the palette can close every type of open session. Closing Main or exiting it normally ends that agent and reserves its conversation for this TUI until the TUI quits. Main stays closed until requested. Explicitly closing an Additional tab keeps its existing removal semantics.
  - With other tabs open, the split stays visible and selection remains valid. With zero tabs, Tasks, Brain Search, or Logs fills the terminal. Focus, filters, selection, scrolling, resizing, tab shortcuts, and error feedback work without a hidden Main target.
  - `Ctrl+M` and the palette restart a closed Main or focus the existing one. Resume its reserved conversation when valid, otherwise explain the fresh start. Agent-directed commands open Main as needed and submit the request once. Restarting Main and restarting the whole TUI remain distinct actions.
  - Ordinary startup retains automatic manual restore. A one-run CLI option starts with zero manual tabs, including when the preferred view targets the agent. It preserves saved sessions. A failed first launch leaves a usable full-screen view and a retry action.
  - A skill or receiver can open as the only tab. Background receiver work preserves main-view focus. Completion of the final tab returns to full screen. Closing a skill retires its completion signal.
  - Intentionally closing a receiver run cancels only that job and prevents automatic replay. If unanswered, the sender receives one cancellation notice through the existing delivery mechanism. An already committed answer takes precedence. Later messages and workspace receiver enablement are preserved.
- **Readiness & verification:** Exercise all three views, both panel sides, keyboard and palette paths, zero/one/many tabs, launch failures, and races between close, completion, and reply delivery.
- **Deferred to milestone spec:** Startup option spelling, exact labels, focus fallback order, and cancellation wording.

## M3: Live ownership on the shared server

- **Outcome:** Brain can identify which TUI owns each running session and which TUI serves each enabled workspace’s receiver, including after the server restarts.
- **Dependencies:** None.
- **In scope:** Registration, ownership checks, status, session changes, reconnects, stale events, and safe release. Establish these guarantees while the current same-workspace launch limit still applies.
- **Out of scope:** Removing that launch limit, automatic receiver takeover, and storing conversation content in server status.
- **Acceptance criteria:**
  - Server and receiver status distinguish the workspace, each live TUI, session role and frontend, native identity when known, and receiver owner. An idle receiver is distinguishable from an active email or SMS run. Diagnostics omit message bodies, credentials, and private routing tokens.
  - Concurrent claims for the same native conversation have one winner. A delayed start, stop, completion, or unregister event from an old launch cannot replace, release, or complete a newer owner’s work. Starting a new conversation updates the correct tab.
  - Simultaneous startup and server recovery converge on one machine-wide Brain server. Surviving TUIs reestablish ownership before contested work resumes. A disconnected live controller retains protection. Verified termination makes eligible sessions reusable.
  - Closing one TUI preserves unrelated registrations. The final TUI’s departure follows the existing server shutdown rules, including the browser-only habits exception. Incompatible versions cannot create a competing server.
- **Readiness & verification:** The [full gate](#m3-verification) passed, including all three matrices with simulated providers. Use process-level server tests with competing registrations, stale process identities, delayed heartbeats, server loss, and reordered lifecycle events, including a TUI with no sessions.
- **Deferred to milestone spec:** Registration protocol, identity representation, reconciliation timing, and status formatting.
- **Spec and plan:** The [approved design](../specs/2026-12-26-multi-tui-m3-live-ownership-design.md) settles those points, and the [implementation plan](2026-12-26-multi-tui-m3-live-ownership.md) builds it.

## M4: Concurrent TUIs in one workspace

- **Outcome:** Multiple TUIs can use the same workspace concurrently. Each gets its own sessions and view state while sharing the server and workspace data.
- **Dependencies:** M2, M3.
- **In scope:** Simultaneous startup, restoration of manual tab sets, isolation of TUI resources, shared workspace operations, and initial assignment of one receiver owner for both channels.
- **Out of scope:** Automatic transfer of the receiver role after owner loss and a manual session-management dashboard.
- **Acceptance criteria:**
  - Start A and B for the same workspace and C for another. All connect to one server. Each may have its own Main, Additional tabs, or no tabs. Selecting, renaming, closing, or restarting a session affects only the intended TUI.
  - Ordinary startup restores the most recently closed compatible set of available manual sessions, preserving titles, order, and native mappings. Without a free set it starts a fresh Main. Existing single-TUI history remains eligible. Simultaneous starters cannot split or duplicate a saved set.
  - While A lives, B cannot claim A’s open sessions or reserved Main, even through recency fallback. After A quits and its agents stop, a new compatible TUI can restore A’s set while B continues undisturbed. A whole-TUI restart preserves its own set across the restart.
  - Task and habit edits survive concurrent use. A stale view cannot silently overwrite a peer’s edit. Daily triage cannot run twice for the same occurrence. Shared sync, generated hooks, skills, and workspace capability files remain usable when a peer starts or exits.
  - Skill completion reaches its originating run. Habits links remain usable under their existing authorization rules. Logs identify each live TUI. Restart, live updates, migration checks, and `brain killall` account for every affected instance.
  - One eligible TUI handles both email and SMS for each enabled workspace. Peers show the same receiver state and cannot race it for jobs or replies. Until M5, an owner loss with no replacement reports unavailable and preserves accepted work for recovery.
- **Readiness & verification:** Run simultaneous same-workspace and cross-workspace processes, including aliases, mixed frontends, older saved state, interrupted startup, peer shutdown, and parallel edits. Verify upgrade and downgrade behavior with multiple saved sets.
- **Deferred to milestone spec:** Saved-set representation, tie-breaking, task refresh and conflict presentation, and log selection when several TUIs are active.

## M5: Automatic receiver takeover

- **Outcome:** Email and SMS continue through an eligible peer when the receiver TUI exits or crashes. Users can identify the new owner and the exact active session.
- **Dependencies:** M1, M4.
- **In scope:** Automatic owner selection and transfer, interrupted work, mixed frontends, queued messages, replies in flight, receiver toggles, and periods with no eligible TUI.
- **Out of scope:** Per-channel pinning, offline agent execution, and new provider delivery guarantees.
- **Acceptance criteria:**
  - When A leaves, one eligible TUI in the same workspace takes over both channels automatically. A late return from A cannot create a second consumer. A TUI with zero tabs is eligible and opens a receiver tab without stealing focus.
  - New messages reach only the selected workspace and owner. Queued work retains ordering and deduplication. Accepted work follows the existing bounded recovery policy with its original frontend and conversation when required. If recovery is impossible, Brain reports the failure through the existing sender-notice path.
  - An owner transition never causes a second answer, duplicate notice, or replay of a cancelled job. Committed replies retain their delivery state, including uncertain provider outcomes. Sender commands `/new` and `/restart` preserve their conversation boundaries.
  - Closing just the receiver tab follows M2. Quitting the TUI permits takeover. Disabling the workspace receiver applies across all peers. With no eligible owner, existing unavailable behavior applies and accepted work remains accounted for.
- **Readiness & verification:** Simulate both channels and duplicate provider events. Remove the owner before launch, during generation, after answer commitment, and during delivery. Repeat with server restart, a stale owner returning, mixed frontend availability, and simultaneous peer exits.
- **Deferred to milestone spec:** Election ordering, handover timing, recovery diagnostics, and the exact status presentation.

## M6: Live ownership follow-ups

- **Outcome:** Make ownership recovery and status easier to observe and keep the interface responsive under routine database contention. Make timing-sensitive checks reliable.
- **Dependencies:** M3 and M5. M4 and M5 can proceed without these changes.
- **In scope:** The following independent outcomes from M3 review. The reference revision is `3e177bc5f15a7309ce757f00abb48061b8d4ed75` on `feat/m3-live-ownership`.

| Item | Current behavior | Acceptance check |
| --- | --- | --- |
| M6-1 · First binding after a timeout | After a first binding times out, the live claim still protects the conversation, but the saved projection can stay empty. | Exercise an interrupted first binding and a later successful retry. Verify that protection survives and the settled mapping is visible. |
| M6-2 · Repeated retry diagnostics | Ownership maintenance can log the same content-free busy diagnostic every second. Answer cleanup also repeats its shutdown-boundary diagnostic. | Hold and release the relevant record lock. Verify useful state-change diagnostics and bounded repeated output during continuing contention. |
| M6-3 · Busy record after a writer exits | Status can remain busy after a writer is killed with an unfinished journal. A single follow-up covers this and the earlier killed-writer observation. | Use an isolated database with an interrupted writer to confirm the status and recovery path, preserving refusal while the record is unavailable. |
| M6-4 · Repeated receiver status scans | Status reads the machine record separately for each workspace. Larger workspace lists repeat the same work. | Check a list with several workspaces. Preserve exact registration matching and incomplete-list handling while avoiding per-workspace record scans. |
| M6-5 · Workspace database waits | An ordinary workspace database writer can delay an interactive receiver tick. Some prepared-launch cleanup can also wait on the interface thread. | Hold an ordinary writer during an enabled receiver tick and during interactive preparation cleanup. Verify prompt input, preserved custody and normal continuation when the writer releases. |
| M6-6 · Fixture timing | Two maintenance tests sometimes advance while the stand-in guard lock is still held just after agent exit. Hook-wait fixtures can miss deadlines under load. | Repeat saved-conversation reuse, switch after maintenance, and Python busy-record and waiting-step fixtures with controlled contention. Synchronize fixture state without weakening the assertions or product timeouts. |

- **Out of scope:** Changing the accepted one-writer, exact-stop, or receiver takeover guarantees.
- **Readiness & verification:** Reproduce each item on the integrated M5 revision before deciding which changes are still needed. Use isolated workspaces and simulated providers.
