# Glossary

Plain-English terms the user says, mapped to the Rust identifiers / modules
they name. When the user refers to something by an everyday word, look it up
here to find the code. Keep this in sync when you rename a concept.

## Workspace vocabulary

| Plain English | What it means | Code / storage |
| --- | --- | --- |
| **workspace** / **brain workspace** | One selected Brain root plus its portable notes, tasks, config, personalization, manifest, and skill customizations. | `workspace::WorkspaceContext`; `<workspace-root>/` |
| **canonical workspace name** | The normalized registry key shown by `brain workspace list` and propagated to detached Brain children. It is trimmed, lower-case, and matches `[a-z0-9][a-z0-9_-]*`. | `workspace::WorkspaceName`; `MachineRegistry.workspaces` key |
| **workspace alias** | A machine-local alternate selector that resolves to one canonical name. | `WorkspaceRecord.aliases` |
| **workspace UUID** | Portable, immutable identity. It survives canonical rename, root changes across machines, aliases, and default changes, and keys runtime paths. | `WorkspaceId`; `.config/workspace.json`; `WorkspaceRecord.workspace_id` |
| **default workspace** | The canonical record selected only when `--workspace/-w` is omitted. Changing the default workspace never changes access mode or any record field. | `MachineRegistry.default_workspace` |
| **selected workspace** | The one immutable root/name/UUID/local-user snapshot resolved at command bootstrap. Ordinary runtime code receives this context instead of reopening the registry. | `CommandContext`; `Arc<WorkspaceContext>` |
| **inbound email (user -> brain)** | An address the person may send from to initiate work in Brain. Every configured person needs at least one. | `User.emails` entries with `inbound_allowed: true`; `.config/users.json` |
| **outbound email (brain -> user)** | The person's selected delivery address for Brain's replies. It must be one of their enabled inbound emails. | `User.response_email`; `.config/users.json` |
| **local user** / **local actor** | The immutable local `ActorContext` resolved once during ordinary-command bootstrap from the machine's `local_user_id`. A legacy-ready workspace without `users.json` retains that ID as an interactive compatibility actor without creating portable state. | `CommandContext::actor`; `actor::local_actor` |
| **workspace-only access** | Advisory prompt enforcement plus best-effort capability filtering. Brain supplies trusted boundary instructions, selected-root cwd, a minimal environment, and capability filtering. It is easy to bypass and is not tenant isolation. | `access::AccessMode::WorkspaceOnly`; `AccessPolicy`; `CapabilityPlan` |
| **unrestricted access** | The compatibility/default mode for the first workspace. Brain supplies no boundary prompt and lets the selected frontend use its ordinary global capabilities. | `access::AccessMode::Unrestricted` |
| **remote workspace identity** | The strict portable manifest at the configured sync target. Its UUID and schema must match the selected workspace before any remote data lane runs; setup may publish it only to an empty remote or after exact UUID adoption. | `sync::identity::VerifiedRemote`; remote `.config/workspace.json` |
| **migration journal** | UUID-scoped, machine-local progress for explicit legacy-to-multi-workspace cutover. It persists the original plan and backup across retries, then disappears after final verification. | `migration::MigrationJournal`; `<workspace-cache>/migrations/multi-workspace-v1.json` |
| **workspace requirement** | One centralized readiness/feature-health row. Availability is required; optional features are independently `off`, `ready`, or `incomplete`, never inherited from another workspace. | `workspace::requirements::{Requirement, RequirementsReport}` |
| **persona** | What Brain knows about **one person** — their name, role, who they work for, their project namespaces, and their tag styles. A workspace holds one per portable member, so "my persona" means the entry for this machine's local user. Managed with `brain persona` (`brain personalize` is a hidden alias). | `personalization::persona::Persona`; one entry in `<workspace-root>/.config/personalization.json` |
| **the personas store** | The whole keyed file: `schema_version` plus user ID → persona. Version 1 was a single unowned persona and migrates onto whichever machine's local user reads it. | `personalization::personas::Personas`; `<workspace-root>/.config/personalization.json` |
| **default agent frontend** | Which frontend the brain panel opens on **this machine** when no `--claude` / `--codex` / `--pi` flag is passed. | `agent::default_frontend`; `default_agent_frontend` in the selected record's env |

## The two-axis layout model

The merged `brain` shell has **three main views** and **one optional app-level panel**.
At most one main view shows at a time; the brain panel appears only when at least
one session is admitted and hides to full-width main-view geometry when zero
sessions are open.

| Plain English | What it means | Code |
| --- | --- | --- |
| **main view** | One of the three full-screen surfaces you switch between. | `main_view::MainView` (`src/main_view.rs`) |
| **tasks view** | The task-management surface (agenda, triage, habits). The **default** at startup. | `MainView::Tasks`; `tui::state::TasksState`; `src/tasks/` modules |
| **brain directory view** / **brain search view** | The fuzzy-search-over-the-selected-workspace surface (this was *bare `brain`* before the merge). | `MainView::BrainSearch`; `src/picker/`, `src/entry.rs` |
| **bucket** | One top-level directory the search view walks and groups results under: `capture/` plus the four PARA folders. | `entry::Bucket` (its directory name comes from `Bucket::dir_name`, the one bucket-to-directory mapping); roots in `tui::search_view::all_bucket_roots` |
| **search command** / **`brain search`** | The non-interactive note search for scripts and agents: every word on one line of a note, or all of them in its path, over the buckets and the root `scratch.md`. Not the brain search view, which fuzzy-matches names inside the TUI. | `search::` (`src/search/`); `command::search`; `cli::NotesSearchArgs` |
| **capture** / **the in-basket** | The user-managed `capture/` directory in a workspace root, where they dump notes, photos, and files before anything decides where those belong. Brain guarantees it exists, keeps it searchable, and can drop a fresh empty note into it (the palette's *Create a new capture note*); filing its contents is the `process-capture` skill's job, and `triage weekly` runs that pass. It is never a filing destination. | `workspace::ensure_capture_directory` / `CAPTURE_DIRECTORY` (`src/workspace/initialize.rs`); `Bucket::Capture`; `startup_migration::capture_directory`; `capture_note` (`src/capture_note.rs`); `skills/process-capture/SKILL.md` |
| **logs view** | The scrollable diagnostic-log surface reached through the palette or the three-view cycle. | `MainView::Logs`; `tui::state::ShellState`; `src/tui/logs_view.rs` |
| **brain panel** | The live agent chat session in a PTY. Claude is the default; `--codex` / `-cx` selects Codex, and `--pi` / `-pi` selects pi. App-level: the panel does **not** belong to a main view and stays open across a view switch. (Formerly called the *claude panel* in the `tasks` project.) | `src/agent/controller/` (`AgentController`); `src/pty_pane.rs` (`PtyPane` transport); controller ownership in `tui::state::BrainPanelState`; frontend configuration in `tui::state::AppContext` |
| **brain-panel tab** | Which session the brain panel is showing: the main session (`BrainTab::Main`) or one additional manual, skill-session, or receiver-run tab (`BrainTab::Session(SessionTabId)`). Every additional tab shares one lifetime-monotonic ID order, while its kind-specific metadata stays distinct. | generic storage in `tui::state::brain::sessions`; active identity in `tui::state::ShellState`; navigation in `src/tui/app_brain_tab.rs` |
| **manual session** | A persistent interactive conversation, either Main or a named Additional tab. Its durable ID, title, order, and native-session mapping survive shell shutdown and bulk preserve-close; individually closing an Additional session removes its mapping, while closing Main reserves its exact conversation until TUI quit. | `manual_session::ManualSessionRecord`; `state::manual_session`; `tui::app_manual_session` |
| **skill session** | A dedicated ephemeral agent session for **one prompt**, run in its own brain-panel tab and auto-closed when the run signals completion. Daily triage is the builtin one; a workspace declares its own in the `skill_sessions` env array (`title`, `prompt`, `command_label`). Nothing requires the prompt to be a skill; that is just the intent. | `src/skill_session/` (`SkillSessionSpec`, `SkillSessionKey`, `signal`, `prompt`); `src/tui/app_skill_session/` (`issued.rs` retains final spawn and exact signal/admission custody) |
| **receiver-run tab** | A background brain-panel tab reserved for one claimed durable receiver job, unique isolated-run instance, and dedicated `AgentController`. Its fresh or native-resume prompt is initial launch data, never injected interactive input. A workspace process admits at most one at a time and shuts down a rejected duplicate. Background admission and terminal removal always preserve keyboard focus, active main view, and any existing tab selection; when admitted into an empty panel, `reconcile_brain_after_change` opens the split on the saved side and selects the receiver as the sole visible tab (keeping keyboard focus on the main view), and removing a sole receiver collapses the panel back to full width. | coordinator in `tui::app_brain::receiver`; metadata and controller in `tui::state::brain::sessions` |
| **panel** | Generic term; in this app the only panel is the brain panel. | — |
| **sub-view** | A mode *inside* one main view, never a fourth entry in `MainView::CYCLE`. Two main views have them. The **tasks view**'s sub-views are its tabbed modes (`today`, `mit`, `past_due`, `week`, `habits`, `backlog`, `all`); these were called "views" in the old `tasks` project, and `Tab` / `Shift+Tab` cycle them. The **brain-directory view**'s sub-views are the fuzzy **search** picker and the directory **tree**; `Alt+Enter` switches to the tree on the highlighted entry, `Ctrl+E` switches to it at the brain root, and `Alt+Enter` or `Esc` returns. | tasks: `view::View` + `View::CYCLE` (`src/tasks/view/`); brain directory: `tui::state::BrainDirView` (`src/tui/state/shell.rs`) + `src/tree/` |
| **tree sub-view** / **the tree** / **the file explorer** | The brain-directory view's directory tree: the entries the search picker already collected, nested under the current search scope, with a synthetic `../` row that re-roots one level up and never climbs above the brain root. "File explorer" is the same thing under the name its palette rows use — `Alt+Enter` opens it on the highlighted entry, `Ctrl+E` at the brain root with nothing expanded. | `tree::TreeView` (`src/tree/`); glue in `src/tui/tree_view.rs`; `EntryCommand::Explore`, `GlobalAction::OpenFileExplorer` |
| **hidden row** | A tree row whose path has a dotted component below the walk root — the dotted name itself *and* anything inside it. Out of sight by default; `.` (or the palette's Show / Hide hidden files row) brings them in, dimmed, and writes the choice to the portable `show_hidden_files` config. The search picker never lists them. | `entry::hidden_below`, `entry::Hidden` (`src/entry.rs`); `TreeView::show_hidden`; `GlobalAction::ToggleHiddenFiles` |
| **focus** | Which surface receives keystrokes: the active main view, or the brain panel. `Alt+H` focuses the active main view and `Alt+L` focuses the brain panel (logical routing on either saved side). | `tui::state::ShellState` |
| **session handle / admission registry** | The authoritative runtime identity and lifecycle phase (`Starting`, `Live`, `Closing`) for every admitted tab. Visibility, projected tab order, and checked close revalidation derive strictly from admitted handles, distinct from a pending skill start waiting with no tab slot. | `tui::model::SessionHandle`; `tui::state::brain::admission::{AdmissionRegistry, AdmissionPhase}` |
| **Main reservation** | Closed Main retaining its durable mapping and native `locked_pid` until TUI quit so `Ctrl+M` / **Reopen Main** resumes the exact conversation without auto-relaunching or adopting unrelated recency. | `tui::app_manual_session::history::MainHistoryState::Reserved` |
| **issued manual spawn** | A Main or Additional tab whose workspace registration is complete and whose controller may have entered the transport. Canceling prevents attachment while Brain retains the controller for checked shutdown. | `agent::controller::issued::IssuedSpawn`, `tui::app_manual_session::ManualSpawn` |
| **issued receiver spawn** | An ordinary or recovery Email or SMS launch handed to a worker. Brain retains the exact Starting admission while the worker runs and keeps the registration through adoption or checked cleanup. | `tui::receiver::{IssuedReceiverRun, IssuedRecoveryRun}`, `tui::app_brain::receiver::{launch_effects, recovery_launch::effects}` |
| **detached cleanup** | Retained cleanup ownership for an unconfirmed controller shutdown, uncommitted manual store release, or fenced receiver launch/answer cleanup that occupies no tab slot once detached and retries until confirmed. | `RetainedFailedController`; `DeferredAdditionalRetire`; `LaunchCleanupPendingReceiverRun`; `ReceiverAnswerControllerCleanup` |

## Session taxonomy

| Category | Subtype | Lifetime and ownership |
| --- | --- | --- |
| **Receiver session** | **Email session** | A receiver-owned Email conversation, with each claimed job running in a background tab. Admitted at probe entry in `Starting` phase without stealing focus; explicit Close (`Ctrl+X` or Close picker) atomically cancels only that unanswered job and queues one unavailable notice. |
| **Receiver session** | **SMS session** | A receiver-owned SMS conversation with the same background launch, exact cleanup, and explicit single-job cancellation semantics. |
| **Skill session** | **Daily triage session** | The builtin ephemeral single-prompt run, keyed by `SkillSessionKey::DailyTriage`. Completion, `Ctrl+X`, or selection in the Close picker removes its tab; it is never persisted. |
| **Skill session** | **User-specified skill session** | An ephemeral run from the machine's `skill_sessions` array, keyed by `SkillSessionKey::Custom(index)`, with the same completion protocol. |
| **Manual session** | **Main session** | The `Brain` tab (`BrainTab::Main`, `ManualSessionRole::Main`) rendered first whenever admitted. Explicit Close or normal exit closes Main into reservation (holding its native lock until TUI quit without auto-relaunching), and `Reopen Main` / `Ctrl+M` reopens its exact conversation. |
| **Manual session** | **Additional manual session** | A named persistent conversation with `ManualSessionRole::Additional` and a stable runtime `SessionTabId`. Closing it removes its durable mapping; quitting the shell preserves it for ordered restoration. |

## View switching vs. panel focus (two different axes)

These are deliberately distinct and use different modifiers:

| Plain English | Effect | Keys | Code |
| --- | --- | --- | --- |
| **cycle main views** | Change *which main view* is shown (tasks ↔ brain directory ↔ logs). | `Ctrl+H` (left) / `Ctrl+L` (right) | `main_view::ctrl_cycles_view` → `MainView::step` |
| **jump to a main view** | Go straight to one named main view. | `Ctrl+T` (tasks) / `Ctrl+B` (brain directory) | `main_view::ctrl_jumps_view` |
| **focus a panel** | Move keyboard focus between the main view and the brain panel (logical: `Alt+H` always focuses the main view and `Alt+L` focuses the brain panel on either saved side). | `Alt+H` / `Alt+L` | `ShellState::{focus_tasks,focus_brain}` with `App` coordination when task reload is required |

## Modals and overlays

| Plain English | What it is | Code |
| --- | --- | --- |
| **command palette** | The one filterable list of **every** command, opened with `Ctrl+P` from any main view. The set never changes with app state; only each row's wording does. | `tui::palette::{Command, CommandPaletteState, catalog_rows}` |
| **named row** / **generic row** | A palette row whose target is already highlighted ("Mark T123 as complete") versus one whose target is missing ("Mark a task as complete"). | `palette::command::naming::label_for` |
| **target picker** | The "which task?" / "which file or directory?" modal a generic row raises before it runs. | `TaskTargetPicker`, `EntryTargetPicker`; `Overlay::{TaskTargetPicker, EntryTargetPicker}` |
| **task actions modal** | The palette's task rows, bound to the entry `Enter` was pressed on, with the ID dropped from each label. | `CommandPaletteState::new_task_actions` |
| **shortcuts modal** / **help** | The `Alt+S` keyboard-shortcuts reference. (Was bare `?` in `tasks`.) | `shortcuts::ALL`, `tui::draw_help` |
| **status line `?` hint** | The dim `Alt+S  all shortcuts` pointer at the end of the compact footer. | `shortcuts::footer_subset`, footer renderer |
| **confirm modal** | The Yes/No (or Yes/No/Skip) overlay for destructive or expensive actions. | `confirm` / `ConfirmState` |
| **brain-input modal** | The multi-line compose box that seeds a message into the brain panel. | `BrainInputState` |
| **session rename picker** | The captive all-session list opened by Rename session. Only Additional manual rows advance; Main, Skill, and Receiver rows are marked not renameable. | `SessionRenamePickerState`; `Overlay::SessionRenamePicker` |
| **session rename modal** | The captive single-line title input opened from a renameable picker row. It starts prefilled and keeps validation errors inline until Enter succeeds or Esc/Ctrl+C cancels. | `ManualSessionRenameState`; `Overlay::ManualSessionRename` |
| **stuck session picker** | The filterable list opened by Clear a stuck session. Enter clears the chosen session. | `palette::stuck::StuckSessionPicker`; `Overlay::StuckSessionPicker` |
| **error banner** | Persistent failure feedback below both panels in every main view. Typing and navigation preserve it; Esc dismisses it after any active modal has closed. | `StatusState::error`; `tui::draw::error` |
| **session palette entry** | A snapshot of any open non-Main admitted tab (Additional Manual, Skill, or Receiver) carrying `{ id: SessionTabId, title, slot: Option<usize> }` for `GlobalAction::ShowSessionTab(id)`, spliced into the palette after the session block alongside the static contextual `GlobalAction::ShowMainBrainSession` row (`Focus Main` / `Reopen Main`) for Main. | `SessionPaletteEntry`; `BrainPanelState::all_open_session_rows` |
| **link picker** | The numbered list of a task's openable links (`Ctrl+O`). | `LinkPickerState` |

## Infrastructure shared by both views

| Plain English | What it is | Code |
| --- | --- | --- |
| **agent frontend** | Which CLI adapter backs the brain panel: Claude by default, Codex with `--codex` / `-cx`, or pi with `--pi` / `-pi`. | `agent::AgentKind`; `Cli::selected_agent` |
| **agent controller** / **agent facade** | The frontend-neutral owner of one live agent. Interactive and skill callers may request semantic input, while all callers, including isolated receiver runs, share launch, lifecycle, completion, terminal, and shutdown operations without building frontend commands or keystrokes. | `agent::AgentController`; `agent::AgentFrontend`; `agent::AgentTransport` |
| **frontend registry** | The exhaustive metadata table for functional frontends: identity, configured command key/default, constructor, command builder, lifecycle installations, health checks, capability evidence, and any compatibility probe. Shared callers iterate it instead of adding Claude/Codex/pi branches. | `src/agent/registry.rs`; `src/agent/registry/contract.rs` |
| **the launch command** / **`claude_cmd` / `codex_cmd` / `pi_cmd`** | The machine-local configured base command for a frontend. Its adapter adds frontend arguments, while the transport applies the selected workspace as cwd. | `agent::configured_command`; `ClaudeFrontend`; `CodexFrontend`; `PiFrontend` |
| **capability enforcement level** | The evidence Brain can honestly claim for a requested MCP or skill: `strictly-selected`, `advisory-only`, or `unavailable`. Logical allowlisting alone never upgrades the level. | `access::CapabilityEnforcement`; `brain skills status` |
| **session store** / **state DB** | The workspace-UUID-scoped SQLite DB (`~/.cache/brain/workspaces/<workspace-uuid>/state.db`) that tracks scoped native-session locks in `brain_sessions` and ordered Manual mappings in `manual_sessions`. A saved mapping resumes only its exact native conversation with frontend evidence; Main uses recency only on first adoption. Claude validates transcripts and live claims, Codex validates its exact on-disk rollout, and pi validates its exact session file. Missing evidence starts fresh under the same Manual identity. | `WorkspacePaths::state_db`; `src/state/`; `src/agent/pi/sessions.rs` |
| **shared server** | The single machine-wide HTTP process elected by live TUIs. It has no independent daemon lifetime and exits after the final orderly unregister or final crashed-lease TTL. | `server::lifecycle`; `~/.cache/brain/server/` |
| **workspace lease** | A renewable, generation-bound claim that one exact workspace TUI is live. Receiver intent comes from the authoritative machine record. | `WorkspaceLease`; `LeaseTable`; `server::control` |
| **receiver ingress** | The portable opaque UUID in a local `/local/<lease>/w/<ingress>/...` path, and the lease-table key a routed provider request resolves through, before any root, credential, user, prompt, or log is read. It no longer appears in a provider URL. | `IngressId`; `.config/workspace.json` |
| **receiver address routing** | How a provider request picks a workspace now that `/sms` and `/email` are machine-wide: the number or address the message arrived at is matched against each workspace's own published `twilio_from_number` / `resend_from_email`. | `server::receiver::routing` |
| **receiver enablement** | Persistent selected-workspace intent. It does not mean a TUI or server exists; accepting requires enablement plus an unexpired exact-workspace lease. | `WorkspaceRecord.receiver_enabled`; `receiver_transition` |
| **unavailable response** | The one channel-specific response emitted when the shared process is alive but the selected target cannot accept. The message is discarded, not queued or replayed. | `server::receiver::unavailable` |
| **lifecycle bridges** | The generic session-start bridge that attributes a root frontend session to its workspace, actor, and channel, plus the generic session-stop bridge that atomically publishes an authorized response. Claude and Codex invoke them as workspace hooks; the thin pi extension translates pi's session and turn events into the same payloads. | `scripts/agent_session_start_hook.py`; `scripts/agent_session_stop_hook.py`; `scripts/pi_brain_extension.ts` |
| **run.sh** | The entry-point script that rebuilds the binary when the sources change, then `exec`s it (no plan, no shell-side effects). | `run.sh` |

| Sharing term | Meaning | Code |
| --- | --- | --- |
| **temporary download link** | A signed URL for one private B2 object, valid for at most seven days. A directory becomes a filtered ZIP first. | `share/`; `brain share` |
| **share modal** | Path selection when needed, expiration input, background progress, and a copyable result. | `tui/share/`; `Overlay::Share`; `EntryCommand::Share` |


**Pending skill start**: an accepted skill-session request waiting for workspace sync
ownership to clear. It is held by `BrainPanelState` and has no running tab yet.

## Sync vocabulary (protocol 2)

| Plain English | What it means | Code / storage |
| --- | --- | --- |
| **runner** | The one background process per workspace that serves sync: it captures local changes, publishes them, checks the remote, and installs what arrived. It exits when idle. Commands ask it; none of them is it. | `brain sync __runner` (hidden), `sync::v2::runner`, `brain_sync::runner`; lock `<workspace-cache>/sync-v2/runner.lock` |
| **store** | The workspace's data in the B2 bucket, under `brain-sync-v2`: immutable objects, revision segments, one head per Mac, and `format.json`. Every Mac of the workspace reads and writes the same store. | `<b2_path>/<v2_path>` in the bucket; `brain_sync::layout` |
| **revision** | One recorded change: the files, rows or fields it sets, each naming the revisions it replaces. Revisions are immutable and identified by a hash of their content. | `brain_sync::Revision`; segments under `logs/` in the store |
| **winner** | The version that is current on every Mac for a file, row, field or metadata key: the newest edit, with ties broken by Mac and then revision id. | `brain_sync::winner` |
| **conflict** | A target whose versions differ, so that more than one is still a candidate. The newest is current, and the others are listed as restorable. No copy file is written. | `brain sync conflicts`; `brain_sync::Conflict` |
| **restorable version** | A losing version of a conflict. Restoring it makes it current on every Mac. Dismissing a conflict keeps the current version and closes it. | `brain sync restore`, `brain sync conflicts --dismiss` |
| **protected file** | A file that is open in an editor, so incoming changes to it wait. Its own edits still sync. | `brain sync protect`; `sync::v2::lease`; `brain_sync::lease` |
| **not syncing (pending path)** | A path the engine could not sync, with its reason, such as an unsupported file, an unreadable file, or a held deletion. It is listed by `brain sync status` and is retried. | `pending` table in the ledger |
| **ledger** | The machine-local database of one workspace: known revisions, what the disk shows, the outbox, requests and status. It is never synced. | `<workspace-cache>/sync-v2/ledger.db`; `brain_sync::Ledger` |
| **sync request** | A row that asks the runner for work: a full pass, a publish, a remote check, a repair, a restore, or a dismiss. Requests are durable, so a runner started later serves them. | `requests` table; `sync::v2::client::submit` |

## M1 Launch & Lifecycle Vocabulary

- **Workspace trust:** Scoped authorization for a single canonical workspace root (never global trust mutation and never blanket hook bypass).
- **Verified lifecycle:** Exact byte-verified Brain hook scripts and plugin files executing from a private launch bundle (`BRAIN_LIFECYCLE_DIR`) or verified workspace path.
- **Readiness:** Launch-local initialization proven by a `0600` regular file `BRAIN_LIFECYCLE_DIR/ready` written by the single designated component for that frontend within the 90 s startup bound (distinct from receiver job acceptance or skill completion).
- **Launch:** One validated, single-use `AgentController` preparation and child spawn under an immutable workspace/actor/channel scope.
- **Acceptance:** Current-attempt receiver evidence (`attempt_accepted_at_unix_ms`) proving the frontend received the exact terminal receiver job marker before Stop (distinct from lifetime acceptance on an earlier attempt).
- **Progress:** Subsequent eligible tool-execution pulses (`PostToolUse` / `tool.execute.after`) correlated to the current accepted receiver turn.
- **Completion:** Verified terminal Stop publication correlated to the current accepted session/turn and exact response artifact.
- **Delivery:** Exactly-once final answer emission through the durable outbox after atomic completion commit.

## Live ownership vocabulary (M3)

| Plain English | What it means | Code / storage |
| --- | --- | --- |
| **TUI ID** (`tui_id`) | The random identifier assigned to one run of the persistent shell. It gets a new random `tui_id` each time, including after **Restart brain**. | `ownership::model::TuiId`; registered by `tui::runtime::ownership` before the server lease |
| **launch** | One attempt to start one agent. Its identity is the existing launch nonce. | `ownership::model::LaunchRow` |
| **native conversation** | A frontend plus the session ID that frontend uses, such as `codex` and a UUID. | `ownership::model::NativeConversation` |
| **ownership record** | The machine-local SQLite file that lists TUIs, launches, and claims. | `src/ownership/` |
| **ownership note** | The per-boot witness outside the cache that names the original record or marks interrupted creation. | `ownership::witness`; `~/.config/brain/ownership/<boot-id>.json` |
| **claim** | The row that says one launch owns one native conversation. | `ownership::decision::ClaimDecision` |
| **leftover agent** | An agent whose TUI is proven gone. | `ownership::decision::TuiLife::Gone` |
| **stuck session** | A conversation that an ended TUI still holds, because its agent runs or is not proven stopped. **Clear a stuck session** and `brain server release` list and clear them. | `ownership::release::StuckSession` |
| **protected** | A claim that cannot be cleared yet, because nothing proves its agent stopped. | `ownership::decision::Unproven` |
| **guard** | A small Brain process that leads an agent's process group. It is how Brain recognizes an agent and stops it. | `src/ownership/` |
| **lost record** | This boot had an ownership record, and the file at its path is not that one. | `src/ownership/` |

## Stopped tab

An admitted brain-panel tab whose agent Brain stopped after a refused conversation switch. The tab shows why and keeps its identity and title. A stopped manual tab can reopen its saved conversation with Enter or **Retry failed session**; a stopped skill tab offers only close. A receiver run follows its ordinary exit policy instead of becoming a stopped tab. `Closing` means shutdown or retained cleanup has not yet finished.
