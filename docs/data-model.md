# Data model

Most of `brain`'s "model" is the in-memory representation of the selected
workspace's directory tree plus the picker's match state. The **persistent
shell** adds a UUID-scoped SQLite store (sessions + layout), described under
"Persistent state" below.

## `Bucket` (`entry.rs`)

```rust
enum Bucket { Capture, Projects, Areas, Resources, Archive }
```

The top-level directories `brain` searches: the user-managed `capture/`
in-basket plus the four PARA buckets. **Declaration order is display order**:
the picker groups sections Capture → Projects → Areas → Resources → Archive
by relying on the derived `Ord`. `label()` returns the human string
("Capture", "Projects", …) and `dir_name()` the directory name under the brain
root ("capture", "projects", …). `dir_name()` is the **only** bucket-to-directory
mapping: the search walk's roots, the palette's rescope rows, and the tree's
derived root all read it, so a label that stopped matching its directory can no
longer leave one of them pointing at a path nothing is under. Capture sorts
first (it is the unfiled material
the user most recently put somewhere, and so the likeliest hit), and
Archive sorts last, because it's retired material that stays searchable
without crowding live work.

`capture/` is a bucket for *search* only. It is not a PARA destination:
nothing is ever filed **into** it, and the `process-capture` skill routes items
out of it into `projects/` / `areas/` / `resources/`, or into the task system.
Brain guarantees only that the directory exists
(`workspace::ensure_capture_directory`); its contents and their naming belong
to the user.

## `Entry` (`entry.rs`)

```rust
struct Entry {
    path: PathBuf,   // absolute path on disk; handed to `open` / the editor / trash
    display: String, // `~/<selected-root-name>/...` form when root is below HOME
    bucket: Bucket,  // which section it renders under
    is_dir: bool,    // recorded during the walk, so nothing re-stats to ask
    is_hidden: bool, // is any component below the walk root a dotted name?
}
```

`collect(brain, roots)` produces these by walking each `(Bucket, root)`
pair with `walkdir`:

- **Hidden files are skipped** — any path component starting with `.`
  (`.git`, `.DS_Store`, dotfiles). This mirrors the old `fd .` default.
  `collect_with(brain, roots, Hidden::Include)` is the same walk with the
  prune removed, for the tree sub-view's hidden-files toggle; `collect` is
  `Hidden::Skip` and is what the search picker always uses.
- **The root itself is skipped** (`depth() == 0`); only its contents are
  pickable.
- **`display` rewrites a selected root below `$HOME` to
  `~/<selected-root-name>/...`** via `display_path`, which strips the selected
  root's parent prefix. Paths outside that prefix fall back to absolute form.
- **Missing roots are silently skipped**, so a brain without an `areas/`
  dir doesn't error.
- **Nothing in `capture/` is normalized.** The in-basket is walked verbatim:
  spaces, capitals, and the user's own nesting all survive into `display` and
  therefore into the fuzzy match.

Both files *and* directories are collected, so you can pick (and reveal /
cd into) a folder, not just a leaf note. Which of the two an entry is comes
from **`is_dir`, captured during the walk** (`walkdir` already knows), not from
a later `path.is_dir()`. That is what makes the tree's shape a pure function of
the entry list — buildable and testable with no filesystem at all — and it also
removes the per-selection `is_file()` syscall the picker's palette context used
to make. An empty directory is still a directory, rather than being mistaken for
a file because nothing nests under it.

`is_hidden` is recorded the same way, by `entry::hidden_below`: **any**
component of the path below the walk root that starts with a `.`, not just the
final segment. A plain `notes.md` inside `.obsidian/` is not visible content
either, and calling it visible would put the whole dotted directory back on
screen as the parent the tree synthesizes for it. It is always `false` on
anything plain `collect` emits, because that walk prunes dotted names one step
earlier; with `Hidden::Include` it is the flag the tree filters and dims on.
Recording it during the walk means a consumer never re-splits the path.

## Picker match model (`picker/`)

### `HaystackBuf` — slug-aware matching

Each entry's `display` is preprocessed once into a `HaystackBuf`:

- `normalized`: the display string with slug separators (`-`, `_`, `.`)
  removed. nucleo matches against this, so a query word like `afloat`
  finds the slug `ann-afloat` without the dash breaking the contiguous
  run. `ann-afloat` → `annafloat`.
- `normalized_char_to_display_byte`: for each char in `normalized`, the
  byte offset of that same char in the original `display`. Built at
  startup so the highlight indices nucleo returns (char positions over a
  `Utf32Str`) translate cheaply to display byte offsets at render time.

`char_positions_to_byte_positions` does that translation; the resulting
`BTreeSet<usize>` of display byte offsets is what `render::entry_line`
colors.

### `Match` and `DisplayRow`

```rust
struct Match { entry_idx, bucket, score, highlight_bytes }
enum DisplayRow { Header(Bucket, count), Match(usize) }
```

`refilter()`:

1. If the query is empty, every entry becomes a zero-score match.
   Otherwise nucleo scores each haystack with a smart-case, substring
   `Pattern`; non-matches are dropped.
2. Matches are sorted by **bucket** (P → A → R → Archive), then **score**
   (descending), then **walk order** (`entry_idx`) as a stable tiebreak.
3. `build_display_rows` walks the sorted matches and inserts one
   `Header(bucket, n)` before each contiguous run of a bucket's matches,
   producing the interleaved render list. Selection only ever lands on
   `Match` rows; the cursor (`selected`) indexes into `matches`, and
   `ensure_visible` keeps the section header directly above the selected
   match on screen.

### Shell-owned search overlays

`picker::App` owns no modal state. `ShellState` derives the highlighted entry's
`palette::EntryContext` (filename, bucket-relative directory, and whether it is
a file / markdown) and `confirm::Confirm` data, and the persistent shell stores
the resulting overlay in its single `Option<Overlay>`. The entry context is what
lets an entry row read **"Create PDF for 'plan.md'"** or **"Delete 'plan.md'"**
instead of its generic wording, and what decides whether the command can run
without a picker. Search confirmation holds the target `path`, a `ConfirmKind`
(`Pdf` → green, defaults Yes; `Delete` → red, defaults No), and the highlighted
button. On `Accept`, Pdf converts the file in place and Delete trashes it; the
picker refreshes and the shell stays open.

At palette open, `App::palette_context()` assembles one `PaletteContext`: the
highlighted task (only while the tasks view is showing), the highlighted entry
(only while the brain-directory view is showing), the workspace's assignment
capabilities, the receiver and daily-triage toggles, the panel side, the
runnable skill sessions, and the `Vec<SessionPaletteEntry>` projection from
`BrainPanelState::all_open_session_rows()`. Each `SessionPaletteEntry` holds
`{ id: SessionTabId, title: String, slot: Option<usize> }`.
`all_open_session_rows()` filters out `BrainTab::Main` and projects every open
non-Main tab (Additional Manual, Skill, and Receiver) in projected strip order
with its 1-based slot hint, and `palette::sessions::session_rows` maps each
returned entry solely to `GlobalAction::ShowSessionTab(entry.id)`. Main is
represented separately by the static contextual `GlobalAction::ShowMainBrainSession`
command (`Focus Main` with `⌥1` when `context.main_admitted`, `Reopen Main`
when absent); display order and skill configuration indices never serve as
action identities.
`GlobalAction::CloseSession` and `ShowMainBrainSession` are declared
commands, always listed, whose pickers handle the empty-panel case.

`PaletteContext::task_target(command)` and `entry_target(command)` are the
prerequisite check: they return the in-context target only when the view that
owns it is showing *and* it satisfies the command (a habit is not a target for
a tasks-only command, a directory is not one for "copy a file's path"). A `None`
answer is what turns a row generic and routes it through a target picker.

`SessionRenameEntry` projects every rendered brain-panel tab into the rename
picker as an optional stable `SessionTabId`, title, and renameable flag. Main
has no runtime tab ID. Only Additional Manual metadata is renameable; Main,
Skill, and Receiver entries remain visible but disabled. A stable enabled-first
sort puts Additional Manual rows before those disabled entries.
`SessionCloseEntry` (produced by `BrainPanelState::close_session_rows()`)
projects every admitted tab (Main, Additional Manual, Skill, and Receiver) in
projected order, followed by any waiting skill requests without slot numbers;
each entry carries a typed `CloseTarget` (`CloseTarget::Tab(SessionHandle)` or
`CloseTarget::Waiting(u64)`), marks every row closeable, and attaches
`RECEIVER_CLOSE_WARNING` (`"Cancel this request and notify the sender if
unanswered"`) to Receiver rows. `ManualSessionRenameState` holds
the selected stable ID, original title, prefilled single-line `buffer`, and
optional inline `error` in `Overlay::ManualSessionRename`. Enter parses against
`Brain` plus the other open manual titles, preserves invalid input, and updates
the exact Additional mapping and live tab title.

## Tree model (`tree/`)

The brain-directory view's second sub-view renders the **same `Entry` list**
the picker holds, nested instead of ranked. No second walk, and therefore no
second source of truth about what exists.

```rust
struct TreeView {
    root: PathBuf,                        // what the tree is currently showing
    brain_root: PathBuf,                  // the ceiling; never ascended past
    items: Vec<TreeItem<'static, PathBuf>>,
    nodes: HashMap<PathBuf, Node>,        // what each drawn row *is*, for the cursor's colour
    state: TreeState<PathBuf>,            // the widget's own selection + opened set
    parent_row: Option<PathBuf>,          // where the synthetic `../` row re-roots to
    show_hidden: bool,                    // are dotted names rows at all?
}
```

- **A row's colour is a pure function of its path.** `kind::classify(path,
  is_dir)` maps a row to a `FileKind` (`Directory`, `Runnable`, `Note`,
  `Data`, `Rendered`, `Archive`, `Other`, plus the synthetic `ParentRow`) from
  the lowercased extension alone, with `is_dir` winning over it and an
  extensionless name (`README`, and a bare dotfile like `.gitignore`, for which
  `Path::extension` returns `None`) reading as a note. `build::row_line` turns
  that kind plus the hidden flag into a styled `Line` through the one palette
  function `render::tree_row_style`; no view module names a colour itself.
- **The selected row is coloured from its own kind.** `build::build_tree`
  returns a `BuiltTree { items, nodes }`: the rows, plus a `HashMap<PathBuf,
  Node>` of the `{ is_dir, hidden }` behind every path those rows draw (the
  `../` row excepted — it is navigation, and `is_parent_row` identifies it).
  Both come out of one call so they cannot describe different builds, and
  `TreeView` refreshes them together in `rebuild`. From it,
  `TreeView::selected_row_style()` answers with
  `render::tree_row_selected_style(kind, hidden)` — the row's own colour
  lifted 12.5% in Oklab by `render::oklab::lighten` — which `view::draw_into`
  hands to `Tree::highlight_style` each frame. One style reaches only the
  selected row, so a style derived from that row's kind needs no item rebuild
  and no per-frame allocation.
- **Identifiers are absolute paths.** Each `TreeItem`'s identifier is the
  entry's own `path`, so identifiers are unique by construction (the widget's
  `TreeItem::new` / `Tree::new` only error on duplicates, which distinct
  absolute paths cannot produce) and a selection converts back to a path with
  no lookup table. The widget addresses a node by the **full path of
  identifiers** from the root down to it, which is what `build::identifier_path`
  builds and `build::opened_for` slices into the ancestor set that must be open
  for a target to be visible.
- **The root is derived, not stored.** `picker::App` keeps entries, not a
  scope, so `root::scope_root` reads the scope back off the entries' buckets:
  exactly one bucket means a scoped search and roots at that bucket's
  directory; several buckets or none roots at the brain root. Deriving it keeps
  one source of truth rather than a stored scope that could drift from the
  entries themselves.
- **A target outside the derived root has to widen the entries.**
  `root::covers` answers whether a path sits inside the tree a given entry set
  would open. The palette's target picker walks *every* bucket, so its pick can
  be a path the current search scope does not contain; opening the tree from
  the picker's entries anyway would root it at the scoped bucket, select
  nothing (the identifier path would be empty), and render blank whenever that
  bucket is empty. `App::explore_entry` therefore takes the free path only when
  `covers` says the scope holds the target, and otherwise re-walks the full
  bucket set for that one open.
- **The `../` row is a synthetic leaf carrying its target.** Off the brain root
  the item list opens with a leaf labelled `../` whose *identifier is the
  directory it re-roots to*. A selection is therefore told apart from a real
  entry by identity (`is_parent_row`), not by label, and acting on it needs no
  extra state. `root::ascend` is the single place the ceiling rule lives — it
  returns `None` at or above the brain root, and for any path that was never
  inside it — and `shows_parent_row` is defined in terms of `ascend`, so the row
  can never offer a move the model would refuse.
- **Ordering** is directories before files, then name, each case-insensitively.
- **`show_hidden` decides what the items *are*.** It lives on `TreeView`
  because every build reads it, and `build::group_children` applies it in the
  one place that already filters by root: dropping a hidden entry there drops
  the ancestor directories it would have synthesized, so `.obsidian/` cannot
  reappear to hold a child that survived. It is seeded from the portable
  `show_hidden_files` config at startup and flipped by the `.` key and its
  palette row, which write the same field *and* the same config. Setting it
  never rebuilds by itself: the picker's entries hold no dotted names, so the
  rows only exist after a fresh `collect_with(Hidden::Include)` walk, which
  `App` owns.
- **Siblings are read off the items, not the widget.** `siblings::sibling_bounds`
  walks the built `TreeItem`s down the selection's parent identifiers and
  returns the first and last child of that level as full identifier paths
  (`None` when the selection addresses nothing). `TreeState`'s own navigation
  reads the identifier list it recorded on its last render, so it is inert
  before the first draw; a pure search over the items is not. At the top level
  the `../` row is genuinely the first of the list, so `H` lands on it.
- **A re-root drops the selection** (`reroot` resets `TreeState`), because a
  different root is a different tree and an old selection could name a node
  that is no longer there. A refresh in place (`rebuild`) keeps the cursor,
  **unless the new entry set no longer renders it**: a selection survives only
  if it is the `../` row's target, an entry's own path, or a directory some
  entry sits under. Otherwise a refresh after a delete would leave the cursor
  naming the trashed path, and every entry command would act on it.
- **No movement may clear the selection.** The widget's `key_left` pops the
  last identifier when there is nothing open to close, and its vertical moves
  fall back to an empty identifier until a render has recorded the visible
  rows; `input::navigate` restores the previous selection whenever a move
  empties it, so the tree always has a cursor to draw and `Enter` always has a
  target.

## Workspace identity (`workspace/`)

`WorkspaceContext` is the immutable in-memory identity for one workspace:

```rust
struct WorkspaceContext {
    id: WorkspaceId,       // immutable UUID identity
    name: WorkspaceName,   // canonical [a-z0-9][a-z0-9_-]* slug
    root: PathBuf,         // absolute lexical path, resolved once
    local_user_id: String, // this machine's selected portable person
    paths: WorkspacePaths, // machine-local paths keyed by id
}
```

Its fields are private and read only through `id()`, `name()`, `root()`,
`local_user_id()`, and `paths()`. This prevents callers from constructing or
mutating a context whose UUID, root, and UUID-derived runtime paths disagree.

`WorkspaceName::parse` trims and lower-cases input, then accepts only canonical
slugs. `WorkspaceName::from_root` derives a name from a root's final component.
`WorkspaceId` wraps a UUID and is the stable identity even if the display name,
root, aliases, or a machine-local default change later.

`WorkspaceContext` stores an already-normalized root. Relative input is resolved
against an explicit supplied current directory; lexical `.` and `..` components
are collapsed without filesystem access, so a missing root and a symlinked root
stay valid inputs. A relative root requires an absolute injected base;
`WorkspaceContext::new` otherwise returns a typed error rather than storing a
relative path. It intentionally carries no alias, default, or registry
reference.

### Shared-server lease routing (`server/lifecycle/`)

The shared process receives only live TUI registrations. Its pure
`LeaseTable` records each `WorkspaceLease` by stable `WorkspaceId` and keeps a
separate catalog of previously seen opaque `IngressId` values. A lease contains
its unique `LeaseId`, canonical workspace name, ingress ID, TUI PID,
receiver-enable snapshot, and monotonic expiry.
It contains no root, registry environment, user identity, credential, prompt,
log, or inbound message data.

`IngressId` is a distinct UUID newtype even though the current portable
manifest still serializes `receiver_ingress_id` through `WorkspaceId`. The two
types preserve exactly the same UUID-string representation at that boundary;
conversion is explicit so a public ingress can never be used accidentally as a
workspace selector. A future manifest migration is therefore unnecessary for
this type split.

At every injected monotonic instant ordinary table operations filter expired
leases without removing them. The shared control and watchdog transition owns
revoke-aware removal. Registration rejects an incoming lease whose expiry is
already elapsed and accepts one
live lease per workspace, ingress, and lease ID. An exact replay of the current
workspace's lease, canonical name, ingress, PID, and derived socket is an
idempotent retry that refreshes expiry and authoritative enablement after a
lost response. A different lease or changed identity still conflicts. It renews only the matching
lease ID and keeps a known ingress after orderly removal or expiry. Routing is
therefore one of `Accepting(live lease)`, `Disabled` (a live lease exists but
the receiver is off), `NoLiveTui` (known but no live lease), or `Unknown`. Expired
leases are never returned. Removing or expiring the final live lease yields
`ShutdownNow`; otherwise the process receives `KeepRunning`. The production
schedule uses a one-second heartbeat and five-second TTL, while tests inject
their own `LeaseTiming` and never sleep. Once pruning removes the final lease,
the table latches that shutdown decision until a successful replacement
registration. A failed late heartbeat, receiver update, or rejected
registration therefore cannot consume the final-expiry signal before the
watchdog observes it.

Watchdog expiry first removes exact lease authority under the control-state
mutex, then revokes matching admissions outside it with one absolute deadline.
Pending and authorized admissions become cancelled; work whose durable
admission already linearized may finish. Orderly disable and unregister wait
only to the request deadline, and a timeout leaves their lease mutation
unapplied.
Ordinary lease-table paths filter expired leases without removing them. Shared
control and watchdog entry use the single revoke-aware removal transition.
Final durable admission performs persisted-intent IO outside the control mutex,
then samples exact TTL, revalidates the route and admission identity, and
performs the admission CAS within one control-mutex operation.

Every mutating control request is tagged with the process generation. A stale
generation yields `StaleGeneration` without touching the table. Registration
contains workspace, lease, and ingress UUIDs, canonical name, TUI PID, and the
TUI-resolved root. The root is a transient
comparison value, never a lease field or state selector. The server reloads the
registry and manifest to verify the identity tuple and normalized root, and
requires the singleton PID to identify a live process. No workspace-local
endpoint enters the lease. Enablement comes from the authoritative registry.
The read-only snapshot exposes only the protocol version, generation, and
live-lease count. The
generation-bound workspace-ingress query exposes only an optional ingress for
the exact requested live workspace UUID. It prunes expiry first and never falls
back to a known historical ingress or another workspace's lease.

Provider routes carry no identity at all: `/sms` and `/email` are machine-wide,
and the workspace is selected from the destination address inside the payload
(see **Receiver address routing** below). For local routes the identity is a
typed portable `IngressId`, never a canonical name, root, default selection, or
query parameter, in the capability shape
`/local/<lease>/w/<ingress>/{habits,habits/done,session/done}`. A local route
accepts the live lease's own ID, plus the single capability that lease
inherited when it superseded a browser-only background lease for the same
workspace; the inherited capability is dropped with the lease that holds it.
Shared-process routing first consults
`LeaseTable::availability` — for a provider route, at the ingress this process
remembers for the addressed workspace (`LeaseTable::known_workspace_ingress`).
Only `Accepting` yields a live lease and a
generation-bound `WorkspaceRouteTicket`. Registry, root, and manifest IO then
occurs without the control-state mutex. The route revalidates that the same
generation and exact authority revision are still accepting before
constructing the immutable `WorkspaceContext`. A heartbeat renews expiry without changing
the revision. Registration and receiver enablement refreshes advance the
workspace's remembered revision. Removal or expiry leaves no accepting
authority, and any later registration advances that remembered revision, so
even a later lease that reuses the same ID, workspace, ingress, and TUI PID
cannot match a ticket from before revocation. A local ticket instead records
the revision its lease was registered at (`registration_revision`), which
receiver changes and `StopIngress` leave alone. An unregister, replacement, or
expiry makes either ticket stale; a disable or a stopped ingress makes only a
provider ticket stale. An address no workspace
publishes, or a workspace this process has never leased, maps to 404; a known
workspace with receiver disabled or no live TUI maps to 503; one address
published by two workspaces maps to 503 as ambiguous. The returned context and lease remain paired with the original ticket
for later durable admission without reopening another selector. Receiver dispatch
reloads the exact canonical registry record after actor/job construction,
requires the same workspace UUID and persisted `receiver_enabled = true`, and
then revalidates that ticket immediately before durable admission. A disable,
unregister, expiry, or replacement during provider work therefore cannot
enqueue, including when a persisted disable's live-refresh notification is
lost. It also derives one absolute handoff deadline,
capped at two seconds and before the separately reserved response window. The
remaining duration is installed before SQLite configuration or migration,
then refreshed and rebound after the database opens so the acceptance
transaction cannot inherit time already spent configuring or migrating.
A registration replay or enablement refresh
computes its next revision before changing expiry, enablement, or registration
state; revision overflow rejects the complete transition without extending or
reviving authority.

For Resend only, a known unavailable ingress can yield its remembered workspace
UUID without yielding a live route ticket. That UUID selects exactly one
registry record for signature verification and bounded in-memory provider-ID
deduplication. It never constructs `WorkspaceContext`, loads portable users, or
opens the state DB. A verified unavailable ID is a permanent
discard in the 1024-key workspace/channel set, not a queued job or durable
replay item. If that exact ID is already being admitted, the verified discard
is deferred without releasing the in-flight reservation and receives 503 until
the pending acceptance resolves. Resolution moves the deferred ID into the
discard set before a later retry can receive success.
The accepted registration is also the source for local habits and triage URL
generation, so a later portable-manifest change cannot redirect a live TUI or
selected short-lived command through a peer workspace's ingress.

Brain retains one local `~/.cache/brain/invocations.lock` inode. Ordinary processes
hold shared ownership for their lifetime; installer maintenance holds exclusive
ownership through migration, package publication and executable replacement.
The lock contains no portable workspace state or persistent transition ticket.
Help/version do not create it. Historical TUI/server evidence is checked without
removing it before exclusive installation work.

The machine-wide lifecycle record is deliberately smaller than a lease. Brain
publishes `~/.cache/brain/server/process.json` with only the process PID,
loopback HTTP port, generation UUID, and RFC3339 start time. Sibling
`control.sock`, `election.lock`, and `server.log` artifacts are infrastructure,
not workspace state. Lifecycle log writers serialize and append each fully
rendered line as one operation, so concurrent processes cannot splice partial
records. The record never contains a workspace UUID or root,
ingress ID, actor, sender, credential, prompt, log payload, or
message body. A generation UUID guards cleanup so a stale owner cannot remove a
new winner's record or socket. The elected process must receive its first
registration within two seconds or it exits and removes its generation
artifacts, covering a starter TUI that disappears before registration.

Authenticated inbound work is durable before provider success. `InboundJob`
is stored as immutable JSON in the addressed workspace's `receiver_jobs` row
and linked to one logical conversation. Acceptance or deduplication and the
64-row `queued` capacity check share one immediate SQLite transaction, so
concurrent ingress cannot overbook a workspace. Only `queued` rows consume this
ingress capacity; progressed, retrying, failed, and done evidence remains
durable without blocking a new slot. Zero live TUIs still means zero server and
no Brain response because routing requires a live enabled lease. The shared
process owns no execution cursor or headless agent. The live TUI consumes these
accepted rows through one durable receiver tick. No socket or in-memory receiver
queue remains as an acceptance or execution path. The live lease is the sole
TUI liveness and route-authority representation.

Receiver controls are durable jobs. An exact claimed `/new` atomically retires
only its logical conversation key, creates an empty unbound conversation under
the same provider identity, moves later unclaimed work for that conversation to
the fresh row, and finishes the command. `/restart` finds the oldest queued
restart and atomically fails every older unclaimed queued or pre-acceptance
retry job in the addressed workspace, including jobs from other actors,
channels, or conversations. It rolls only the command's exact conversation and
preserves the active owned run plus later work. Every conversation record,
transcript, and binding remains stored, including those belonging to unrelated
older jobs that the workspace-wide queue cut failed; other workspaces are never
changed.

After the process-wide startup migration boundary, status uses a separate
`ReadOnlyWorkspace` bootstrap policy. It reads an
already-valid current-schema selected record, manifest, portable users, persistent
intent, and any existing generation snapshot without invoking recovery or
write-capable command stores. The earlier migration may clean obsolete global
hooks, reconcile workspace lifecycle artifacts, and update the machine migration
stamp. Explicit workspace Create/Attach/Repair preparation, or the complete
explicit workspace migration coordinator, runs once before managed compatibility
requires portable identity. The machine stamp advances only after the prepared
operation and required traversal succeed; a partial committed setup remains
committed when later compatibility fails.
After that common boundary, status preserves the four-field receiver projection
(`Receiver`, `TUI`, `Server`, `Accepting`) without changing bytes or process
state. One generation-bound control response carries the process lease count
and exact-workspace lease state. The underlying lease-table view filters
expired entries without removing them or changing revisions and shutdown
state. The control request that carries the question removes expired leases
first, as every control request does. `Accepting` is `no` for a draining lease.

`WorkspacePaths` derives its full base from the ID:

```text
~/.cache/brain/workspaces/<workspace-uuid>/
├── state.db
├── tui.lock
├── users.transaction.lock
├── tasks.transaction.lock
├── inbox/
├── responses/
├── logs/                  (reserved, currently unused)
├── active-logs.json      (live TUI session pointer, mode 0600, removed on clean shutdown)
├── capabilities/
├── migrations/
│   └── multi-workspace-v1.json
├── migration-backups/
├── sync/                 legacy engine (protocol 1)
│   ├── sync.lock
│   ├── journal.db
│   ├── current.json
│   ├── current.log
│   ├── bisync/
│   └── baselines/
└── sync-v2/              protocol 2: ledger.db, runner.lock, staging/, rcd.log, active-log.json (live runner pointer)
```

Its state database, transaction/TUI locks, inbox, responses,
capability material, migration journal/backups, reserved log path, and sync
working data are all children of that base. `cache_dir()` borrows the stored
base; each child accessor derives an owned path. Distinct IDs therefore cannot
share runtime paths. `WorkspacePaths` remains the sole UUID-derived authority;
sync's focused workdir and CSV-baseline helpers only append below its `sync/`
children. Active run logs live under `~/.cache/brain/logs/` through
`src/logging/`, are created exclusively with mode `0600` inside a mode
`0700` directory, and receive only centrally redacted argv values.
`WorkspacePaths::logs_dir` is reserved and unused; it does not describe the
current diagnostic-log destination.

Run-log filenames use one grammar:
`<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log`, where
role is one of `tui`, `server`, `runner`, `cli`, `migration`, `hook`,
`install`, or `unknown` (unparseable fallback), workspace is the sanitized
slug (lowercase ASCII `[a-z0-9-]`, at most 48 chars, `global` when no
workspace applies), and `__r<part>` (`r002` and up) marks 10 MiB rotation
segments of the same run (`__r001` and up also disambiguate open collisions).
The daily hook log is `<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`.
A pure parser (`parse_log_filename`) recovers date, start time, role,
workspace, and PID for listing and filtering; unparseable names fall back to
role `unknown`, workspace `global`, and file mtime.

Three PID-verified sidecars point at live files without guessing from
mtimes. Each holds `{ pid, generation?, started_at, current_path, files }`
(mode `0600`, atomically replaced, trusted only while `pid` is live):
`~/.cache/brain/workspaces/<workspace-uuid>/active-logs.json` for the TUI
session (its own segments plus registered related server, runner, and hook
files), `~/.cache/brain/server/active-log.json` for the shared HTTP server,
and `~/.cache/brain/workspaces/<workspace-uuid>/sync-v2/active-log.json` for
the sync v2 runner. `brain logs path` resolves these pointers first and
falls back to the newest matching finished file. Retention in the logs
directory keeps 10 days up to 500 MiB total (see [architecture.md](architecture.md)).

The former legacy receiver socket is not part of `WorkspacePaths` or live lease
state. The automatic 0.86.2 cutover may remove only its exact stale,
owner-controlled Unix socket leaf. It opens the cache hierarchy
descriptor-relative with no-follow, validates the socket parent through the
opened descriptor, and retains that descriptor through recovery, liveness
inspection, and removal. A replacement parent pathname cannot redirect a later
step. It reads only a bounded, regular, owner-controlled sibling singleton
through the held descriptor and never connects through the legacy socket
pathname. It preserves live or ambiguous
endpoints and removes a proved stale identity only after descriptor-relative
quarantine and post-rename identity verification. If a raced replacement is
moved, no-overwrite link restoration keeps or recovers that socket at the exact
legacy name without replacing a later leaf. The quarantine link remains as
durable recovery authority after restoration, so a post-link replacement cannot
orphan the moved socket. Bound recovery runs before missing-leaf reconciliation
on later startups, visits at most 256 total parent entries, and retains at most
eight matching authorities per successful recovery pass. The cutover does not
introduce a new schema field or change state-database schema v13.

Machine startup migrations have one separate version record:
`$XDG_CONFIG_HOME/brain/migrations/version`, falling back to
`~/.config/brain/migrations/version`. It records the target Brain version whose
ordered migrations were last applied. It is machine state, not portable
workspace data and not part of a workspace's UUID cache. A later ordinary
invocation still reconciles current managed artifacts even when this stamp
already matches, which is how a missing hook is recreated without user action.
The 0.84.8 receiver-cleanup boundary also reconciles one-sided cleanup-fence
metadata. It reconstructs the missing identifier only when one fully
attributed receiver registration and native-session row match the durable
conversation's frontend, user, channel, and native binding plus the job's
workspace, conversation, channel, and known cleanup half. Exact acknowledgement
repeats those predicates against the job and complete tuple before release.
Ambiguous or mismatched evidence becomes terminal with notice intent;
the invalid partial fence is cleared, but unproved registrations and locks are
retained. Its 0.84.7 down mapping makes cleanup-pending recovery terminal and
non-replayable while retaining the complete instance/session tuple,
registration, and native-session lock for exact cleanup after a later upgrade.

### Receiver address routing (`server/receiver/routing.rs`)

One machine serves one webhook URL per channel, `<public-url>/sms` and
`<public-url>/email`, so nothing in a provider request's path selects a
workspace. The **destination the provider names** does:

| Channel | Destination in the payload | Matched against the record's |
| --- | --- | --- |
| SMS | Twilio's `To` form field | `twilio_from_number` |
| Email | a Resend payload's `data.to` and `data.cc` | `resend_from_email` |

Both sides are normalized before comparing (`users::normalize_phone` for a
number, `users::normalize_mailbox` for a mailbox), so an E.164 number matches
however a human typed it into setup, and `Display Name <ADDR>` matches `addr`.
`select_workspace` is pure over the machine registry and returns one of three
answers, never a guess:

- **`Workspace(id)`** — exactly one registered workspace publishes a named
  destination. Receiver intent is deliberately *not* consulted here, so a
  disabled workspace is still found and answers with its own unavailable reply
  rather than looking like a URL nobody serves.
- **`Ambiguous`** — two workspaces publish the same address. Refused (503):
  delivering to either would hand one workspace another's private message.
- **`Unknown`**: no workspace publishes any named destination. Email returns
  HTTP 200 with `unknown_recipient`; SMS returns an empty 404. Neither response
  lists configured addresses.

Before email selection, `resend_recipient_domain` optionally filters destinations
by an exact domain or a `*.example.com` subdomain pattern. Wildcards require a
nonempty subdomain, match at label boundaries, and exclude the bare base domain.
Only eligible destinations participate in workspace selection, so a permitted
unrelated CC cannot authorize a workspace addressed on a forbidden domain.
Unset or empty policy preserves exact-address routing without an extra filter.

Routing reads the payload *before* any signature is verified, which is safe
because the destination only decides **whose** signing credential the request is
then checked against; a request that fails that workspace's own credential is
rejected exactly as an ingress-scoped one was. After verification, the
now-authenticated destination is re-checked against the routed workspace's own
published address (`confirm_destination`), which closes the remaining gap for
workspaces that share one provider account — and therefore one signing
credential — and for a registry that changed under a live route.

### Machine registry schema v5 (`workspace/registry/`)

The sole machine-global workspace registry is
`$XDG_CONFIG_HOME/brain/env.json`, or `~/.config/brain/env.json` when XDG config
is unset. Deterministic ordered names and aliases make its JSON stable:

```json
{
  "schema_version": 5,
  "default_workspace": "brain",
  "env": {
    "markdown_to_pdf_path": "/Users/example/.local/bin/markdown-to-pdf",
    "brain_receiver_public_url": "https://brain.example.com"
  },
  "workspaces": {
    "brain": {
      "workspace_id": "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
      "root": "/Users/example/brain",
      "aliases": ["personal"],
      "local_user_id": "local-user",
      "receiver_enabled": false,
      "env": {}
    }
  }
}
```

The top-level `env` map is **machine-global**: values that describe this machine
rather than any one workspace, so every registered workspace resolves the same
answer. It is optional and omitted when empty. `crate::env` routes a declared
variable to this map or to the selected record by
`env::schema::MACHINE_GLOBAL_VARS`, which is the single source of truth for the
scope; `brain env get/set` uses the same bare name either way.

`resend_recipient_domain` is an optional machine-global string, reloaded for
each email request. Invalid configured types or domain patterns are configuration
failures, not permission to accept all domains. Webhook rejection envelopes carry
`ok: false`, `queued: false`, a stable `error_code`, and a readable `error`.

**Schema 1 → 2 → 3 → 4 ↔ 5.** v2 introduced the record map; v3 added the
machine-global `env` and hoisted `markdown_to_pdf_path` into it; v4 hoists
`brain_receiver_public_url` the same way, once one machine-wide webhook URL
replaced the per-workspace ingress path; v5 is a minimal reversible
compatibility fence introduced with M2 (`0.122.0`, `RUNTIME_COMPAT_EPOCH = 3`)
so older M1 binaries cannot silently rewrite or overwrite an upgraded registry
or M2 grant-enforcing hooks, and `brain` downgrading below `0.122.0` cleanly
reverses `5 -> 4` alongside restoring frozen M1 assets under
`src/startup_migration/assets/m2/`. An older file fails the exact-version
check, which routes it into `workspace::registry::upgrade` during exclusive
startup migration (`session_grant::preflight_and_publish_v5_barrier` /
`session_grant::up`): a pure JSON rewrite that moves every `MACHINE_GLOBAL_VARS`
key out of the records (first canonical workspace name wins, blanks skipped)
and stamps the new version, wrapped by the active-store transaction, an
exact-bytes backup, and strict re-validation before saving.
`RegistryStore::load_readable` applies the same pure upgrade **in memory** for
read-only probes, which must not write.

`WorkspaceId` is encoded as a UUID string. Canonical keys, aliases, and the
default deserialize through `WorkspaceName` validation rather than bypassing
the newtype. Missing `aliases`, `receiver_enabled`, and `env` fields default to
an empty set, `false`, and an empty object respectively. Canonical-equivalent
duplicate workspace keys or aliases are rejected during deserialization rather
than silently collapsed by the ordered map or set.

The trusted deserialization boundary is a private raw schema DTO followed by a
fallible conversion that runs all whole-registry validation. Both public
`Deserialize<MachineRegistry>` and `RegistryStore::load_from` cross that same
boundary. The store parses the raw DTO directly only to preserve the distinction
between structural JSON errors (operation, path, and parser message) and typed
domain validation errors.

`receiver_enabled` is persistent intent, not evidence of a server or live TUI.
All mutation surfaces use `ReceiverAction` plus the pure
`receiver_transition(current, action)` decision. Persistence reloads under the
registry transaction and requires both the selected canonical key and the UUID
captured at bootstrap. A replaced record therefore fails without changing the
new record or any peer. Runtime availability is the conjunction of persistent
intent and an unexpired exact-workspace lease in the current shared-process
generation. Authoritative route loading rechecks the exact record's persistent
intent, so a disable takes effect even before the live lease refresh arrives.

Every record is a silo. Canonical, alias, and omitted-selector/default lookup
returns a borrowed `(canonical_name, record)` view of exactly one record; no
environment fields are copied or merged across workspaces. Access policy is
portable workspace data and is never stored in this machine registry.
Validation is whole-registry and requires schema `2`, at least one record, a
canonical default, selector uniqueness under ASCII case folding (including
alias versus canonical collisions), unique UUIDs, and absolute roots that,
after lexical normalization, are neither equal nor ancestors/descendants of
one another. `add_alias` also treats reinserting a case-folded alias already on
the same record as a typed error; it never reports a no-op as success.

Rename rekeys only the `BTreeMap` canonical name and updates the default when
needed, preserving the UUID and every `WorkspaceRecord` field. Changing the
default workspace never changes access mode and changes no record field.
Removal detaches a record only and never touches its
root or contents. At the storage boundary all writers acquire the stable
adjacent `.env.json.transaction.lock` database with `BEGIN IMMEDIATE` before
loading. Under that lock they clone, mutate, whole-registry validate, perform a
same-directory atomic save, then replace the live value. Validation or write
failure preserves the original in-memory value and file bytes. The bounded
acquisition error is typed with the lock path, wait duration, and owner PID
when readable from the stable `.owner` sidecar. SQLite releases a crashed
process's lock, and guards never unlink the stable lock database or sidecar.

Methods on `MachineRegistry` are in-memory transactions: they clone, validate,
and replace the live value but do not persist. `RegistryStore::update` reloads
inside the interprocess transaction, advances the file first, and replaces the
caller's live value only after the atomic save succeeds. IO failures retain the
failed operation, relevant destination or temporary paths, error kind, and
message. Startup migration and selected-record env writes use this same
transaction owner.

### Workspace CLI decisions (`workspace/command/`)

Clap retains `--workspace/-w` as an unresolved `Option<String>`. At the registry
boundary, `MachineRegistry::select` case-folds it and resolves a canonical name
or alias. Before Clap delegates a trailing task argument list, one shared
real/test normalization extracts `--workspace value`, `-w value`, or
`--workspace=value` from any pre-`--` position and keeps the exact raw value.
Selector-looking tokens after `--` remain delegated values. Bootstrap applies
this selection once for every ordinary command and returns one immutable
`CommandContext`. Every ordinary store and runtime path receives that context
or an explicit path derived from it; no handler reselects the default.

Detached Brain children carry the canonical `--workspace` selector, never the
alias the caller happened to use. Brain-owned integrations receive exactly the
common identity boundary `BRAIN_WORKSPACE_ID`, `BRAIN_WORKSPACE`, `BRAIN_ROOT`,
`BRAIN_ACTOR_ID`, and `BRAIN_CHANNEL`; agent-session variables are layered on
separately.

Collected management values first become a pure `Mutation` enum. `Create` and
`Attach` carry a validated canonical name plus an absolute, tilde-expanded,
lexically normalized root. Rename and alias decisions carry validated new
names; default/removal carry only selectors. In particular, `Remove` has no
filesystem path or deletion operation. The shell then loads the current schema directly
and persists via `RegistryStore`; it never flattens through legacy env helpers.

Fresh create records receive a new UUID, empty local-user placeholder,
disabled receiver, no aliases, and an empty machine env. `create` may create
only its requested root after candidate validation. It records the exact
missing directory chain. If later provisioning or persistence fails, every
path created by that invocation is preserved. Brain performs no automatic
directory deletion because safe Rust 1.88 path APIs cannot atomically verify
ownership and delete the same object. The structured error retains the
original failure as its source and lists only those invocation-created paths,
deepest first, for manual inspection and cleanup. `AlreadyExists` during
creation is treated as a race, left untouched, and omitted from the cleanup
list. `attach` requires an existing directory with a strict portable manifest
and adopts its UUID. Rename, alias, and default
changes preserve the record's UUID and all unrelated data. Removal detaches a
non-default record only.

### Portable workspace manifest and command readiness

`<workspace-root>/.config/workspace.json` is portable and strict:

```json
{
  "schema_version": 1,
  "workspace_id": "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
  "receiver_ingress_id": "e806258e-491a-436d-9db4-a5ca9903e0d4",
  "minimum_brain_version": "0.18.3"
}
```

Schema `1` is the only accepted portable-manifest schema; older and newer
numeric schema values are both unsupported. Brain and minimum versions use a
numeric `major.minor.patch` core. Missing, extra, or nonnumeric components are
errors. A client older than the minimum fails with the exact update guidance
`workspace requires Brain <minimum> or newer; this is Brain <current>`.
Unknown fields and malformed UUIDs are also errors. The manifest UUID must
equal the selected registry record; the stable receiver ingress UUID remains
portable across machines. Create
writes the manifest before registry persistence. Attach reads it without
editing it. Legacy flat-env migration creates the root and first matching
manifest before replacing the flat registry.

The ingress UUID is generated only by `WorkspaceManifest::new` for a newly
initialized workspace. Receiver setup loads and validates it without writing
the manifest. Attach adopts it, while canonical rename, alias changes, and
machine-default changes operate only on the machine registry and cannot rotate
portable ingress identity.

`workspace::bootstrap` maps every parsed route to `None`, `InternalNoPrompt`,
`RegistryOnly`, `ReadOnlyWorkspace`, or `ReadyWorkspace`. The last two classes
select a record. `ReadOnlyWorkspace` requires already-valid registry,
manifest, and user bytes and opens no recovery or write seam. `ReadyWorkspace`
may run ordinary readiness and repair. Readiness is manifest validity/UUID
agreement plus portable
membership when `.config/users.json` exists. In that schema, the machine-local
`local_user_id` must parse as a user ID and name one member. Missing values become a pure
`ReadinessAction::Prompt(fields)` interactively or a typed error carrying exact
repair commands headlessly. Successful interactive repair happens under the
registry transaction, then bootstrap reloads and constructs one
`CommandContext` containing `Arc<WorkspaceContext>` and `RegistryStore`.

One missing value never prompts or fails: when the manifest is present, exactly
one portable person exists, and `local_user_id` was never set, readiness returns
`ReadinessAction::AdoptLocalUser(id)`. A single-user workspace can only mean that
one person, so bootstrap adopts them as this machine's local actor under the
registry transaction (a one-line themed note on stderr) and continues the
requested command in **every** mode, interactive or headless. This self-heals a
workspace that reached the users-present/`local_user_id`-empty state, so an
ordinary command such as `brain skills sync` never stops to send the user off to
run `brain user local`. Adoption is deliberately narrow: a nonblank but unknown
`local_user_id`, or two or more people with no local selection, is a genuine
choice that still prompts (interactive) or errors with the exact repair command
(headless).

That interactive prompt **offers the roster** rather than asking for an ID.
Reaching it means the workspace has members and none of them is this machine's,
so `Who is this machine?` lists every portable person as
`<n>) <id> (<name>)` and takes a row number; an exact ID still works, and an
answer matching neither re-asks instead of ending the command the user actually
ran. Nobody can be expected to recall an ID they never typed, and the previous
free-text prompt validated only after the fact, inside the repair transaction.
The choices come from `users::local_user_choices`, and the numbering and
answer-interpretation are the same `users::select` helpers the `brain user`
commands use. An unreadable or empty roster falls back to the plain ID prompt,
because readiness repair is the last thing that should fail.

The first create deliberately leaves `local_user_id` empty. Its next ordinary
interactive command creates the first portable person, selects it locally, and
continues the requested command. Headless setup uses `brain user add` followed
by `brain user local` (or, once one person exists, the sole-user adoption above).
An existing workspace with no `users.json` and a non-empty legacy local ID
remains ready because ordinary startup never activates migration. The explicit
workspace migration command performs the reviewed conversion.

### Requirement health is not readiness

`workspace::Requirement` is a read-only projection over one pinned
`CommandContext`:

| Field | Meaning |
| --- | --- |
| `scope` | One required component or optional feature, including dynamic MCP and skill names. |
| `status` | `Required(Ready|Unavailable)` or `Feature(Off|Ready|Incomplete)`; required and optional states cannot be confused. |
| `prompts` | Labels plus a secret/non-secret bit for an interactive setup surface; no stored value is retained. |
| `remediation` | Exact noninteractive CLI syntax for an unavailable or incomplete row. |

Required rows cover the selected root, compatible matching manifest, nonempty
schema-1 portable user registry, and a local user ID that names a portable
person. Optional rows cover sync/watcher, receiver/SMS/email,
access/MCPs/skills, triage habits/modal, PDF, Linear, the local person's
persona, other members' personas, and
browser/web views. A disabled feature has no setup error. A present malformed
sync block or provider field fails closed as incomplete. Receiver channel
activation comes from receiver intent plus current provider-field presence or
portable inbound mappings, not a second channel toggle.

The inspector reloads the exact canonical record and rechecks its UUID against
the pinned context. It never falls back to another record. Sync requirement
health describes complete local configuration; every actual setup, sync,
repair, or check still probes the remote portable manifest and refuses a UUID
mismatch before data movement.

### Portable people (`.config/users.json`)

Schema `1` is strict and rejects unknown fields:

```json
{
  "schema_version": 1,
  "users": [
    {
      "id": "alex-smith",
      "name": "Alex Smith",
      "phones": [{ "value": "+12125550123", "inbound_allowed": true }],
      "emails": [{ "value": "alex@example.com", "inbound_allowed": true }],
      "response_email": "alex@example.com"
    }
  ]
}
```

User IDs are exact lower-case kebab identifiers. Names are non-empty display
labels. Phone values are normalized to unambiguous E.164, and email values are
trimmed and ASCII-lowercased without provider-specific rewriting. A person
cannot repeat one contact, and one enabled inbound contact cannot belong to
multiple people. User configuration requires an enabled inbound email and a
`response_email` matching one of that person's enabled inbound emails. Display
labels call these inbound (user -> brain) and outbound (brain -> user), without
renaming either key. Parsing remains compatible with incomplete legacy records
so `brain user update` can repair them; configuration rejects incomplete results.

Legacy conversion associates a workspace-level response email with the first
portable person only when it matches a normalized email receiver allowlist
entry. An unmatched response address and every other allowlisted address stay
in the unresolved proposal for explicit assignment. A response setting by
itself does not authorize an inbound email identity. Interactive setup explicitly
collects both directions before creating the person.

Receiver setup performs explicit assignment against this model. A selected
phone or email is normalized, inserted or updated on one exact user, and
carries its own `inbound_allowed` boolean. A new ID also requires a display
name. Both email directions are required for every configured person; email-only
receiver setup has no phone requirement.

Removing a person can change `tasks.csv`, `habits.csv`, and `users.json` as one
recoverable group. Same-directory staged files and backups preserve each live
file's mode. The transient `.config/.brain-user-transaction.json` journal lives
inside the root but is **machine-local**: it, its staged/backup/restore scratch,
and the receiver-setup lock are sync excludes, because recovery means rolling the
group back to *this* machine's pre-edit generation and that is never true of a
peer (see [decisions](decisions.md#a-transaction-journal-is-machine-local-even-though-it-lives-in-a-synced-root)).
Relative paths in it are validated before recovery. The SQLite serialization lock is
machine-local at
`~/.cache/brain/workspaces/<workspace-uuid>/users.transaction.lock`. Before a
portable-user load, Brain rolls any journaled group back to its complete old
generation. Removing the journal commits the new generation.

`local_user_id` stays in the machine registry because different machines may
be used by different people in the same portable workspace. Two machines may
also select the same portable ID for the same person; Brain does not create a
machine-specific version of that person. The field denotes the person acting
locally, not a device identity, workspace owner, creator, authentication claim,
or audit principal.

### Legacy flat-env migration

`workspace::registry::migrate` turns pre-v2 `env.json` into one default record.
It preserves every machine-local flat value except the structural `root`, the
receiver switch moved into `receiver_enabled`, and access-policy keys that do
not belong in machine data. Nested JSON values remain unchanged. The root uses
the legacy precedence (flat value, read-only pointer, `<home>/brain`), expands
leading `~`, and is made absolute and lexically normalized without filesystem
canonicalization. A valid normalized basename supplies the canonical name;
invalid basenames use `brain`.

When the migrated root already has a valid portable manifest, the record adopts
that manifest's immutable workspace UUID and preserves its receiver-ingress UUID
and exact bytes. Only an absent manifest causes migration to generate those
identities and create a matching manifest. Migrated records have empty aliases
and an empty `local_user_id`; the outcome marks local identity setup required,
and migration does not invent that user identity.
Existing flat bytes are copied exactly
to the first free adjacent `env.json.legacy-backup[.N]` before atomic registry
replacement. A valid v2 registry input is never rewritten or backed up, making
reruns UUID-stable and byte-stable. Before that path succeeds, Brain strictly
validates each registered root's portable access mode and atomically seeds
missing modes: the current default receives `unrestricted`, and nondefault
roots receive `workspace_only`. Valid existing values are never rewritten.

On a machine with no registry, a first explicit create/attach establishes the
requested workspace directly. A fresh ordinary or repair invocation instead
synthesizes the compatible default `brain` workspace and then crosses the
normal readiness boundary.

### Current identity and schema boundary

The current release resolves one immutable `ActorContext` at ordinary command
bootstrap, before task, reindex, TUI, or local-agent work. Local/TUI work
resolves `local_user_id`; authenticated
SMS/email work resolves an enabled portable identity and takes precedence over
that machine default. A queued receiver job contains the workspace UUID and
the resolved actor, never an untrusted sender string as `BRAIN_ACTOR_ID`.
`InboundJob` is a bounded JSON frame containing a fresh job UUID, workspace
UUID, `ActorContext`, channel, normalized authenticated sender, prompt,
attachment references, receipt time, provider delivery ID, authenticated
thread participants, the actor's acceptance-time normalized response email,
and the acceptance-time allowed response recipients. Authenticated ingress
stores that frame plus the canonical receiving number or email address that
signature verification and destination confirmation proved in the job's
nullable `response_sender` column before provider
success. A provider retry with the same workspace/channel/provider identity
returns the original durable job rather than replacing its accepted frame.
Follow-ups retain the
initiating actor and channel even if machine registry or portable user data
changes during the turn. A ready legacy workspace whose portable
user store is absent uses its exact lower-case kebab local ID as an immutable
compatibility actor and does not create `users.json`. Malformed nonblank legacy
IDs are readiness errors with an explicit machine-local repair command. This
does not add authentication,
ownership, creator metadata, audit history, or device identity. The release
now provides canonical `assigned_to` task and habit fields. The value is a
portable `UserId`; creation defaults to the immutable effective actor,
unrelated edits preserve it, and explicit changes validate membership. Readers
accept legacy `assignee`, prefer `assigned_to` when both exist, and writers
migrate to `assigned_to` by column name. Task rows accept an optional
`task_uuid` during the compatibility window; all new rows receive UUIDv4, and
mutations preserve any existing UUID. The coordinator-only schema helper derives
legacy UUIDv5 values from
`<workspace-uuid>:<csv-kind>:<legacy-task-id>`, backs up both CSVs, both
counters, and `SCHEMA.json`, then writes task schema version 2 with
`task_uuid` as immutable merge identity and `task_id` as mutable display
identity. The caller supplies an existing durable backup base; a backup
destination is accepted only when its canonicalized path is beneath that base
and disjoint from the workspace tree. Before copying, every pre-existing
inventory parent and destination is inspected without following symlinks;
nested symlinks and non-directory components are rejected. Each missing descendant is created
separately, and every actual parent is synced before continuing, including on
retry through a partially created chain. Exact backup bytes are file-synced
and their actual parent directory is synced before any portable replacement.
The helper publishes a durable prepared/committed transaction journal before
sequential atomic replacements, so retry can roll back an interrupted prepared
generation or finish cleanup for a committed one; failed journal publication
removes its temporary file immediately. Current detection validates the merge
key, mutable display identity, canonical assignment, `system_key`, and UUIDs,
not the schema version alone. It is called only by explicit
`brain workspace migrate`. The rollout coordinator owns the last legacy
semantic sync, acknowledgement and identity gates, portable backup, step
journal, activation, schema-last remote publication, and final verification.
The local migrated header uses a complete canonical order for every known task
column, then appends forward-compatible columns in lexical order. Migration
sets `forward_compatible_columns: true`, so independently migrated legacy
copies and later semantic merges converge byte-for-byte without discarding
newer fields. Existing legacy files retain
`task_id` as their merge key until migration. Schema-v2 files merge by
`task_uuid` and reconcile mutable display IDs without activating that
migration.

Pre-existing duplicate UUIDs are normalized before current publication: the
first row in deterministic tasks-then-habits order keeps its UUID, while later
duplicates receive deterministic replacements derived from workspace, CSV kind,
original UUID, display ID, and row position. Resumed verification repeats this
idempotent repair and republishes current CSVs and baselines before checking the
remote copy.

### Coordinated rollout journal and retained backup

Explicit `brain workspace migrate` owns one machine-local rollout generation
per workspace UUID. Its active journal is
`<workspace-cache>/migrations/multi-workspace-v1.json`; its retained backup is
`<workspace-cache>/migration-backups/<UTC>-pre-multi-workspace/`. Both paths
come only from `WorkspacePaths`, so two workspaces can migrate independently
without sharing recovery state. Neither path is portable or synced.

Before discovery, planning, or journal creation, the coordinator acquires the
workspace UUID sync lock and retains it through the complete rollout. It then verifies the selected manifest and
workspace UUID, remote identity when sync is configured, explicit all-machine
acknowledgement for a synced headless rollout, and a disjoint machine-local
backup destination. Unconfigured migration also finishes portable user and
assignment mapping before journal creation. Configured migration first records
the final legacy sync in the journal. If the remote marker is absent or is the
recognized pre-v2 task schema, this is the ordinary legacy semantic merge. If
a present remote marker strictly
declares supported schema v2, a migration-owned join merges the legacy
baseline/local generation with current remote rows by `task_id`, preserves the
remote UUID for every matching row, and performs no remote task publication.
The same replayable bridge reconciles each local id counter to
`max(local, remote, joined_max + 1)` before the journal can record the legacy
semantic step complete. Missing or malformed counter text is absent input;
joined rows still provide the safe floor. Neither CSV nor counter state is
published by this bridge.
The coordinator then reloads config, portable users, and
both CSV assignment columns and reruns mapping preflight before backup or
portable mutation. If both `assigned_to` and legacy `assignee` exist,
`assigned_to` is canonical. One mapping answer either adds a portable person or
adopts an existing one. Adopting an existing person for an assignment value
records that value in an assignment rewrite set instead of creating a second
person; the recheck that must find no remaining issue runs against the rewritten
values, and the journaled task cutover applies the same set to `assigned_to` in
both CSVs while the retained backup keeps the original values. An adopted phone
or email records no rewrite because those identities move into the member
record itself. The journal binds the migration ID, workspace UUID,
canonical root, original plan, original timestamp, retained backup, and
completed steps. Reentry must match that identity exactly and resumes the same
generation; a mismatch fails closed.

The ordered steps are final legacy semantic sync, portable backup, user
migration, local task-schema migration, remote task-schema transition,
managed-triage reconciliation, reindex, and final verification. The final
legacy sync completes before UUID task identity can become authoritative. The
local migration and remote transition share the UUID sync lock. The transition
publishes current `tasks.csv` and `habits.csv`, durably writes both exact
machine-local baselines, and publishes `tasks/SCHEMA.json` last. Those three
paths are excluded from ordinary rclone transfer. Each completed step is
atomically journaled, and the task-schema subtransaction has its own
prepared/committed recovery boundary for multi-file replacement. An active
rollout journal makes ordinary sync and sync setup refuse after taking the UUID
lock, so crash recovery must resume the journaled transition. Success removes
only the active rollout journal and retains the backup. An interrupted run
prints the exact resume command. Recovery is resume-only for every active
journal state because remote task publication may have completed before its
step record became durable. Restoring only one machine could therefore diverge
from the authoritative remote generation. Rerunning a
fully current workspace is byte-idempotent and creates no new backup.

The backup hardening rejects all pre-existing nested symlink and non-directory
components. Publication writes through a verified temporary file outside the
backup tree, opens the destination parent with no-follow directory flags, and
renames through that descriptor. A parent replacement after validation cannot
redirect either the temporary write or the final publish.

Managed triage identity lives in the optional `system_key` column. The reserved
values `brain.triage.daily` and `brain.triage.weekly` identify Brain-owned
chains even if their display names change. When enabled, reconciliation keeps
exactly one pending occurrence for each key; recurrence creates a fresh UUID
and retains its key and assignment. When disabled, one journaled grouped
replacement removes every keyed task/habit row plus exact derived UUID/display
references. Every managed UUID is removed. A managed display ID is also
removed unless an unmanaged row with that display ID survives; duplicate
managed rows do not make their shared display ID ambiguous. Name-only matches
are never purged.

The managed-triage transaction journal is schema version 2. It records the
workspace UUID, normalized root, state (`preparing`, `prepared`, or
`committed`), generated transaction ID, and exact live/staged/backup set.
Recovery authenticates those fields before touching a file. Project purge
rewrites only the top-level `.METADATA.json:tasks[]` reference field;
malformed JSON, invalid UTF-8 indexes, and traversal errors abort the whole
transaction before publication. A display reference shared with an unmanaged
row is preserved because the surviving row remains its possible target.

## Native removal policy (`src/tasks/removal/`)

The removal domain represents dependency policy as `reject`, `unlink`, or
`rewire`, and linked-issue policy as `configured`, `keep`, or `cancel`.
Its options default to no habit opt-in, rejected dependents, and configured
linked-issue handling. Domain failures retain a stable `code`, human-readable
`message`, and structured JSON `details`. Metadata inspection IO failures use
`snapshot_read_failed` (operational exit 1); intentional path/traversal/symlink
validation retains `invalid_workspace_path` (validation exit 2).

Portable `task_removal_integration` is absent/null by default (keep). It contains
only adapter name, the v1 `linear_issue` field, and keep/cancel policy. Machine
`task_removal_adapters` belongs only to the UUID-pinned selected workspace record
and defaults to an empty map. Validated snapshots retain adapter argv, a sorted
set of allowed environment names, and timeout in milliseconds. OS environment
values and presence are never serialized or fingerprinted. Full and dotted env
updates validate the merged adapter map before persistence. See
[config.md](config.md#task-removal-integrations) for the exact configuration.

Snapshot resolution reuses the completion locator for explicit display IDs,
unambiguous bare numbers, and unique name fragments. It resolves every input
before returning, deduplicates row selections, and orders them by CSV kind and
numeric display ID. Missing and ambiguous targets reject the batch and retain
the original input plus candidate ID/name pairs. Nonblank stored UUIDs must be
valid; resolving legacy rows does not edit the schema. The removal validation
boundary rejects mixed task/habit batches, requires habit opt-in for habits,
rejects that opt-in for tasks, and reuses managed-triage protection when enabled.
The explicit-batch removal CLI uses this service directly; TUI consent is a
separate integration. The public clap DTO exposes only the two policy enums;
the service and private snapshot types remain crate-private.

CLI JSON envelopes use `schema_version: 1` and `kind`. Preview contains
`fingerprint`, `ready`, `targets`, `effects` (workspace-relative updated paths,
external actions, successor identities, and a `relationships` projection),
`blockers`, `warnings`, selected
`options`, and fixed `available_options`. Result contains `operation_id`,
`status` (`committed` or `committed_with_warnings`), `committed`, `removed`,
`updated`, typed `external` progress, and `warnings`. Error contains stable
`code`, `message`, and structured `details`. Operation contains `operation_id`,
`phase`, `fingerprint`, selected `targets`, typed `external` progress, and an
optional result envelope in `receipt`. No public DTO includes file before/after
bytes, adapter environment values, or canonical input snapshots. The projection
contains `tasks` (named task, relationship `field`, and named `previous`/`next`
IDs), `projects` (relative metadata path and named memberships), and `handoffs`
(named removed/successor tasks). It excludes reference URLs/prose, notes, unknown
CSV columns and unrelated metadata. Blocked previews have no executable edits;
`dependents_exist` includes `task_id`, `task_name`, `prerequisite` and
`prerequisite_name`. Every apply error after durable operation persistence, and
resume errors, retain `details.operation_id` for recovery. Private saved plans
add a default-empty `presentation_labels` map containing only named IDs used by
affected relationships. This map is not executable input: comparison ignores
only this field, while the canonical fingerprint still binds all source names.
Older saved plans without the field remain valid for the same canonical state.

The pure `dependencies::rewrite` transforms an ID-to-prerequisite-set graph for
one complete removal batch. Removed rows disappear; `reject` refuses any surviving
incoming edge, `unlink` filters only removed IDs, and `rewire` expands deleted
chains into deduplicated surviving prerequisites, preserving other blockers.
Expansion checks traversed rows; DFS validation starts only at changed surviving
rows. Disconnected pre-existing cycles and missing edges are preserved. Traversed
missing rows and cycles (including exposed self-edges) return typed `Problem`
values with `missing_prerequisite` or `dependency_cycle` codes and a `task_id` in
`details`; `dependents_exist` includes `task_id` and `prerequisite`.
`ordered_prerequisites` supplies numeric ordering based on normalized display IDs
for eventual CSV serialization, while preserving each original token. Malformed
IDs have a deterministic lexical fallback after valid IDs. The graph boundary
expects IDs already resolved to the same namespace; it does not canonicalize keys
or write CSVs.

`Snapshot::read` is an acquiring test-fixture convenience; production
`read_owned` verifies an existing owner so an apply transaction retains
ownership. Both recover
pending grouped transactions before reading canonical inputs. Each CSV keeps
its exact optional before-image, parsed rows, and immutable identities together.
Absence differs from an empty file. Every row is validated for duplicate display
IDs and UUIDs, including collisions between persisted and derived legacy UUIDs.
Legacy UUIDs use the existing workspace/kind/display-ID derivation without schema
or counter writes. Metadata scans cover `projects/` and `archive/projects/`,
including grouping folders, and stop descending beneath a folder containing
`.METADATA.json`. They retain exact bytes plus typed metadata and do not follow
symlinks. Nested resource and backup metadata inside a project are excluded.
Malformed project-root metadata fails; missing referenced projects produce
structured warnings.

The version-1 canonical fingerprint binds workspace UUID, actor ID, execution
date, options, both complete CSV before-images, sorted project metadata
before-images, managed-habit enablement, and integration semantics. Selected
identity keys (CSV kind, UUID, display ID) are sorted and deduplicated internally;
presentation labels and random operation IDs are excluded. The integration seam
contains the optional full portable policy (adapter name, `linear_issue` link
field, and `keep`/`cancel` action) and selected machine adapter argv, sorted
environment variable names, and timeout. It cannot carry environment values.

`RemovalPlan` is the private consent-bound before/after plan;
`operations::Receipt` is the durable record of what committed, rather than a
second public plan API. Public CLI envelopes expose only their safe projections.
The [operation and receipt storage](#removal-operation-and-receipt-storage)
contract below defines phases and the separate immutable acknowledgement.

`plan::plan(snapshot, targets, options)` composes a pure, serializable preview:
resolved identities, canonical fingerprint, ordered file before/after images,
grouped external actions, agenda successor IDs, blockers, and warnings. Any
blocker withholds every executable effect. It never writes a file or launches
an adapter. CSV transformation retains the original header, unknown fields,
assignment, IDs, completion dates, and defer counts. Only changed surviving rows
receive today's `last_touched`; a missing original touch column blocks such an
edit with `missing_last_touched_column`, while deletion-only legacy files remain
supported. Removal snapshot parsing deliberately does not normalize legacy
assignment headers. Duplicate headers and records wider than their header fail
with `invalid_task_csv` before any cells can be discarded. Short legacy records
retain empty defaults for missing trailing cells. Changed dependency fields use
canonical matching and numeric ordering, retain the first original token for existing prerequisites, and use
stored surviving display IDs for new rewire edges. Unchanged fields retain their
original values.

Chunk families use base title, original session total and project. Duplicate
positions or same-title dependency edges crossing those family keys return
`ambiguous_chunk_family` before mutation; deletion does not guess a family.
Chunk evidence is validated against the full original snapshot before deleted
sessions are filtered. Each removed session maps to the next surviving unfinished
family session only when that selected session is `not_started`/`in_progress`,
visible today, and free of unfinished surviving task or habit blockers after
relationship edits. There is no fallback past an ineligible next session. A
future start date prevents the handoff; a future due date alone does not.
Handoffs include non-MIT anchors and already-MIT successors, and multiple anchors
may share a successor. Only an MIT anchor with a successor lacking MIT changes
the successor's tag; an existing tag is never duplicated or touched solely for a
handoff.

`external_policy::plan` is also pure. Explicit `keep` wins; `configured` uses the
portable policy or defaults to keep. Cancellation of a nonempty trimmed link
requires a named portable policy and available selected adapter, otherwise
`adapter_unavailable` blocks the preview. A surviving unfinished row in either
CSV sharing that link blocks with `shared_external_link`. Identical trimmed
links produce one action, in stable issue order, with a deterministic action ID.
No links means no external action. Config parsing, executable validation,
provider state, and all process execution belong to the later adapter boundary.

`references::strip_items` removes only pipe-delimited items whose trimmed text
exactly matches a removed display ID; surviving items retain their text and
order, including URLs and prose that merely contain an ID. `projects::clean`
consumes the snapshot's already-scanned metadata before-images, including
archived and stale reverse links independently of each task's forward project.
It validates JSON objects and optional string-array `tasks`, removes exact
matching IDs without sorting survivors, and retains every other JSON value.
It returns a workspace-relative path-to-bytes map containing only changed
metadata after-images. Missing `tasks`, unchanged arrays, and missing metadata
produce no after-image; unchanged file bytes remain the snapshot's exact
before-image. No cleanup helper writes files or updates project status.
Malformed inputs return `invalid_project_metadata` with their path.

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

## Agenda document (`src/tasks/agenda/doc.rs`, `<agenda_markdown_dir>/<date>.md`)

The day's agenda is markdown, not a record format, so the model is deliberately
minimal: a `Document` is a **preamble** (every line before the first `## `
heading — the title, `**Load:**`, `**Bottom line:**`) plus an ordered list of
`Section { heading, body }`, where a section runs from its `## ` heading to the
next one. Deeper headings (`### `) are body content, so a sub-heading never
splits its parent. `Document::render` rejoins the parts and restores the source's
trailing-newline state, which is what makes "everything we didn't touch comes
back byte-for-byte" a property of the type rather than a promise.

Sections are addressed by **heading prefix**, never exact text, so the agenda's
author keeps their wording:

| Prefix | Section | How the sync treats it |
| --- | --- | --- |
| `## ❗` | The MIT callout | Drop lines naming the mutated id; on a completed chunk, swap in the next surviving unfinished family session's line. |
| `## Suggested order` | The ordered plan | Same, plus renumber `1..N`; a chunk swap keeps the number and time slot. |
| `## Cut order` | What to drop first | Drop lines naming the id, then renumber. |
| `## 🔁` | Today's habits | Re-derived from `habits.csv` every run. |
| `## ✅` | Completed today | Re-derived from both CSVs every run. |
| `## Appendix <!-- brain:optional-content -->` | Appended optional content | Never edited; it is the boundary a newly inserted core section is placed **before**. |

A line "names" an id only in bolded form (`**T535**`), matching the `/todo`
rule that every agenda line shows ID *and* name — so `Follow up on T1` in prose
is not a match. The two re-derived sections render as a two-column markdown
table, cells padded to an even count, and are omitted entirely when nothing
qualifies.

## Project record (`project/model.rs`, `<brain-root>/projects/<slug>/.METADATA.json`)

`name`, `namespace`, `title`, `status`, `priority`, `due`, `directory`, `tasks`.
The slug is `<namespace>__<outcome>` in lowercase kebab, and three fields are
derived from where the project actually lives: `name` is the folder, `namespace`
is the part before `__`, and `directory` is the path relative to the brain root
(`projects/<slug>`, or `archive/projects/<slug>` once archived). Every write
realigns those three, because a record that disagrees with its own location is
the failure this file exists to prevent.

`status` is one of `not-started`, `in-progress`, `blocked`, `extracting-ips`,
`done`; `priority` is `p0`–`p4`, the same scale tasks use; `due` is an absolute
`YYYY-MM-DD` or `none` — strictly, because the due date is what a project list
sorts by. `tasks` is maintained bidirectionally with the task CSVs' `project`
column, and `brain tasks lint --fix` repairs the metadata side of that link.

Fields core does not model are carried through untouched on every write, so a
caller (or a purge's `deleted_backlog_tasks` breadcrumb) can keep its own state
in the same file.

## Contacts book (`contacts/`, `<brain-root>/resources/contacts/contacts.csv`)

One CSV per workspace, columns in a fixed order: `id`, `name`, `job`, `company`,
`email`, `phone`, `preferred_comms`, `address`, `tags`, `birthday`, `notes`,
`created_date`, `last_updated`. Ids are `C###`, assigned as one past the highest
in the file and **never reused** — reusing a freed id would silently re-point
anything that referenced the old contact at a different person. Rows are always
written back in id order, so the file stays diffable and syncs cleanly. `tags`
is `;`-separated and matched whole, not by fragment. `preferred_comms` accepts
only `email`, `whatsapp`, or `phone`.

`contacts.config.json` beside it may carry an opaque `notion_fallback` block.
Core neither parses nor acts on it: `brain contacts fallback` prints it, and what
the service is, and how to reach it, is the caller's.

## Day streaks (`tasks/streak.rs`, `<brain-root>/tasks/.streaks/<name>.json`)

`{"dates": ["YYYY-MM-DD", …]}` per named streak. The name is restricted to
letters, digits, `-` and `_` because it is a file name. The *streak* is the
consecutive run ending at the target day, or at the day before when the target
itself is unmarked — the caller has not decided about today yet, and yesterday's
run is still real. Any older gap means broken, and broken is zero.

## Monthly-triage mark (`tasks/triage_state.rs`, `<brain-root>/tasks/.monthly_triage.json`)

`{"last_monthly_triage_month": "YYYY-MM"}`. "Monthly triage" is the first weekly
triage of a calendar month, so the whole state is which month has had one.

## Portable access policy (`access/`, `.config/config.json`)

`AccessMode` accepts exactly `unrestricted` and `workspace_only`. It is
portable workspace data, not a field in `MachineRegistry`: the first migrated
or created root is seeded unrestricted, later created roots are seeded
workspace-only, and a default-workspace change never rewrites either file.
Attach and valid-v2 startup apply the same default/nondefault rule to missing
values before registry publication or readiness succeeds. Existing config is
strictly parsed, unrelated fields are preserved, and access writes use a
same-directory temporary, file sync, atomic replace, and parent-directory sync.
Malformed/non-object config and invalid stored modes are errors, never an
implicit unrestricted fallback.

At launch, `AccessPolicy` snapshots the trusted mode, selected
`WorkspaceContext`, and resolved `ActorContext`. User and inbound message text
remain only in `LaunchRequest::initial_prompt`; it cannot change the policy
snapshot. Unrestricted mode has no boundary prompt. Workspace-only mode builds
one advisory prompt naming the selected root and actor, then every interactive,
SMS, email, fresh, resumed, and triage request carries it to the selected
frontend after an option terminator, so a leading `-` remains prompt data. `workspace_only` is advisory prompt
enforcement plus best-effort capability filtering, easy to bypass, and not
tenant isolation. It reduces accidents and naive leakage among trusted users;
adversarial or sensitive isolation requires an external OS, VM, machine, or
container boundary.

`CapabilityPlan` is a separate immutable launch snapshot. Portable config owns
only ordered logical `allowed_mcps` and `allowed_skills` names. Resolution reads
only `agent_capabilities` from the already-selected machine registry record and
retains that record's workspace UUID as credential provenance. Missing MCP
connection data, incomplete credentials, and missing custom skill paths become
`Unavailable`. Logical names use a lower-case canonical form derived from an
ASCII letter/digit plus ASCII letters, digits, `.`, `_`, or `-`; whitespace,
controls, Unicode, other punctuation, and duplicates after case normalization
are configuration errors. MCP commands are exact non-whitespace executables
with control-free argument strings. HTTP transports require exact `http` or
`https` URLs with a host and control-free header data. Credential kinds must
match their transport, and protected frontend environment names are rejected.
Unrestricted plans delegate to frontend global configuration. Workspace-only
plans preserve an explicit empty list, while a missing skill list receives the
nine core defaults (the four compatibility-era defaults plus the five focused
successors). Current selections are exact: compatibility routing and triage
composition never expand an allowlist. A requested but unselected delegated
skill reports `skill is not selected by allowed_skills`. Machine skill records
that claim a bundled name are unavailable with an explicit ownership collision,
even if the machine path is missing. The controller requires one workspace-only plan and rejects
a mode mismatch or credential provenance UUID from another workspace before
frontend translation.

A machine skill `path` is absolute. Its root-owned first component is the
trusted source anchor. Brain canonicalizes that anchor and the complete path,
requires the result to stay below the anchor, rejects symlinks in every
component below it and in all source descendants, and stores the canonical
path in the capability plan. This accommodates operating-system aliases such
as `/var` without treating a configurable parent symlink as trusted.

Capability artifacts use the selected workspace's UUID cache directory as
their trusted filesystem root. Recursive cleanup validates that root and every
ancestor of its target with `symlink_metadata`; the final target may be an
unlinked symlink, but no ancestor symlink is followed. Missing targets are a
no-op and any unexpected entry type fails closed.

`classify_obvious_outside_path` is a pure defense-in-depth warning for literal
absolute and `~/` paths. It does not resolve symlinks or aliases and does not
attempt prompt-injection detection. Paraphrasing and indirect requests can
bypass it.

## Persistent state (`state/`, `<workspace-cache>/state.db`)

The persistent shell tracks frontend-scoped actor sessions and the layout
preference in SQLite (WAL). Receiver completion uses the same generic lifecycle
bridge for all registered frontends.
The state schema has eight tables, plus `retired_frontend_rows` in a database
that held OpenCode sessions before 0.124.0. Every column that stores a frontend name is
constrained to the registered set, and that `CHECK` list is generated from the
frontend registry, so a database created before Brain learned a frontend is
rebuilt when it is opened rather than left rejecting the new name
(`state/frontend_contract.rs`). When Brain stops running a frontend, opening the
database first moves that frontend's rows into `retired_frontend_rows`
(`source_table`, `row_json`), which only a downgrade reads
(`state/retired_frontend.rs`). A receiver conversation keeps its row and
transcript and loses only its session pair.

```sql
brain_sessions(
  agent_kind         TEXT NOT NULL,  -- claude | codex | pi
  agent_session_id   TEXT NOT NULL,
  brain_instance_id  TEXT NOT NULL,  -- one per running `brain` shell (a lineage)
  locked_pid         INTEGER,        -- live brain holding it, or NULL when free
  source             TEXT,           -- last session-start source (startup/resume/clear/…)
  workspace_id       TEXT NOT NULL,
  actor_id           TEXT NOT NULL,
  channel            TEXT NOT NULL,  -- interactive | sms | email
  created_at         INTEGER NOT NULL,
  last_active_at     INTEGER NOT NULL,
  completion_status  TEXT NOT NULL,  -- active | completed
  PRIMARY KEY(agent_kind, agent_session_id, workspace_id, actor_id, channel)
)
meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)
  -- 'panel_side'            = 'left' | 'right'
  -- 'skills_synced_version' = brain version that last rendered this workspace's
  --                           skills (the startup auto-resync stamp)

receiver_conversations(
  conversation_id      TEXT PRIMARY KEY,
  workspace_id         TEXT NOT NULL,
  user_id              TEXT NOT NULL,
  channel              TEXT NOT NULL,  -- sms | email
  conversation_key     TEXT NOT NULL,
  transcript_markdown  TEXT NOT NULL,
  agent_kind           TEXT,           -- paired with agent_session_id
  agent_session_id     TEXT,
  created_at_unix_ms   INTEGER NOT NULL,
  updated_at_unix_ms   INTEGER NOT NULL,
  UNIQUE(workspace_id, user_id, channel, conversation_key)
)

receiver_jobs(
  job_id                    TEXT PRIMARY KEY,
  job_token                 TEXT NOT NULL UNIQUE,
  workspace_id              TEXT NOT NULL,
  conversation_id           TEXT NOT NULL REFERENCES receiver_conversations,
  channel                   TEXT NOT NULL,  -- sms | email
  provider_id               TEXT,
  inbound_json              TEXT NOT NULL,
  state                     TEXT NOT NULL,
  received_at_unix_ms       INTEGER NOT NULL,
  updated_at_unix_ms        INTEGER NOT NULL,
  claim_owner               TEXT,
  claim_expires_at_unix_ms  INTEGER,
  retry_count               INTEGER NOT NULL,
  retry_at_unix_ms          INTEGER,
  retry_from_state          TEXT,
  last_error                TEXT,
  launched_at_unix_ms       INTEGER,
  accepted_at_unix_ms       INTEGER,
  progressing_at_unix_ms    INTEGER,
  completed_at_unix_ms      INTEGER,
  observation_instance      TEXT,
  observation_session_id    TEXT,
  observation_revision      INTEGER NOT NULL,
  attempt_accepted_at_unix_ms   INTEGER,
  attempt_progressing_at_unix_ms INTEGER,
  latest_progress_at_unix_ms    INTEGER,
  launch_expires_at_unix_ms     INTEGER,
  acceptance_expires_at_unix_ms INTEGER,
  progress_expires_at_unix_ms   INTEGER,
  recovery_expires_at_unix_ms   INTEGER,
  absolute_work_expires_at_unix_ms INTEGER,
  recovery_count            INTEGER NOT NULL,
  attempt_kind              TEXT NOT NULL,  -- ordinary | recovery
  recovery_cleanup_instance TEXT,
  recovery_cleanup_session_id TEXT,
  response_sender           TEXT,
  UNIQUE(workspace_id, channel, provider_id)
)

receiver_deliveries(
  delivery_id                 TEXT PRIMARY KEY,
  job_id                      TEXT NOT NULL REFERENCES receiver_jobs,
  job_token                   TEXT NOT NULL,
  response_kind               TEXT NOT NULL,
  envelope_json               TEXT NOT NULL,
  completion_evidence_json    TEXT,
  frozen_fallbacks_json       TEXT NOT NULL,
  state                       TEXT NOT NULL, -- cleanup-gated | ready | delivering | retrying | acknowledged | failed | ambiguous
  attempt_id                  TEXT,
  attempt_count               INTEGER NOT NULL,
  retry_at_unix_ms            INTEGER,
  claim_owner                 TEXT,
  claim_expires_at_unix_ms    INTEGER,
  provider_io_started         INTEGER NOT NULL, -- 0 | 1
  first_attempt_at_unix_ms    INTEGER,
  provider_reference          TEXT,
  error_category              TEXT,
  ambiguity_reason            TEXT,
  fallback_decision           TEXT,
  created_at_unix_ms          INTEGER NOT NULL,
  updated_at_unix_ms          INTEGER NOT NULL,
  UNIQUE(job_id, response_kind)
)

receiver_answer_cleanups(
  job_id                  TEXT PRIMARY KEY REFERENCES receiver_jobs,
  job_token               TEXT NOT NULL,
  workspace_id            TEXT NOT NULL,
  conversation_id         TEXT NOT NULL,
  brain_instance_id       TEXT NOT NULL,
  agent_kind              TEXT NOT NULL,
  actor_id                TEXT NOT NULL,
  channel                 TEXT NOT NULL,
  registered_session_id   TEXT NOT NULL,
  actual_session_id       TEXT NOT NULL,
  controller_shutdown_acknowledged INTEGER NOT NULL,  -- 0 | 1
  session_released        INTEGER NOT NULL,  -- 0 | 1
  artifacts_removed       INTEGER NOT NULL,  -- 0 | 1
  created_at_unix_ms      INTEGER NOT NULL,
  updated_at_unix_ms      INTEGER NOT NULL
)

receiver_session_registrations(
  workspace_id           TEXT NOT NULL,
  conversation_id        TEXT NOT NULL REFERENCES receiver_conversations,
  agent_kind             TEXT NOT NULL,  -- claude | codex | pi
                                         -- CHECKed against the frontend registry
  actor_id               TEXT NOT NULL,
  channel                TEXT NOT NULL,  -- sms | email
  brain_instance_id      TEXT NOT NULL,
  registered_session_id  TEXT NOT NULL,  -- Brain-supplied fresh ID or resumed native ID
  actual_session_id      TEXT,
  PRIMARY KEY(workspace_id, brain_instance_id)
)
```

**Durable response delivery.** Schema v12 adds `receiver_deliveries` as a
dedicated content-bearing outbox. One job may have one row for each semantic
response kind, which keeps a final answer distinct from a later safe fallback
or notice. `envelope_json` freezes the acceptance-time outbound sender and
authorized SMS destination and shaped body, or the outbound sender, email
recipient set, subject, text, HTML, provider lineage, `In-Reply-To`, and
`References`. `frozen_fallbacks_json` contains only acceptance-time
authenticated alternate destinations. `fallback_decision` is NULL while a row
is active and becomes the content-free `fallback-planned` or
`no-safe-fallback` fact on every failed or ambiguous terminal row. The sender is non-secret routing identity; account identifiers,
API keys, and authentication tokens remain live machine-local configuration
and are never stored. Stable
final-answer completion also freezes a private `completion_evidence_json`
record containing the exact job and token, conversation and remote instance,
frontend, actor and channel, registered, actual, and completed sessions,
original inbound prompt and answer, envelope, rendered transcript turn, and
lifecycle cursor. Same-version repair leaves this nullable for delivery rows
written before the field existed; an exact replay of such a row fails closed.
Later conversation turns and binding changes therefore cannot redefine an
earlier completion. Stable delivery and attempt IDs, finite claim columns,
attempt count, retry deadline,
nonblank provider reference, error category, and ambiguity reason remain
content-free. Rendering rejects the entire email response when any frozen
accepted recipient is invalid, so normalization can never silently narrow the
authorized set. Loading a serialized envelope validates its channel shape,
normalized destination set, SMS limit, and static email lineage invariants
without copying attacker-controlled content into the error.
The public status and every Debug implementation redact envelope, recipient,
sender, provider reference, and answer content. Status groups terminal rows into
stable content-free reason categories and remains read-only when the database or
newer delivery columns do not exist.

`ReceiverWorkSummary` is a transient frontend-neutral projection, not a new
table. One deferred read transaction executes one aggregate query over finite
job and delivery states, counts, recovery attempts, and the ordering columns
needed to select the oldest active row. It returns agent queue depth, oldest
active phase, recovery attempt and fixed limit, cleanup-gated response count,
and `ReceiverDeliveryCounts`. Delivery rows are joined to `receiver_jobs` and
filtered by the selected workspace UUID before counting. Unknown finite states
fail the read as malformed;
an absent database or required table returns unavailable. No content-bearing
column is selected or decoded, and the read-only path neither creates nor
migrates state. The oldest row's `attempt_kind` is the authority for recovery:
an ordinal and limit are present only for an active `recovery` attempt, never
for ordinary work whose persisted recovery count happens to be zero.

Lifecycle diagnostics are another typed projection of committed state. Their
schema is limited to a finite event name, optional finite agent or delivery
phase, queue or cleanup count, recovery ordinal and limit, and stable reason
code. The model deliberately has no actor, workspace, job, token, session,
prompt, transcript, answer, envelope, recipient, sender, provider body,
credential, root, or path field.
After a successful commit, summary-derived counts may be unavailable because a
different malformed finite row in the selected workspace prevents aggregation. That condition is encoded
as `unavailable` enrichment and never suppresses the transition record itself.
The delivery lifecycle mapper is finite too: every accepted delivery and job
state is named explicitly, and an unknown value returns an error rather than
falling through to `failed` or to no terminal fact.

Same-version reconciliation compares the normalized full canonical CREATE TABLE
contract for `receiver_deliveries` and `receiver_answer_cleanups`, not selected
clauses. Any drift in state, lease, provider-IO, foreign-key, uniqueness, or
other table invariants rebuilds the complete table transactionally. Before any
claim or reconciliation row is decoded into unsigned or typed fields, a raw
SQLite-value pass validates delivery and attempt identities, response kind,
state, counts, retry and lease times, provider-IO state, and terminal reasons.
An exact malformed row is terminalized as `invalid-request`, clears every claim
and retry authority, and receives a deterministic replacement delivery ID when
needed. An orphan whose job, token, or response kind cannot be recovered is
removed. Both outcomes let later valid FIFO work advance. Read-only status does
not invoke this repair.

`final-answer`, `unavailable-notice`, `control-acknowledgement`, and
`fallback-notice` use the same state machine. `/new` persists its acknowledgement
in the exact conversation-roll transaction. `/restart` persists its
acknowledgement and one unavailable notice for every dropped job in the exact
queue-cut transaction. Schema v13 adds the unavailable-notice-only
`cleanup-gated` state and removes the pending bit and its two writer-lease
columns from `receiver_jobs`. Terminal recovery freezes its semantic response
in the same transaction as the source transition. Exact cleanup acknowledgement
promotes that row to `ready`; provider retry then proceeds without agent replay.
The v12 upgrade converts pending rows to `cleanup-gated` when an exact cleanup
tuple remains and to `ready` otherwise. A deterministic render or authorization
failure records `notice-no-authorized-destination`; storage failures roll back
the conversion for exact retry. This applies to the pending bit in every valid
v12 job state. An existing semantic row satisfies an interrupted cutover only
when its exact job token, delivery state, and deserialized immutable envelope
equal the deterministic render. A different valid envelope, malformed stored
envelope, conflict, or declined insert rolls back without clearing the legacy
authority.
Downgrade maps unfinished semantic deliveries to the
deterministic `downgrade-no-replay` terminal rather than restoring a
process-local acknowledgement lease. Missing rows and missing tables receive
the same non-replayable mapping for every semantic response kind. Same-version
repair adds fallback columns, supplies `[]` authority to older rows, records
`no-safe-fallback` for older terminal rows, preserves valid generic rows, and
terminalizes malformed active rows before later due work is claimed. A valid
acknowledged fallback and its same-job terminal source with
`fallback_decision = 'fallback-planned'` form the durable success relation that
keeps the job done through repeated repair and v12 downgrade.

The response sender is canonicalized and captured when authenticated ingress
accepts the job, not when the agent finishes. Human-formatted SMS numbers and
trimmed, case-normalized email addresses therefore become the same immutable
identity that authenticated destination confirmation proved. Completion never
rereads mutable environment configuration. Same-version repair adds the
nullable column without extending the deny-unknown inbound JSON frame, so the
prior schema-v12 release can still read new jobs. A legacy NULL, noncanonical,
or malformed sender becomes a terminal `invalid-request` outcome. Defensive
email rendering, envelope decoding, and repair require the persisted value to
equal the canonical bare lowercase mailbox returned by normalization; they do
not silently accept a display name or case variant. An email answer with no
trusted accepted recipient atomically advances
the transcript and cleanup authority but records a failed `authorization`
outcome that cannot be claimed for provider delivery.
An accepted job whose frozen SMS recipient, email recipient, provider email ID,
or optional message ID is malformed receives the same atomic transcript and
cleanup commit with a terminal `invalid-request` delivery and failed job. This
includes Resend lineage with `message_id: Some("")`. Duplicate completion after
restart matches the immutable completion proof and returns the existing outcome,
so completed agent work is never run again. Serialization and SQLite failures
remain transactional errors and do not become input failures.

The pure delivery policy permits one initial provider attempt followed by
delays of one, five, and 30 minutes only for transport failures proved not
accepted. Authorization, credentials, invalid request, provider rejection, and
other permanent categories remain terminal even if an adapter misclassifies
them as definitely not accepted. A retry is due at exact deadline equality,
and deadline arithmetic saturates. Resend may
repeat the byte-identical envelope and delivery ID after an ambiguous result
only when the scheduled retry itself remains inside the exact 24-hour
idempotency boundary. Resend HTTP 5xx and
`concurrent_idempotent_requests` are ambiguous results that use that safe replay
policy; `invalid_idempotent_request` and other 409 conflicts are terminal
provider rejection. Twilio HTTP 5xx is terminal ambiguity because create has no
equivalent key and retrying an accepted request could duplicate the SMS.
Curl exits 5, 6, and 7 are safe pre-provider transport failures for both
providers because proxy resolution, host resolution, or TCP connection failed.
Neighboring generic exits and timeouts remain conservative.
Atomic App answer persistence now writes this outbox before
provider IO. A separate oldest-due claim advances the frozen row through
provider IO and an exact provider-result commit without restoring agent
ownership. Worker-construction unavailability publishes one
definitely-not-accepted transport result for the retained claim, consuming the
ordinary bounded retry budget rather than releasing the same row for immediate
reclaim.

**Post-answer cleanup authority.** The same answer transaction inserts one
machine-local `receiver_answer_cleanups` row with the exact job, token,
conversation, instance, frontend, actor/channel, and registered plus actual
session identity. It contains no message, recipient, provider payload, or
credential. A durable controller-shutdown acknowledgement fences the row until
the originating exact Brain instance has confirmed that its exact child exited.
A different App may take over only after authoritative startup dead-lock
reaping atomically persists that acknowledgement before unlocking the exact
dead session. Both writes are conditional on the sampled frontend, session,
instance, workspace, actor, channel, and locked PID in one immediate
transaction. A replacement owner therefore keeps its lock and the cleanup
fence. PID equality, inequality, or reuse is not takeover proof, and a
remaining exact lock keeps cleanup waiting. Independent flags acknowledge exact session release and private
artifact removal. Artifact removal may succeed while session release is still
pending; neither flag authorizes the other. The row is not an agent claim and
does not participate in FIFO blocking. Its job primary key permits multiple
pending rows for one Brain instance, so a later answer can commit and launch
while earlier cleanup retries. Eligible cleanup rows are ordered by
`updated_at_unix_ms`, then `created_at_unix_ms` and job ID. When a pass cannot
finish a row, Brain advances that row's update time past the current eligible
set, preserving its exact flags and authority while making a later row next. If
the workspace ordering clock is already saturated at `i64::MAX`, one immediate
transaction shifts peer timestamps down before leaving the failed row at the
maximum. Stable creation-time and job-ID tie breakers remain unchanged, so
timestamp saturation cannot starve a peer.
Brain deletes each row only after both flags,
task reload, and any configured sync launch succeed, so recurring ticks can
finish cleanup without re-entering agent work. The schema-v12 down path first
requires the durable handoff proof, removes the three exact private artifacts,
and discharges the exact registration and session lock. A file failure retains
schema v12 and its cleanup authority for an idempotent retry; only a successful
drain removes the machine-local cleanup table and outbox. The same transaction
then removes `receiver_jobs.response_sender`, restoring the exact schema-v11
jobs table and retained job data before it records schema version 11.
Same-version repair reconstructs the shutdown acknowledgement only for a
pre-fence row whose `session_released` flag already proves its session authority
was discharged. It does not invent acknowledgement for an untouched row.

Runtime and downgrade artifact removal are descriptor-bound. Brain opens the
raw authorized absolute cache-parent path from the filesystem root, then opens
the cache root, every relative ancestor, and the target without following
symlinks; verifies the held target is the same regular file named by the parent
descriptor; and unlinks through that descriptor. A symlinked ancestor or
replaced target deletes nothing outside the cache. Runtime retains cleanup
authority for retry, while downgrade fails and retains schema v12.

`actual_session_id` records the lifecycle-native session authorized for that
exact registration. Accepted-work reconciliation writes it together with the
conversation's frontend/native binding under the same exact job, token, actor,
channel, instance, registered-placeholder, current-lock, and observed-session
proof. It may confirm the same native ID but cannot replace a different existing
registration or conversation binding. When an ordinary Fresh fallback started
from a real prior conversation binding, the launch placeholder and observed
lifecycle-native session remain cleanup identity rather than new continuity.
The reconciler preserves the prior binding and any null-or-prior
`actual_session_id`, terminalizes the unsafe recovery, and records the observed
instance/session cleanup tuple only under the separate exact Fresh-conflict
proof. Missing or mismatched attribution records no new cleanup tuple.

**Transient observation cursor.** `AgentObservationCursor` is returned by the
frontend-neutral controller and is never persisted as provider grammar. It
retains the highest parsed revision, represented lifecycle phases, the exact
accepted/progressing/completed timestamps already observed, and the latest
monotonic progress timestamp. A later poll
may add only phases that follow the cursor's lifecycle order while preserving
every prior timestamp; rewrites, erasure, late earlier phases, and decreasing
emission order fail conservatively before any durable receiver mutation.
The TUI rebuilds this opaque cursor from `observation_revision`, the current
attempt's accepted/progressing timestamps, its latest progress evidence when
that attempt has progressed, and the terminal completion timestamp before every
poll. The normalized result does not expose the raw producer revision; only the
state model's cursor conversion can transfer it into `observation_revision`.
The lifetime `accepted_at_unix_ms` and
`progressing_at_unix_ms` fields retain the first facts across a recovery attempt
and are not cursor input. Revision zero therefore means no evidence for the
current process even when the job has lifetime accepted or progress proof. A
positive revision must correspond to a possible lifecycle. Completion-only
evidence is valid; progress without acceptance,
timestamp reversal, and revision/evidence disagreement are rejected.
Once progressing exists, a higher revision may carry only a strictly newer
progress pulse. Equal or lower pulse timestamps are not new evidence; the first
progressing timestamp remains immutable.
The exact signed SQLite maximum is a valid nonnegative revision across JSON
parsing, controller normalization, App conversion, SQLite storage, and cursor
reconstruction. At that value, an equal snapshot is no-change and producers
retain the existing bytes rather than wrapping or manufacturing newer evidence.

**Durable receiver identity.** `ReceiverJobId` and `ReceiverConversationId`
are immutable UUID-backed values. `ReceiverJobToken` is a separate opaque random
correlation identity created at durable ingress. It never replaces the public job
ID or authorizes a mutation. During v8 and partial-v9 reconciliation, token
allocation visits rows in `job_id` order and reserves every earlier token. A
repeated random candidate is retried, while a later duplicate persisted token
is replaced and the lowest-job-ID row keeps the original value. Each
replacement permits one candidate per currently reserved unique token plus one
fresh-candidate slot. Exhaustion returns a stable error and rolls back the
whole schema transaction, including any earlier provisional token assignment.
The database handle itself is pinned to one
workspace UUID and rejects an inbound job or conversation identity from any
other workspace. A conversation identity is the composite
`(workspace_id, user_id, channel, conversation_key)`, never a global SMS or
email bucket. SMS uses the stable key `sms`. Verified email provider lineage
uses `thread:<provider-thread-id>`. Uncertain email lineage mints a unique
`fresh:<uuid>` key, so subject text alone can never merge conversations. Resend
currently supplies only a per-message ID at authenticated ingress, not a
verified stable thread key, so BR-13 always constructs `Uncertain` Email
lineage. A provider retry still deduplicates to the original job and
conversation before that fresh identity could insert another row.

**Durable receiver jobs.** Acceptance inserts the conversation when needed and
the complete immutable `InboundJob` in one transaction before provider
acknowledgement can depend on it. A non-null provider ID deduplicates only
inside its exact workspace and channel. A null provider ID does not create an
accidental shared deduplication key. FIFO claim order is
`received_at_unix_ms, job_id`. Provider and exact-job deduplication run before
the queued-capacity decision. That decision counts only `queued` rows and caps
them at 64 inside the same immediate transaction; concurrent writers therefore
cannot admit a sixty-fifth queued job.

The stored lifecycle is `queued`, `claimed`, `launching`, `launched`, `accepted`,
`processing`, `answer-ready`, `delivering`, `retrying`, `failed`, or `done`.
A claim stores a non-blank owner and millisecond expiry without deleting its
job. That short lease is only a writer fence; renewing it never extends a
lifecycle deadline. Claiming ordinary or recovery work establishes a separate
two-minute launch deadline. Before that deadline a claim whose agent has not
started can be held, which renews both, or given back as `retrying`, due at once,
with the same `retry_count`; a recovery given back has the origin `accepted`.
Exact post-spawn launch commit establishes a
90-second acceptance deadline. Exact acceptance establishes a five-minute
progress deadline and an immutable 30-minute accepted-work limit; later exact
progress can renew only the progress deadline and must remain capped by that
absolute limit. All expiries become due at `now >= expires_at`. Only the live
exact owner may mutate the row. After claim expiry,
queued work becomes claimed by the new owner. A due retry keeps `retrying`,
retains its retry schedule and origin until a phase-specific compare-and-swap
consumes them, and lets the live owner transition to the phase being retried.
Every ordinary or recovery claim transaction refuses another job while any
workspace job has a live lease. FIFO claim returns the immutable job plus
logical conversation without deleting either row. Launch preparation accepts
only the exact unexpired owner of `claimed`, or a due retry whose recorded
origin is `claimed`/`launching`, and requires the caller's expected ordinary or
recovery attempt kind before atomically moving it to `launching`. Launch commit
repeats that attempt-kind fence. Only a
proved synchronous spawn failure may turn that attempt into a bounded Spawn
retry. Once spawn succeeds, an
uncommitted `launching` row is ambiguous and cannot be reclaimed by ordinary
claim selection. The recovery transaction scans the oldest blocking
nonterminal row under an immediate writer lock and compares a complete snapshot
of its token, owner, instance/session, attempt, deadlines, recovery count,
cursor, and retry facts. A failed comparison commits nothing and publishes no
effect.

The process-local recovery state has two additional authority shapes around
that boundary. `RecoveryPreSpawnCleanup` owns the exact claim, controller, and
optional committed registration until shutdown and exact release complete; a
store-unavailable decision then restores the same `RecoveryClaimed` value,
while proven loss does not. `RecoverySpawned` owns the successfully launched
controller, exact attribution, PID, durable-commit knowledge, and optional tab
until it becomes `Active`, finishes shutdown-first cleanup, or an explicit Close
whose store cancellation returns a cleanup effect moves it to `CleanupPending`.
That shape keeps the tab and the exact effect until shutdown, artifact removal,
and acknowledgement complete. An ambiguous
launch-commit error retains `RecoverySpawned` and compares the exact job token,
attempt, instance, and registered session on a later tick instead of guessing
whether the durable write occurred.

Both cleanup shapes carry an explicit cleanup authority: unresolved or one
exact reconciliation effect. For a spawned recovery, shutdown completion is
followed by one immediate transaction that returns `Exact(effect)` or
`Changed`; database failure remains a separate error. The transition accepts a
matching recovery even after its writer lease expires, validates the original
job, token, conversation, claim owner, frontend, actor, channel, instance,
registered/native session, present lifecycle source, registration actual value, and
locked PID, and terminalizes it with the exact cleanup tuple. An already
terminal matching tuple returns the same effect. Changed identity retains local
authority. Only exact acknowledgement clears the tuple, registration, and lock.
If launch-deadline reconciliation arrives first, the same narrow durable Resume
proof derives the tuple before any launch observation; incomplete proof retains
the registration without inventing a cleanup session.

An expired unaccepted attempt releases its owner and registration, clears the
superseded cursor, increments only the bounded launch retry counter, and becomes
an ordinary due retry. A first accepted stall instead preserves the job token,
conversation, immutable inbound identity, absolute limit, first
accepted/progress facts, frontend, and exact native binding. It clears the
superseded attempt cursor, increments `recovery_count`, sets `attempt_kind` to
`recovery`, and persists an ownerless due retry with `recovery_expires_at` capped
by the absolute limit. It also persists the superseded instance and native
session as an all-or-none cleanup fence while retaining their exact
registration. The acknowledgement seam requires the same job, token, recovery
snapshot, instance, session, registration, and matching durable conversation
frontend, user, channel, and native binding in one immediate transaction;
only then does it release the registration and native-session lock and clear
the fence. An ordinary Fresh fallback can instead retain a real prior
conversation binding while its launch placeholder rotates to another observed
native session. That exact prior-binding conflict is unsafe for same-session
recovery, so it terminalizes without replacing the prior binding or
registration actual ID. Its cleanup fence names only the observed Fresh run.
Acknowledgement releases that run's lock and exact placeholder registration
under the same job/token/instance/session/prior-binding proof, while preserving
the prior session and unrelated registrations. If neither ordinary binding nor
the exact Fresh-conflict proof succeeds, terminalization derives no cleanup
tuple from the observation. The failed row therefore releases FIFO without an
unacknowledgeable fence while all unproved session state remains untouched. The
same exact acknowledgement is valid for every cleanup-fenced
terminal attempt, regardless of whether its pending notice was already handed
off. Until then, the failed row retains
the tuple and recurring reconciliation returns the same terminal cleanup
identifiers after restart. That read-only redrive does not create another notice
intent and the terminal row does not block later FIFO work. The separate
recovery-claim seam accepts only that cleanup-acknowledged due row when it is
also the workspace's globally oldest claimable or blocking row. An
`answer-ready` or `delivering` job with an exact matching semantic outbox
row belongs to the independent delivery lane and is excluded from this agent
FIFO blocker scan; an incomplete row without that exact proof still blocks and
reconciles closed. The claim establishes
the launch deadline and never rediscovers accepted work or increments recovery
count. An unclaimed recovery remains a reconciliation candidate and becomes
`failed` at exact recovery or absolute expiry. Exhaustion, missing resume
evidence, incomplete legacy completion, and exact recovery planning,
registration, spawn, or shutdown failure also freeze an unavailable response
with a content-free stable reason; terminal rows
do not block FIFO. The existing launch-retry mutation accepts only ordinary
attempts.
The cleanup fence and terminal notice have independent authority. Schema v13
stores notice gating on the semantic delivery row itself. Exact delivery ownership then
uses the delivery ID, job, token, attempt, owner, and finite expiry. Terminal
rows and response-delivery leases never participate in ordinary agent FIFO
blocking or the workspace live-job-claim predicate.
The schema-v12 outbox and pure delivery policy define answer-ready and delivery
recovery. Exact artifact completion now inserts the immutable final-answer row
and moves its job to `answer-ready` before any provider IO. Later delivery work
owns only the outbox state machine and cannot re-enter agent execution.
Each semantic delivery claim has its own owner, finite expiry, and fresh attempt ID.
`provider_io_started` is the durable replay boundary: zero can be safely
released or requeued without consuming an attempt, except that a typed local
worker-construction failure consumes the bounded retry attempt through a
separate no-IO CAS while keeping the marker zero. A marker of one requires
provider-specific ambiguity policy after restart. Typed results commit only
through the exact live delivery tuple. If provider acknowledgement is received
but its result commit fails, the marker remains one so expiry and reopen select
safe Resend replay or conservative Twilio ambiguity. Acknowledgement stores only
the provider reference, while retries retain the immutable envelope and
completion evidence.
Pre-spawn planning, registration, and synchronous spawn failures
release the lease and record only a stable content-free reason. Two retries are
scheduled; the third failed launch leaves the durable job terminally `failed`.
Retries originating at `accepted`, `processing`, or delivery phases cannot be
prepared as another launch. This preserves the evidence a later recovery policy needs. Failed
and done rows are terminal and cannot be reclaimed. Retry counters are checked
against `u32::MAX` before SQLite can increment them, and every `u64`
millisecond value is range-checked before it is stored as an SQLite integer.

The TUI keeps at most one durable receiver run locally. This is transient effect
state, not an inbound work queue or scheduling authority; every later boundary
revalidates the durable owner in the state DB. Its local state
distinguishes ordinary and recovery claims, preparation, issued launches,
active runs, answer cleanup and recovery cleanup. Recovery cleanup remembers whether controller shutdown and
artifact removal already succeeded, so retries do not re-enter active renewal
or repeat completed steps. Answer cleanup uses its separate state row after the
answer transaction releases agent ownership. A separate bounded cleanup FIFO holds up
to eight exact controllers awaiting confirmed shutdown, independent of the one
durable receiver run. One cleanup controller is retried per cleanup pass and a failure
rotates to the back; a ninth completed run stays in its exact tab until capacity
opens. Disabling receiver intent prevents a new claim while idle and prevents
every pending ordinary or recovery claim from starting a process. It still
renews pending claims and manages active completion, child exit, or cleanup,
including across a later re-enable. Later arrivals remain `queued` and
unclaimed until that run closes; the next tick
again selects by `received_at_unix_ms, job_id`. A post-spawn launch first commits
`launching` to `launched`. Newer exact lifecycle evidence can then move it to
`accepted` or `processing`. Every boundary from one normalized snapshot is
written in one exact-owner transaction. That transaction requires the exact
current `brain_sessions` tuple to remain locked and registered to the same
conversation; `observation_session_id` adds continuity but cannot authorize an
unlocked or rotated session. The current lifecycle session replaces the launch
placeholder only under that exact proof, and `observation_revision` advances
once. Equal revision, expired or
replaced ownership, identity mismatch, and state mismatch mutate no field.
The generic single-observation value uses
`ReceiverNonterminalObservationPhase`, whose complete variant set is accepted
and progressing. It cannot represent completion; terminal evidence requires the
registration-aware batch transaction below.

A valid exact artifact can move `launched`, `accepted`, or `processing` directly
to `answer-ready` without fabricating missing accepted or progressing
timestamps. One immediate transaction validates the exact workspace, job,
token, owner, live claim, conversation, instance, registered and actual native
session, frontend, actor/channel scope, and stored plus incoming lifecycle
timelines. It preserves lifetime facts, merges the current-attempt cursor,
appends one Markdown-fenced authenticated user and assistant turn, freezes one
unique final-answer envelope, replaces the binding, clears the agent claim, and
marks the job answer-ready. Lifecycle evidence without an artifact may advance
only accepted or progressing state and cannot complete the job. An identical
answer duplicate proves the delivery row and its immutable completion evidence
before returning its existing delivery ID. The proof includes the original
registered, actual, and completed sessions, answer, envelope, transcript turn,
and lifecycle cursor, independently of the conversation's current transcript
tail or binding. A differing answer or any immutable identity conflict fails
closed. Any statement failure
preserves the prior transcript, job, claim, registration, binding, and outbox
for another tick. The
coordinator samples a fresh clock after artifact and lifecycle validation and
passes it independently into the terminal transaction as authorization, so
validation cannot outlive the owner's lease. A validated completed producer
timestamp remains the durable evidence time even when it is later than that
lease; it is never reused for authorization. Without a completed lifecycle
boundary, the same fresh App time is the durable fallback, clamped at least to
the latest stored accepted or progressing boundary. That artifact evidence
advances a revision-zero cursor to revision one and records the exact completed
native session, so every durable terminal row remains cursor-representable
without inventing accepted or progressing timestamps. A binding mismatch,
concurrent lifecycle rotation, or
storage error rolls the
whole attempt back, so the run remains nonterminal with its claim,
registration, tab, and completion artifact available for another tick. The
transaction accepts only the exact artifact-validated session while that same
row remains locked and `completed`; a newly active session for the remote
instance cannot replace it. Losing exact ownership forbids every durable
lifecycle, answer, session, and job mutation. Provider delivery is a later
outbox operation, never part of the answer transaction. An expired `launched`, `accepted`,
or `processing` row remains unchanged until the recurring reconciler records
its exact recovery or terminal action; it is never reclaimed or launched again
as ordinary work.
The background tab collection independently rejects a second simultaneous
receiver insertion and shuts down its controller, so even a bookkeeping bug
cannot create two live remote agents in one workspace process.
Before choosing that FIFO row, the same immediate claim transaction parses
queued unclaimed jobs for an exact `/restart`. If one committed first, no
ordinary row is claimed; if ingress commits only after the claim transaction,
the new control preserves that legitimately active owner. Completing an exact
claimed `/new` while intent is disabled still rolls its conversation, but it
does not claim the following job from the new boundary.

**Conversation continuity.** Each conversation stores the continuously
maintained Brain-owned markdown transcript plus an optional paired
`(agent_kind, agent_session_id)` binding. A same-frontend request may resume
the opaque native session ID. A frontend change must start a fresh native
session from the markdown transcript, because native IDs and histories are not
portable between Claude, Codex, and pi. The transcript and binding are
replaced atomically with an explicit observed-at millisecond timestamp. At
answer completion after a fresh or resumed launch, the answer-ready job
transition, portable transcript append, immutable final-answer insert, native
binding replacement, cleanup-fence insert, and agent-claim release share one
immediate transaction that reads the exact locked remote instance. It verifies
the durable registration's workspace, logical conversation, frontend, actor,
channel, instance, and original registered ID.
The store permits equality for a fresh Claude registration with exact locked
lifecycle evidence. The receiver launch coordinator uses a separate native
UUID and internal `pending-receiver-…` placeholder, so its fresh SessionStart
rotates the registered placeholder before observations can advance.
Fresh Codex launches must rotate their placeholder to a distinct
lifecycle-reported native ID. A resumed launch is different: its registered ID
already equals the exact same-frontend durable conversation binding, so that
equality confirms resume for Claude, Codex, and pi. Unbound placeholders
remain rejected. The transaction appends the authenticated user and assistant
turn exactly once, writes the native ID to the conversation binding, and makes
`answer-ready` visible only when every answer mutation can commit. Provider
acknowledgement later owns the terminal delivery state.
The ordinary launch planner treats a same-frontend pair as a candidate rather than
proof: the selected adapter must still find its native history and the caller's
exact-session claim must succeed. Every uncertain outcome selects a fresh
session supplied by the caller. That fresh plan carries a 36 KiB maximum recovery
prompt with the newest UTF-8-safe transcript suffix, a distinct current-message
section, and the accepted attachment references. A resumed plan carries only
the current message and attachment references. The planner owns no tab,
durable claim, binding update, or coordinator state.

Accepted-work recovery uses a separate planner with different inputs and no
fallback. It receives only the opaque job ID, opaque token, and already
validated exact native session. Its session plan is always Resume. Its bounded
instruction tells the existing conversation to inspect prior work, avoid
repeating completed effects, and finish the pending response, then ends with the
same token marker. Immutable inbound content, attachments, transcript, routing,
provider data, and prior response text cannot enter that planner.

An active recovery keeps its local controller as durable cleanup capability
when another writer wins renewal or observation persistence. The typed outcome
is either the exact persisted cleanup effect or `Changed`; an unavailable or
changed outcome never authorizes dropping that capability. Once exact, the
local run records shutdown and artifact progress separately and releases the
registration and native-session lock only in the cleanup acknowledgement
transaction. Restart cleanup requires the same tuple plus a dead recorded PID.
Wrong tuples, live PIDs, missing tabs, and unrelated registrations change
nothing.

State schema v6 created both receiver tables and their ready-work index in one
transaction. Schema v7 adds `retry_from_state`, constrained to the resumable
nonterminal phases. Schema v8 adds the exact receiver-session registration
table. Schema v9 adds the opaque job token, post-spawn `launched` state, four
lifecycle evidence timestamps, exact observation instance/session identity,
and monotonic revision. Schema v10 adds recovery deadlines, attempt identity,
notice intent, and the exact cleanup fence. Schema v11 adds the all-or-none
finite unavailable-notice owner and expiry. Schema v12 adds immutable response
delivery. Schema v13 moves terminal-notice cleanup gating into the outbox row
and removes the three obsolete job columns. Every DB open reconciles the tables and managed
columns for new, partially repaired, damaged, and already-current workspaces.
Token reconciliation parses UUID identity, chooses one canonical spelling per
identity, regenerates invalid or semantically colliding rows through the bounded
allocator, and is idempotent once every row is canonical and unique.
The automatic 0.80.0 migration upgrades every existing registered workspace
state DB without creating an otherwise unused DB. Its down operation rebuilds
a v8-compatible jobs table before the older downgrade chain continues. Every
`launching`, `launched`, `accepted`, `processing`, `answer-ready`, `delivering`,
or `retrying` row becomes a conservative `failed` row with claim and retry
authority cleared, so the old coordinator cannot replay post-spawn ambiguity.
A newly attached workspace receives the current schema on its first ordinary
DB open. The older v6
down operation still transactionally removes the receiver schema and returns a
v6 DB to v5. BR-18 still owns the remaining representation cleanup and any
later schema migration or reconciliation it requires.

Receiver attachment staging owns one exact job directory. Downloads write only
`.part` files and rename after success. The owning batch moves from the worker
result into the prepared run; dropping either removes the whole directory,
including unread queued results and partial files. Orderly receiver shutdown
runs before generic controller shutdown. It cancels and reaps the one published
provider process group and joins its worker. Work that has not spawned may take
its exact Planning retry after cleanup. A successful-spawn run removes only the
local tab and exact instance files while preserving durable lifecycle and
registration correlation, then drops the owning staging-directory guard.
Repeated shutdown is a no-op.

The generic `meta` table stores `skills_install_receipt` as JSON:
`{"version":{"binary_version":"<version>","compatibility_revision":2},"manifest_sha256":"<sha256>"}`.
The installer writes this receipt and `skills_synced_version` in one SQLite
transaction after verifying publication, while holding the workspace install
lock. The SHA-256 covers actual committed `managed.json` bytes. Currentness
requires equality of the full receipt and intact managed artifacts, not merely
a matching legacy version string. Failed stamping retains the committed install
journal for recovery. There is no second success-stamp file or global done marker.

**The lock + recency model.** A session is "free" when `locked_pid IS NULL`.

- `SessionStore::sessions_by_recency` selects free sessions only within the exact
  agent/workspace/actor/channel scope, newest (`last_active_at DESC`)
  first, and **excludes `source = 'fork'` rows**: a fork is a branch into some
  other agent's conversation, never the panel's own. The session-start bridge no
  longer records forks at all, so the query is what keeps DBs written by older
  versions clean. Claude walks them and resumes the first whose **transcript exists**
  on disk *and* that **no live process still holds**
  (`ClaudeFrontend::resume_candidate_exists` +
  `agent::claude::project_dir_name` +
  `agent::claude::session_registry`); a session opened but never chatted in has a
  DB row but no `<id>.jsonl`; a transcript holding only `ai-title` /
  `agent-name` bookkeeping and no `user` / `assistant` turn is one
  `claude --resume` answers *"No conversation found"* for; and a session a live
  Claude process owns (a background agent, or a second attached CLI) is one
  `claude --resume` refuses outright. Either way the candidate is
  skipped (and the user gets a status-line alert when that forces a fresh
  chat). A stale DB candidate therefore falls through to the next
  row or a fresh launch. Codex resolves the same question against its own rollout
  store: a stored id is resumable when
  `~/.codex/sessions/<YYYY>/<MM>/<DD>/rollout-<timestamp>-<id>.jsonl` exists, which
  is the only evidence available since Codex exposes no machine-readable session
  listing. The id must occupy the whole trailing filename segment, so no session
  can be resumed by prefix collision, and the search descends only to the day
  level so one check cannot become a full-disk walk. Brain starts Codex fresh
  when no exact rollout remains.
- `SessionStore::claim` → lock a free session in the exact composite scope to this
  shell's PID (loses cleanly if another shell grabbed that scoped row first).
- `SessionStore::register` inserts a Brain-supplied fresh ID for any registered
  frontend with complete immutable attribution and `active` status. The
  session-start bridge records the actual frontend session ID only when the
  exact tuple is registered or
  the ID rotates an already registered active shell lineage; every other event
  is rejected. The authorization reads and accepted rotation mutation
  share one `BEGIN IMMEDIATE` transaction, so concurrent target claims are
  serialized and a rejected or failed attempt preserves both lineages.
- `SessionStore::mark_completed` and the session-stop bridge transition the exact scoped
  row to `completed`; an accepted session-start event or
  `SessionStore::mark_active` after a successful local or queued submit returns
  it to `active`.
- Legacy schema-v2 through schema-v4 rows migrate transactionally as Claude,
  interactive rows
  for the selected workspace and its machine-local user; existing locks,
  source, and timestamps are preserved. Schema v5 adds
  `completion_status`, defaulting every existing row to `active`.
- Receiver runtime state holds one `DurableReceiverRun`: `Idle`, ordinary
  `Claimed` / `Probing` / `Preparing`, recovery `RecoveryClaimed` /
  `RecoveryProbing` / `RecoveryPreparing` / `RecoveryPreSpawnCleanup` /
  `RecoverySpawned`, `Active`, `Exited`, `AnswerCleanupPending`,
  `CleanupPending`, or `LaunchCleanupPending` (D64/D66 uncertain ordinary launch
  retention & fencing, storing the controller, attribution, optional
  `fenced_session_id` written by `Db::fence_uncertain_ordinary_launch`, and
  independent `shutdown_complete` / `artifacts_removed` flags until exact
  cleanup acknowledgement or `Db::terminalize_uncertain_receiver_launch`
  completes). It never aliases the interactive main-panel session. Post-fence
  `P -> N` rotations with `P.locked_pid IS NULL` are proven dead on restart via
  `cleanup/rotated_stale.rs` (excluding `'fork'` and
  `recovery-native-session-unavailable` rows so `fresh_conflict` stays
  isolated).
- Manual teardown uses `Db::release_manual_session` with the immutable scope
  and manual ID to release only its mapped native session. Shell shutdown
  shuts down all controllers first, then releases every confirmed stopped manual
  mapping's lock without deleting the mappings. Explicit Additional close
  removes only that mapping and releases its native row; explicit Main close or
  established Main exit transitions Main into `MainHistoryState::Reserved`,
  retaining its mapping and exact `locked_pid` until TUI quit.
- `SessionStore::reap_dead_locks` → on startup and on guarded workers after
  successful clearance or maintenance, saved manual preparation, and applicable
  refusal judgments, free exact scoped rows whose PID is no
  longer alive (`kill -0`) and whose native conversation and instance are not
  protected by another TUI in the ownership record. An unreadable record protects
  every candidate. The post-recovery pass runs on a worker before new starts.
  Equal opaque IDs in other frontend/workspace/actor/channel scopes remain
  independent.

The invariant: at most one live shell holds a given session (no tangled
threads), and exactly one session per instance is current (the session-start
bridge frees the instance's others on every start, handling `/new`). The
`PanelSide` enum (`Left` / `Right`, default `Right`) lives in `state/`
because it's the persisted layout value.

### Persistent Manual session mappings (schema v14)

`manual_sessions` records the ordered set separately from native-session
history. The workspace state database owns both tables, with an exact foreign
key from each mapping to its `brain_sessions` row.

| Column | Contract |
| --- | --- |
| `manual_session_id` | Stable `ManualSessionId`, generated as a UUID and passed as this tab's `BRAIN_INSTANCE_ID`. It survives native-session replacement. |
| `agent_kind`, `workspace_id`, `actor_id`, `channel` | Immutable lookup scope; frontend is Claude, Codex, or pi, and channel must be `interactive`. |
| `agent_session_id` | The exact current native conversation, including the fresh placeholder before the frontend's first accepted start event. |
| `title` | Trimmed nonblank name. Uniqueness uses ASCII case-insensitive comparison, matching SQLite `NOCASE`; Main reserves `Brain`. New Additional rows default to `<workspace>-<three random lowercase letters>`. |
| `position` | Nonnegative saved order, unique within scope. Main is 0; Additional positions are positive and compact after a close. |
| `role` | `main` or `additional`; a partial unique index allows only one Main row in each scope. |

The composite primary key is scope plus manual ID. Registration inserts the
fresh native row and mapping in one immediate transaction; attaching an
existing native row first proves its exact claimed manual owner. Replacement
keeps identity, title, role, and position while atomically registering the new
native row, repointing the mapping, and releasing the old row. Closing Main
retains its mapping and native lock in `MainHistoryState::Reserved` until TUI
quit; for Additional, close deletes one mapping, releases its exact native lock,
and compacts later positions without changing their IDs. Release alone keeps
the mapping, making shell shutdown and bulk preserve different from an explicit
individual Additional Close.
Rename refuses Main and updates only an Additional mapping's `title`; its
manual ID, native `agent_session_id`, role, position, and lock are unchanged.

The generic session-start bridge updates only the mapping matching the accepted
instance and full scope in the same transaction that rotates `brain_sessions`.
An older database without this table keeps its existing hook behavior. Schema
up creates the mapping table and index without choosing a historical Main;
down removes only those objects and preserves native history and receiver v13
state. Current-version reconciliation repairs missing managed objects without
rewriting an already-healthy database. Startup without a Main mapping may adopt one eligible recent native
session, excluding mapped Additional conversations. Once saved, each mapping
uses only its exact native ID, with fresh replacement under the same identity
when resume evidence is absent or the frontend refuses it.

**Skill-session tabs are deliberately *absent* from both tables.** Each ephemeral
skill session in `BrainPanelState` is launched by an `AgentController` from a
fresh `LaunchRequest`. Its hook metadata carries the session-done URL and token
but no `BRAIN_INSTANCE_ID`, `BRAIN_STATE_DB`, or `BRAIN_RESPONSE_ID`. The
session-start bridge no-ops without the tracking values, so no `brain_sessions`
row is ever written and it is never a resume candidate. A tab lives only in
process memory: the shared session-tab collection owns its `SessionTabId`, title,
kind-specific metadata, and controller, while `ShellState` owns the active
`BrainTab`. Skill metadata remains the `SkillSessionKey` plus completion token.
Receiver metadata is a separate variant containing the durable `ReceiverJobId`
plus remote instance identity; it is never represented as a configured skill.
Manual metadata is a third variant holding its durable `ManualSessionId` and
the optional native ID used for resume, plus a shared startup state
(`Starting`, `Established`, or `Failed`). Fresh restoration and refusal recovery
are both guarded generations; a failed generation cannot become a normal exit
just because time passes. Manual liveness observations preserve probe errors
as unknown rather than treating them as alive or exited. The single counter spans all three
kinds and never reuses an ID after removal. Panel visibility and projected tab
order derive strictly from `AdmissionRegistry` (`tui/state/brain/admission.rs`),
which assigns each admitted Main, Additional, Skill, or Receiver tab a checked
`SessionHandle` and `AdmissionPhase` (`Starting`, `Live`, `Closing`); Main
retains its durable `ManualSessionId` and `MainHistoryState` (`FirstAdoption`,
`ClosedUnbound`, `Reserved(MainReservation)` in
`tui/app_manual_session/history.rs`, driving `MainOpenPlan::{ReuseReserved, ResumeSaved, FirstAdoptionScan, FreshAfterClosedUnbound}`) independently of whether it is currently
admitted, so the panel hides to full width when zero handles are admitted.
`PendingLaunchTable` (`tui/state/brain/pending.rs`, `pending/retired.rs`) tracks
in-flight workers alongside deferred retirement cleanup (`deferred_main_retire`,
`deferred_additional_retires: BTreeMap<String, DeferredAdditionalRetire>`, and
`RetainedFailedController`) so failed shutdowns or transient SQLite errors stay
in `AdmissionPhase::Closing` and retry per tick before any reuse; failed manual
and skill launches record safe retry metadata in `FailedSessionRegistry`
(`tui/state/brain/retry.rs`). Ordered records travel through
`AppInit` into startup restoration (skipped for one run under
`--no-manual-sessions`); a replacement native conversation
retains the same manual ID, title, position, and live tab ID.

For an explicit open that encounters an exited Main and a busy ownership
stop, `MainRetirement` retains the original `SessionHandle` and launch nonce.
Its optional `MainReopen` holds the navigation revision and an optional
prompt. A request with no prompt still means open Main. Canceling the
request leaves the retiring handle available for cleanup checks. These
fields live only in memory and never enter the old generation's prompt queue.
A workspace grant-revocation error cancels that request even when machine
ownership is also busy. The retained controller, bundle, lease and retiring
handle still own cleanup until it succeeds.

The table keeps issued manual spawns separate from discardable preparations.
Each carries its pending key, launch generation, exact admitted handle, controller
worker, and `DeferredManualCleanup` with the original scope, PID, manual record,
registration kind and any binding frozen at grant revocation. A reopened Main
also retains its original reservation for comparison before replacing the
native ID and ownership nonce. Fresh Additional rollback uses the current
position inside the same transaction because removing a neighbor compacts
the order. The manual and native IDs, role, source and owner still have to match.
These fields live only in memory.

Issued Skill spawns retain their original `SkillSessionKey`, `SessionHandle`,
launch generation, definition, completion token and focus intent. The signal slot
stays live through successful adoption, including completion published before the
UI collects the result. Cancellation retires that exact slot immediately.
`SkillCleanup` keeps the original key, handle, generation and token with an
unadopted controller until confirmed stop. Cleanup checks the current admission
and pending token before removing the tab. The saved schema and protocol stay
unchanged.

Each receiver launch also owns a unique canonical UUID `BRAIN_INSTANCE_ID`,
never the main TUI instance. A fresh launch registers a
unique placeholder before spawning; a resume launch claims only its exact
validated native session. An armed registration guard releases that exact
remote owner on early return, while the main interactive lineage is untouched.

Main, Additional manual, skill-session, and receiver-run values are `AgentController` instances,
not raw PTYs.
Their shared semantic API owns launch, input, session, completion, terminal,
and shutdown behavior; only frontend adapters translate those operations.
Whole-shell teardown explicitly shuts down every controller before releasing
the exact manual-session locks. The durable tick joins receiver state to this shared tab
collection. Background receiver admission and terminal removal always preserve
keyboard focus, active main view, modals/filters/scroll, and any existing tab
selection; when admitted into an empty (hidden) panel,
`reconcile_brain_after_change` opens the split on the saved side and selects the
receiver as the sole visible tab (keeping keyboard focus on the main view), and
terminal removal of a sole receiver collapses the panel back to full width.

## Skill sessions (`skill_session/`, `skill_sessions` env)

A workspace's own skill sessions live in its machine-local env record as
`skill_sessions`, a JSON array of objects:

```json
"skill_sessions": [
  { "title": "Email triage", "prompt": "/email-triage", "command_label": "Run email triage" }
]
```

`prompt` is the only required field — an entry without one is not a session and is
dropped. `title` defaults to the prompt; `command_label` defaults to
`Run <title>`. A dropped entry does **not** renumber its siblings: a session's
identity is `SkillSessionKey::Custom(<index in the raw array>)`, so fixing a
malformed neighbor can never silently repoint a palette row at a different
session. The builtin daily triage is `SkillSessionKey::DailyTriage`, is not stored
here, and is offered only while the workspace's daily-triage check is enabled.
Parsing (`skill_session::parse_configured`) and offering
(`available` / `runnable`) are pure.

## Skill-session completion signal (`skill_session/signal/{mod,slot}.rs`, `<workspace-cache>/skill-sessions/<token>.{slot,json}`)

The cross-process signal that closes a skill-session tab. Before spawning a
skill child, the TUI creates an exclusive `0600` slot file
`<workspace-cache>/skill-sessions/<token>.slot` via `register_slot`
(`O_NOFOLLOW`), storing `{workspace_id, token, generation, capability, retired}`.
When a run finishes it POSTs `{"token": "<one-time-token>", "require": ["<path>", …]}` to the brain
server's `POST /local/<exact-live-lease>/w/<selected-ingress>/session/done`; after
live-lease and manifest resolution, the handler calls `record_done_authorized`
(`slot::publish_authorized`), which never creates directories or slots on POST,
opens only the existing slot with `O_NOFOLLOW | O_NONBLOCK`, acquires an
exclusive `fs2` lock, revalidates regular-file `0600` mode, inode identity,
workspace ID, token, non-retired status, and optional capability, and publishes
the first valid `<token>.json` via atomic no-replace `hard_link` + temp unlink
(`PublishOutcome::{Recorded, Ignored, AlreadyRecorded}`):

```json
{ "token": "<one-time-token>", "require": ["/abs/path/one", "/abs/path/two"], "at": 1730000000 }
```

`token` is the value brain handed the session in `BRAIN_SESSION_TOKEN`; it must be
safe as a file name (alphanumerics, `-`, `_`; brain issues UUIDs) or the POST is a
400, since the value arrives in a request body. `at` is an epoch-seconds
diagnostic. `require` is the set of **output paths this run declared must exist
before its tab may close** — the fix for a premature signal closing a tab before
the run's outputs were written. **Core declares none**, so `require` is empty
unless the run was told otherwise (for daily triage, by an extension rendered in
at the `triage:daily-required-outputs` hook); `skill_session/signal/` and the TUI stay
completely ignorant of *what* the paths are. The TUI polls each open tab's own
token each tick and closes that tab only when its signal arrives **and** every
path in `require` exists on disk (an empty list closes immediately, so a fork with
no extensions behaves as before). Existing signal files (even malformed ones)
are never overwritten, so a replay cannot weaken `require`. On completion,
explicit close, failure, or contention, `clear` -> `retire_slot` marks
`retired = true` inside the locked `.slot` before unlinking `<token>.json` and
`<token>.slot`, so a concurrent or late POST cannot recreate a retired signal
file or close a successor tab, and the shell clears every abandoned file on
singleton-owned startup (`clear_all`). `parse_signal` and `ready_to_close` are
pure; `register_slot` / `record_done_authorized` / `read_signal` / `clear` /
`clear_all` form the cross-process file bridge around them.

## Personalization (`personalization/`, `<brain-root>/.config/personalization.json`)

Content *about the people using a workspace*, stored beside `config.json` in the
brain config dir (`settings::config_dir()`) — just another brain config, inside
the brain root so it travels with the brain. A missing/broken file parses to no
personas — the app never requires personalization.

`Personas` (`personalization/personas.rs`) is the whole store: a
`schema_version` (`2`) plus `personas`, a `BTreeMap<String, Persona>` keyed by
the same portable user IDs as `users.json`. Ordering is by ID, so the file has
one canonical serialization no matter which machine wrote it.

`Persona` (`personalization/persona.rs`) is one member's entry:

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `name` | `String` | `""` | Optional display name. |
| `role` | `String` | `""` | Free-text role the assistant serves. |
| `works_for` | `String` | `""` | Org, `myself`, or empty. |
| `namespaces` | `Vec<String>` | `[]` | Project `<namespace>__<outcome>` life-buckets. Empty falls back to the generic defaults (`work`, `personal`); edited via the onboarding / `brain config set namespaces` checklist (`personalization/namespaces.rs`). |
| `tag_styles` | `Map<String, TagStyle>` | `{}` | Per-tag display overrides. The tag *set* (its keys) is chosen via the same checklist (`brain config set tags`). |

**Schema 1 → 2 migrates on read.** Version 1 was one unowned `Persona` at the
top level. `Personas::parse` takes the reading machine's `local_user_id` and
keys a legacy object onto it, because that is the only person who can truthfully
claim an unowned record; the next write persists the keyed schema. A legacy
object with nothing set migrates to *no* personas, so nobody inherits a blank
record they would then be nudged to fill in. A file that already has a
`personas` key is never reinterpreted as a legacy persona.

Reads are per person: `store::load_persona(workspace, id)` and
`store::local_persona(workspace)`; a user with no entry reads as an empty
`Persona` rather than an error. `store::save_persona` is read-modify-write over
the whole map, so writing one member never disturbs another's entry.
`Personas::missing(roster)` reports which of the workspace's members still have
nothing filled in (an entry that exists but is empty counts as missing) and
drives the `other members' personas` optional-feature row in workspace status.

`TagStyle` (`personalization/tags.rs`) is `{ emoji: String, label: String }`,
rendered as `"{emoji} {label}"`. Resolution (`TagStyles`) layers the user's
overrides over the generic defaults (`mit` → `❗ MIT`, `personal` → `✌ personal`,
`work` → `💼 work`); an unknown tag falls back to its raw name. The TUI
loads the selected workspace's styles explicitly and retains them in its
`App`; there is no process-global personalization cache that another workspace
can inherit.

The `brain persona show` block is the **skill-lookup contract**: a stable,
keyed `user:`/`name:`/`role:`/`works_for:`/`namespaces:` text block that
identity-dependent skills read at runtime to learn who they serve. The
`namespaces:` line always shows the *effective* set (the configured list, or the
generic defaults when unset), so a skill like `projects` always sees a usable
namespace list. `brain persona list` emits one such block per member,
blank-line separated, marking the local person `(this machine)`; a member of
`users.json` with no entry still gets a block of `(unset)` values, and a stored
persona whose user has left the roster is still listed, so nothing a skill
depends on silently disappears. Both are built by pure functions
(`command::persona_block`, `command::roster_block`).

The **interactive checklist** (`personalization/checklist/`) is the shared UI for
choosing a set (namespaces, tags): a pure state machine (`Checklist` +
`handle_key`, unit-tested) rendered by a thin `/dev/tty` ratatui shell (`run`).
All rows start checked; space toggles, `a` opens a tolerant "create new" line
(commas/semicolons/whitespace, per-item normalize + dedupe), Enter confirms, Esc
cancels. Onboarding runs it for namespaces then tags; `brain config set
namespaces|tags` re-runs it seeded with the current set.

## Brain env (`env/`, the selected record in `~/.config/brain/env.json`)

Machine-local config is siloed under each workspace record, deliberately
**outside** every brain root so it never rides whatever syncs the brain
directory. Workspace management resolves explicit selection directly against
the registry. Env callers receive the selected `CommandContext`; writes reload
under the registry transaction and require both canonical name and immutable
UUID before replacing that record's free-form `env` object.
See [config.md](config.md) for migration and storage details.

`env::schema::VARS` (`src/env/schema.rs`):

| Variable | Type | Default | Meaning |
| --- | --- | --- | --- |
| `markdown_to_pdf_path` | `String` | *(unset)* | Path to the `markdown-to-pdf` command on this machine. Auto-discovered and self-healed by the startup gate (`settings::markdown_pdf`). |
| `default_tui_view` | `String` | `tasks` | Machine-global startup target: `tasks`, `brain_dir`, or `brain_llm`. The pure startup resolver substitutes brain directory on the main-view side whenever `tasks.csv` contains no tasks, and `brain_llm` keeps focus on the resolved main view when `--no-manual-sessions` skips startup restore or Main fails to open. |
| `agenda_markdown_dir` | `String` | `/tmp` | Directory holding the day's agenda markdown, `<YYYY-MM-DD>.md`. Tilde-expanded. Read by `tasks::agenda::resolve_targets`. |
| `claude_cmd` | `String` | `claude --dangerously-skip-permissions` | Command used to launch the Claude brain-panel frontend on this machine. Resolved by `agent::configured_command`; blank falls back to the default, and a legacy portable config value is honored only when env is unset. |
| `codex_cmd` | `String` | `codex` | Command used to launch the Codex brain-panel frontend on this machine. Resolved by `agent::configured_command`; blank falls back to `codex`. |
| `agent_capabilities` | `Object` | *(unset)* | Selected-workspace machine material. `mcps[]` contains a logical `name`, exactly one `command` plus optional `args` or `url`, and optional `credentials` (`environment`, `headers`, `bearer_token`). `skills[]` contains a logical `name` and machine-local directory `path`. Credential descendants render as `(set)` in env listings. |

All declared env variables and recursively flattened nested values render
through the same `Resolved { name, value, description }` type `brain config`
uses (re-exported from `settings::schema::Resolved`). Nested paths use dot
notation, for example `sync.remote.key_id`; array elements use numeric path
segments.

`brain env` groups those rows into a `Breakdown` (`src/env/breakdown.rs`):
a registry path, the machine-global rows (every top-level `env.json` key except
`workspaces`, flattened the same way), one `WorkspaceEnv { name, is_default,
is_selected, rows }` per registered workspace, and a `VarDoc { name,
description }` legend. Per-workspace rows come from `vars::resolve_all_at(root,
env)` — **root-based, not selected-context-based** — so a block resolves each
value, each default, and each legacy `config.json` fallback against its own
workspace and can never borrow a peer's. `assemble` is pure over
`(raw_json, registry, selected_uuid)`; `collect` is the thin registry-reading
shell, and an unreadable registry yields an empty view instead of an error.
`src/env/render.rs` turns a `Breakdown` into text (pure given a `Theme`),
padding one shared name column across all sections.

The workspace root is not an env variable. It is a validated structural field
on `WorkspaceRecord`; free-form env writes reject `root` and other structural
names. Legacy flat `root` and the old pointer are consumed only while building
the first registry record.

The `sync` field is not in `VARS`, but its nested values are still listable and
addressable with dotted `brain env get` and `brain env set` paths. The sync
setup flow remains the preferred way to create or validate the complete block.

## Sync config (`sync/`, the `sync` block in `env.json`)

`sync::SyncConfig` (`src/sync/config.rs`) is a typed view of the `sync` object
nested under the selected workspace record's `env`. Both engines read it. The
protocol 2 engine builds its configuration from it in `src/sync/v2/config.rs`,
and the rclone daemon's remote comes from the same `b2_*` and `crypt_*` fields
(see [integrations.md](integrations.md)). An absent `sync` block parses to all
defaults, so sync reads as disabled and Brain behaves as if the key did not
exist.

**Machine-local state** (never synced) lives under `<workspace-cache>/sync-v2/`:

- `ledger.db`: the sync ledger. See [Sync ledger](#sync-ledger).
- `runner.lock`: the election lock that names the workspace's runner process.
- `rcd.log`: the log of the rclone daemon the runner starts.
- `staging/`: staged blobs and downloads in flight. It sits on the workspace's
  volume; `<root>/.brain-sync-staging` is used when the cache is on another
  device.
- `migration-report.json`, `legacy-manifest.json`, `legacy-copies.json`,
  `store-path` and `join-base/`: the records of the migration. Their meaning is
  in [sync-engine.md](sync-engine.md#migration).
- `workspace-seed.owed`: present while a root that has not met the store still
  owes its first-run seed.

Protocol 1 keeps its own runtime files under `<workspace-cache>/sync/`. They
are described in [Sync journal (legacy only)](#sync-journal-legacy-only) and
[Sync lock (legacy only)](#sync-lock-legacy-only).

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `enabled` | `bool` | `false` | Master on/off switch for Backblaze B2 sync. |
| `b2_bucket` | `String` | `""` | B2 bucket name. |
| `b2_path` | `String` | `""` | Optional path prefix within the bucket. |
| `b2_key_id` | `String` | `""` | B2 application key id. |
| `b2_app_key` | `String` | `""` | B2 application key (secret; stays machine-local in `env.json`, never synced). |
| `crypt_password` | `String` | `""` | Optional rclone-obscured crypt password. Empty disables the `rclone crypt` layer. |
| `crypt_password2` | `String` | `""` | Optional rclone-obscured crypt salt. Used only when `crypt_password` is non-empty. |
| `crypt_filename_encryption` | `String` | `""` | Optional rclone crypt filename mode override (empty uses rclone's default, `standard`). |
| `crypt_directory_name_encryption` | `bool` | `true` | Whether rclone crypt encrypts directory names. |
| `watch` | `bool` | `true` | Run the watcher while the runner serves the workspace. It uses native file events (FSEvents on macOS). Edits settle for `debounce_ms` before they are captured. `watch=false` turns the watcher off, and the remote is still checked on schedule. |
| `debounce_ms` | `u64` | `3000` | The quiet time in milliseconds after the last local change before it is captured and published. A burst that keeps going is captured at the latest after 30 s. `debounce()` maps it to a `Duration`. |
| `max_delete_percent` | `u8` | `50` | Delete guard. A pass that would delete more than 10 files or rows, and more than this percent of the live files and rows, holds its deletions back until `brain sync --confirm-deletes`. Under protocol 1 the same number bounds the bisync deletions. |
| `exclude` | `Vec<String>` | `[]` | Extra rclone exclude patterns, appended to the built-in excludes (e.g. `"**/test-data/**"`). |
| `max_size` | `String` | `""` | Skip files larger than this rclone size string (e.g. `"100M"`); empty means no cap. |
| `protocol` | `Option<u32>` | absent | The engine binding: `2` routes the workspace to the v2 engine (`sync::v2::Protocol::of` is `V2`); absent or any other number is the legacy engine. From 0.112.0 the startup migration sets `2` on every enabled and complete block that has no `protocol` key and never changes an existing one (`sync::v2::binding::bind_ready`); a downgrade removes it again (`unbind`). |
| `v2_path` | `Option<String>` | absent | The v2 store's prefix inside the remote root; absent or empty is `brain-sync-v2`. |

Two derived predicates:

- `SyncConfig::is_configured()` — `enabled && !b2_bucket.trim().is_empty()`.
  Sync only counts as "configured" once both the switch is on *and* a bucket is
  named.
- `SyncConfig::watch_effective()` — `is_configured() && watch`. The watcher is
  on by default whenever sync is configured; `watch: false` is the explicit
  opt-out.
- `SyncConfig::crypt_enabled()` — `!crypt_password.trim().is_empty()`. When
  true, `sync::remote::build_remote` returns the env-defined `BRAINCRYPT:`
  remote layered over the B2 remote instead of the raw `BRAIN:<bucket>/<path>`
  target.

Generated workspace skills (`.agents/skills`) and their `.claude/skills`,
`.codex/skills`, and `.opencode/skills` frontend trees are machine-local outputs,
excluded only at the workspace root. Their portable inputs remain
`.config/extensions` and `.config/plugins`. On protocol 1, the rclone baseline cache keeps the original listing backups under `sync/bisync/skill-output-backups/<id>/` when it removes generated-skill records. Protocol 2 keeps no listing baseline, so there is nothing to update.

The sync transport executable is not part of this data model. `brain sync`
checks for external `rclone` before invoking the configured remote.

`SyncConfig::load(command)` reads the `sync` key out of the selected workspace
record and deserializes it, falling back to `SyncConfig::default()`
on a missing key or a parse failure — a broken or absent `sync` block never
blocks startup. `sync::v2::sync_config_in(store, workspace)` does the same from
an explicit registry store.

**Under protocol 2** (`src/sync/v2/config.rs`) the block becomes the engine's
`EngineConfig`: `watch`, `debounce_ms` and `max_delete_percent` keep their
meaning; `max_size` is parsed as bytes in binary multiples (`k`, `m`, `g`, `t`,
`p`, each with an optional `b`, `i` or `ib`, and a fraction such as `1.5g`); the
exclude list is the legacy built-in list without `*(conflict *)*`,
`*.__brainconflict__*`, `tasks/tasks.csv` and `tasks/habits.csv` (the engine
makes no conflict copies, and adapters claim the two tables), plus each
generated skill directory as `/<dir>/**`, then `exclude`. The engine's
machine-local state is `<workspace-cache>/sync-v2/` (`ledger.db`, the
`runner.lock` election file, and `staging/` when that is on the workspace's
volume, otherwise `<root>/.brain-sync-staging`). The machine identity it binds
the ledger to is `IOPlatformUUID` on macOS, where a failed read is an error and
never falls back to the cached UUID, `/etc/machine-id` on Linux, or a UUID
created once at `~/.cache/brain/machine-id` elsewhere.

**Migration state** sits in the same directory. The Mac that raises the
legacy remote workspace manifest keeps it as it was just before that raise
at `legacy-manifest.json` (mode 0600), replaced at every raise (M7.6 B3),
and the runner writes `migration-report.json` while a
genesis runs: `mode`, `started_ms`, `finished_ms`, `files`, `bytes`,
`in_store`, `copied_by_hash`, `copied_by_time` and `uploaded` (each
`{files, bytes}`), `pending` (counts by kind), `legacy_listed`, and, once
the conflict-copy cleanup ran (M6.4), `legacy_copies`. That cleanup's own
record is `legacy-copies.json` (mode 0600): `removed`, a count, and `kept`,
each kept copy's root-relative path to `differs`, `no_original` or
`unreadable`; its presence means the cleanup ran for this ledger. The
ledger's schema step 11 adds `blobs.sha1` and the `legacy_objects` listing,
both dropped when genesis is done; its `meta` keeps the genesis phase, times
and tallies.

**Editor leases** (`brain_sync::lease`, `src/sync/v2/lease.rs`)
live in the ledger's `leases` table (schema step 10): one row per
workspace-relative `path` and `owner`, with its `created` time. `owner` is
`manual` (from `brain sync protect <path>` or the palette, removed by
`unprotect`) or `pid:<pid>:<start>`, the owning process and its start time as
`ps -o lstart=` prints it (from an editor tab's `sync protect --owner-pid $$`).
A process lease is live while the process with that ID still has that start
time; the engine removes it once it is not. While a path has a live lease the
engine installs nothing over it and records a `protected` pending row; the
row clears when the lease ends and the held change is resolved.
`Status::leases` lists every lease for `brain sync status`, even before an
engine has opened the ledger.

## Sync ledger

The ledger is the engine's local database for one workspace on one machine:
`<workspace-cache>/sync-v2/ledger.db`. It is SQLite, opened in WAL mode with a
5 s busy timeout. It is never synced. Brain reads it only through the engine's client functions, which write requests into it and read its status.

| What it holds | Tables |
| --- | --- |
| Known revisions and their mutations, with the candidates each target still has | `revisions`, `mutations`, `candidates`, `observed` |
| What the disk shows, and which revisions it was written from | `disk`, `shown`, `dirty` |
| Local revisions waiting to publish, and this stream's segments | `outbox`, `own_segments`, `cursors`, `blobs` |
| Paths that are not syncing, and why, and the writes in flight | `pending`, `applies`, `documents` |
| Editor protection | `leases` |
| Requests from Brain, the attempts that served them, the runner's status and transfers | `requests`, `attempts`, `status`, `transfers`, `frontends` |

A ledger whose schema is newer than the engine's is refused. Each change is one short transaction, and no transaction
spans a network call or a read of a workspace file. The full schema, its
versions, and the rules for a copied state directory are in
[sync-engine.md](sync-engine.md#ledger). The runner's requests, attempts and
status are in [sync-engine.md](sync-engine.md#runner) and
[sync-engine.md](sync-engine.md#status-model).

## Sync store layout

The store is the remote prefix `<b2_path>/<v2_path>`. Its keys are relative to
that prefix, and only the runner that owns a stream writes its head.

| Key | Holds | Written |
| --- | --- | --- |
| `format.json` | Protocol, workspace UUID, required features, creating replica | Once, never overwritten |
| `objects/<first two hex>/<64 hex>` | File content, named by its SHA-256 | Immutably |
| `logs/<stream>/<first>-<last>.<hex>.jsonl` | A segment: one revision per line | Immutably |
| `heads/<stream>.json` | The stream's last sequence and its 64 newest segments | Overwritten by the stream's owner |
| `legacy-manifest.json` | The legacy workspace manifest as it was just before the most recent raise, for a downgrade | By the Mac that raises the manifest, at every raise |

```json
{"protocol":2,"workspace":"<uuid>","required":[],"created_by":"<replica uuid>","created_at":1763500000000}
```

A revision holds at most 1,000 mutations, and a segment at most 5,000. Publish
order is blobs, then the segments, then one head, so a crash leaves nothing
visible that is incomplete. The full layout is in
[sync-engine.md](sync-engine.md#remote-layout).

## Remote workspace identity (`sync/identity/`)

Every remote data path is owned by one portable workspace manifest at
`.config/workspace.json`. The remote file uses the same strict schema and UUID
as the selected root's local manifest. The pure observation distinguishes an
empty target, a nonempty manifestless target, a compatible manifest with its
UUID, an invalid or incompatible manifest, and a manifest that is listed but
cannot be read. The identity decision then
allows a match, permits setup initialization for an empty target, and refuses
mismatched UUIDs or untrusted manifests. Ownership claims used during empty
initialization live at `.config/workspace-claims/<workspace-uuid>.json`. They
contain the claimant's exact manifest bytes and are append-only setup metadata;
claim paths alone do not make the target nonempty for setup retry.

Ordinary sync, push, pull, repair, and `brain check` accept only the matching outcome on protocol 1. On protocol 2 the store's `format.json` names the workspace UUID, and the engine refuses a store that names another one. Setup first publishes and reads back its UUID-named claim. A newly
published claim ends that attempt without canonical publication. A retry
strictly enumerates and validates all claim names and the elected claim
contents, and elects the lexically lowest UUID. It then re-probes the canonical manifest;
only the winner may publish the selected root's exact existing manifest bytes
to an empty remote, using immutable-copy defense, and must read them back and
revalidate before saving the
candidate sync block or writing check markers, CSVs, counters, or legacy bisync data.
The local manifest is immutable validation input in this flow and is excluded
from ordinary rclone transfer. A remote that already contains data but lacks a
manifest is never adopted implicitly. Setup displays the local canonical name
and UUID, target, and observed remote status, then requires either an explicit
interactive confirmation or `--adopt-workspace-id <UUID>` matching the exact
selected UUID. The setup stages hold the UUID-scoped sync lock from identity
through task-schema preparation and initial baseline, then persist credentials
only for a clean outcome. No portable remote workspace name exists. Ordinary sync and
internal server paths cannot supply adoption authority or prompt. Registry
records, machine-local env credentials, and UUID-derived runtime state remain
outside the portable remote.

## Sync journal (legacy only)

**Legacy only.** Code `src/sync/journal.rs`; file `<workspace-cache>/sync/journal.db`. Protocol 1 records each run here. Protocol 2 records its attempts in the ledger instead (see [Runner](sync-engine.md#runner)), and it never reads this file.

Every `brain sync` run (including `setup`'s initial baseline) is recorded into
a SQLite journal, machine-local and **never synced** (it lives under the
selected UUID cache, not inside the brain root). WAL mode, like the
state DB. One table:

```sql
sync_runs(
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  started_at    TEXT NOT NULL,     -- RFC3339 UTC timestamp
  finished_at   TEXT NOT NULL,     -- RFC3339 UTC timestamp
  direction     TEXT NOT NULL,     -- "both" | "push" | "pull" | "resync"
  outcome       TEXT NOT NULL,     -- "clean" | "needs_attention" | "aborted"
  transferred   INTEGER NOT NULL,  -- files transferred (rclone's file-count line)
  deleted       INTEGER NOT NULL,  -- files deleted
  conflicts     INTEGER NOT NULL,  -- conflict copies renamed to their friendly name this run
  errors        INTEGER NOT NULL,  -- rclone-reported transfer errors
  note          TEXT NOT NULL      -- human-readable detail; empty when outcome is "clean"
)
```

`Journal::record` inserts a row per run; `Journal::recent(n)` returns the last
`n`, newest (`id DESC`) first — `brain sync status` reads just the most recent
one (`command::format_last_run`) alongside the configured trigger flags
(`command::format_triggers`) and the open-conflict count.

`Journal::latest_downstream_completion()` returns the newest non-aborted
`both`, `pull`, or `resync` completion. Push-only rows do not refresh this
timestamp. The receiver compares it with the current UTC time and starts a
pull before dispatch only when it is missing or more than two hours old.

**Outcome classification** (`src/sync/verify.rs`,
`classify(run, conflicts, leftover_markers)`): `Clean` only when rclone exited
successfully, reported zero errors, created **no** conflict copies, and left no
un-renamed conflict markers; a nonzero error count, a `conflicts > 0` count
(copies created and renamed this run), or a leftover marker is
`NeedsAttention`; an rclone abort (the `--max-delete` guard, or rclone's own
"prior listings missing" guard — see [integrations.md](integrations.md)) is
`Aborted`. Surfacing `conflicts > 0` is what keeps a real conflict from being
reported as clean once its markers have been renamed away (leftover 0). Both
carry a human-readable `note` that becomes the journal row's `note` and the
message `brain sync` prints. `note` can also carry (prefixed onto whatever
outcome message would otherwise apply) **"auto-resumed after interrupted
baseline"** — `command::sync_once` sets this when a run aborted with
`AbortKind::PriorListingMissing` and it automatically retried once as a
resync (see [integrations.md](integrations.md) and
[decisions.md](decisions.md) for why this one abort kind is safe to
auto-retry while others are not).

## Sync lock (legacy only)

**Legacy only.** Code `src/sync/lock.rs`; file `<workspace-cache>/sync/sync.lock`. Protocol 2 takes no workspace sync lock. Its runner election lock is `<workspace-cache>/sync-v2/runner.lock`, which only elects the runner.

The advisory lock is one file per workspace UUID (beside that workspace's sync
journal, machine-local and never synced). Different workspaces may sync
concurrently; the same workspace still serializes every trigger. Its "record"
is intentionally minimal: **the file's contents are
the bare owning PID** (the decimal `std::process::id()`, no JSON, no timestamp).
The timestamp is the file's mtime: `Guard` refreshes it from a heartbeat thread
while the sync is running. It is created atomically with `create_new` (O_EXCL),
so a second acquirer can't race in; `try_acquire` returns `Some(Guard)` on
success (the `Guard` stops the heartbeat and removes the file on drop, but only
if it still holds our PID) or `None` when a live, fresh sync already holds it. A
stale lock (owner PID no longer alive per `kill -0`, heartbeat mtime older than
the stale cap, or an unreadable/garbage file) is reaped and re-taken. See
[integrations.md](integrations.md) for how every sync trigger coalesces through
it.

## Check-access marker (legacy only)

**Legacy only.** Protocol 2 writes no marker and needs none.

rclone's `--check-access` guard requires a marker file named `RCLONE_TEST` at
both sync roots. brain owns that marker lifecycle through
`src/sync/check_access.rs`: `brain sync setup` and `brain sync repair` write a
generic `<brain-root>/RCLONE_TEST` file and copy it to the remote root before
the resync baseline is established. The marker contains no secrets and is
ordinary synced metadata. Normal sync runs do not recreate it proactively; if it
is missing on either side, rclone aborts and brain automatically announces and
runs the narrow `brain sync repair` flow. An explicit repair remains available
when the automatic recovery cannot complete.

## Conflict-copy naming (legacy only)

**Legacy only.** Code `src/sync/conflicts.rs`. Protocol 1 writes a `(conflict <host> <date>).ext` copy for each losing side. Protocol 2 writes no copy. Its losers stay in the ledger and are restorable (see [Conflicts JSON](#conflicts-json)). The name parser is still used to tidy the copies the legacy engine left behind during migration.

`rclone bisync` is configured (`args::bisync_args`) to keep, not drop, the
losing side of a same-file conflict, marking it with a `__brainconflict__`
suffix on the filename. rclone's real format is
`<original>.<MARKER><N>` — a literal dot, the suffix, and a trailing integer
`N` ≥ 1 (e.g. `one.md` → `one.md.__brainconflict__1`, `README` →
`README.__brainconflict__1`); the marker lands on **both** sides. Right after
the rclone run, `conflicts::rename_markers` walks the brain root and renames
every such marker file (matched by `conflicts::is_marker`, which strips the
`.<MARKER><digits>` tail) to a friendly name:

```
name (conflict <host> <date>).ext
```

— e.g. `note.md` → `note (conflict mac 2026-07-25).md`; an extensionless
`README` → `README (conflict mac 2026-07-25)`. `<host>` is this machine's
short (unqualified) hostname (`command::hostname`) and `<date>` is the sync
run's date (`YYYY-MM-DD`). The patterns `*(conflict *)*` (friendly copies) and
`*.__brainconflict__*` (raw markers) are both default rclone excludes, so
neither is synced back out on a later run (the marker exclude does not stop
rclone from creating the initial copy). `conflicts::list_conflicts` finds
existing friendly-named copies under the root (paths relative to the root) for
`brain sync conflicts` and the `brain sync status` open-conflict count;
`leftover_markers` counts any `__brainconflict__` files the rename pass failed
to rewrite, which `verify::classify` surfaces as `NeedsAttention`.

One consequence drives the resolve lane: the marker lands on both sides, but
`rename_markers` only walks the **local** root, so the remote keeps the raw
`<original>.<MARKER><N>` name — and because both patterns are excludes, no later
sync can delete it or pull it down. `conflicts::marker_original` is the
marker-side inverse of `parse_conflict_name` (recovering the original from a raw
marker), and `conflicts::remote_losers_for_original(original, paths)` returns
that original's losers among `paths` under *either* naming form — sorted, and
never the original itself. That is the matcher the remote half of `brain sync
resolve` runs against a remote listing.

## Conflicts JSON


`brain sync conflicts --json` under protocol 2 (`src/sync/v2/command/conflicts/`) prints a versioned document, described below. Protocol 1 prints a bare array of groups; see [Legacy shape (protocol 1)](#legacy-shape-protocol-1).


A v2 workspace has no conflict copies. A conflict is a target (a file, a task
row or field, or a metadata key) whose candidates hold two or more values;
the engine's `Conflict { target, winner, losers, field_candidates }` lists it (contract 5.3),
and `brain_sync::client::conflicts(state_dir)` reads the list from the ledger
read-only, with the reading Mac's replica so the listing can say "this Mac".
`brain sync conflicts --json` prints:

```json
{"version":2,"conflicts":[{"path":"notes/a.md","target":{"file":"notes/a.md"},
  "winner":{"revision":"<64 hex>","replica":"<uuid>","at":1763500000000,"deleted":false},
  "losers":[{"revision":"<64 hex>","replica":"<uuid>","at":1763499990000,"deleted":false}]}]}
```

`path` is the file, or the document holding the cell. `target` is the wire
target (`file`, `row`, `field` or `meta`, contract 5.1). Losers come newest
first. `at` is the version's edit time in milliseconds. A cell's versions
also carry `"text"`, its value; a row's versions are a kept row (`deleted:
false`) or a deletion. The legacy output is a bare array, so the
`/brain-sync resolve-conflicts` skill branches on `version`. Restoring a
loser and dismissing are `Restore` and `Dismiss` requests whose `args` carry
the `target` (and for a restore the `revision`), served by the runner. They
also carry `winner`, the revision that was current when the choice was made;
the runner refuses the request, recording nothing, when the conflict closed or
its winner is another revision. `winner` is optional on the wire, so a request
without it acts on whatever is current. They also carry `losers`, every
loser's revision as listed when the choice was made (M7.6); the runner
refuses the request when the conflict's losers are another set, so a version
that arrived after the review is never closed unseen. `losers` is optional on
the wire too: a runner that predates it ignores it, and a request without it
is checked against `winner` only. A row's choice also carries
`field_candidates`, the revisions of every candidate of the row's fields as
listed (M7.6 review), refused and ignored the same way. The JSON listing does
not print them; Brain takes them from the listing the choice is made from.

Machine-local build outputs are not workspace data. The file lane excludes
dependency trees and Python bytecode (`node_modules/**`, `__pycache__/**`, and
`*.pyc`), and the change watcher applies the same classification.

### Legacy shape (protocol 1)

**Legacy only.** The protocol 1 grouping of `conflict` copies, from `src/sync/conflicts.rs` and `src/sync/command/mod.rs`.


`parse_conflict_name` is the strict inverse of the friendly-name builder
above: given a path, it recovers a `ParsedConflict { original, host, date }`,
or `None` if the file name isn't exactly the `name (conflict <host>
<date>).ext` grammar (rejects raw markers, malformed dates, empty hosts, and
merely-similar titles). `group_conflicts(files: &[ConflictFile]) ->
Vec<ConflictGroup>` folds the flat `list_conflicts` output into one group per
canonical original:

```rust
struct ConflictGroup { original: PathBuf, copies: Vec<ParsedCopy> }
struct ParsedCopy { path: PathBuf, host: String, date: String }
```

Copies that don't parse are dropped; both the group list and each group's
copies are sorted for deterministic output. `copies_for_original(original,
files)` returns just one original's copy paths (never the original itself) —
the lookup `brain sync resolve` uses to know what to delete.

The plain `brain sync conflicts` line-list is derived from those same
`ConflictGroup` values, not directly from the looser filesystem scan, so it
matches `--json` on what counts as an open conflict copy.

`command::conflicts_json` (`src/sync/command/mod.rs`) renders `&[ConflictGroup]`
into the JSON `brain sync conflicts --json` prints — a `serde_json::Value`
array, one object per group:

```json
[
  {
    "original": "notes/idea.md",
    "original_exists": true,
    "copies": [
      {
        "path": "notes/idea (conflict mac 2026-07-25).md",
        "host": "mac",
        "date": "2026-07-25",
        "modified": "2026-07-25T10:04:11Z",
        "bytes": 1841
      }
    ]
  }
]
```

All paths are relative to the brain root. `original_exists` and each copy's
`modified`/`bytes` are read off the filesystem by injected closures (kept out
of the pure builder for testability); a copy whose metadata can't be read
serializes `modified`/`bytes` as JSON `null` rather than omitting the fields.
No groups at all serializes as `[]`. This is the shape the `/brain-sync
resolve-conflicts` skill parses; see [integrations.md](integrations.md) for
the resolve side of the contract.

## CSV semantic merge (legacy only)

**Legacy only.** Code `src/sync/csv_merge/` and `src/sync/csv_sync/`. Protocol 1 merges the two task CSVs three ways. Protocol 2 does not use that merge. Its table adapters parse the same CSVs with the same table shape and domain rules, and merge each field by its own register (see [sync-engine.md](sync-engine.md#documents-and-adapters)). The parser and the domain rules live in `csv_merge/` and are shared; the three-way `merge.rs` is not.

`tasks/tasks.csv` and `tasks/habits.csv` are excluded from the bisync file
lane (`args::bisync_args`'s default excludes) and reconciled instead by a
pure, id-keyed 3-way merge, so the two files never produce a `(conflict …)`
copy the way a bisync'd file would (see [integrations.md](integrations.md)
for the transport, [decisions.md](decisions.md) for why).

Their two id counters, `tasks/.tasks_next_id` and `tasks/.habits_next_id`, are
likewise excluded from bisync and reconciled out-of-band. The counter takes
`max(local, remote, emitted_max + 1)`, so display-ID reconciliation cannot
leave a counter able to issue an ID that sync just emitted.

`Table` (`csv_merge/table.rs`) is the parsed shape, keyed by the active merge
column found by name:

```rust
struct Table {
    header: Vec<String>,                  // preserved output order
    rows: BTreeMap<String, Vec<String>>,  // task_uuid, or legacy task_id -> cells
    schema_status: SchemaStatus,          // selected from tasks/SCHEMA.json
}
```

**Portable identity is adopted, not minted, when a machine joins.** A root with
no `.config/workspace.json` and a configured remote takes the remote's manifest
(`src/sync/identity/adopt.rs`): Brain reads it, refuses it unless its
`workspace_id` matches the registry record, and writes it locally, so
`receiver_ingress_id` stays identical across machines. Minting from the registry
UUID is the fallback only when the remote carries no manifest either. This runs
*before* the first sync, because the sync's identity gate reads the manifest. It matters because a locally minted manifest would fork portable identity with nothing able to reconcile it.

Whether a remote is *legacy* is decided by what its task CSVs contain, not by
whether CSV files exist: `classify_remote_csvs`
(`src/sync/csv_merge/remote_csvs.rs`) returns `Absent`, `Current`, or `Legacy`,
and empty content proves nothing. A remote missing only its schema document has
it published during the sync, so no separate command is needed.

`tasks/SCHEMA.json` is required input for every schema decision, so Brain
carries the canonical current document (`src/tasks/schema/task_schema.json`,
embedded with `include_str!`) and seeds it into any workspace that has none.
Seeding is write-only-when-absent, exactly like the portable manifest: a
document that arrived over sync is authoritative and never replaced. It runs
both when an empty workspace is initialized and, for a workspace created before
Brain shipped the document, on the ordinary root-initialization path, so an
existing workspace repairs itself. `src/tasks/schema/seed.rs` owns it, and
`RequirementScope::TaskSchema` reports a workspace that still lacks it as
`incomplete`.

`merge(base, ours, theirs) -> (Table, Report)` uses `task_uuid` only when
`tasks/SCHEMA.json` activates the current task schema, and otherwise preserves
the inactive-migration compatibility path keyed by legacy `task_id`. Merely
adding a `task_uuid` column does not activate migration: normal writers may
populate it for new rows while existing rows remain blank. Rows are aligned by
column name before these rules run:

- **Present on one side only, absent from `base`** — added; kept as-is.
- **Added on both sides under the same id** — field-merged against an empty
  base (below), so identical adds collapse and differing adds still
  reconcile.
- **In `base`, missing from one side, unchanged on the other** — deleted.
- **In `base`, missing from one side, but edited on the other** — the edit
  wins over the delete (a soft conflict, journalled: "deleted on one side but
  edited on the other; kept the edit").
- **Present everywhere, unchanged from `base` on one or both sides** —
  whichever side actually changed it wins; unchanged-on-both keeps the
  `base` row untouched.
- **Changed on both sides relative to `base`** — a cell-by-cell field merge
  (`field_merge`):
  1. **Completion wins first, at the row level.** If exactly one side set
     `status=done`, that side's `status` and `completed_date` cells win
     outright before any other column is even considered.
  2. **Every other column merges independently.** A column unchanged from
     `base` on one side takes the other side's value (so disjoint field
     edits from both sides survive together); a column changed to the
     *same* value on both sides takes that value; a column changed to
     *different* values on both sides is a genuine same-field conflict,
     resolved by `resolve_conflict`.

`resolve_conflict` is last-writer-wins keyed off the row's own
`last_touched` column. Both `tasks.csv` and `habits.csv` carry it, and every
row mutator stamps the changed row before writing; the side with the greater
`last_touched` wins, with ties broken by the greater cell value so the
outcome never depends on which side is "ours" vs. "theirs" (needed for
convergence, below). A legacy or malformed table without the column still
falls back to a deterministic lexicographic tiebreak (the greater cell value
wins), noted as a soft conflict in the `Report`.

The output header is the deterministic union of names from local, remote, and
base. Under schema version 2, every known task field uses one canonical order
and forward-compatible fields follow in lexical order. Schema version 2 requires `task_uuid`, `task_id`, `assigned_to`, and
`system_key`; `last_touched` remains the preferred conflict timestamp but is
not an identity requirement. A nonempty legacy table must contain `task_id`.
Unknown columns survive only when `SCHEMA.json` declares
`forward_compatible_columns: true`. The manifest and all six base/local/remote
task and habit tables are preflighted together. The remote schema marker is
fetched and parsed before either remote CSV; absence is exactly legacy, while
malformed, incompatible, newer, or local/remote status mismatch is a refusal.
Any rejection occurs before
either CSV, baseline, metadata file, remote object, or counter changes.

**Habit occurrence dedup (`dedupe.rs`).** The id-keyed rules above see
identity only through `task_uuid`, which is correct for edits to an existing
row but not for a recurring habit's next occurrence: completing (or reviving,
or skipping) a habit spawns a brand-new row with a fresh `task_uuid`
(`tasks::complete::complete_ops::spawn_next_occurrence`,
`tasks::triage_habits::reconcile::reconcile_enabled`). If that same
occurrence is spawned independently on both machines before they sync, each
spawn mints its own UUID (and, since each machine's `.habits_next_id` counter
is independent until synced, almost always its own display ID too); neither
side's table contains a duplicate on its own, so the id-keyed union has no
way to see the two rows as the same occurrence — both merge in as unrelated
"added" rows. `dedupe_habit_occurrences` runs immediately after the row union
and immediately before display-ID reconciliation, and closes that gap: it
groups the merged rows by `(task_name, due_date)`, and for any group with
more than one row, folds them into a single survivor through the same
`field_merge` rules used for a same-`task_uuid` conflict — completion wins
first, at the row level, then every other column merges independently — so a
`done` occurrence always beats a duplicate that isn't, and remaining ties
break on `last_touched` exactly as any other field conflict does. The
surviving `task_uuid` is the lexicographically smallest in the group, a pure
function of the group's content so it never depends on which side is `ours`
vs. `theirs` (required for convergence). It only runs against schema-v2,
`task_uuid`-keyed tables that have a `recur_interval` column — i.e. exactly
`habits.csv`'s shape — so it never touches `tasks.csv`, which has no
recurrence columns and cannot exhibit this race. Each collapse is journalled
as a soft conflict and counted in the `Report`'s `deleted` total.

After row merge and habit dedup, `reconcile.rs` groups equal display IDs. The
lexicographically smallest UUID retains each contested label; loser UUIDs are
ordered deterministically and assigned numbers after the maximum display
number across all three inputs. `relationships.rs` first resolves each side's
pipe/comma-separated `blocked_by` labels through that side's pre-reconciliation
display-to-UUID map, then emits the final labels. `see_also` is free text: task
IDs may be space-separated or surrounded by punctuation because writers append
URLs with a space. Its column-specific rewrite changes only bounded `T###` or
`H###` references outside `http(s)` URLs, preserving whitespace, punctuation,
separators, URLs, and text such as `T100` when only `T10` changed. It falls back
to the original display label when a referenced row is deleted, so temporary
UUID markers never reach disk. The same final table derives each project's
`.METADATA.json:tasks[]`; every metadata file is parsed and staged before any
local rewrite. Remote publication sends every authoritative metadata file,
including locally unchanged files, so retry heals a prior partial upload.

`serialize` writes rows in current merge-key order (the `BTreeMap`'s natural
ordering), so two machines merging the same three inputs — even with
`ours`/`theirs` swapped — produce **byte-identical** output (convergence),
and merging an already-merged table with itself is a no-op (idempotency);
both properties are asserted directly in `csv_merge`'s test suite
(`convergence_swapping_ours_and_theirs_is_byte_identical`,
`idempotency_merging_a_merged_table_with_itself_is_a_no_op`).

**Baseline.** `csv_sync::baseline_path(paths, name)` resolves to
`<workspace-cache>/sync/baselines/{tasks.csv,habits.csv}` — a machine-local
cache of the last-synced (post-merge) content for that file, never synced
itself, alongside the selected workspace's sync journal. `sync_one`
reads it as `base` (empty if absent, so the very first CSV sync on a machine
merges as a safe union of local + remote); after merging, it writes the
result to the local file and the remote (via `rclone copyto`), then
overwrites the baseline with that same merged text so the next sync's `base`
reflects exactly what was agreed this round. The whole-operation result also
carries task and habit display-ID floors directly from those reconciled tables;
counter reconciliation does not fetch either remote CSV again. Push-only sync
still advances the local counters to those floors before the next allocation.
The gated two-workspace local transport test runs baseline publication for two
UUIDs concurrently and asserts both path and byte ownership remain separate.
Its mismatch case leaves the selected workspace's workdir absent, which pins the remote-manifest gate ahead of both legacy bisync state and portable mutation.

**Journal note.** `command::format_csv_note` folds the `Report` from both
CSVs into one segment appended to the sync journal's `note` column (see
"Sync journal" above), e.g. `csv: +3 ~2 -1 (1 soft)` (added/merged/deleted
counts, plus a soft-conflict count when nonzero); empty when nothing
changed, so a clean run's note isn't cluttered by a no-op CSV pass.

**Read-only pending diff.** `brain check` does not run the full 3-way merge
or update any CSV state. Instead `check::CsvSideDiff` compares one side
against the cached baseline by `task_uuid` when the current task schema is
active (legacy `task_id` otherwise), aligns cells by column name, and counts
whole-row additions,
changes, and deletions. `check::CsvPending` holds one push diff
(`baseline` vs. local CSV) and, when the remote fetch succeeds, one pull diff
(`baseline` vs. remote CSV). This is a preview of pending row movement, not a
merge-result adjudication: same-field last-writer-wins is still applied only
by `brain sync`. If the baseline text is missing, `check` treats identical
local/remote CSVs as clean instead of double-counting both sides; when both
sides are non-empty and differ, it uses the remote CSV as a provisional
snapshot for local deltas so a local-only task addition does not appear as a
spurious pull. Schema metadata and all three CSV generations use a fallible
read boundary. Invalid schema, malformed records, or duplicate active keys
stop the preview with a labeled warning, without mutating CSVs, baselines,
metadata, counters, or remotes and without reporting a false clean state.

## Binary stdout (the output "schema")

The intentional stdout families are `config/env/version`, `workspace list`,
receiver details and addresses, `server status`, `server release`, explicit
plain-task output, and help. `--verbose` mirrors logs to stdout for
non-TUI commands. Clap errors and diagnostics go to stderr. The TUI renders to
`/dev/tty`. `brain logs path`, `brain logs list`, and `brain logs search`
also print intentional stdout output (clean paths, tables, or JSON only).
There is no plan protocol; the TUI performs its
file-open, Finder, PDF, trash, and `claude`-launch effects by spawning
processes itself. See [integrations.md](integrations.md).

## Share result

`brain share --json` returns `{"path":"<absolute shared file>","url":"<signed HTTPS download URL>","expires_at":"<RFC3339 UTC timestamp>"}`.
For directories, `path` identifies the generated ZIP inside that directory.
The expiry is read from the signed URL. Results are runtime data, never stored
in workspace metadata or logs. A share adds no persistent configuration schema.


### Removal operation and receipt storage

`WorkspacePaths::task_removals_dir()` selects the UUID-scoped cache directory.
An operation is stored as `<operation-uuid>.json`, with schema version 1,
workspace UUID, actor ID, original date and fingerprint, serialized canonical
inputs, complete plan before/after edits, phase, per-action external progress,
and an optional receipt. Phases are `prepared`, `external_pending`,
`external_complete`, `local_committed`, `complete`, `needs_reconfirmation`,
and `abandoned`. UUID syntax is validated before constructing operation paths;
records are atomically replaced with mode 0600 under operation ownership.

`<operation-uuid>.commit.json` is separate immutable local-commit evidence.
It contains a workspace-scoped version-1 commit record and receipt. Receipt
fields are operation ID, committed flag, removed typed identities, `updated`
(sorted, deduplicated workspace-relative canonical file paths), external
outcomes, and warnings. The shared removal journal carries this record and
cannot be deleted after commit until the receipt is durable. Recovery validates
workspace scope and edited-path agreement, publishes only the immutable file,
and never acquires operation ownership or changes mutable progress. Receipt
presence overrides stale progress. Completed progress may retain additional
derived-output warnings, but cannot override immutable local commit facts.
Removal refresh uses `RemovalAgendaChange { removed_id, successor_id }`, built
from saved plan targets and explicit successors, rather than a deleted row.
`RemovalOutcome` distinguishes `NoAgenda`, `Unchanged`, `Updated { pdf }`, and
`Warning { stage }`. Warning receipts use code `agenda_refresh_failed` with a
safe `details.stage`: `agenda_read`, `snapshot_read`, `transform`, `agenda_write`,
or `pdf_render`. The transformation boundary currently has no failing branch;
it retains the fallible sync interface. These downstream warnings belong only
to Complete operation progress. `Receipt.updated` continues to contain canonical
workspace-relative paths, and the immutable commit record is never rewritten.

Uncommitted resume rechecks the original plan against the current local date
and selected actor. A changed fingerprint requires reconfirmation. Committed
operations cannot be abandoned. Status does not recover journals or query the
provider. External progress contains the consented `action_id`, adapter name,
issue, and typed `state`: `pending`, `unknown`, or `succeeded`. These identities
must match the plan in stable order. Pending means never invoked or confirmed
unfinished by status. Unknown intent is durable before cancel invocation;
acknowledgement makes success durable before proceeding to the next action.
Provider messages and credential values or presence are never persisted.

All remaining preflights must be ready before cancellation begins. Partial
failure retains every local row and returns `external_pending` with the operation
ID. Resume queries unknown actions first and never repeats a confirmed success.
It can reconcile old unknown history despite changed local rows, provided the
current integration exactly matches the saved semantics. Before another cancel
or local commit, the complete original consent must match the current snapshot;
otherwise progress becomes `needs_reconfirmation`. No new effects are substituted.
Only the original actor may resume or abandon. Abandon rejects an active owner
with `operation_active`, rejects unknown outcomes with `external_pending`, and
otherwise preserves local rows and recorded external history as `abandoned`.

Removal plans optionally carry a serde-default, omitted `maintenance` intent:
`backlog_purge { cutoff }` or `backlog_dedupe { replacements }`. A replacement
stores duplicate and survivor identities; the canonical fingerprint projects
them to CSV kind, immutable UUID, and display ID, excluding presentation labels.
Purge notes before-images are scoped to resolved selected projects and preserve
missing versus empty files. Both maintenance policies are task-only Rewire/Keep;
dedupe intent selects substitution semantics. `successors` remains exclusively
chunk agenda handoff output. Absent maintenance and notes fields preserve schema-1
ordinary plan JSON and canonical bytes, including reading old operation records.


During a supported installer downgrade, ownership manifests remain authoritative.
The down callback clears `skills_install_receipt` and `skills_synced_version` DB
keys for validated available roots after local recovery; it does not remove
managed-file hashes or immutable removal commit receipts. Target publication
writes a new ordinary receipt with the actual target version, manifest SHA-256
and compatibility revision 0 for audited 0.101.0 (2 for the current coordinator
version). Missing roots have no new receipt or cache created. No persistent
installer ticket or target-digest manifest field is added.


### Optimistic TUI task jobs

Each running TUI assigns monotonic job IDs to owned FIFO requests. Completion
requests bind workspace, actor, CSV kind, immutable task UUID, display label and
confirmation date. Deletion requests bind the reviewed plan, fingerprint and a
preallocated operation UUID. Native previews also carry a transient
`pending_consent` digest (skipped by serde) of affected before/after rows,
non-CSV edits, targets, relationship labels and execution/integration context.
After ownership becomes available, the worker compares that consent against a
fresh plan, preserving unrelated edits. A matching fresh plan supplies the
complete fingerprint and file images for strict execution validation. Saved
operations and CLI plans retain their original strict fingerprint contract.
Per-job effects project completion dates/status or hide removed targets over
separate authoritative task/habit rows. Failed jobs drop only their own effect.
Committed effects remain until evidence is known to follow the commit. If worker
evidence cannot be read, the effect is explicitly uncertain until the next
successful authoritative refresh, with a persistent diagnostic. The accepted-job
count is distinct from modal generations, read-only previews, and retained
recovery records. None of this process-local intent state adds a disk schema or
promises crash replay.

An authoritative-refresh revision fences worker snapshots captured before a
newer independent row replacement. Each queued job carries that revision and
whether its removal ID was newly preallocated. Rejected snapshots trigger one
coalesced asynchronous fresh snapshot; accepted-job settlement remains independent
of snapshot adoption. These revisions and refresh requests are process-local.

Effect state includes a FIFO snapshot coverage watermark. Accepted snapshot job
IDs prove which prior jobs their rows follow, independently of the refresh
revision fence. Covered settled effects retire even when newer canonical rows
reopen or restore their target. An independent refresh retires effects already
settled before that refresh, while pending effects remain. Snapshot failure or
rejection never advances coverage.


## SMS queue and start receipts

New non-control SMS admission atomically stores a `meta` entry keyed by
`receiver-start:<job-id>` whose value is the exact job token. Selection joins
this receipt to a same-workspace SMS job with `accepted_at_unix_ms` present.
Consuming it is an exact job/token CAS before provider publication. Duplicate
admission does not recreate receipts, and pending receipts survive restart.
No historical jobs are backfilled and no schema change is required.

A verified final completion also proves receipt when the submit hook was missed;
its pending start notice is attempted before the final answer.


### Managed workspace package evidence

The managed-install manifest supports schemas 1 and 2. Its `files` map always
contains only generated `.agents/skills/<name>/...` files. Schema 2 adds a
separate package record: instruction region receipt and original document
before-image (including absence), the original receipt when adopting a synced
managed region, removed legacy spans, config-field history,
and source-projection history with canonical source bytes and per-block origins.
A skill-only refresh retains that record.

The instruction receipt records schema, generated revision, owned body digest,
and source snapshot digest. Revision 3 owns a whole generated file: text outside the frame invalidates
currentness, and reconciliation replaces the document from core and extension
sources. Revisions 1/2 retain their historical frame-only verification for recovery.
The whole observed before-image still fences publication against concurrent edits;
a caller-supplied hash alone does not establish ownership.

Package journals add typed regular-file entries for `AGENTS.md`, the
`allowed_skills` field in `.config/config.json`, and the two audited legacy
extension destinations. Each entry binds complete before/after bytes to the
transaction fingerprints. Config patches compare field values while preserving
other object members. Source patches retain their destination before-image and
canonical input evidence, and must reproduce the audited pure projection.
Journal and manifest reads and writes share the 16 MiB state limit.

Legacy package output is a genuine schema-1 skill manifest, omitting newer
fields. Immutable package archives retain the metadata and typed changes that
older readers cannot carry. Their filename digest and recorded workspace UUID,
canonical root, transaction identity and target manifests authenticate the
retained evidence. Archive applicability must be checked against current
instruction/config/source post-images; the archive alone does not claim a
completed downgrade.


Explicit instruction restoration optionally carries a `TargetInstructionContract`
(binary version and audited core bytes). The transaction requires that version to
match the next manifest. Its post-image is a deterministic replacement of the
verified owned frame, or an append/create after valid absence. This desired core
is not ownership evidence, and unknown matching user text is never deduplicated.


### Capability split field provenance

The pure compatibility name projection produces an optional `JsonFieldPatch`
for `.config/config.json` and `allowed_skills` only. Explicit legacy names retain
their configured spelling and order, then receive deduplicated successors in
legacy-list order. Empty, custom-only, canonical-only, and already-expanded lists
need no patch; an absent field uses new defaults without materialization. The
refresh coordinator must establish pre-split eligibility before requesting this
projection and preflight machine ownership alongside the existing plugin/tree/
frontend checks before publishing the complete package.

Reverse decisions accept history from the authenticated managed package, verify
that each before/after pair is exactly a legacy expansion, and derive introduced
entries from that pair. They remove only those exact introductions still present
in the current list. Other current names and unrelated JSON values survive.
Before reversing, every selected legacy umbrella and focused successor must have
its complete equivalent legacy scope selected. Canonical-only scopes and later
narrowing of an umbrella fail explicitly. Reversal requires the legacy selector
to remain present: removing it conflicts even if every focused successor remains.
The reverse projection only removes recorded additions and never synthesizes a
missing legacy selector. Missing-field defaults remain missing.
History validation proves derivation, not independent ownership: callers must
supply validated package metadata, never untrusted portable history.


### Published extension snapshots and receive state

Schema-2 `PackageMetadata.extension_snapshot` stores checked relative extension
origins and exact bytes plus a SHA-256 digest of their serialized map. Validation
uses the shared source snapshot parser and state byte limit; snapshots do not
carry actor or capability authority. Package journals, rollback and retained
archives carry this typed metadata unchanged. Missing snapshot fields in older
metadata deserialize as absent and require a complete repair before launch.
Instruction ownership binds the compiled source digest, and preparation verifies
the retained snapshot reproduces the published managed body.

The local UUID sync journal also owns `portable_receive`: one slot with
`workspace_id`, `phase` (`receiving` or `reconcile`) and `started_at`. It is durable
receive evidence, distinct from completed `sync_runs`. Unknown phases or a foreign
UUID fail closed. Completed package conflicts are recorded as needs-attention;
only successful package reconciliation deletes the pending row. No portable
workspace schema or minimum Brain version changes for this split.

Receive failures retain the `receive_conflict` category with an optional structured
`cause`: a classified diagnostic with its stage, validated relative artifact and
repair hint. Arbitrary error strings and source contents are excluded. Receipt
write failures identify local state persistence, while instruction composition
failures name `AGENTS.md` only at that instruction-validation boundary.

The selected capability report binds the actual content-addressed rendered directory
and successfully available skill names. Its digest covers complete relative paths
and bytes, including packaged resources. Identical inputs reuse verified immutable
files; conflicting existing content fails closed. These actor-specific generations
remain local, outside transient capability/MCP cleanup. No session garbage
collection or lifetime model is introduced.

Managed state, pending journals and retained archives are created with mode 0600.
Selected generation staging parents and published roots are 0700, with generated
files 0600. Raw snapshot bytes are retained as private machine state.

Receive and managed-receipt lookups use a stable private SQLite main-plus-WAL
snapshot. Missing databases, schema or receipts can enter the existing locked
repair path. Malformed, unsafe or unstable evidence is refused; it is
never interpreted as absence. The probe creates no sidecars beside the source.


Skill installation receipts remain small rows in the shared UUID state database;
unrelated state growth does not invalidate them. The read-only observation path
streams the complete database and WAL to private files, checks repeated SHA-256
content plus file identity/timestamps, and queries the private SQLite image.
The capture has bounded memory and retries, not a 64 MiB state-file limit.


Pending skill starts are process-local `SkillSessionSpec` values keyed by
`SkillSessionKey`. They have no running tab or persisted session until launch succeeds.
Sync contention retains the request; success or a non-contention failure removes it.
Exiting the TUI discards this pending state.


Installer receive preparation (coordinator 0.106.20) consumes the existing UUID-bound
`portable_receive` phases without a new marker or journal schema. `receiving`
permits one verified bounded pull; `reconcile` permits local package reconciliation.
A completed automatic pull with conflicts retains `reconcile` instead of clearing
its recovery evidence. Clean workspaces require no transport. Failed preparation
retains the installed executable, machine version stamp, and remaining receive
state; the installer performs its read-only target preflight afterward.

## Server status report

`brain server status --json` prints one object, `schema_version` 1. It is built
by `ownership/report/mod.rs` from this boot's ownership record and the server's
registration list. Brain never stores this output.

| Field | Values |
| --- | --- |
| `server.state` | `running`, `not-running`, `different-version` |
| `server.pid` | a number, or `null` when not running |
| `record` | `readable`, `damaged`, `lost`, `busy`. Unless `readable`, both lists are empty |
| `tuis[]` | `workspace`, `workspace_id`, `tui_id`, `pid`, `brain_version`, `registered`, `receiver`, `sessions[]`. A TUI whose live lock cannot be checked is retained in this list, not treated as proven gone |
| `tuis[].registered` | `true`, `false`, or `null` when the server could not say: it runs another version, or its list was not received (too long, or the request failed) |
| `tuis[].receiver` | `off`, `idle`, `answering-email`, `answering-sms`, `waiting-for-server` |
| `sessions[].role` | `main`, `additional`, `skill`, `email`, `sms` |
| `sessions[].title` | the tab title |
| `sessions[].frontend` | `claude`, `codex`, `pi` |
| `sessions[].session_id` | the native session ID, or `null` when not known yet |
| `sessions[].state` | `starting`, `running`, `stopping`, `reserved` |
| `needs_attention[]` | `workspace`, `workspace_id`, `frontend`, `session_id` (or `null`), `reason`, `release_command` |
| `needs_attention[].reason` | `agent-running`, `processes-remain`, `unidentified`, `restart-needed`, `unknown` |

`Home::receiver_owner` answers the narrower question of which live TUI serves
one workspace's receiver, and what it is doing, from the record and the live
locks alone. An unchecked live lock returns unavailable if no live owner is
found. Receiver status matches the owner against the same-generation server
registration list by both TUI and workspace ID. An unmatched owner in an
incomplete list has unknown registration. Server status matches its registration
by TUI ID; for
an unlisted TUI, an unreadable workspace registry makes the receiver-enabled
fallback false.

## Receiver status JSON (`command/server/receiver/json.rs`)

`brain receiver --json` and `brain receiver status --json` print one object,
`schema_version` 1, with a `workspaces` array: every registered workspace (or
the `-w` one) for the first, the selected workspace for the second. It holds no
address, URL or credential, and is never stored.

| Field | Values |
| --- | --- |
| `workspace` | the workspace name |
| `workspace_id` | the workspace UUID, or `null` when it needs setup |
| `state` | `ready`, `live-state-unavailable` (the server could not be asked, or the ownership record could not be read), `needs-setup` |
| `enabled` | persisted intent, or `null` when it needs setup |
| `tui_live`, `server_running`, `accepting` | `true`, `false`, or `null` when the server could not be asked or the workspace needs setup |
| `owner` | the full ID of the live TUI that serves the receiver, or `null` when there is none or it is unknown |
| `activity` | `off`, `idle`, `answering-email`, `answering-sms`, `waiting-for-server`, `unknown`, or `null` without an owner |

## Live ownership types (`ownership/model.rs`)

Plain data structures shared by the ownership record, pure ownership decisions,
and status readers:

- **`TuiId`**: UUIDv4 newtype identifying one run of the persistent shell
  (`new`, `parse`, `Display`, and `short`, which returns the 8-character prefix
  shown in status output). **Restart brain** allocates a new `TuiId`.
- **`NativeConversation`**: `{ frontend: AgentKind, native_id: String }`.
  `ownership::decision::claimable` filters out blank strings and
  `pending-receiver-` placeholders before a conversation can be claimed.
- **`BindingReceipt`**: `{ tui_id, launch_nonce, conversation: NativeConversation,
  revision }`, the hook's workspace-binding evidence. The revision is captured
  in the claim/binding-intent transaction before workspace or receipt writes,
  never filled in by a reader. `Ownership::maintain` takes an owned launch
  snapshot before asking for this receipt. Settlement requires identical TUI,
  nonce, frontend, and receipt/snapshot/current revisions; missing or old-format
  receipt evidence preserves every claim.
- **`SessionRole`**: launch purpose stored as fixed lowercase text: `main`,
  `additional`, `skill`, `email`, or `sms`.
- **`LaunchState`**: launch lifecycle stage stored as fixed lowercase text:
  `claimed`, `spawning`, `running`, `stopping`, or `reserved`.
- **`AgentProcess`**: `{ pid: u32, started: Option<String> }` for a process
  whose process group has the same ID as `pid`.
- **`TuiRow`**: one `tuis` row (`tui_id`, `workspace_id`, `workspace_name`,
  `brain_version`, `process: AgentProcess`, `live_lock`, `started_at`, and
  `superseded`, which is read from the record when the same process registered
  a newer TUI and ignored when writing).
- **`LaunchRow`**: one `launches` row (`launch_nonce`, `tui_id`,
  `workspace_id`, `instance_id`, `tab_title`, `role`, `frontend`, `native_id`,
  `state`, `agent: Option<AgentProcess>`, and `revision`).
- **`Owner`**: `{ launch: LaunchRow, tui: TuiRow }` pairing a launch with the
  TUI that started it.

## Live ownership record (`ownership/schema/`, `ownership/witness.rs`, `ownership/store/`)

Machine-local SQLite store tracking which TUI and launch own each live native
conversation across all workspaces on this computer (schema `PRAGMA user_version = 1`):

- **Per-boot file:** `~/.cache/brain/ownership/<boot-id>.db`, keyed by the OS
  boot ID (`kern.bootsessionuuid` on macOS, `/proc/sys/kernel/random/boot_id` on
  Linux). Each boot gets at most one record. `Record::open` and startup's
  `Record::resume_creation` use the same creation path under the writer lock.
  `Record::open_read_only` writes and creates nothing.
  `remove_earlier_boots` deletes earlier boots' databases, notes, and guard
  directories (refusing symlinked, non-directory, or foreign-owned roots);
  `remove_all` clears both directories for a downgrade by marking the note
  unfinished before deleting cache and then config.
- **Record identity:** `<record-id>:<inode>`, combining a random UUIDv4 stored
  in `meta.record_id` with the file's inode number. `RecordFile` also remembers
  `(dev, ino)` so `RecordFile::require_current` (called before and after every
  short transaction) fails with `RecordError::Lost` once the path no longer
  names that exact file. A copy has another inode; a new file reusing an inode
  has another `record_id`. `meta` must hold exactly one row, with that ID. Opening
  the record and every transaction on it check this and otherwise fail with
  `RecordError::Lost`.
- **The witness note:** `~/.config/brain/ownership/<boot-id>.json`, stored
  outside `~/.cache` and not moved by `XDG_CONFIG_HOME`, serialized by
  `~/.config/brain/ownership/lock`. It holds
  `{ "schema_version": 1, "record": null | "<record-id>:<inode>" }`.
  - No note and no database file: first use in this boot; create the record.
  - The note must be a JSON object with exactly one `schema_version` and
    one `record` key. Only an explicit `null` for `record` marks unfinished
    creation or safe removal in progress. Arrays, missing keys and duplicate
    keys count as a lost record. Failed directory inspection cannot establish
    first use.
  - `record: "<identity>"` matching that exact file: normal open.
  - Missing or replaced database file, missing/unreadable/symlinked/unrecognized
    note, or a `meta` table with no row, another `record_id` or more than one
    row: `RecordError::Lost` (never replaced until the next boot).
- **Permissions and safety:** `~/.cache/brain/ownership` and
  `~/.config/brain/ownership` are mode `0700` owned by the effective user; the
  database, witness note, and witness lock are mode `0600`, regular files with
  `nlink == 1` owned by the effective user. When an unlocked witness read races
  an atomic `Writer::write` rename and observes `nlink == 0` on the replaced
  inode, it retries up to four times before failing closed as `RecordError::Lost`,
  while hardlinks (`nlink > 1`) fail closed immediately. Every open refuses
  symlinks, hardlinks, foreign ownership, looser permissions, corrupt files, or
  a mismatched `user_version` (`RecordError::Damaged` or `RecordError::Lost`);
  schema or column decoding errors on reads also return `RecordError::Damaged`.
  Write connections keep SQLite's default rollback journal (`journal_mode = delete`)
  with `synchronous = OFF`, `foreign_keys = ON`, and a 5-second busy timeout;
  interactive close temporarily uses zero wait while holding the record mutex,
  then restores its prior timeout on success, error, or unwind;
  the lifecycle hooks wait about 25 ms of elapsed time per try while they hold
  `state.db` or a skill's `grant.lock`, within the same 5-second total. They open
  the record without a SQLite timeout for that and repeat the statement
  themselves. Between tries they only look: opening the record may wait 25 ms, but
  the exclusive lock is asked for without waiting and released at once;
  `Record::contents` reads `tuis` and `owners` in a single deferred read transaction.
  Every snapshot, targeted ownership read, and write transaction validates claim
  storage once: required columns, the `(frontend, native_id)` primary key, the
  `claims_by_launch` index columns, decoded claim values, and references from
  every claim to its launch and every launch to its TUI. Explicit orphan checks
  still work when a damaged database lacks a foreign-key declaration. A launch
  with a non-null `native_id` must also have the claim with the same `frontend`,
  `native_id`, and `launch_nonce`, in every launch state. Otherwise the record is
  damaged and nothing is claimed, cleared, or released until that claim is
  restored or the computer restarts. The reverse is not required: a launch may
  hold further claims during a rotation or after a missed Start, and a null
  `native_id` needs none. Both hooks apply the same checks and decode all TUI,
  launch, and claim rows before writing. TUI
  insertion additionally decodes all TUI and launch rows before writing.
  Final guard-stop authorization and clearing each validate their own transaction;
  an earlier valid snapshot cannot authorize operations after damage. These checks
  also apply when a launch's native ID is unknown.
  Immediately before spawn, a read transaction compares the published launch and
  original preparation identity with the exact claimed conversation; known IDs
  require exactly one matching claim and unknown IDs require none yet.
- **Tables:**
  - `meta`: `record_id TEXT NOT NULL` (this file's random identity component).
  - `tuis`: `tui_id` (PK), `workspace_id`, `workspace_name`, `brain_version`,
    `pid` (`CHECK (pid > 1)`), `process_started`, `live_lock`, `started_at`.
    `superseded` is computed on read when a newer `tuis` row shares both `pid`
    and a non-null `process_started`.
  - `launches`: `launch_nonce` (PK), `tui_id` (FK to `tuis`), `workspace_id`,
    `instance_id`, `tab_title`, `role` (`main`, `additional`, `skill`, `email`,
    `sms`), `frontend`, `native_id`, `state` (`claimed`, `spawning`, `running`,
    `stopping`, `reserved`), `agent_pid` (`NULL` or `> 1`), `agent_started`,
    `revision`, `created_at`, `updated_at`. Advancing to `reserved` clears
    `agent_pid` and `agent_started`. Every successful additional claim attempt,
    including an already-held ID, advances `revision` in the same transaction
    so reacquiring an earlier conversation invalidates old binding receipts.
    A completed rotation advances it again; concurrent lifecycle or title
    changes can conservatively defer cleanup until fresh binding evidence.
  - `claims`: `frontend`, `native_id`, `launch_nonce` (FK to `launches`),
    `claimed_at`, with `PRIMARY KEY (frontend, native_id)` and index
    `claims_by_launch (launch_nonce)`.
- **Never stored:** message or prompt text, credentials, server lease IDs,
  ingress IDs, webhook tokens, skill-completion tokens, environment values, or
  workspace paths. Placeholder IDs such as `pending-receiver-...` never become
  claims.

### Never-spawned ownership cleanup custody

`LaunchLease` retains its claimed launch snapshot and the snapshot captured at
`Spawning`. The transition and complete snapshot are captured in one immediate
transaction, with lease custody assigned after commit and before post-commit
file identity checks. Only a preparation known never to have called transport spawn can
transfer either snapshot to the shared `Ownership` retry queue. `clear_prepared`
compares the complete row inside an immediate transaction before deleting its
claims. The queue contains data rather than leases, so discarded workers and
controllers do not lose cleanup authority or create an ownership cycle.
Possibly started launches stay on the existing exit-proof path. Busy, lost, or
damaged record errors retain queued snapshots; when the same original file
returns, cleanup still requires the complete row to match. A lost or replaced
record never receives a retry write.

Dropping a never-spawned lease only enqueues its snapshot. A drain reads a copy
without holding the queue mutex during SQLite or guard-file I/O; the original
entry remains queued until checked cleanup succeeds or proves that the exact row
has changed. Concurrent enqueues are preserved. Maintenance, a later claim, and
ordered final leave retry this custody, including when another drain is active.
The TUI wakes its existing maintenance worker on the next tick when custody is
queued; an unsuccessful drain backs off for one second before retrying.

An ordinary receiver controller rejected during probing or registration has not
entered controller preparation and owns no machine lease. Its interactive stop
leaves unrelated abandoned snapshots in this queue. Exact workspace registration
cleanup and durable claim/retry changes keep their existing order; the shared
cleanup helper preserves registration if controller shutdown fails or is pending.

The ordinary receiver's transient `IssuedReceiverRun` retains the original
`SessionHandle`, preparation budget and generation, job/token/claim owner,
committed session attribution, staged attachments, cancellation state and
`IssuedSpawn`. Its controller can already own a live process. A successful
handoff moves the same claim, attribution and attachments to `Active`.
`LaunchCleanupPending` holds them with the actual controller on an uncertain
handoff. The existing cleanup fence gates delivery until shutdown, artifact
cleanup and exact acknowledgement. No new durable field is needed.

`ActiveReceiverRun.local_stop_pending` records a terminal stop of an
already active ordinary run in memory. The same claim, attribution, tab ID
and staged attachments remain together across retries. The controller stays
on the exact tab. A matching reconciliation effect takes the whole run into
`CleanupPending` and records whether shutdown already succeeded. A failed
Close preserves Closing while this stop is pending.

`IssuedRecoveryRun` holds the same worker and Starting authority with the
recovery claim, its registered PID and the persisted frontend and native
session attribution. It carries no original attachments. `SpawnedRecoveryRun`
retains the returned controller and the original handle while checking the
launch commit. After allocation it tracks the new Live handle. A caller error
can follow a visible commit, so the local `durable_launch_committed` flag
alone cannot prove that registration release is safe. Exact cleanup authority
survives a pending stop or a failed acknowledgement.

Title updates and interactive reserved-Main releases use a separate coalesced
queue in `ownership/updates.rs`, keyed by the originating launch nonce, never by
an instance lookup performed later. Main retirement captures this nonce before
discarding its controller; deferred retirement and refused-stop completion carry
it into the transient `MainReservation.ownership_nonce`. This adds no persisted
column or protocol field.

Each worker attempt reads that same launch and requires this TUI plus the
appropriate role/state: Additional in Spawning/Running for title changes, Main
in Reserved for release. The write transaction compares the complete captured
row and revision, then checks cancellation after acquiring SQLite's writer. A
changed snapshot makes that attempt a no-op; a later attempt still targets only
the original nonce and rechecks its role/state. Replacing queued intent cancels
the older attempt. Missing or damaged original records retain intent for retry.
Maintenance wakes promptly for this queue too, and ordered final leave drains it.


Interactive manual and Skill close use the original lease's owning TUI and nonce.
A busy mutex or SQLite busy/locked result is `RecordError::Busy`, distinct from
missing identity, lost authority, damaged storage, and other operational errors.
The controller returns a pending stop and retains its bundle/lease. If transport
exit already succeeded, the lease still retains the exact record and guard until
confirmed settlement. Existing Closing and retained-controller state retries on
later ticks without deleting mappings or allowing duplicate launches. Bulk close
cancels the same target's readiness tracking before detaching its controller.
Final ordered shutdown uses the original waiting transitions and drains abandoned
custody before releasing session locks and leaving ownership.

### TUI ownership context and launch names (Task 7)

`AppInit`, `AppContextInit`, and `AppContext` carry `Option<Ownership>` for one
runtime registration; production startup supplies `Some`, neutral fixtures use
`None`, and config replacement preserves the same handle. Main uses role `main`
and title `Brain`; Additional and skill launches use their displayed title.
Ordinary and recovery receiver requests use `email`/`Email` or `sms`/`SMS`.
Recovery's recorded frontend comes from its durable conversation binding.

Main's machine claim becomes `reserved` only after successful launch and proven
exit. A fresh replacement releases that old reservation, and runtime leave drops
it at quit. A failed exact reopen releases its failed machine claim while keeping
the workspace database reservation. Additional rename updates the same instance's
launch title after the workspace rename succeeds. This staging step changes no
workspace or ownership database schema.


### Live ownership compatibility

| Contract | Brain 0.124.0 | Brain 0.125.0 |
| --- | --- | --- |
| Runtime compatibility epoch | 4 | 5 |
| Shared server control protocol | 3 | 3 |
| Private launch grant | 1 | 2, adds `tui_id`, `ownership_db`, and `ownership_id` |
| Machine ownership record | Absent | 1 |
| Workspace database | 14 | 14 |
| Workspace registry | 5 | 5 |
| Users | 1 | 1 |
| Tasks | 2 | 2 |

The epoch fences live processes even when the registry is already at schema 5.
A deferred upgrade records 5 as the minimum settler epoch. Saved tabs,
titles, order, receiver jobs, and answers stay in the workspace database in
both directions. Reversing the migration removes only the separate machine
ownership state after the old hooks have been restored. On macOS, when
inherited permissions prevent reopening the database, new witness lock or
note, or removing the temporary note or journal, startup leaves both
directories absent so a later command can retry. An older failed first
open can leave an explicit null note. Startup retries that case only with
no rollback journal and a missing database or an empty private regular
file owned by the current user with one link. It rechecks under the lock.
A named record is never replaced, even when its database is empty.

Downgrade validates the current boot's record before recovery. A record
with no TUI rows, launches or claims needs no SQLite write access. A
nonempty record requires a writable connection to that same database.
Before recovery that connection must acquire and release an exclusive
transaction. The record ID, witness and file must still match afterward.
An existing rollback journal must be a regular file owned by the current
user with a single link and must allow both reads and writes.

### Launch ownership grant and binding receipts

`lifecycle/grant.json` uses schema 2. In addition to its existing private
launch identity and scope, owned launches carry `tui_id`, absolute
`ownership_db`, and `ownership_id` (`<record-id>:<inode>`). The path is private
launch input and never appears in refusal files or hook diagnostics. Its fixed
`<home>/.cache/brain/ownership/<boot>.db` layout also identifies the existing
`<home>/.config/brain/ownership/<boot>.json` authority note. Both open Rust
handles and hooks require that safe note to name the same `ownership_id` at
each authority check. This adds no grant field or schema change, and does not
consult ambient home or XDG settings. A lost note leaves only exact previously
bound completion available through the existing receipt checks.

`binding-receipt.json` uses schema 1 with `tui_id`, `launch_nonce`, `frontend`,
`session_id`, and a positive integer `revision`. The revision is captured in
the ownership claim transaction, including an already-held claim. The pending
receipt retains `from_session_id`, `to_session_id`, and `provisional`, and adds
`binding`, containing that complete immutable receipt, plus a unique `attempt`
identifier. Every Start stages an attempt, including same-conversation retries.
Post-commit publication and compensation require the same pending object and
original grant under workspace authority. Recovery copies the original binding;
readers must never substitute the record's current revision. A legacy receipt
without this proof is workspace-lineage evidence only, never cleanup authority.
The Rust `BindingReceipt` maps `session_id` to `conversation.native_id` for
ownership maintenance, with the other identity fields unchanged. The reader
rejects unversioned, mismatched, shared, linked, oversized or malformed receipts;
it passes the captured revision through unchanged.

`binding-refused.json` is a private atomic JSON object containing only
`launch_nonce`, `session_id`, and `reason` (`conflict`, `unavailable`, or
`binding-failed`). A `binding-failed` report also has nullable positive integer
`previous_revision` and `revision` fields. These contain the preceding final
receipt revision and the failed claim revision, never synthesized authority.
The launch revision can also increase when the title or process metadata changes.
A higher value alone proves neither completion nor supersession. A completed
binding remains current for refusal checks while this launch still holds the
claim and names the receipt's native conversation.
An allowed Start removes only the exact prior notice it observed. Publication and
compare-and-clear share a private `binding-refused.lock` filesystem lock so later
refusals survive. A lost-record fallback accepts only a valid
versioned receipt naming this exact TUI, launch, frontend, and conversation.
After a workspace commit but before receipt publication, Stop can recover the
original pending `binding` only through current grant and exact workspace
authority reconciliation. Pre-commit intent and a skill's unpublished binding
cannot supply lost-record authority. Damaged claim keys, stored values, or
references allow the same receipt fallback but grant no claim creation, final
binding, or cleanup rights.
An unsafe immediate parent or record file permits only that exact receipt
fallback, with no machine-record writes. When workspace open, setup, or transaction
start fails, Stop may still protect the turn's ID or publish a refusal, but cannot promote pending proof or publish completion.
No ownership or workspace database schema changes in Task 8.

### Ownership maintenance in the TUI

`OwnershipWork` owns separate completion channels for startup recovery, workspace
lock reaping and periodic maintenance, plus the next monotonic deadline and the
last record-health result. No durable schema changes. `AppServices` and `Db`
share the current TUI's ownership handle. A dead `locked_pid` alone is never
sufficient to release an owned lock or acknowledge stale receiver cleanup.
A pending receiver retains its controller preparation and registration while
record health blocks starts; running attempts keep their existing cleanup rules.

After machine settlement, the TUI workers for startup recovery, palette clear,
maintenance and free-conversation refusal judgment reap dead workspace locks.
Saved manual preparation also reaps after acquiring its machine claim. Each
pass opens the selected workspace database with the current ownership handle.
It checks the PID and other-TUI protection before opening the workspace write
transaction, then clears only the sampled frontend, native ID, instance,
workspace, actor, channel, and PID tuple. Existing claims and exact workspace
locks protected by another TUI stay intact. Workspace reaping errors are
separate from boot-record health. The worker reaper reports a fixed open or
reap failure category to its caller.

Absent receiver cleanup keeps one `PendingLaunch<()>` in `AppServices`, with a
private result channel and captured command context, ownership handle, and exact
job/token/instance/session effect. The worker samples SQLite `data_version`
before proving staleness and compares it inside the exact acknowledgement
transaction before file effects. Any intervening workspace commit invalidates
that sample. Cancellation, protection, changed proof or file failure preserves
the durable cleanup fence; only successful file cleanup commits acknowledgement.
This adds no schema or activation change.

### Stopped session admissions

`AdmissionPhase::Stopped` represents an admitted tab whose refused-switch controller has confirmed shutdown. `StoppedNote` carries its explanation and whether the saved manual conversation can reopen. `Closing` remains distinct while shutdown or retained cleanup is pending. The note belongs to the exact `SessionHandle`; attaching the next live controller clears it. No workspace or ownership database schema changes.

A checked refusal is a candidate until the UI accepts its current publication, exact launch, and admission and transfers the controller into shutdown custody. Only that accepted transfer suppresses further judgments for the launch; a rejected candidate leaves subsequent current reports eligible. A refused-stop worker owns the complete suspended controller slot and its captured admission. Manual and skill slots return only to finalize the same admission; receiver slots return with their original job and instance metadata for normal exit handling. Restoration requires the captured handle and kind, a Closing admission, and an empty controller destination. A replaced or missing admission keeps its old complete slot for cleanup without attaching it to the replacement. Failed shutdown retains custody, and orderly quit waits for that custody before receiver file cleanup and the existing controller and lock cleanup.

### Registered TUI leases (Task 12, 0.125.13)

Brain 0.125.13 introduces control protocol 4 with an optional typed `TuiId` in
registration: mandatory for
live TUIs and absent for browser-only habits leases. `WorkspaceLease` retains
that identity and a `draining` bit. Draining keeps lease lifetime and persisted
receiver intent independent from accepting new messages. `LiveTui` exposes
TUI/workspace identity, canonical workspace name, PID, receiver intent and
accepting state; it carries no lease ID, ingress ID or root. No ownership or
workspace schema changes. Epoch 5 still starts at 0.125.0.
