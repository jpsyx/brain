# M3 design · Live ownership on the shared server

**Pablo approved this design on December 26, 2026, with one change (H1).** The
written spec is self-approved by its writer, which is what Pablo chose for this
job. It is not user-approved. Implementation is on the milestone branch. Substantive re-review and final acceptance remain pending.

**Revised on December 27, 2026, before implementation.** The Coordinator's review
of this text found two rules that could free a conversation without proof: how a
[lost record](#a-lost-record) was replaced, and how an agent was
[identified and stopped](#proof-that-an-agent-stopped). Both now fail closed. No
decision below changed.

**Clarified on December 29, 2026, after Task 5 review.** Binding receipts must
carry the revision of their intended transition, settlement verifies ownership
again after slow probes, and process listings never identify termination targets.
These corrections preserve G2 and H1's proof requirement.

The baseline is Brain 0.124.0 at `84c030d6eae08921dafed849c4f281f8cd7c74c9`. See
the [multi-TUI roadmap](/docs/superpowers/plans/2026-12-16-multi-tui-roadmap.md),
the [M1 launch contract](/docs/superpowers/specs/2026-12-17-multi-tui-m1-prompt-free-trust-design.md)
and the [M2 session contract](/docs/superpowers/specs/2026-12-19-multi-tui-m2-close-sessions-reopen-main-design.md).

## Outcome

Brain knows which TUI runs which conversation, across the whole machine. One
conversation has one owner. That stays true when the shared server restarts, a
TUI crashes, or an event from an old launch arrives late. `brain server status`
and `brain receiver status` show it.

One TUI per workspace stays the limit. Out of scope: several TUIs in one
workspace, saved-set selection, and one designated receiver owner among peers
(M4); automatic receiver takeover (M5); any later milestone; conversation
content in status; a session-management dashboard.

## Terms

| Term | Meaning |
| --- | --- |
| **TUI** | One run of the persistent shell. It gets a new random `tui_id` each time, including after **Restart brain**. |
| **Launch** | One attempt to start one agent. Its identity is the existing launch nonce. |
| **Native conversation** | A frontend plus the session ID that frontend uses, such as `codex` and a UUID. |
| **Ownership record** | The new machine-local SQLite file that lists TUIs, launches and claims. |
| **Claim** | The row that says one launch owns one native conversation. |
| **Leftover agent** | An agent whose TUI is proven gone. |
| **Protected** | A claim that cannot be cleared yet, because nothing proves its agent stopped. |
| **Guard** | A small Brain process that leads an agent's process group. It is how Brain recognizes an agent and stops it. |
| **Lost record** | This boot had an ownership record, and the file at its path is not that one. |

Product text keeps the word "TUI", which `brain server status` already uses.

## Decisions

Pablo gave no reasons beyond the choices, so the reasons below are the writer's.

| ID and scope | Question and options | Recommended and why | User chose | Rejected | Followed recommendation? | Impact |
| --- | --- | --- | --- | --- | --- | --- |
| **G1** Ownership record | Where does Brain keep who owns each running conversation? A: one machine-local database shared by TUIs, hooks and the server. B: the shared server's memory, with launches waiting while it is rebuilt. C: the per-workspace databases with stronger process checks. | A. It survives a server restart, covers claims across workspaces and lets sessions start while the server is down. | A | B, C | Yes | A new file, created on upgrade and removed on downgrade. |
| **G2** Leftover agent after a crash | What happens to an agent that outlives its TUI? A: stop it gradually once its identity and its TUI's end are proven, otherwise keep it protected and show recovery steps. B: only stop it when asked. C: wait until it exits. | A. Nobody can see or use it, Brain already refuses its answers, and an unattended Mac recovers by itself. | A | B, C | Yes | A file change in progress can be cut short. |
| **G3** Switching into an owned conversation | What happens to a tab that switches to a conversation another tab has open? A: stop its agent, keep the tab, offer to reopen the previous conversation. B: warn and let both write. C: move ownership to the second tab. | A. One owner, and the first tab is not interrupted. | A | B, C | Yes | Text typed right after the switch can be lost. |
| **G4** Older TUIs during the update | A: defer the migration until older TUIs restart, and name them. B: run mixed versions with unknown ownership for older TUIs. | A. With B the one-owner rule has gaps while any old TUI is open. | A | B | Yes | Compatibility epoch 5. One restart of every open TUI. |
| **H1** The full design | A: approve as written, where `brain server release` could clear an unproven claim after a warning. B: approve with changes. C: not yet. | The writer recommended A. The Coordinator recommended B: a manual release must also have proof that the agent stopped, or that the Mac restarted. That keeps the one-owner rule without an exception. | B, with that one change | A, C | Yes, the Coordinator's. No, the writer's. | A conversation whose agent cannot be identified stays protected until the Mac restarts. See [What can stay stuck](#what-can-stay-stuck). |

The full design put four additions in front of Pablo by name, and H1 approves
them: `brain server release`, `brain killall` also stopping agents, the receiver
waiting until its TUI is registered again, and full session IDs in status.

The revision of December 27 keeps G2 and H1 as Pablo approved them: the same
moments, the same gradual stop, and no exception from proof. It changes what
counts as proof. Its one visible addition is a guard process beside each running
agent.

## What is missing today

| Gap | Where |
| --- | --- |
| A conversation is exclusive only inside one workspace, actor and channel. | `brain_sessions` in [database.rs](/src/state/database.rs) and [session_store.rs](/src/state/session_store.rs) |
| A lock names the TUI's process, and is freed as soon as that process is gone, even if the agent still runs. | `reap_dead_locks` in [database.rs](/src/state/database.rs), [receiver cleanup](/src/state/receiver/store/reconciliation/cleanup.rs) |
| Process start times are never recorded, so a reused process ID looks like the old process. | [bundle/owner.rs](/src/agent/controller/bundle/owner.rs), [singleton.rs](/src/tui/singleton.rs) |
| The server knows workspace leases, not sessions, and forgets them on restart. | [lease table](/src/server/lifecycle/table.rs), [heartbeat.rs](/src/server/control/heartbeat.rs) |
| A quitting TUI leaves the server before it stops its agents. | `SHUTDOWN_ORDER` in [shutdown.rs](/src/tui/runtime/shutdown.rs) |
| When a start hook refuses a conversation, the agent keeps running and nobody is told. | `target-conflict` in [the start hook](/scripts/agent_session_start_hook.py) |
| Skill sessions have no durable owner. | [skill lifecycle](/src/tui/app_skill_session/lifecycle.rs) |

## Architecture

```text
 TUI ──── claims, releases, recovers ────┐
 agent hooks ── claim on start/rotate ───┤──► ownership record (one file per boot)
 shared server ── checks registrations ──┤        decides who owns a conversation
 brain server status / release ── reads ─┘
 TUI ──── registers, heartbeats ─────────► shared server
                                              decides who receives messages
```

Two authorities, with separate jobs. The **ownership record** decides who owns a
conversation. The **shared server** decides which TUI receives a workspace's
messages. Neither stands in for the other: losing the server never frees a
conversation, and owning a conversation never makes a TUI reachable.

A new module, `src/ownership/`, holds all of it. Decisions are pure functions.
SQLite, process probes and the guard are thin shells around them.

| Unit | Job | Depends on |
| --- | --- | --- |
| `model.rs` | `TuiId`, `NativeConversation`, `SessionRole`, `AgentProcess`, `LaunchState`, `Protection` | Nothing |
| `decision.rs` | Pure: `tui_life`, `agent_life`, `claim_decision`, `release_decision` | `model` |
| `process.rs` | `ProcessProbe` trait and the real probe: start time, group members, boot ID. It sends no signal. | OS |
| `guard/` | The guard process, its lock and its stop request. The only code that signals an agent of a dead TUI. | OS |
| `witness.rs` | The note that says which record this boot uses | OS |
| `schema.rs` | Path, permissions, schema version, first creation, and whether a file is this boot's record | `rusqlite`, `witness` |
| `store/` | `tuis`, `launches`, `claims`, `read`: short transactions | `schema`, `model` |
| `recovery.rs` | Clear proven-stopped claims, ask guards to stop leftover agents | `store`, `process`, `guard`, `decision` |
| `handle.rs`, `lease.rs`, `service.rs` | One TUI's place in the record, one launch's row, and upkeep | `recovery`, `store` |
| `release.rs` | `brain server release`, `brain killall` and the downgrade | `recovery` |
| `report.rs` | The read-only model behind both status commands | `store::read`, server client |

## The ownership record

The file is `~/.cache/brain/ownership/<boot-id>.db`. The directory is `0700`, the
file `0600`. Every open refuses a symlink, another user's file, or a newer schema.

**One file per boot.** The boot ID is `kern.bootsessionuuid` on macOS and
`/proc/sys/kernel/random/boot_id` on Linux. No agent survives a restart of the
machine, so a new boot starts with an empty record, and that is all the "reboot
evidence" there is to check. The first TUI of a boot deletes files of earlier
boots. A boot ID that cannot be read is an error that stops the launch.

| Beside it | Holds |
| --- | --- |
| `~/.config/brain/ownership/<boot-id>.json` | The **note**: the identity of this boot's record. It is not in the cache, so it is still there when the cache was deleted. |
| `~/.cache/brain/ownership/<boot-id>.guards/` | Per launch, the lock its [guard](#proof-that-an-agent-stopped) holds and, when asked to stop, a request |

A record's **identity** is a random ID inside it plus its file number. A copy has
another file number. A new file that gets the same number has another random ID.

```sql
PRAGMA user_version = 1;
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
```

- **No write-ahead log.** With SQLite's rollback journal, a connection whose file
  was deleted, moved or replaced can no longer write. With a write-ahead log it
  still could. Both were tried.
- **`live_lock`** is the file name under `~/.cache/brain/live/` that this TUI
  keeps locked for its whole life. The kernel drops the lock when the TUI ends.
- **`native_id`** is empty until the frontend reports it. A placeholder such as
  `pending-receiver-…` never becomes a claim.
- **`reserved`** is a closed Main that its TUI still holds under M2. It has no
  agent, so it is free as soon as the TUI is gone.
- **Never stored:** message or prompt text, credentials, the server lease ID,
  ingress IDs, webhook tokens, skill-completion tokens, environment values, or
  workspace paths.

The workspace database keeps its schema, version 14, and its jobs: saved tabs,
history, scope and completion. `brain_sessions.locked_pid` stays as the
workspace's own bookkeeping. It no longer decides on its own that a conversation
is free.

### Identity across workspaces and profiles

A claim's key is the frontend and its session ID. All three frontends use UUIDs,
so two profiles that show the same ID are treated as the same conversation. If
that is ever wrong, Brain refuses a launch it could have allowed, and never the
other way round.

## Claiming

| Moment | What happens |
| --- | --- |
| **Resume a saved conversation** | Claim it before the agent starts. If refused, nothing starts. |
| **Fresh, ID chosen by Brain** (Claude, pi) | Claim that ID before the agent starts. |
| **Fresh, ID chosen by the frontend** (Codex) and fresh receiver runs | Record the launch with no ID. The start hook claims the real one. |
| **New conversation in a tab** (`Ctrl+N`, `/new`, `/clear`, `/resume`) | The start hook claims the new ID, updates the workspace database, then lets go of the old ID. |
| **Reopen a reserved Main** | The new launch takes the claim from the reserved row in one transaction, only within the same TUI. |

`launch_nonce` guards every write. A row changes only if its nonce matches the
caller's, and for launches also its `revision`. An event from an older launch
matches nothing and does nothing.

**Claim decision.** Read the row, probe processes with no transaction open, then
open `BEGIN IMMEDIATE`, confirm the row did not change, and apply. A changed row
restarts the decision.

| Current owner of the conversation | Decision |
| --- | --- |
| None, or this launch | Grant |
| A reserved row of the same TUI | Transfer |
| Another launch, TUI live or not proven gone | Refuse: already open |
| Another launch, TUI gone, agent stopped | Clear it and grant |
| Another launch, TUI gone, agent running (its guard lives) | Ask the guard to stop it, then decide again |
| Another launch, TUI gone, neither proven | Refuse: protected |
| Unknown, because the record is [lost](#a-lost-record) or damaged | Refuse |

**Interrupted binding evidence.** A receipt carries its owning TUI, launch nonce,
frontend/native ID, and the launch revision reserved by the successful claim
transaction before any workspace or receipt write. Every new binding attempt,
even for an already-held ID, advances that revision. Final binding compares it
before releasing the previous claim, then advances it again. Maintenance takes
an owned launch snapshot before reading the receipt and requires the receipt,
snapshot, and current revision to agree atomically. Legacy receipts without
this evidence preserve claims; a reader never invents a revision from current
state. This applies whether receipt publication precedes or follows final
binding, including the skill hook's bind-before-receipt path.

**Lock order.** The workspace database first, the ownership record second. Code
that holds an ownership transaction never opens or waits for a workspace
database. A crash between two steps leaves an extra claim on the same launch.
That is safe, and the launch's owner removes it.

**Start order in the controller.** State `claimed` with the claim, then
`spawning`, then the grant, then the process, then `running` with its process ID
and start time. `spawning` and the guard's lock file are there before the process
can exist, so a `claimed` row with a dead TUI never had an agent.

## Proof that an agent stopped

### What the system can prove

| Evidence | What it proves |
| --- | --- |
| No process has the ID, and its group is empty | The agent and everything in its group ended. |
| The ID now has another start time | The same. The kernel does not reuse an ID while its group exists. |
| The ID has the same start time | Nothing. macOS reports whole seconds and Linux hundredths, and an ID can come back sooner. |
| A probe that failed | Nothing |
| A check that was right a moment ago | Nothing about the moment of a signal. The ID can change hands in between. |
| A kernel lock that only the agent's guard takes is held | The guard lives, so the group it leads is the agent's group. |

So a start time can end a claim but never identify an agent, and no process may
signal an agent because of what it saw.

Both systems have calls that are bound to one process, and none of them fits.
macOS can signal one exact process (`proc_signal_with_audittoken`), but not its
group. Linux can signal a group through a process handle (`pidfd`) from version
6.9, but that handle ends with the TUI that holds it. Both need unsafe code, which
this repository forbids, or a new dependency. The guard needs neither and covers
the whole group on both systems.

### The guard

Brain starts each agent through itself: `brain __agent-guard` leads the agent's
process group, takes the launch's lock, then starts the agent's command as its
child. The process ID that Brain records is the guard's.

- It refuses to start the agent if its TUI is already gone.
- While its TUI lives it does nothing. The controller stops the group as today,
  and the guard passes on the agent's exit code.
- When its TUI ends, it hangs up on its own group, as the closed terminal does
  today, and then waits until the group is empty or somebody asks it to stop.
- Another process asks by writing the launch's stop request. The guard acts on it
  only when its TUI is gone. It hangs up, terminates and kills its **own** group,
  which the kernel addresses without any process ID, so the signal cannot reach a
  stranger.
- It holds the lock for its whole life. Any end of it drops the lock.

Nothing else signals an agent of a dead TUI. A live controller still signals the
group it started: that process is its own child, and the kernel keeps the ID of a
child until its parent has collected it.

### The decision

`agent_life`, for an agent whose TUI is gone:

| Recorded | Observed | Life |
| --- | --- | --- |
| `claimed` or `reserved` | Anything | **Stopped** |
| `spawning`, no process ID | Anything, even a guard | **Unproven** |
| Process ID | Its guard's lock is held | **Running** |
| Process ID | No guard, no process in the group | **Stopped** |
| Process ID and start time | No guard, the ID has another start time | **Stopped** |
| Process ID | No guard, the ID has the same start time, or none was recorded | **Unproven**: not identified |
| Process ID | No guard, group exists, leader gone | **Unproven**: child processes remain |
| Process ID | A check failed | **Unproven** |

A free guard lock alone proves nothing, because a guard can be killed while its
agent goes on. The evidence is read again right before a claim is cleared.

The controller that started an agent has better evidence: its own confirmed
shutdown of the group. It releases with that and needs no probe.

`tui_life`:

| Observed | Life |
| --- | --- |
| Its live lock is held | **Live** |
| Not held, and its process is gone or has another start time | **Gone** |
| Not held, and the same process has registered a newer TUI (**Restart brain** keeps the process ID) | **Gone** |
| Anything else | **Unknown**, treated as live |

A missed heartbeat, an expired lease, a closed terminal and a dead server are
never evidence.

## Recovery

| When | Scope | Clears proven-stopped claims | Stops identified leftover agents |
| --- | --- | --- | --- |
| A TUI starts, before it restores tabs | Its workspace | Yes | Yes |
| A TUI starts, and every 30 seconds after | The machine | Yes | No |
| A claim meets another launch's claim | That conversation | Yes | Yes |
| `brain server release` | The chosen conversation | Yes | After confirmation |
| `brain killall` | The machine | Yes | Yes |

Stopping means asking the agent's guard, which uses the stages of a normal quit:
hang up, terminate, kill, with the same waits. Brain then needs **Stopped** before
it clears the claim. If the guard ends and that is not proven, the claim stays.

Immediately before guard stop I/O, after the final slow probe, every caller
rechecks the original record and the current launch against the owner snapshot.
A lost record or changed launch authorizes no stop request.

All probes and waits run on workers, never on the UI thread or inside a
transaction. Restored tabs show **Starting…** while recovery runs.

**Places that trust a dead TUI today.** `reap_dead_locks` and the receiver
cleanup checks ask one question instead: is this conversation, or this instance,
still protected? They free a lock only when it is not.

### A lost record

A boot gets one record. Once a TUI could have used it, no other file can take its
place, because nobody could tell what the first one protected: a live TUI knows
its own claims, but nobody speaks for a leftover agent, or for one that was killed
while starting. So a lost record is not replaced or rebuilt. **Restarting the
computer is what ends it**, and the new boot ID is the proof.

| Note | File | Meaning |
| --- | --- | --- |
| None | None | **First use** in this boot. Create the record. |
| "Being created" | Anything | The first creation was interrupted and nobody could use the file yet. Start over. |
| Names a record | That record | Normal |
| Names a record | Missing, or another file | **Lost** |
| None | Any file | **Lost** |
| Unreadable or not understood | Anything | **Lost** |

The first use writes "being created", then the complete record, then its identity,
all under one lock. TUIs that start together agree on one record.

While the record is lost:

| Who | What happens |
| --- | --- |
| **A new process** | It cannot claim, whether it comes before or after anybody noticed the loss. A new TUI does not open, and says why. |
| **An open TUI** | It starts no agent and no receiver job. It says so once. Its server registration stays, but it cannot register with another server. |
| **A running agent** | It continues in its conversation, and a receiver answer in progress is delivered. A switch to another conversation is refused and the agent is stopped, as below. |
| **A leftover agent** | It is not stopped, and its conversation is not freed. |
| **`brain server release`, `brain killall`, a downgrade** | They clear nothing. The downgrade changes nothing. |

The message is: "Brain lost its record of running conversations. Agents that are
running continue, but no other one can start until you restart this computer."

**Processes from before the loss** cannot use what they still have open:

- **A TUI's connection.** Before and after each record operation, Brain requires
  the original database file and a safe authority note naming its exact identity.
  A retained connection cannot keep granting authority after the note alone is
  lost. Final spawn, guard-stop, cleanup and server re-registration checks use
  the same boundary, without a process probe or writer-lock wait. Each transaction
  also requires the record's own ID, exactly once, before it reads or writes an
  owner. The UI's cached check reads only files.
- **An agent's hook.** The launch grant carries the record's identity and fixed
  home/boot path. Hooks derive that boot's note from this captured path, never
  ambient home settings, and check it alongside the pinned record before each
  ownership write and commit, and again after a successful claim. The grant
  format does not change. Without the record or its matching safe note, a hook
  accepts only the conversation that this launch was already bound to, which its
  private receipt names. It never accepts a new one.

When the original file and its matching private note are both present again,
this boot's record can be reused. Restoring only one does not restore authority.

**A damaged record.** If the file is still there but cannot be read, or a launch
names a conversation without holding its exact claim, the same rules apply. Hooks and
TUIs check this alike. Restoring the claim makes the record usable again. An open TUI
finds out with its next launch or its 30 second check. The message is: "Brain's
ownership record is damaged. Restart this computer to start a new one."

### What can stay stuck

If a TUI is killed between "about to start the agent" and "the agent's process
ID is recorded", Brain never learned which process to look for. No later check
can prove that agent stopped. The same is true if somebody kills an agent's guard,
or if only some of its child processes remain.

- The conversation stays protected. Other conversations are not affected.
- When child processes remain, or a process that may be the agent has its ID,
  `brain server release` lists observations only while group evidence remains
  unchanged across the listing. Their ownership remains unverified: Brain does
  not stop them or suggest terminating them. Changed evidence suppresses the
  list. Fresh stopped evidence on a later retry permits release.
- When no process ID was recorded, **restarting the computer is the only
  supported recovery.** There is no force option.
- A [lost record](#a-lost-record) stops every new launch on the computer until a
  restart. It takes somebody deleting or replacing Brain's files while it runs.
- On an unattended Mac, one email or SMS conversation can wait for that restart.
  Its jobs follow the existing bounded recovery and unavailable-notice rules.

## Switching into a conversation that is open elsewhere

The start hook runs after the agent has switched. When the claim is refused it
changes nothing in either database and writes `binding-refused.json` in its
private launch directory, with the launch nonce, the session ID and a reason.

1. The TUI sees the file on its next tick and checks the ownership record itself.
   The file alone is never enough.
2. It stops that agent with the normal controller shutdown.
3. The tab stays, with: "This conversation is already open in *workspace*, tab
   *title*. Press Enter to reopen the previous conversation, or Ctrl+X to close."
4. Enter and the palette's **Retry failed session** both reopen the tab's saved
   conversation. A skill tab has no previous conversation and offers only close.
   A receiver run ends as a child exit and follows its existing recovery policy.

If the check finds that the other owner was a leftover that is now cleared, the
message is: "This conversation was left behind by a TUI that ended. It is free
now. Reopen the previous conversation, then switch again."

If the ownership record could not be reached, the agent is stopped too, with:
"Brain could not protect this conversation, so it was stopped." The saved
conversation of the tab stays saved.

**Operational Start failure.** Workspace contention or failed binding publication retains acquired protection and requests normal controller shutdown after revalidating the exact grant, live launch and any acquired claim. An own claim without current final receipt proof does not dismiss the failure. A tab rename or delayed process observation leaves the binding outcome unchanged. Revoked or superseded attempts publish nothing, and a later successful binding invalidates an older report. Failed compensation keeps the existing pending proof and both claims for stopping or exact later settlement.

**What each frontend does by itself.** Claude 2.1.358 warns and switches. pi
1.12.0 switches without a word. Codex 0.180.0 refuses to open a conversation that
another process is writing. Nothing changes hands then, and Brain has nothing to
do. Codex also reports a switch only with the next prompt, so Brain refuses it at
that moment. Brain's rule does not depend on any of this.

**A start event that never arrives.** The stop hook compares the session ID of
the finished turn with the launch's claims. If this launch does not hold it, the
hook claims it when it is free, and writes the same refusal file when it is not.
It never changes which conversation the tab is saved under, because the turn may
belong to another agent run inside this one.

## The shared server

Election, one server per machine, idle shutdown and the browser-only habits
case do not change. Control protocol 4 adds:

- **`tui_id` on `Register`.** The server accepts it only if the ownership record
  lists that TUI with the same process and workspace, its live lock is held, and
  the existing registry, manifest, root and singleton checks pass. File and
  database reads stay outside the lease mutex. Background habits leases have no
  `tui_id`.
- **`StopIngress { generation, lease_id }`.** The lease stays, but the server
  treats the workspace as not accepting messages.
- **`LiveTuis { generation }`.** Per lease: `tui_id`, workspace ID and name,
  process ID, receiver enabled, accepting. No lease ID, ingress ID or path. If
  the list exceeds the 16 KiB frame, the server returns `omitted: true` and
  status uses the ownership record alone.

`Snapshot` keeps its shape, so an older `brain server status` still answers.
Every other request from another protocol version is refused as today, and an
older TUI that finds a live newer server never starts its own.

**After a server restart.** Every TUI elects or finds the new server, then
registers with the same `lease_id`. A delayed heartbeat or unregister carries an
old generation or lease ID and changes nothing. Running agents are not touched,
except receiver work issued but not yet adopted (see Receiver readiness). A
TUI whose record is lost would be refused, so it neither starts nor joins a
server. It takes no messages until the computer restarts.

**Receiver readiness.** The receiver starts a new job, ordinary or recovery, only
when its TUI is registered with the current server, startup recovery for the
workspace has finished, **and** the ownership record is still this boot's one. A
running job continues, and committed answers are still delivered. The exception
is receiver work whose agent launch was issued but not yet adopted when
registration was lost: it is stopped and, after cleanup, reports unavailable,
even if registration returns at once.

**Quitting.**

1. `StopIngress`, with a 2 second limit. A missing server is not an error.
2. Stop the receiver.
3. Stop every agent and wait for confirmed exits.
4. Release the claims of confirmed exits. Keep the rest.
5. Unregister. The server applies its existing shutdown rule.
6. The remaining steps as today. The live lock is dropped last.

An agent that would not stop becomes a leftover, and the exit message says so and
names `brain server status`.

## Status

`brain server status` reads the ownership record itself and asks a running
server for its registrations. It starts nothing, writes nothing, creates no file
and works with no server.

```text
Brain server  running
Process       4211
Live TUIs     2

brain
  TUI 7f3a5c21  process 5120, Brain 0.125.0
    Receiver    on, answering an email
    Main        claude  3c9e1b52-6f0e-4a55-9a51-0d2f6f1f6f11  running
    Additional  codex   0199a7c4-55d2-7c31-8f0a-2f9f2f0f7a10  running   "brain-abc"
    Email       claude  88aa40d1-0a8f-4f8e-9d0e-6c1b1b2f3a44  running
family
  TUI b2104e9d  process 6033, Brain 0.125.0
    Receiver    on, idle
    No open sessions

Needs attention
  brain  codex  0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b
    Its TUI ended and the agent may still be running.
    Check it with: brain server release codex 0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b
```

| Item | Values |
| --- | --- |
| Session state | `starting`, `running`, `stopping`, `closed, kept for this TUI` |
| Session ID not known yet | `not known yet` |
| Receiver | `off`, `on, idle`, `on, answering an email`, `on, answering an SMS`, `on, waiting for the server` |
| TUI without a registration | `reconnecting to the server` |
| No server | `Brain server  not running`, then the same TUIs and **Needs attention** |
| Server of another version | `Brain server  running a different version`, and what to restart |
| Record lost, damaged or busy | Its message in place of the TUIs, which are not known then |

`brain receiver` and `brain receiver status` add two rows per workspace, **Owner**
(`TUI 7f3a5c21` or `none`) and **Activity** (`idle`, `answering an email`,
`answering an SMS`, or `waiting for the server`). The palette's receiver status
shows the same.

**`--json`** on `brain server status`, `brain receiver` and
`brain receiver status` prints one object with `schema_version: 1` and stable
kebab-case values. It holds the fields above, full IDs, and `null` for an ID not
known yet. `record` is `readable`, `lost`, `damaged` or `busy`. Color never appears
in it.

## Clearing a stuck conversation

```text
brain server release [<frontend> <session-id>] [--yes]
```

| Situation | Result | Exit |
| --- | --- | --- |
| No arguments, in a terminal | List what needs attention and choose one | |
| No arguments, not in a terminal | Print the list and the exact command for each | 2 if any, else 0 |
| Nothing needs attention, or no such claim | Say so | 0 |
| Its TUI is live or not proven gone | Refuse, name the workspace and tab | 1 |
| Agent proven stopped | Clear it | 0 |
| Agent running, its guard lives | Ask to stop it. `--yes` skips the question. Stop, prove, clear. | 0, or 1 if it would not stop |
| Child processes remain, leader gone | Refuse; list observed process IDs and names only when group evidence is stable, marking ownership unverified | 1 |
| A process has the agent's ID, and nothing proves that it is the agent | Refuse; show stable observations as unverified, suggest retry after fresh stopped proof or a computer restart, and give no termination instruction | 1 |
| No process ID was recorded | Refuse, and say that restarting the computer clears it | 1 |
| The record is lost or damaged | Refuse with its message | 1 |

A launch with no session ID yet is chosen from the list, and addressed as
`<frontend> launch:<first 8 characters of its nonce>`.

The palette gets **Clear a stuck session**, always listed. It opens a picker with
the same rows and runs the same function. With nothing to clear it says "No stuck
sessions." It has no shortcut.

## Update and downgrade

| Contract | Before | After |
| --- | --- | --- |
| Compatibility epoch | 4 | 5 |
| Control protocol | 3 | 4, introduced in 0.125.13 |
| Launch grant | 1 | 2, adds `tui_id`, `ownership_db` and `ownership_id` |
| Ownership record | none | 1 |
| Workspace database, registry, users, tasks | 14, 5, 1, 2 | unchanged |

**Up** (`live_ownership`, introduced with the first release that claims):

1. Check every workspace's managed files first. Change nothing if one is unsafe.
2. If this computer keeps nothing about ownership yet, create this boot's record.
3. Install the new hooks in every ready workspace.

It runs again on later starts and repairs hooks. It never replaces a lost record.
If older TUIs or an older server are live, the existing deferral applies: the new
binary is installed, the migration waits, and commands name the TUIs to restart.

**Down:**

1. Refuse while a TUI or server is live, as today.
2. Clear proven-stopped claims and stop identified leftover agents.
3. If a claim is still protected, stop before changing any hook or file. Name each
   conversation and its `brain server release` command, or the restart it needs.
   Do the same if the record is lost or damaged, because then nothing is known.
4. Restore the exact 0.124.0 hooks in every workspace.
5. Delete both ownership directories last, the note after the record.

Saved tabs, titles, order, receiver jobs and answers live in the workspace
database, whose schema does not change, so both directions keep them. Agents left
by a crash of an older Brain before the update are not covered.

## Privacy

- Status, JSON, logs and refusal files hold no message text, prompt, answer,
  address, credential, lease ID, ingress ID, webhook URL, completion token or
  workspace path.
- Tab titles and full session IDs appear in status, because people need them to
  recognize and resume a conversation. Logs use the first 8 characters of an ID
  and never a title.
- The record, the note, the guard files, their directories and the refusal file are
  readable only by their owner. The note holds a random ID and a file number.

## Limits

- Brain protects only conversations started through Brain. Claude's own
  live-session list is still honored. Codex and pi offer nothing like it.
- Text typed right after a refused switch can be lost.
- An agent stopped after a crash may have been in the middle of a file change.
- A process that leaves its agent's process group is not tracked, as today.
- Each running agent has a guard process beside it. In a trial it used 1.7 MB and
  no measurable processor time.
- Brain recognizes a lost record by its note. It cannot tell if somebody deletes
  both `~/.cache/brain` and `~/.config/brain` while agents run, or writes older
  content into the same file. The second folder also holds the list of workspaces.
- An agent that another agent starts inside a tab inherits that tab's launch
  environment, as today. M3 does not tell the two apart. The stop-hook check keeps
  both conversations claimed.

## Verification

**Unit, pure.** Every row of the tables above, for all three frontends where the
frontend matters.

**Process level, real binaries and real SQLite.** Two or more processes meet at a
barrier, then race. Cover both winners. No sleeps as synchronization.

| Area | Must be shown |
| --- | --- |
| Competing claims | Two workspaces and one conversation: one winner, the loser starts nothing |
| Stale events | Late start, stop, completion, release, heartbeat and unregister change nothing |
| Rotation | A crash after each step leaves the conversation owned by its launch |
| Process identity | With evidence chosen by the test: an ID reused within the same second, reused later, without a recorded start time, unreadable, changing between two looks, and changing during a stop. None of them stops or frees anything it should not. |
| The guard | A real guard in a real terminal: an agent that ends, one that ignores hangup, one that leaves children, a request under a live TUI, a TUI that is already gone, a killed guard |
| Lost record | A new process that claims after the file was deleted, or replaced by an older copy, and before anybody noticed: refused, and no file appears. The same for open TUIs, hooks, release, killall and downgrade. A leftover and an uncertain launch stay protected. A new boot starts over. |
| First use | Several TUIs at once agree on one record. A creation interrupted at each step starts over. |
| Crash points | Killed at `claimed`, `spawning`, `running` and `stopping` |
| Server | Killed during use, two TUIs re-register, old generation refused, one server elected |
| Order | Quit keeps the lease until agents have stopped |
| Compatibility | Older TUI live during the update, older client against a newer server, downgrade refused and allowed |
| Read-only | Status and refused releases leave every file unchanged |

**Public acceptance, new `O` cases.** Real `brain` commands and a real terminal,
with isolated homes, simulated email, SMS and models, never real providers.
"All" means Claude, Codex and pi.

| Case | Frontends | Requirement |
| --- | --- | --- |
| O01 | All | Status and JSON show Main, Additional and Skill with the right TUI, frontend and ID. A planted secret appears nowhere. |
| O02 | One | A TUI with no tabs, opened through an alias, shows its receiver as idle |
| O03 | All, email and SMS | Active and idle receiver differ in both status commands |
| O04 | All | The same conversation in two workspaces: one opens, the other is refused |
| O05 | All | A tab that switches into an owned conversation is stopped, says where it is open, and reopens the previous one. The first tab gets every later turn. Codex refuses by itself while the other agent runs, so its case then switches into a conversation that a closed Main still holds. |
| O06 | All | A new conversation in one tab updates that tab only, and survives a restart |
| O07 | All | The TUI is killed and its agent survives: the next start stops exactly that agent and resumes |
| O08 | One | Killed in the middle of a start: protected, release refuses, a new boot ID clears it |
| O09 | All | The server is killed: agents continue, both TUIs return, a waiting job starts only after registration |
| O10 | One | Three workspaces started together: one server |
| O11 | One | One of two TUIs quits: the other is unaffected. The last one ends the server. The habits page keeps it. |
| O12 | One | Update beside a live 0.124.0 TUI waits and names it. Downgrade refuses while protected, then succeeds. |

That is 29 cases: six "All" cases on three frontends (18), O03 on three
frontends and two channels (6), and five single ones. The M1 and M2 matrices run
again, because this changes launches, hooks and the server.

## Roadmap acceptance

| Roadmap criterion | Design section | Evidence |
| --- | --- | --- |
| Status distinguishes workspace, TUI, role, frontend, ID, receiver owner, idle and active, without private data | [Status](#status), [Privacy](#privacy) | O01, O02, O03 |
| One winner. Late events cannot affect a newer owner. A new conversation updates the right tab. | [Claiming](#claiming), [Switching](#switching-into-a-conversation-that-is-open-elsewhere), [A lost record](#a-lost-record) | O04, O05, O06, stale-event and lost-record tests |
| One server after any start or recovery. TUIs reestablish ownership first. A disconnected live controller stays protected. Proven termination frees. | [Proof](#proof-that-an-agent-stopped), [Recovery](#recovery), [The shared server](#the-shared-server) | O07, O08, O09, O10, process-evidence and guard tests |
| Closing one TUI preserves others. Last exit and habits as before. No competing server. | [The shared server](#the-shared-server), [Update and downgrade](#update-and-downgrade) | O11, O12 |
