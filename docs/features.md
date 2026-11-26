# Features

`brain` is the central terminal dispatch for the second brain and task
system. Everything below is reachable from the persistent shell (bare
`brain`), as a subcommand, or from a command palette.

## The merged shell: three main views + one brain panel

Bare `brain` (and `brain tasks …`) opens a persistent shell with **three main
views** and one app-level **brain panel** (see [glossary.md](glossary.md)):

- **Tasks view:** the default startup view when tasks exist. The task-management surface over the
  selected workspace's `tasks/{tasks,habits}.csv`: tabbed sub-views (`today`, `mit`,
  `past_due`, `week`, `habits`, `backlog`, `all`; `Tab`/`Shift+Tab` cycle
  them), vim navigation, notes expand/render, mark-complete / remove / defer /
  open-links, agenda (`Ctrl+A`), and the daily-triage startup nudge. The full
  key list is in [keybindings.md](keybindings.md).
- **Brain-directory view** — the surface over `capture/` plus the four PARA
  buckets, with **two sub-views**: the fuzzy **search** picker (the startup
  sub-view, formerly what bare `brain` opened) and the directory **tree**,
  reached with `Alt+Enter` on the highlighted entry or `Ctrl+E` at the brain
  root. Both are described later in this doc. The tree is a sub-view, not a
  fourth main view: the main-view cycle is still three.
- **Logs view:** a scrollable view of the current run log, opened from the
  palette or the main-view cycle.
- **Brain panel** — a live, interactive agent session in an embedded PTY,
  running this machine's `default_agent_frontend` (Claude unless set), or the
  frontend named by `--claude` / `-cl`, `--codex` / `-cx`, `--open-code` /
  `-oc`, or `--pi` / `-pi` for one run, open at startup and shared by all
  main views. Main is permanent at internal tab 0; switching views or exiting
  its controller does not hide the panel. Additional Manual, Skill, and Receiver
  sessions share the ordered tab strip beside Main.

Switch main views with `Ctrl+L`/`Ctrl+H` (cycle) or `Ctrl+T` (tasks) /
`Ctrl+B` (brain directory). `Alt+S` opens the keyboard-shortcuts help modal
from either view (the compact footer's `Alt+S  all shortcuts` hint points at
it). Startup follows this machine's `default_tui_view` brain-env value:
`tasks` (the default), `brain_dir`, or `brain_llm`. When the task store is
empty, the main-view side always starts on brain directory; `brain_llm` still
focuses the open brain panel.

The rest of this document describes the brain-directory view's picker + brain
panel in detail; the tasks view's behavior mirrors the pre-merge `tasks`
shell.

## The brain panel and the search view

`Alt+H` focuses the left panel and `Alt+L` the right (vim-style, spatial);
the focused panel's border brightens and the unfocused one dims. The shell
starts focused on the tasks view so task navigation works immediately; the
brain panel is still spawned at startup with the selected frontend ready
one `Alt+`-switch away. Main resumes its saved conversation in that workspace;
only its first launch without a saved mapping scans recent conversations,
skipping any the frontend can't reopen, including one that never got a real
exchange, one another live agent is still in, and any belonging to a background
agent you started from the panel. If a resume is refused anyway the agent quits
at once, so brain opens a fresh session in its place and tells you *"couldn't
resume your last conversation; started a new brain chat"*. A fresh startup
failure leaves the permanent tab visible with an unavailable status.
`Alt+U` / `Alt+D` scroll the focused panel a half-page
up / down (the brain panel by half its visible rows, the search panel by a page
of its match list): a keyboard-only alternative to the wheel that fires even
while the selected agent has focus or the filter is being typed. macOS
Option-produced equivalents are accepted too, so richer keyboard reporting in
embedded frontends does not strand the scroll binding.

Every live main or additional-tab session sits behind an `AgentController`.
Keyboard, render, scroll, completion, receiver-run, and close paths call semantic
operations on that facade; only the Claude, Codex, OpenCode, and pi adapters know their
commands, input sequences, session rules, and hooks. Whole-shell teardown
explicitly shuts down all controllers before their transports are dropped.

**Closing vs quitting.** Main is a Manual session fixed at internal tab 0
(display slot 1): a normal agent exit relaunches its controller in the same tab
without moving focus or the selected tab. A launch
failure leaves Main and its status visible. `Ctrl+X` never closes Main or a
receiver run. It closes only the selected Additional manual or skill session.
To **quit `brain`** entirely, press `Esc` or `Ctrl-c` from the **search** panel.

Manual sessions retain their identity, title, order, and native-session mapping
across shell restarts. Startup restores Main first, then Additional manual
sessions in their saved order. A missing transcript or refused resume starts a
fresh native conversation under the same manual identity. A failed restore
retains its saved record for the next restart, including a child that spawns
successfully but exits during startup. Every manual launch must be observed
alive after its five-second startup grace period before a later exit counts as
normal. An early fresh exit leaves the saved session unavailable, without
repeated respawns; Main remains visible. Closing an Additional manual
session (including a normal agent exit) removes its saved mapping; quitting the
shell preserves every mapping and releases each exact manual-session lock
after shutting down all controllers.

**Start and rename manual sessions.** The command palette offers **Start new
brain session** immediately after **Message brain**.
It starts a fresh Additional manual session immediately, without asking for a
name. The title is the selected workspace's canonical name, a hyphen, and three
random lowercase letters, such as `brain-abc` or `family-xyz`.

It also offers **Rename session**. Its picker lists Main and every
Additional tab. Main, Skill, and Receiver rows are dimmed, struck through, and
marked `[not renameable]`; only Additional manual sessions can be selected.
Selecting one opens a single-line input prefilled with its current title.
Enter saves the trimmed unique title, Backspace edits, `Ctrl+U` clears, and Esc
or `Ctrl+C` cancels. Blank names and ASCII case-insensitive duplicates of
Main's `Brain` title or another open manual title remain visible with an inline
error. Renaming updates Brain's durable tab title without changing the native
session identity tracked by Claude, Codex, OpenCode, or pi. Neither row has a
direct shortcut annotation.

Manual-session launch, persistence, and close failures appear in a red error
banner below both panels, visible in Tasks, Brain Search, and Logs. The message
wraps to the terminal width and survives typing, focus changes, and view
switches until Esc dismisses it. An open modal keeps its own input and Esc
behavior; the error remains available after that modal closes. Launch failures use
plain-language explanations, distinguishing an active sync from an unfinished
incoming sync. The complete diagnostic and workspace-specific recovery command
remain in the current TUI run log, available through **Show brain logs**.
Editing skills in another session does not itself mark a sync as unfinished.

**Start a new conversation in the selected tab.** `Ctrl+N` starts a fresh agent
conversation in the brain panel: it sends `/new` to the running frontend for you. It fires
from either panel when the selected Manual or Skill session has a live
controller. It preserves a Manual session's name and position; Receiver
sessions ignore the action.

**Skill sessions: one tab per single-prompt run.** A **skill session** is a
dedicated, ephemeral agent session for *one* prompt — typically a slash command
for a single skill, hence the name, though the prompt can be anything. It runs in
its **own brain-panel tab** so a long run doesn't tie up your main session, and it
**closes itself** when the run finishes.

Daily triage is the **builtin** one. Saying **Yes** to the startup "Today's
triage isn't done. Run it now?" nudge no longer types `/triage` into your main
session and blocks it for the whole pass; the panel grows a **Daily triage** tab
holding a separate session seeded with `/triage`, and the pass runs there while
tab 1 stays free. The builtin is offered only while the workspace's daily-triage
check is enabled (`brain config set enable_daily_triage_check=…`, or the
palette's *Disable/Enable daily triage alert* row), and it is not editable or
removable — unlike the ones you declare yourself.

**Declare your own.** Any prompt you run often and want out of your main session
goes in the machine-local `skill_sessions` env array:

```sh
brain env set skill_sessions '[
  {"title": "Email triage", "prompt": "/email-triage", "command_label": "Run email triage"}
]'
```

Or, with no value, `brain env set skill_sessions` walks you through
add / edit / delete. Each entry contributes:

- **`prompt`** — what the session is seeded with (the only required field);
- **`title`** — its brain-panel tab title (defaults to the prompt);
- **`command_label`** — its **command-palette row**, verbatim (defaults to
  `Run <title>`).

Pick that row in the palette (`Ctrl+P`) and the session starts in a new tab.
**While it runs, its row disappears**, so the same session can't be started
twice. Several *different* skill sessions can run at once, each in its own tab.

**Switching tabs.** Cycle with **`Alt+[`** / **`Alt+]`** (previous / next) from
either panel; the panel shows a `1 Brain` · `2 Daily triage` · `3 Email triage` …
strip while any additional tab is live, in the order tabs were opened. The
**command palette** carries **Show main brain session** followed by **Show
<title> session** rows in stable tab order for each open manual or skill tab,
plus **Next brain tab** / **Previous brain tab**. It always carries **Close a
brain session**, which opens a picker containing every session: Additional
manual and Skill sessions are closeable and appear first; Main and Receiver
sessions appear last, dimmed and crossed out with a yellow `[not closeable]`
annotation. (`Alt+1` selects the
main session and `Alt+<n>` the nth additional tab directly too, but terminal
`Alt+digit` handling is unreliable, so the bracket cycle and palette rows are the
dependable paths.)

The same strip and slot order can hold a distinct background receiver-run tab.
Receiver sessions have Email and SMS subtypes and remain receiver-owned.
Insertion never selects that tab, changes the main view, or moves keyboard
focus. When receiver intent is enabled, the single
event-loop consumer preserves the sync-freshness gate, claims the oldest ready
durable job, and launches a new PTY and frontend-neutral `AgentController` in
that background tab even while the main panel is busy. Later arrivals remain
durable until the active run reaches a valid exact completion. Answer commit
releases agent ownership at `answer-ready`; cleanup shuts down only that
controller and waits for the transport to confirm that exact child exited.
Exact session release and private artifact removal stay fenced until that
confirmation is durably acknowledged. If the origin dies, authoritative
startup lock reaping atomically records the same handoff before it unlocks the
exact session; PID equality or reuse is never takeover proof. Those two cleanup
effects retry independently, then task reload
and sync finish the handoff while leaving the active view, tab, and focus
unchanged. A bounded cleanup-only registry detaches completed receiver tabs,
retains their exact controllers, and gives each pending shutdown one fair retry
per pass. The ordinary receiver lane can launch and complete later FIFO jobs
while those exits remain unconfirmed; only a full eight-controller registry
holds the next completed controller in its exact tab. Cleanup retries do not
block a later job. A fresh App applies the same fairness to durable cleanup
rows: an incomplete oldest row moves behind its eligible peers before another
pass, so its persistent session, artifact, reload, or sync failure cannot
starve a later answer's exact cleanup. Timestamp saturation shifts only the
workspace's peer ordering timestamps in the same transaction, so the failed row
still moves last at `i64::MAX`. Only a proved
  synchronous spawn failure enters bounded retry. A later child exit without
  exact completion preserves the fenced post-spawn job for BR-16.

Every skill session is **ephemeral**: never recorded in the session DB, never
resumed. Because a run can involve back-and-forth with you, "the agent stopped
talking" is not a reliable done signal — instead brain appends a short completion
protocol to the prompt it sends, and the run POSTs a one-time token to the local
brain server once it truly finishes. brain then **auto-closes that tab**,
dropping you back to tab 1 with a `✓ <title> complete` flash. The run may also
declare output files that must exist first, and brain holds the tab open until
they do. Closing a tab yourself is `Ctrl+X` while on it (it ends only that
session). If you quit `brain` mid-run the session is simply lost — nothing to
resume, so start it again (and the daily-triage nudge fires again next launch).
See [integrations.md](integrations.md) for the completion-signal wiring.

**Saying Skip is deterministic — no agent.** The nudge's third button, **Skip**,
means "not today." Skipping is pure bookkeeping (mark today's Morning Triage
occurrence done and spawn tomorrow's — nothing to decide), so brain does it
**in-process** the instant you press it: no brain panel opens, no prompt is
typed, no agent runs. It is the exact mutation of
`brain habits complete-managed-triage daily` (see below), and it **respects
`enable_triage_habits`**: with the feature off, Skip just dismisses the nudge
and touches nothing. The agenda refreshes in place and a `✓ daily triage
skipped` flash confirms it. (Contrast **Yes**, which is agent-driven because a
real pass involves judgement.)

**Session resume.** Startup restores each saved Manual session's exact native
conversation. Only Main's first launch without a mapping searches recency,
excluding conversations already mapped to Additional sessions. Claude requires
a real conversation in the workspace transcript that no live process holds.
OpenCode asks the configured command for
`session list --format json` in the selected root and resumes only a live,
non-archived, non-deleted root session whose reported directory is that exact
root. If a stale DB row no longer has matching frontend evidence, Brain skips
it and starts a fresh chat with a status-line explanation. Codex resumes when it
still holds the session's rollout on disk, and starts fresh when it does not. If you type `/new` (or `/clear`) inside an agent, or press
`Ctrl+N`, the generic lifecycle bridge atomically records the new root-session
ID and updates that Manual session's exact mapping when the frontend emits its
start event. Brain permits one live TUI per workspace UUID:
a second TUI for the same UUID receives a clear
already-running message, while TUIs for different workspace UUIDs may run at
the same time. If the
candidate is stale, Brain starts a fresh chat and says so in the status line.
See [integrations.md](integrations.md) and
[data-model.md](data-model.md) for saved mappings and scoped native-session locks.

Claude is selected per run with `--claude` / `-cl`; Codex with `--codex` /
`-cx`; OpenCode with `--open-code` / `-oc`; pi with `--pi` / `-pi`. The
selectors may appear before or
after `tasks` and its delegated positionals, stop at `--`, and reject mixed
frontend selection. With no selector, this machine's `default_agent_frontend`
env value decides (`claude` when unset), so `brain env set
default_agent_frontend=codex` makes Codex the default here without changing what
any other machine on the workspace launches.
The adapters use `codex_cmd`, `opencode_cmd`, `pi_cmd`, and `claude_cmd` from
brain env.
Codex
participates in the same frontend/workspace/actor/channel session store but
resumes when the exact session rollout remains on disk and starts fresh when
that rollout is missing. Every
ordinary Brain command refreshes the registry-declared lifecycle artifacts in
all existing configured workspaces before bootstrap, so remote prompts and
completion delivery use the same current protocol. When brain
injects a prompt into an already-open Codex panel, it sends `Tab` as the final
native busy-turn queue key. Claude and OpenCode receive `Enter`. pi receives
`Alt+Enter`, its follow-up queue, delivered once the agent has finished all of
its work; pi treats that key as an ordinary submit when it is idle, so the
common case of injecting a prompt into a waiting panel still just sends it.
Plain `Enter` would instead *steer* a running pi turn, folding Brain's separate
request into whatever pi is already doing. Text and the
adapter-defined final key are one semantic facade operation, so callers never
construct frontend keystrokes.

pi participates in the same session store and resumes when pi still holds a
session file for the exact id Brain chose. Its launch is deliberately hermetic:
`--no-approve` declines project-local pi resources so an unattended panel can
never stop on pi's project-trust prompt, and Brain instead passes exactly what
it needs on the command line: its lifecycle extension
(`-e <root>/.brain/hooks/pi_brain_extension.ts`, which pi loads before trust is
resolved) and its rendered skills (`--skill <root>/.agents/skills`). The user's
global pi configuration, skills, and extensions are untouched. Because pi
identifies a session with `--session-id`, which opens an existing session and
creates a missing one, a fresh and a resumed launch differ only in whether the
session already exists.

Workspace-only launches also resolve portable logical MCP and skill allowlists
against only the selected workspace's machine record. Claude receives selected
MCPs through a cache-local runtime config while preserving the shared login.
Brain reports this selection as strict only when `claude_cmd` is a safely parsed
direct Claude invocation with no conflicting Brain-owned flags; indirect or
shell-ambiguous commands are reported as advisory. Codex receives documented
per-call config overrides, but its inherited
global MCP and skill sources cannot currently be proven excluded. OpenCode
receives Brain-owned `agent.brain`, `default_agent`, selected `brain_ws_*` MCP
entries, and a selected skill path through merged inline configuration, but
inherited global sources also cannot be proven excluded. pi has no MCP
mechanism at all, so every requested MCP is reported `unavailable` there rather
than as guidance the agent might follow; its skill selection, by contrast, is
the one Brain can make exact (`--no-skills` plus the rendered selection), and is
reported `strictly-selected` when `pi_cmd` is a safely parsed direct pi
invocation. Selected skill names are trusted guidance for the other three
frontends. `brain skills status`
labels each requested capability as `strictly-selected`, `advisory-only`, or
`unavailable`, rather than claiming isolation the frontend does not provide.
Unrestricted launches skip capability parsing and remove stale workspace-only
artifacts before using the frontend's ordinary global configuration. TUI
startup therefore ignores malformed `allowed_mcps` or `allowed_skills` values
only in unrestricted mode; it still validates `access_mode` and all live TUI
settings, while workspace-only startup validates the capability lists too.

**Swap the layout.** The palette's "Move brain panel to the left/right"
command flips which side the brain panel sits on; the choice is persisted
(`<workspace-cache>/state.db`), so it sticks across runs. `Alt+H`/`Alt+L`
follow the new layout (always left/right).

**Opening files never closes the shell.** Selecting a file in search opens
it without tearing the shell down (see "The fuzzy picker" below): text files
open in a **new iTerm2 tab**, everything else hands off to the system
`open`. You stay in brain.

## The command palette (`Ctrl-p`)

**Everything `brain` can do is in the command palette**, opened with `Ctrl-p`
from any main view. It is a **modal overlay** on top of whatever you were
doing, so `Esc` (or `Ctrl-c`) just closes it and drops you back where you were;
it does **not** exit `brain`.

Two rules define it:

1. **The palette is the parent set of every command.** Every keyboard shortcut
   has a palette row (see [keybindings.md](keybindings.md)), and plenty of
   commands are palette-only. If `brain` can do it, it is in this list.
2. **The list never changes with what you are looking at.** Task commands are
   there from the brain directory; file commands are there from the tasks view.
   What changes is how each row is *worded*, and what running it does first.

### Named rows and generic rows

A command that needs something to act on (a task, a file, a directory) reads
one of two ways:

- **Named**, when the thing is already highlighted: *Mark T123 as complete*,
  *Defer T123 +7d*, *Create PDF for 'plan.md'*, *Delete 'plan.md'*,
  *Open dir 'projects/atlas'*. Running it acts on exactly that.
- **Generic**, when it isn't: *Mark a task as complete*, *Defer a task +7d*,
  *Create a PDF from a markdown file*, *Delete a file or directory*. Running it
  **asks which one first**, then does exactly what the named row would.

A long filename or path is elided in a named label so one row can't stretch the
modal: a filename keeps its head and its full extension
(`Create PDF for 'really-long-na...md'`), while a directory keeps its bucket
category and drops the middle (`resources/.../final/parts`).

The "ask which one" step is a picker of its own:

- **Which task?** A filterable list of every task (and habit, where the command
  accepts one), matched on ID or name. Habit-only rows never appear for a
  tasks-only command like defer or remove.
- **Which file or directory?** The same fuzzy brain-directory picker the search
  view uses, boxed as a modal. Pick something the command can't use (a directory
  for *Copy a file's path*, a non-markdown file for *Create a PDF*) and `brain`
  says so rather than doing the wrong thing.

`Esc` in either picker abandons the pending command.

### What's in it

- **Brain sessions.** *Message brain* `[^M]` selects and focuses Main,
  launching it if unavailable; *Start new brain session* immediately opens a
  workspace-named Additional manual tab; *Rename session* and *Close a brain
  session* `[^X]` open the all-session pickers; *Start a new conversation in
  this session* `[^N]`; *Show main brain session*, each configured skill-session
  **Run** row, and a **Show** row per open manual or skill tab.
- **Tasks.** *Add task*, *Start*, *Mark as complete* `[^D]`, *Message brain
  about* `[^⇧M]`, *Expand / Collapse notes* `[l]`, *Open link* `[^O]`, *Remove*
  `[^⌫]`, *Reassign*, *Defer +1d / +7d / +14d*, *Filter by assignee*, *Search
  tasks* `[/]`, *Clear the task filters* `[Esc]`, *Reload tasks and habits*
  `[r]`, and a row per sub-view (*Show today's tasks* `[t]`, *MIT* `[m]`,
  *past-due* `[p]`, *this week's* `[w]`, *habits* `[h]`, *the backlog* `[b]`,
  *all tasks* `[a]`).
- **Brain directory.** *Create a new capture note*, *Open a file or directory*
  `[↵]`, *Reveal a directory in Finder* `[^↵]`, *Copy a file's path*, *Copy a
  directory's path*, *Create a PDF from a markdown file* `[^G]`, *Delete a file
  or directory* `[^D]`, the rescope rows (*Search capture* for the unfiled
  in-basket, *Search projects*, *areas*, *resources*, *archive*), *Global
  search* across all five, and *Refresh the brain directory* `[^R]`.
- **Views and layout.** *Show the tasks view* `[^T]`, *Show the brain
  directory* `[^B]`, *Show brain logs*, *Open brain logs as text file*,
  *Copy recent brain logs to clipboard*, *Move brain panel to the left / right*
  (the label names the direction it would move), *Focus the brain panel* `[⌥L]`,
  *Focus the main view* `[⌥H]`, *Next / Previous brain tab* `[⌥]` / `[⌥[`].
- **Workspace.** *Open today's agenda* `[^A]`, *Open habits in browser*,
  *Sync brain now*, *Show sync status*, *Review sync conflicts*, *Enable /
  Disable receiver*, *Show
  receiver server status*, *Show receiver logs*, *Disable / Enable daily triage
  alert*, *Show keyboard shortcuts* `[⌥S]`, and *Quit brain* `[^Q]`.

The only rows a workspace can be missing are the assignment controls (*Add
task*, *Filter by assignee*, *Reassign*), which a single-member workspace has
no use for. That is a property of the workspace, not of what you're looking at.

A direct keystroke, where one exists, does the same thing without opening the
palette: `Ctrl-g` and `Ctrl-d` on an entry open a confirmation modal (see
below); the rest run their action. The list also auto-refreshes after a PDF is
created or an entry is deleted, so the change shows without a manual refresh.

### Driving it

The palette is a filterable text input: typing narrows the rows. Each row's
matchable text includes its 1-based number, and the words may come in any
order, so you can type a digit (`6`), any word from the label (`message`), or
several (`brain message`) and the list narrows to the hits. Navigate with ↑/↓,
`Ctrl-k`/`Ctrl-j`, or `Ctrl-p`/`Ctrl-n` (the selection wraps at both ends);
`Backspace`/`Ctrl-u`/`Ctrl-w` edit the query; `Enter` runs the highlighted row;
`Esc` or `Ctrl-c` closes the overlay and returns you to where you were. The
modal is sized to its widest row rather than a fixed width, and it takes at most
three fifths of the terminal's height: the list scrolls inside that box, keeping
the selection visible and leaving what's behind it readable, and the footer
shows your position (`31/55`) whenever there's more list than box.

## Subcommands

Bare `brain` (no subcommand) opens the shell on the configured startup target. Short-lived
management and reporting commands stay outside the persistent shell.

| Command | Behavior |
| --- | --- |
| `brain` | Open the persistent shell on this machine's `default_tui_view` target (`tasks` unless set, with brain directory substituted when there are no tasks) and the brain panel on this machine's `default_agent_frontend` (Claude unless set). |
| `brain --claude` / `brain -cl` | Open the same shell with Claude in the brain panel, whatever this machine's `default_agent_frontend` says. |
| `brain --codex` / `brain -cx` | Open the same shell with Codex in the brain panel. |
| `brain --open-code` / `brain -oc` | Select the OpenCode brain-panel adapter. Brain launches OpenCode in the selected workspace, passes the initial prompt separately, tracks the OpenCode session ID, and delivers completion through the shared controller lifecycle. Selecting two frontends exits with `🔴 Choose one agent frontend: --claude, --codex, --open-code, or --pi.` |
| `brain --pi` / `brain -pi` | Select the pi brain-panel adapter. Brain launches pi in the selected workspace with the session id it chose, its own lifecycle extension, and Brain's rendered skills, and delivers completion through the shared controller lifecycle. |
| `brain env set default_agent_frontend=<claude\|codex\|opencode\|pi>` | Choose which frontend the brain panel launches on **this machine** when no selector flag is passed. Machine-local, so each machine on a workspace can differ. |
| `brain env set default_tui_view=<tasks\|brain_dir\|brain_llm>` | Choose this machine's TUI startup target. The setting is machine-global across its registered workspaces and never syncs to another machine. |
| `brain --workspace <workspace>` / `brain -w <workspace>` | Select a workspace by canonical name or alias before an ordinary command runs. Omitting it selects the machine default. The option may appear before or after a subcommand or delegated task positional. `--workspace=<workspace>` is equivalent; `--` ends option extraction. |
| `brain tasks [view/date/query] [flags]` | Open the shell on the given tasks view/selector/search. `--claude` / `-cl`, `--codex` / `-cx`, `--open-code` / `-oc`, or `--pi` / `-pi` may be passed before or after `tasks` and its delegated positionals. `--` stops selector extraction. |
| `brain tasks --no-tui …` | Print the resolved task list as plain text (no TUI). |
| `brain tasks complete <id>` | Mark a task or habit complete natively, no TUI. Also re-syncs the day's agenda markdown the completion just invalidated (see [Keeping the day's agenda in sync](#keeping-the-days-agenda-in-sync)). |
| `brain tasks sync-agenda [<id>] [--action done\|defer\|touch] [--date YYYY-MM-DD]` | Re-sync the day's agenda after any task/habit mutation, without mutating anything itself. This is the one implementation of that sync; native completion runs the same code in-process and the bundled `/todo` mutator scripts shell out to it. Omitting the id refreshes only the CSV-derived snapshot sections; `--action` defaults to `touch`, which never edits the plan. |
| `brain tasks add --name <name> --type <type> --priority <p0..p4> [OPTIONS]` | Create a task or habit through native Brain logic, preserving assignment, project/Linear metadata, chunking, validation, and CSV behavior. `--habit` (with `--interval`/`--unit`) creates a recurring habit and accepts `--ideal-time "6:45 AM"` to place it in the habits views' Morning/Afternoon/Evening grouping; `--ideal-time` is rejected for a plain task. Use `--json` for automation; plain output prints each created ID. |
| `brain tasks set <id> [--name\|--due\|--priority\|--status\|--notes\|--project\|--linear-issue\|--duration\|--ideal-time]` | Edit fields on one existing task or habit by absolute value (aliases: `edit`, `update`). Accepts `t123`/`H43`/a unique fuzzy name; `--due` takes `YYYY-MM-DD`, `today`, `tomorrow`, or empty to clear. Deliberately never touches `defer_count` — this is the surface an external tracker mirrors onto, and someone else's reschedule is not the user's slip. A habit row requires `--habit`. Reports each `before → after`; `--json` for automation, and a no-op edit writes nothing. Omitting every field drops a human into an interactive field picker. |
| `brain tasks all --no-tui --linear-issue <ID>` | Find the local task mirroring an issue-tracker identifier (case-insensitive exact match on `linear_issue`). `--linear-issue` is a global filter, so it composes with any view and with `--include-done` / `--include-deferred` to reach closed or parked mirrors. |
| `brain tasks remove <target>... [--habit] [--dependents reject\|unlink\|rewire] [--linked-issue configured\|keep\|cancel] [--dry-run] [--yes] [--expect-plan HASH] [--json]` | Preview or remove an explicit batch (aliases: `rm`, `drop`). Defaults reject surviving dependents and use configured linked-issue policy. Habits require `--habit`; managed triage remains protected. |
| `brain tasks defer <id> <+Nd\|YYYY-MM-DD> [--no-count]` | Push a task out, with the defer penalty: `defer_count` climbs, the `mit` tag is shed, and a `p0` drops to `p1`. A task that is `waiting` or `blocked_by` another defers for free, as does `--no-count`. Later chunks of a chunked task cascade forward only when they would otherwise land before it, and never inherit the penalty. |
| `brain tasks touch <id>` | Bump `last_touched` to today and change nothing else — the chronic-ignore "yes, I still care" acknowledgement. |
| `brain tasks assign <id> <user>` | Hand a task or habit to another portable workspace member. The user ID must name a real member. |
| `brain tasks lint [--fix]` | Check the task automation rules over both CSVs and the task ↔ project links; `--fix` applies what can be applied mechanically. What the check reports is exactly what the fix would do. Exits non-zero when a check finds issues. |
| `brain tasks chronic [--json\|--count]` | List chronically-ignored tasks: not done, not parked, actionable, deadline imminent or absent, and either 21 days untouched, 14 days stuck in progress, or old-thin-and-never-started. |
| `brain tasks stale-waiting [--threshold N] [--json\|--count]` | List tasks stuck in `waiting` longer than N days (7 by default). A row with no `waiting_since` is surfaced regardless — not knowing how long it has waited is itself the problem. |
| `brain tasks linked [--open-only] [--json\|--count]` | List tasks carrying an external issue-tracker link. Brain never contacts the tracker; this is the read a caller reconciles from. |
| `brain tasks streak <name> [status\|mark\|unmark] [--date]` | Count consecutive days on which a named thing happened, and record or forget one. Deliberately generic: brain stores the dates and counts the run; what the name means is the caller's. |
| `brain tasks agenda-pdf [--date]` | Render the day's agenda to `<agenda_dir>/agenda-<date>.pdf` with `--agenda --compact`, stripping HTML comments from a copy first. Automatic refreshes use the same compact density. Unlike the mutation path's regen, this builds one whether or not a PDF already exists — asking for it *is* the request. |
| `brain tasks agenda-appendix --content <file> [--date]` | Bake caller-supplied markdown into the day's agenda as one generic appendix section. Re-running replaces it rather than duplicating; core never discovers the content. |
| `brain backlog` | Review the backlog, stalest first, with how long each has been parked. `--json` for automation. |
| `brain backlog park\|restore <id>` | Park a task indefinitely (schedule cleared, hidden from every active view) or bring one back to `not_started` without a due date. |
| `brain backlog purge [--dry-run\|--report]` | Delete tasks parked for more than six months, leaving a breadcrumb in any project they belonged to. Silent by design. |
| `brain backlog dedupe [--dry-run\|--report]` | Delete parked tasks an active task has already superseded — a near-identical twin created *after* the parking date. Silent by design. |
| `brain habits defer <id> [--occurrences N]` | Skip a habit's next occurrence by advancing its due date one recurrence interval (or N), using the same catch-up maths completion uses. Nothing is marked done. |
| `brain habits cleanup` | Sweep completed habit occurrences older than a week. Managed triage rows are never swept: removing one is a transactional decision. |
| `brain triage state [--mark]` | Report whether today's weekly triage is also this month's monthly one, or record that it has happened. "Monthly triage" is the first weekly pass of a calendar month, so this is one bit of state. |
| `brain contacts [add\|edit\|delete\|list\|find\|get\|fallback]` | The workspace's local contacts book. Bare `brain contacts` lists everyone; `--pretty` prints a table instead of JSON. Ids are `C###`, assigned in sequence and never reused. Resolution takes an id, then an exact name, then a name fragment, and **refuses** rather than guessing when more than one contact matches. |
| `brain project new <slug> --title <t> --priority <p0..p4> [--status] [--due] [--description]` | Scaffold a PARA project: the folder, its full `.METADATA.json`, and a README with the H1 and description — then rebuild `projects-lookup.csv`. Refuses to overwrite an existing project, and refuses a due date that isn't an absolute `YYYY-MM-DD` or `none`. Deciding the namespace, outcome slug, and priority stays with the person; writing the record exactly does not. |
| `brain project set <slug> [--title\|--status\|--priority\|--due]` | Change a project's state. Only the fields you pass move, each is validated, unknown fields in the file are carried through untouched, and the lookup is rebuilt — so there is no way to leave it stale. Reports only what actually changed. |
| `brain project archive <slug>` | Move a project to `archive/projects/<slug>`, keeping its folder name, repointing `.METADATA.json:directory`, and rebuilding the lookup. |
| `brain project show <slug> [--json]` | Describe a project, plus how many of its tasks are open and how many the chronic-ignore sweep flags. When *every* open task has been ignored it says so outright (`died_quietly`): a project whose tasks all went quiet stopped rather than finished, and archiving it should be a decision rather than a way of papering over rot. |
| `brain clean [--dry-run]` | Remove tool byproducts (Finder metadata, Python caches, editor scratch) from the workspace root. Idempotent; the pattern list is conservative and closed. |
| `brain tasks doctor` | Run the state/hook health check, no TUI. |
| `brain tasks search <q>` | Open the shell with an initial search over all tasks. |
| `brain config [list\|get\|set]` | Read or change persistent, portable config (see below). |
| `brain env [list\|get\|set]` | Read or change your machine-local brain env. Bare `brain env` (and `env list`) breaks the whole machine down: machine-global values plus one block per registered workspace. `get`/`set` act on the selected workspace only; use `brain env set name=value` for direct or dotted updates, or omit the assignment to choose a variable interactively. |
| *(any ordinary command)* | Before running, Brain makes the selected workspace usable: it **creates the root directory** when this machine has never had it (`env.json` rides between machines, so registering a workspace on one registers it on all), writes the portable manifest from the UUID the registry already holds, pulls from the configured sync, and seeds PARA + the task/habit CSVs + ID counters when there is nothing to pull. See [Workspace setup on first use](#workspace-setup-on-first-use). |
| `brain workspace list` | List every attached workspace in canonical-name order, including default, root, aliases, local-user readiness, receiver state, and portable access mode when present, **followed by each workspace's required/optional feature health**. Add `-w <name>` to report health for that one workspace only. A workspace that still needs setup renders a one-line note naming its repair command instead of failing the listing. |
| `brain workspace {create\|attach\|rename\|alias add\|alias remove\|default\|remove\|repair\|migrate}` | Manage the schema-v2 registry, portable manifest, and coordinated legacy rollout. Omitted human values prompt on `/dev/tty`; every value also has a noninteractive flag or positional form. |
| `brain sync [--push\|--pull] {setup [--b2-bucket <name> --b2-key-id <id> --b2-app-key <key>] [--adopt-workspace-id <UUID>]\|repair\|status\|conflicts\|restore\|resolve\|protect\|unprotect}` | Manually sync the selected workspace root to its private Backblaze B2 target via `rclone bisync` (see below). Opt-in per workspace: does nothing until `brain sync setup` configures that record, which also binds it to the v2 engine. Setup's dedicated UUID flag is the noninteractive authority for adopting a nonempty manifestless target. `conflicts` takes `--json` for structured output; `resolve <original>...` deletes resolved conflict copies, locally and on the remote. Under protocol 2, `restore` and `conflicts --dismiss` choose a conflict's version instead, and `protect <path> [--owner-pid <pid>]` / `unprotect <path>` keep a file open in an editor from being replaced (see [Under protocol 2](#under-protocol-2-the-v2-engine)). |
| `brain share [<path>] [--expires <duration>] [--json]` | Create a temporary private-bucket download link. Relative paths use cwd; directories become filtered ZIPs. See [Temporary download links](#temporary-download-links). |
| `brain check` | Read-only report of pending sync changes (what a `brain sync` would push/pull), via dry-run `rclone bisync` plus task/habit CSV baseline diffs (see below). |
| `brain reindex [--projects\|--resources\|--tasks]` | Rebuild the derived lookup CSVs (`projects-lookup.csv`, `zotero-lookup.csv`) from the canonical `.METADATA.json` + `notes.md`, and re-apply the task/habit automation rules. Bare `brain reindex` does all three; the flags narrow it. This is the `/organize reindex` and `/todo reindex` operation (see below). |
| `brain persona [show\|list\|get\|set\|edit]` | Read or change one workspace member's persona (identity + tag styles), keyed by portable user ID. Bare `brain persona` runs onboarding when the person at this machine has nothing set, else shows their current values (see below). `brain personalize` is a hidden alias. |
| `brain skills sync [--root <dir>]` | Render + install bundled skills into the selected brain root's `.agents/skills`, then link them into that root's `.claude/skills`, `.codex/skills`, and `.opencode/skills`, and prune skills brain rendered before but no longer produces. `--root` selects a sandbox workspace (see below). |
| `brain skills sync --all-workspaces [--json]` | Repair every registered root independently, including when the default root is unavailable. JSON is one aggregate document; unavailable roots remain pending. |
| `brain logs [FILE] [--copy]` | Open the selected run log in the system text editor, or copy up to its latest 2,000 lines / 256 KiB. Prompts for FILE when omitted. |
| `brain skills status` | Show each selected workspace capability's requested state, machine availability, and separate Claude/Codex/OpenCode/pi enforcement level without printing connection material or credentials. |

After a Brain version update, the first ordinary invocation migrates the core
skills into every registered workspace, even when legacy global skill copies
still exist. Old global files are retained; TUI startup syncs the selected root
before opening the brain panel.
| `brain server {status\|logs}` | Inspect the shared process without starting, stopping, or repairing it (see below). |
| `brain killall` | Stop every running Brain shared server and TUI process on this machine, including receiver-serving server processes. |
| `brain habits` | Open today's habits page. Always available: it reuses whatever is already serving (an open TUI's shared server, or an earlier background one) and elects a background server only when nothing is running. A workspace with no route yet registers a background lease of its own, so `brain habits -w family` works while a `brain` TUI is open. |
| `brain habits kill` | Stop a background habits server. It is rejected while any brain TUI is open. |
| `brain --with-receiver` | Persistently enable receiver ingress for the selected workspace before its TUI lease registers, then open the TUI. |
| `brain config set enable_daily_triage_check=false` | Open the TUI without ever showing the daily-triage startup nudge. Portable config, so every machine on the workspace agrees; the palette still toggles it per session. |
| `brain config set show_hidden_files=true` | Open the brain-directory tree with dotted names showing (dimmed). Portable config; the tree's `.` key and the palette's Show / Hide hidden files row flip it and write it back. |
| `brain receiver {setup\|set\|start\|stop\|status\|url\|email\|phone\|logs}` | Configure receiver providers, persistently enable or disable the selected workspace, inspect intent and live availability, print the provider webhook URLs or configured addresses, or read shared-process logs. No receiver command starts or restarts a process. |
| `brain receiver` | Report this machine's one webhook URL per channel (with the public base URL it is built from), then every registered workspace's receiver details: intent, live TUI/server/accepting state, and the configured email and phone — the addresses that route a message to that workspace. `-w` narrows the workspace blocks to one; the URL block is machine-wide either way. Informational and read-only: an unconfigured value reads `not set` and an unreadable workspace names its repair command rather than failing the whole listing. Provider secrets are never printed. |
| `brain receiver {email\|phone}` | Print the bare address the selected workspace's receiver answers on (`resend_from_email` / `twilio_from_number`), on stdout with no styling, so a script or an agent can read it without parsing a status block. This address is also the **routing key**: it is what selects this workspace out of every workspace sharing the machine's one URL. `-w` picks another workspace. An unset address names the variable and both ways to set it, and exits non-zero. |
| `brain receiver url [--sms\|--email]` | Print the exact webhook URLs to paste into the Twilio/Resend portals. There is **one URL per channel for the whole machine** (`<public-url>/sms`, `<public-url>/email`); nothing in a URL names a workspace, so `-w` cannot change the answer and every workspace's portal gets the same pair. The output says so, alongside the paste-exactly rule. Informational: it reads this machine's machine-global `brain_receiver_public_url`, so it works before receiver ingress is ever enabled or running. Both channels by default. |

`brain tasks mark <id> [as] done` is rewritten to `brain tasks complete <id>`
before clap parses it.

Every run writes brain's diagnostic log to a timestamped file under `/tmp/`.
`--verbose` additionally mirrors that log to stdout and prints the log path at
exit. In the persistent TUI, logs still go to the file but never to stdout;
use the command palette's **Show receiver logs** or **Show brain logs** rows
for a scrollable view that opens at the latest entries. Brain logs use the same
bounded recent window as clipboard export so days-long runs stay readable.
Reopening a row reloads the file. `g` goes to the beginning and `G` to the latest page; `q` or `Ctrl-C`
returns to tasks. The complete command palette remains available in Logs.
**Open brain logs as text file** opens this run's actual file in the system's
text editor, outside the TUI. **Copy recent brain logs to clipboard** copies up
to the latest 2,000 lines and 256 KiB of log content, preceded by the Brain
version, source path, and an explicit notice when older content was omitted.
The excerpt retains chronological order and full diagnostic text within that
window. No finite excerpt guarantees every earlier cause; use the complete
file when the failure predates the copied window.
The equivalent CLI commands are `brain logs FILE` and `brain logs FILE --copy`.
Omitting FILE prompts for the log path on a terminal. They use an explicit file,
so they cannot accidentally export the new CLI invocation's own log.
The log includes command dispatch, normalized
arguments, task CSV paths and mutation results, sync/rclone phases, server
lifecycle decisions, doctor probes, and skill install counts.

### `brain config`

Reads and writes brain's persistent, **portable** config
(`<brain-root>/.config/config.json`) — the values that are right on every
machine (Linear workspace, triage settings, the calendar id, …). Rides whatever
syncs the brain directory.

- `brain config list` (or bare `brain config`) — aligned table of every
  variable, its effective value, and its description, followed by a muted note
  naming the variables another store answers.
- `brain config get <name>` — the effective value of one variable.
- `brain config set <name>=<value>` — set and persist a variable (unknown
  names rejected).

Three variables — `response_email`, `allowed_sms_senders`, and
`allowed_email_senders` — name facts the portable `users.json` roster owns.
`list` and `get` resolve them from that roster first and fall back to
`config.json` only when no portable user answers, so a receiver configured
through `brain receiver setup` reports the addresses it actually accepts
instead of `(unset)`. Only `inbound_allowed` identities count. `set` refuses
all three and names `brain user list`, `brain user add`, and
`brain receiver setup` instead, because writing them to `config.json` would
persist a value nothing enforces.

`config` runs before the `markdown-to-pdf` prerequisite gate, so it always
works even when that tool is missing. See [config.md](config.md) for the schema
and the prerequisite/auto-discovery rules.

### `brain env`

Reads and writes your **machine-local** brain env inside the selected workspace
record in the schema-v2 registry (`$XDG_CONFIG_HOME/brain/env.json`, falling
back to `~/.config/brain/env.json`). These are values that would be *wrong* if
copied to another machine: `markdown_to_pdf_path` (a machine-specific binary path, auto-discovered and
self-healing, and **machine-global**: stored once for the machine rather than per workspace), `claude_cmd`/`codex_cmd` (this machine's functional agent launch commands),
`opencode_cmd` (the machine-local OpenCode launch command),
`default_agent_frontend` (which frontend this machine opens by default),
`default_tui_view` (the machine-global TUI startup target), and the
Backblaze `sync` block (written by `brain sync setup`, below — see
[config.md](config.md) for its fields). Mirrors `brain
config` exactly, over the env store instead:

- `brain env list` (or bare `brain env`) — the **whole-machine env breakdown**,
  the counterpart to `brain workspace list`: the registry path, a **Global**
  block holding every top-level `env.json` key outside `workspaces`
  (`schema_version`, `default_workspace`, and the machine-global `env` values —
  lifted to their bare names, so `markdown_to_pdf_path` reads the way you type
  it), then **one block per registered workspace** (headed like `workspace list`, with `*` on the
  default and `(default)` / `(selected)` labels) listing every declared variable
  — `(unset)` included — plus that workspace's own nested dot-separated paths,
  and finally a **Variables** legend explaining each name once. Every row is
  resolved against its own workspace's root, so no block shows a peer's value;
  `(empty)` marks a value that is set to an empty string, and credentials show
  as `(set)` in every block. See [config.md](config.md) for the layout and the
  redaction rule.
- `brain env get <name>` — the effective value of one variable or nested path,
  such as `sync.b2_bucket`.
- `brain env set <name>=<value>` — set and persist a variable or nested path,
  preserving sibling values. Nested values can be addressed as
  `objName.key1.key2`. Structural fields such as `root`, UUID, aliases,
  local-user selection, receiver enablement, and access policy are rejected.

`env`, like `config`, runs before the `markdown-to-pdf` prerequisite gate.
The registry is never Backblaze-synced (it lives outside every workspace root
on purpose). A legacy flat `root`, the read-only `~/.config/brain-root`
pointer, and `~/brain` are one-time migration inputs; migration creates one
structural `WorkspaceRecord.root`. See
[config.md](config.md) for the full store/schema description and
[data-model.md](data-model.md) for the `sync` block's fields.

### `brain workspace`

Manages the schema-v2 registry at the fixed machine path without going through
the selected record. Canonical names and aliases are trimmed, ASCII
lower-cased selectors that must match `[a-z0-9][a-z0-9_-]*`;
`--workspace/-w` is global and may be placed around nested
subcommands or after a delegated task positional. The long equals form is also
accepted. A `--` option terminator leaves later selector-looking tokens in the
delegated task values.

- `workspace create [--name <name>] [--root <path>]` normalizes the root
  against explicit home/current-directory inputs, creates that requested root,
  writes a strict portable `.config/workspace.json`, and registers that UUID.
  A missing name derives from the root basename;
  the first record becomes default and later creates preserve the current
  default. The complete registry candidate is validated before root creation.
  `RegistryStore` serializes every writer before its load. If persistence
  or later directory creation fails, brain preserves the created manifest and
  never automatically deletes a created path because verification and deletion cannot be coupled atomically
  with the supported safe standard-library API. The structured error preserves
  the original failure as its source and lists only paths this invocation
  created, deepest first, for manual inspection and cleanup. An
  `AlreadyExists` path belongs to the competing actor and is preserved without
  being listed as invocation-created.
- Explicit create, attach, repair and workspace migration complete their
  requested setup once before managed-skill compatibility validates every
  available registered root. Strict identity validation remains required.
  Earlier migration failure prevents setup; later compatibility failure
  reports committed local setup and a nonzero overall outcome, keeping the
  previous machine stamp. Workspace migration retains its complete mapping,
  sync, backup and recovery workflow.
- Automatic managed-skill compatibility tolerates an active installer with a
  bounded thirty-second wait per workspace. It retries only typed install-lock
  contention, validates identity under ownership, and fails startup on expiry.
  Explicit repair and installer/downgrade acquisition retain fail-fast behavior.
- When the selected workspace contains only Brain setup metadata (including
  `.brain/`, `.agents/`, `.claude/`, `.codex/`, and `.opencode/` managed artifacts) and
  empty scaffold directories, the first tasks launch completes initialization
  before loading the task view. It creates the portable config, task and habit
  CSVs, task counters, lookup CSVs, and `capture/`, `projects/`, `areas/`,
  `resources/`, `archive/`, and `tasks/`. A configured workspace sync is completed before
  this check, and a successful initialization is pushed afterward. Any user
  file makes the workspace non-empty, so Brain leaves it untouched.
- `workspace attach [<root>]` requires a strict, compatible manifest, adopts
  its stable workspace UUID, and otherwise leaves the directory unchanged.
  Invalid or colliding identities do not mutate registry bytes or root contents.
- `workspace rename [<workspace>] [<name>]`, `workspace alias add/remove`, and
  `workspace default [<workspace>]` preserve the complete selected record and
  persist through the interprocess registry transaction and atomic-save
  boundaries. Adding an alias
  already present on the same record, including a case-folded equivalent, fails
  without changing registry bytes.
- `workspace alias add [<workspace>] [<alias>]` and
  `workspace alias remove [<workspace>] [<alias>]` are the exact nested alias
  forms shown by clap.
- `workspace remove [<workspace>]` detaches only a non-default registry record.
  It never deletes root, config, cache, sync, or remote data. Choose another
  default first when removing the current default.
- `workspace repair [--manifest] [--local-user-id <id>]` retains the legacy
  manifest and local-ID repair surface. New portable workspaces select an
  existing person with `brain user local <id>`.
- `workspace migrate` explicitly runs or resumes the legacy-to-multi-workspace
  rollout. It creates a UUID-scoped machine-local journal and retained portable
  backup, runs a final legacy semantic sync when configured, maps every
  unresolved sender and canonical `assigned_to` value before mutation, and
  activates task UUID merge identity. After the final sync it reloads config,
  portable users, and assignments before that mapping gate, so newly pulled
  senders or triage policy apply to this run. The schema transition publishes
  current task and habit CSVs, durably establishes their UUID baselines, and
  publishes `tasks/SCHEMA.json` last. It then rebuilds derived data and verifies
  every identity boundary before removing the journal.
  Each mapping question names the legacy phone, email, or assignment value in
  plain English and offers every existing portable person as a numbered row
  before the row that adds someone new; an answer is a row number or an exact
  member ID. Adopting an existing person for an assignment records a rewrite
  instead of inventing a second person for the same human: the cutover moves
  those `assigned_to` rows onto the chosen member inside the same journaled task
  transaction, and the retained backup keeps the pre-rewrite values. A legacy
  assignment value that is not valid lower-case kebab case can only be adopted,
  never kept as a new ID. Synced headless use requires explicit
  `--workspace <workspace>` selection plus
  `--acknowledge-all-machines-updated`; incomplete mapping prints exact
  `brain user ... -w <workspace>` remediation, offering both
  `brain user add` and `brain user reassign` for an unresolved assignment. A failed step reports the
  retained backup and the exact resume command. Every journaled failure is
  resume-only, including a failure before the remote-publication step is
  recorded, because a remote write may have succeeded before the local journal
  update. The retained backup is for forensic or coordinated manual recovery,
  never a one-machine restore while the rollout journal exists.
  Before current-schema publication, migration repairs duplicate `task_uuid`
  values left by older writers. The first row in deterministic tasks-then-
  habits order keeps its UUID; later rows receive workspace-scoped
  deterministic replacements. Resumed verification republishes repaired
  current CSVs and baselines while the migration lock is held, allowing the
  remote copy to converge without manual file edits.
- `workspace list` uses themed semantic tokens and becomes deterministic plain
  text under `NO_COLOR`. Valid portable modes include an honest three-line
  access/enforcement/sandbox status. It then appends the selected workspace's
  redacted requirements matrix. Required availability is distinct from
  optional `off`, `ready`, and `incomplete` feature state. The list path does
  not seed missing modes, repair setup, render skills, create locks, or inspect
  a peer workspace as a fallback. Malformed selected config is reported as
  incomplete rather than guessed as unrestricted. The **task schema** row
  reports whether the workspace declares `tasks/SCHEMA.json`; a workspace
  without it cannot sync, so it renders `incomplete` instead of `ready`.
- The brain panel's title names **the workspace**, not the product:
  `family · Claude`, or `family · Daily triage · Claude` on the triage tab, with
  ` exited` appended when the frontend has stopped. With more than one workspace
  open, the title was the one place that could tell them apart and said `Brain`
  for all of them.
- A workspace Brain creates is seeded with one document, **`AGENTS.md`**:
  shared workspace/actor identity, PARA placement, authorization, naming,
  native-data ownership, capture protection, media/note pairing, link repair,
  cleanup, focused workflow routes, and central response presentation. Canonical
  workflow routes include conditional legacy fallbacks for older installations.
  Generated text has explicit managed-region markers; surrounding text belongs
  to the user. Initialization writes only an absent document and does not seed a
  root that already holds content. It never replaces an existing document.
  Brain seeds no companion `README.md`; existing README files remain intact.
  The authored contract and response sources live in `templates/workspace/`,
  embedded into the binary. See [instruction ownership](config.md#workspace-instruction-ownership)
  for the pure reconciliation model and conflict rules.
- **Crash-recovery journals never leave the machine that wrote them.** Brain's
  multi-file writes (portable users, triage habits, task schema) stage a journal
  plus backup copies inside the workspace, and its setup locks live there too.
  Those artifacts are excluded from sync and never trigger the change-watcher,
  because a journal means "undo this" and is only ever true locally: transferred,
  the next machine to read that file would roll its own copy back to the backup
  and then push the rollback outward, reverting the workspace from one
  interrupted edit.
- Machine-local agent build artifacts inside a workspace (`node_modules/**` and
  `__pycache__/**` at any depth, `*.pyc`, plus
  `.opencode/{package.json,package-lock.json,bun.lock,.gitignore}`)
  are excluded from sync and never trigger the change-watcher. Every machine
  rebuilds them for itself. Brain's `.opencode/plugins/brain.js` bridge is still
  synced.
- A sync whose remote is missing `tasks/SCHEMA.json` **publishes it** rather than
  refusing, provided the remote's task CSVs hold no legacy rows. Remote CSVs that
  genuinely predate the current schema still refuse, naming
  `brain workspace migrate` as the remedy. Whether the remote is legacy is
  decided by what its CSVs contain, never by whether CSV files exist.
- A machine opening a workspace it has never had gets its **task store seeded
  before the first sync** (both CSVs, both id counters, and the schema document),
  because the sync's CSV lane reads them and bisync excludes them. The schema
  document is taken from the remote when it has one, so a customized workspace
  schema reaches every machine; Brain's canonical document is the fallback.
- A machine opening a workspace it has never had, whose remote is already synced,
  **adopts that workspace's portable identity from the remote** and says so
  (`Adopted <name>'s portable identity from the remote`) before its first sync. A
  remote owned by a different workspace UUID is refused without writing anything.
  A remote with no manifest falls back to minting from the registry UUID, which
  is the genuinely-new-workspace case.
- Every workspace is seeded with the canonical `tasks/SCHEMA.json` when it has
  none, on both the empty-workspace and ordinary root-initialization paths, so a
  workspace created before Brain shipped the document repairs itself on the next
  command. An existing document is never overwritten.

For create, attach, remove, and repair, brain collects and validates all missing
values from `/dev/tty` before legacy classification, migration, or mutation.
EOF/cancellation leaves legacy env and pointer bytes, root contents, manifests,
backups, and registry bytes unchanged. Complete flags and positional values do
not open the terminal; after preflight they perform any required migration and
execute normally.

Every ordinary command crosses one readiness gate after selection. A workspace
must have a compatible manifest whose UUID matches the registry. When
`.config/users.json` exists, it must contain at least one portable person and
the machine's `local_user_id` must name one of them. The first interactive
ordinary command creates that first person, optionally collecting receiver
contacts already configured for the workspace, selects the person locally,
and continues. When exactly one person already exists and no local user is set,
any command (interactive **or** headless) silently adopts that sole person as
this machine's local actor and continues, printing a one-line note; a user is
never told to run `brain user local` when there is only one possible choice.
When two or more people exist and none is this machine's, the interactive
prompt **offers the roster** — `Who is this machine?` followed by
`<n>) <id> (<name>)` per member — and takes a row number; an exact ID still
works, and an answer matching neither re-asks instead of ending the command the
user actually ran. So `brain receiver setup` on a shared workspace asks who you
are and carries on rather than sending you off to run `brain user local`.
Headless invocations with a genuinely ambiguous gap never open `/dev/tty`; they
stop with exact `brain user add` and `brain user local` commands. Create and attach remain
registry-only setup operations. For compatibility, an existing workspace with
no `users.json` and a non-empty legacy local ID remains ready and is not
silently migrated only when the ID is already exact lower-case kebab case.
Brain treats that ID as a compatibility actor for the request without writing
portable user data. A malformed nonblank legacy ID stops with an exact
`brain workspace repair --local-user-id` command instead of failing later in
actor bootstrap. Help, version, and hidden internal server execution never
prompt.

Every public command except help and version runs automatic machine migrations
before workspace bootstrap. On upgrade Brain removes superseded global
lifecycle hooks and installs or repairs the workspace-local Claude, Codex, and
OpenCode lifecycle artifacts in every existing configured workspace. Matching
versions reconcile the same target state, so a deleted managed hook comes back
on the next command. Direct Claude and Codex sessions short-circuit Brain-owned
project hooks before Python starts because they lack Brain's launch environment.
Workspace-local compatibility shims keep hook commands
cached by already-running agent processes forwarding to the new generic hooks;
current frontend settings never register those legacy paths. The version stamp
is best-effort during ordinary startup:
if its directory is read-only, idempotent reconciliation repeats next time and
the requested command retains its own diagnostics. `install.sh` detects an existing binary and performs the
same forward transition during upgrade or the registered reverse transition
before downgrade. The installer accepts `--name <command>` to select the binary
filename (default `brain`) and `BIN_DIR` to select its directory (default
`$HOME/.local/bin`). Version detection and migrations use that exact named
binary; repeating the invocation replaces it in place. Help exits before tool
checks or writes. Unknown arguments, missing names, and path-like names are
rejected before installation. The receiver cleanup fence has its own 0.84.8 boundary.
Upgrade reconstructs a missing fence half only from one fully attributed
registration and native-session row that match the durable conversation's
frontend, user, channel, and native binding plus the job's workspace,
conversation, channel, and known cleanup half. Exact acknowledgement repeats
that proof before releasing a complete tuple. Ambiguous or mismatched evidence
fails closed without releasing either unproved resource. Downgrade to 0.84.7 terminalizes
cleanup-pending recovery, preserves the exact cleanup tuple and lock, and makes
the work non-replayable by the older binary. Users do not run a migration
command.

After readiness, the selected workspace and one resolved actor are pinned in
the command context for the invocation's lifetime.
Root-local config and personalization, task paths, reindex scripts, TUI state,
locks, responses, and sync runtime files all derive from it. Two workspace UUIDs
may hold TUIs and run syncs concurrently; a second TUI or sync for the same UUID
is still rejected or coalesced. Changing the machine default affects only a
future invocation. Brain-owned child scripts receive the selected workspace
and immutable actor identity through `BRAIN_WORKSPACE_ID`, `BRAIN_WORKSPACE`,
`BRAIN_ROOT`, `BRAIN_ACTOR_ID`, and `BRAIN_CHANNEL`. Agent panels also receive
`BRAIN_AGENT_KIND`.

The first record becomes the default; later create/attach operations preserve
it. Rename updates the default's canonical name when needed. Changing the
default workspace never changes access mode, UUID, root, local user, receiver
switch, or env. Removing a workspace detaches the machine record only.

The first migrated or created workspace defaults to `unrestricted`; later
created or attached workspaces default to portable `workspace_only`. A selected
valid schema-v2 record is checked before use: missing modes are seeded from its
current default/nondefault status, while valid existing modes are preserved.
Listing or explicitly migrating the registry checks every record. Changing
the machine default cannot rewrite either mode. Every interactive, SMS, email, resumed,
fresh, and daily-triage agent launch snapshots the selected workspace mode from
trusted config. `workspace_only` adds advisory system/developer instructions,
selected-root cwd, and a filtered child environment. The PTY evaluates the
configured frontend command without loading login or interactive shell
profiles, so those profiles cannot restore filtered variables. An initial
prompt uses the adapter's protected prompt argument (an option terminator for
Claude/Codex and one quoted `--prompt` value for OpenCode), so option-looking
user or inbound text stays prompt data. `workspace_only` is advisory prompt
enforcement plus best-effort capability filtering, easy to bypass, and not
tenant isolation. It reduces accidents and naive leakage among trusted users.
Real adversarial or sensitive isolation requires an external OS, VM, machine,
or container boundary. Claude, Codex, OpenCode, and pi continue to use the
user's shared frontend login; selecting a workspace does not create another
identity.
A pure literal-path check can warn about obvious absolute or `~/` paths outside
the root, but paraphrasing, aliases, links, and indirect requests can bypass
it; it is deliberately not a prompt-injection detector.

### `brain user`

Portable members live in `<brain-root>/.config/users.json` and travel with the
workspace. IDs use exact lower-case kebab case and identify people, not devices
or authorization roles. The same person may use the same ID on multiple
computers; machines do not create distinct identities for that person.
`brain user list` shows every member with explicit **Inbound email (user -> brain)**
and **Outbound email (brain -> user)** labels. Disabled identities are labeled separately.
`brain user add` and `brain user update` accept a
display name, repeatable `--phone`/`--email` or
`--add-phone`/`--add-email` values, and `--response-email` for outbound delivery.
The flags and stored keys are unchanged. Creating or updating a user requires
at least one enabled inbound email and one outbound email drawn from that list.
Interactive creation asks for missing inbound emails, then offers a numbered
outbound picker containing only those addresses. Headless creation supplies
both `--email` and `--response-email`; updates can add an inbound email and
select it for outbound delivery in one command. Invalid changes write nothing.
Existing incomplete records remain readable and can be repaired with `user update`.
Migration preflight collects missing email settings interactively or reports
the required user command before writing portable state.

Phones are stored as unambiguous E.164 values; common North American formatting
is accepted only when it can be normalized without guessing. Emails are
trimmed and ASCII-lowercased, with no provider-specific alias rewriting.
Only contacts explicitly marked by the add/update commands are enabled for
inbound identity resolution. An enabled phone or email may identify only one
portable person. First-user setup also collects both email directions, even without an email
receiver configured. A legacy response email migrates to the first
person only when it matches that allowlist; otherwise it remains unresolved
for explicit review.

`brain user reassign [<from>] [<to>]` moves every task and habit assigned to one
raw `assigned_to` value onto an existing portable person. `<from>` is any literal
value found in the task files, including one that was never a portable member
(`me`, a first name, a retired ID); `<to>` must already exist. Interactive
invocations list the assignment values that name nobody in the registry, then
list the members, and accept a row number or an exact value at either prompt. The
reassignment reports how many tasks moved, never adds or removes a person, and
writes nothing when no row matches. Both CSVs are replaced through the same
grouped portable transaction used by removal.

`brain user local [<id>]` selects an existing portable person for this machine.
`brain user remove [<id>]` refuses to remove the last person and scans both
`tasks/tasks.csv` and `tasks/habits.csv` for `assigned_to` (plus the legacy
`assignee` heading). If work is assigned, removal requires
`--reassign-to <existing-id>`. Brain stages and syncs replacement files plus
mode-preserving backups, publishes a portable recovery journal, then installs
assignment files before `users.json`. The workspace UUID-scoped machine lock
serializes this sequence. Ordinary errors restore the complete old generation;
if the process stops after the journal is published, the next portable-user
load performs the same recovery before continuing. Journal removal is the
commit point, after which leftover staging files are safe to clean up.

Task and habit readers temporarily accept the legacy `assignee` heading and
prefer `assigned_to` when both appear. Any later write migrates the heading by
name, preserves the value, and emits only `assigned_to`. New rows default to
the immutable effective actor for the request. An unrelated edit never changes
assignment; `--assigned-to` creation overrides and explicit reassignment must
name a portable workspace member. One-person workspaces keep filling the ID but
hide assignment detail, controls, and filters. Shared workspaces expose those
surfaces without changing the actor default. The task shell resolves this mode
once from the selected workspace's portable registry. Shared task cards show
their assignment, `Ctrl+P` adds **Add task** and **Filter by assignee**, and a
task's `Enter` actions add **Reassign this task**. The filter opens a captive
numbered member picker with an **All assignees** clear row and remains visible
in its own task-header row while active. That live row is the header's only
assignment state; static chips retain other CLI filters but never a stale
startup assignee. Switching members and clearing to
**All assignees** always work from the complete current-view data. Add and reassign hand the interactive choice
to the embedded agent's `/todo` flow; the scripts remain the noninteractive
path. `brain tasks --assigned-to <user-id>` validates the ID against the
selected workspace and initializes the same process-scoped filter used by the
picker; plain output applies the equivalent final filter. A one-person or ready
legacy workspace keeps assignment-specific TUI surfaces hidden, but an explicit
valid startup filter remains recoverable because task-view `Esc` clears it
before quitting.

New task and habit rows also receive immutable UUIDv4 `task_uuid` values.
Commands still locate rows by mutable display `task_id`, then preserve the
matched UUID during completion and edits. A spawned habit occurrence receives
a new UUID while retaining assignment and `system_key`. Deterministic UUIDv5
conversion for legacy rows is activated only by explicit workspace migration.
It requires the rollout-owned last-legacy-sync state, an existing durable
machine-local backup base, and an explicit destination beneath that base.
Existing legacy CSV sync remains keyed by `task_id` until coordinated
migration. The coordinator holds the UUID sync lock from local CSV migration
through remote CSV and baseline publication, with schema metadata last. An
active rollout journal blocks ordinary sync and setup until migration resumes.
The helper rejects backup/workspace path overlap, creates a deep backup
path one component at a time while syncing every actual parent, durably syncs
every exact backup, and journals the three-file replacement so a retry
recovers from failure or interruption at any replacement boundary. Journal
publication errors also remove their temporary file before returning. Once a
coordinator activates schema version 2, sync switches to immutable
`task_uuid` identity while `task_id` remains a mutable display label.

Managed triage habits are a portable per-workspace feature, enabled by
default. Brain identifies its daily and weekly chains with
`brain.triage.daily` and `brain.triage.weekly`, independent of visible names.
TUI startup, task reindex, and a successful explicit `brain sync repair`
restore one open occurrence per enabled chain. Ordinary CLI, TUI, web, and
skill mutation paths refuse to remove, revive, or skip managed rows.
**Completing one is never refused**: being managed means Brain owns the chain's
existence and cadence, not that you may not tick an occurrence off, so
`brain tasks complete`, the TUI's mark-complete, and the habits page all treat a
managed occurrence like any other habit (done today, next one spawned, still
carrying its `system_key`). The triage skill additionally has a narrow
marker-aware helper that completes the chain by `system_key` when it has no id
in hand. Every native
or bundled-script task, habit, and display-counter writer participates in one
workspace UUID-scoped task-store lock. Native acquisition recovers interrupted
managed-triage and removal transactions before reading canonical data. Project
create/set/archive, derived reindex, and both sync publication lanes participate
in that same ownership boundary. Python writers also verify the exact
bytes they read before atomically replacing a CSV, and `/todo remove` uses the
native `brain tasks remove` planner and executor.

`brain config set enable_triage_habits=false` stages config, both task CSVs,
and affected derived references as one recoverable transaction. It removes
open and completed managed history while preserving unmarked similarly named
habits and unrelated transcripts. The startup modal stays suppressed, but
manual daily and weekly triage continue without habit mutation. Re-enabling
creates fresh UUIDs and does not restore history. The grouped journal is bound
to the selected workspace ID and root, accepts only schema-defined live targets
and exact sibling artifacts, and rejects duplicates, symlink ancestors, and
path escapes. Existing live files are replaced atomically from synced staged
files, so readers never observe a missing-file interval.

### `brain reindex`

Rebuilds brain's **derived lookup indexes** from their canonical sources.
The two lookup CSVs are derived, not authored:

- `projects/projects-lookup.csv` — one row per `projects/<name>/.METADATA.json`
  (archived projects excluded); `directory` comes from the filesystem path, so
  a renamed folder is reflected without editing JSON.
- `resources/zotero-lookup.csv` — one row per `resources/**/.METADATA.json` plus
  a scan of the colocated `notes.md` for `has_summary` / `has_other_notes` /
  `annotation_count`. Resource metadata is heterogeneous (a numeric or string
  `year`, an `item_type` or `type` key, optional/`null` fields), so parsing
  coerces defensively rather than dropping records.

`brain reindex` (bare) rebuilds both CSVs and re-applies the task/habit rules;
`--projects` / `--resources` / `--tasks` narrow the run. The `--tasks` half
shells out to the shared `/todo` rule scripts with the selected root in
`BRAIN_ROOT`, so non-default workspaces are reindexed in place.
Output is LF-terminated, matching brain's other CSVs. This is the operation the
`/organize reindex` and `/todo reindex` skill rows invoke.

### `brain sync`

Manual, bidirectional cross-machine sync of the selected workspace root to a
private Backblaze B2 bucket, via `rclone bisync`. Sync
is **opt-in**: with no configured `sync` block (see [config.md](config.md)),
`brain sync`, `brain sync repair`, `brain sync status`, and `brain check` print a
plain explanation that cloud sync is not set up yet and end with the exact next
command: `brain sync setup`. These commands create the configured brain root on
demand if it does not exist yet; `brain env` does not create it because env
configuration lives outside the brain root.

During a configured run, sync prints the current phase as it proceeds: the
workspace-scoped lock, local manifest validation, remote identity probe,
comparison and selected direction, rclone's live file progress, task/habit CSV
merge, and journal write. If `rclone` is missing, it stops before remote work
and prints two clearly labeled installation choices: the Homebrew command
(`brew install rclone`) or the official installer command.
If a rollout journal is active, ordinary sync refuses immediately after taking
the UUID lock and directs the user to resume `brain workspace migrate`.

- `brain sync` (bare) — bidirectional sync; a same-file conflict is resolved
  by newest edit.
- `brain sync --push` — upload local additions and edits with a one-way,
  non-deleting `rclone copy --update`. It never downloads remote-only files;
  deletions reconcile during a later bidirectional or pull-biased sync.
- `brain sync --pull` — biases this run remote-wins on a same-file conflict.
- `brain sync setup` — the first command for a machine that has not enabled
  cloud sync yet. It says that it is enabling cloud sync on this machine, then
  runs a guided walkthrough. It first asks *"do you already have
  a Backblaze private bucket to connect to?"*; answering no prints a step-by-step
  guide to creating one (private bucket, Default Encryption **enabled**, Object
  Lock **disabled**, and a bucket-scoped application key) and waits for you before
  continuing. Then it collects the B2 bucket + credentials (writes the `sync`
  block into **brain env**, not brain config, see [config.md](config.md)).
  `--b2-bucket`, `--b2-key-id` and `--b2-app-key` give those values as flags:
  a value given as a flag is not asked for, and with all three no question is
  asked. Without a terminal, a value not given comes from the existing `sync`
  block, and setup fails naming the flags when one is still missing. The
  bucket must already exist and be reachable. Setup validates the selected
  workspace's existing local manifest and probes remote
  `.config/workspace.json`. It displays the local canonical workspace name and
  UUID, configured remote target, observed remote status, and remote UUID when
  a compatible manifest supplied one. A matching identity proceeds; an empty
  remote first receives an append-only exact-manifest claim under the selected
  UUID. Publishing a new claim is a staging attempt only: setup stops before
  canonical publication or credential persistence and asks the user to retry.
  A retry enumerates and validates the durable claim set, deterministically
  elects one UUID, and only the winner may publish and read back the canonical
  manifest. This two-phase rule remains safe when object copy is not atomic and
  a lower competing UUID arrives after another claim. A nonempty
  manifestless remote requires an explicit `y`/`yes` confirmation, or
  `--adopt-workspace-id <UUID>` with the exact selected UUID for noninteractive
  authorization. A generic `--yes` does not authorize adoption. Mismatched,
  malformed, incompatible, and present-but-unreadable remote manifests remain
  hard refusals. Every authorized initialization or adoption publishes and
  verifies the manifest before credentials or any other remote data are written.
  Setup then binds the workspace to the v2 engine (see
  [Under protocol 2](#under-protocol-2-the-v2-engine)): it merges the
  credentials into the existing `sync` block, keeping every other key, sets
  `"protocol": 2` and `v2_path` (`brain-sync-v2` unless one is set), stops
  the workspace's live sync runner so the next one reads the new block, and
  follows one sync through a fresh runner, which creates the store in an
  empty bucket or joins the one already there. When that sync fails (for
  example because the store belongs to another workspace UUID, which the
  error names along with this one), setup puts the previous `sync` block back
  and stops the runner it started. A workspace still on the legacy engine is
  rebound under its UUID sync lock, so no legacy sync runs meanwhile; a
  workspace already on the v2 engine takes no sync lock and never fails with
  "another sync owns this workspace". If a workspace migration journal is
  active, setup refuses before remote identity work.
- `brain sync repair` — (re-)establish the bisync baseline for a machine that
  already has `sync` env configured. A normal sync automatically performs this
  narrow repair when rclone reports a missing check-access marker, announcing
  that it is running the repair and why. Use this command directly for an
  explicit repair or when rclone reports another baseline problem. It
  recreates the `RCLONE_TEST` marker on both sides before the resync. It does
  **not** collect Backblaze credentials or enable cloud sync; if it is run
  before setup, brain explains that `brain sync setup` must come first.
- `brain sync status` — if a sync is running right now (in a detached
  background process or another shell), a `syncing now: <dir> · started … ·
  pid …` line first; then the last completed run (from the local sync
  journal), the startup-pull/change-push/message-pull policy (with the
  watcher's debounce window shown as `(3000ms debounce)`), and the count of
  open conflicts.
- `brain sync conflicts` — list open conflict copies using the same strict
  friendly-name parser as the structured form. `--json` emits those same
  groups as JSON (one object per canonical original, its
  `original_exists` flag, and its `copies` with `host`/`date`/`modified`/
  `bytes`) instead of the themed line-list — meant for agents/skills to
  consume, e.g. the `/brain-sync resolve-conflicts` skill.
- `brain sync resolve <original> [...]` — after you've merged a conflict back
  into its canonical file, safely delete that original's leftover conflict
  copies (never the canonical itself). Refuses (and deletes nothing) if the
  named original doesn't exist — merge into it first. Bare `brain sync
  resolve` (no arguments) drops into an interactive picker over the currently
  open conflict groups. Deletion only: it never runs a sync itself.
  - **Both sides.** rclone writes the losing copy on the local root *and* the
    remote, and both conflict-name patterns are sync excludes, so a normal
    `brain sync` can neither remove the remote object nor bring it down.
    `resolve` therefore also deletes that original's loser objects from the
    remote (matching rclone's raw `<original>.__brainconflict__<N>` names,
    which only the local side ever gets renamed away from), reporting them as
    `(removed 1 copy, 1 remote object)`. It still never runs a sync, and never
    touches anything but that original's losers. With no remote configured, or
    no `rclone` installed, it quietly stays local-only. A remote it *cannot
    reach* is reported as `could not check the remote` rather than passed off
    as clean.
  - Because the remote half is independent of the local half, resolving an
    original whose local copy is already gone still collects the remote orphan
    (`resolved X (no local copies, 1 remote object)`) — which is how a conflict
    resolved by an older brain, or by another machine, gets cleaned up.
  - *Caveat:* a conflict copy is recognized purely by its
    `name (conflict <host> <YYYY-MM-DD>).ext` shape, so a genuine file you
    happened to name exactly that way is indistinguishable from a real
    conflict copy — `conflicts`/`resolve` would treat it as one. Don't hand-name
    files in that pattern.

Like `config`/`env`/`persona`/`skills`, `sync` is dispatched **before**
the `markdown-to-pdf` prerequisite gate, so it always works even when that
tool is missing.

**Live progress.** A running sync is no longer a silent block. Before any slow
work begins, brain prints the sync mode, local root, remote target, and the
plain-English plan. It then announces lock coordination, local manifest
validation, the remote identity probe, safety-marker check, rclone handoff,
task/habit CSV merge, and journal write before each phase starts. During the
rclone phase, file progress streams to the terminal live, with a one-line
update roughly every 10 seconds (files/bytes transferred, percent complete,
transfer rate and ETA). This is useful on the first sync of a large brain,
which can take a while.

Every sync (foreground or background) mirrors that same progress to a machine-
local log (`<workspace-cache>/sync/current.log`) and records a small `current.json`
"a sync is in progress" marker while it runs. That is how a background sync
stays observable without ever printing to a terminal: `brain sync status` reads
the marker, and a `brain sync` run started while another sync is already going
**attaches and follows** that live log to completion instead of starting a
second sync or erroring (Ctrl-C stops watching; the sync keeps running).
The marker, log, journal, lock, rclone workdir, and task/habit baselines all
belong to the selected workspace UUID. A status or follower invocation cannot
read another workspace's current run or history, and two different workspaces
may hold their sync locks concurrently.

**Never renders into the TUI.** Automatic syncs run in a **separate detached
process**, never on a thread inside the persistent shell, so their output can
never bleed over the TUI. (This is also why quitting the shell can't interrupt a
sync — see below.)

**Crash-safe / resumable.** brain owns rclone's bisync working directory
(`<workspace-cache>/sync/bisync`) rather than leaving it at rclone's default. Since
brain's workspace lock already serializes that workspace's syncs, any leftover rclone lock
file in that workdir is necessarily from a dead, interrupted run (a quit shell,
a powered-off machine), so brain reaps it before each run. If an interrupted run
left the baseline listings unusable, the next sync detects it and self-heals
with a one-time resync automatically — you never have to know a sync was
interrupted, and turning off the machine mid-sync never leaves a stuck state.

**Automatic sync (startup pull / periodic pull / change push / receiver
freshness / receiver completion push).** A configured shell checks for remote
changes every five minutes in addition to reacting to local and receiver
events. There is no exit sync.

Every trigger below spawns a **detached background `brain sync` process** (with
the canonical `--workspace <workspace>` plus `--if-idle`, so changing the machine
default cannot redirect it and an alias is never propagated). The child also
carries the selected UUID in `BRAIN_WORKSPACE_ID`; bootstrap refuses to run if
that expected UUID disagrees with the selected registry record. None runs a
sync on a thread inside the shell. The shell never waits on, and can never be
interrupted by, the network.

- **On start.** Opening any sync-configured shell always kicks a pull-biased
  background sync so local state catches up with the remote. The first frame
  renders immediately, while the footer shows that sync is active.
- **Every five minutes while open.** Each sync-configured shell starts a small
  timer that launches a pull-biased background sync every five minutes. The
  workspace lock coalesces timers from multiple shells, so a long-running main
  or receiver TUI cannot remain stale indefinitely.
- **Live watcher (`sync.watch`).** While the shell is open, a filesystem
  watcher starts a one-way, non-deleting upload after edits under the brain
  root settle (`debounce_ms`, default 3000ms). A burst coalesces into one push.
  It does not download remote files, write task CSV merges back locally, or
  advance the downstream freshness timestamp, so it cannot create a
  self-triggering sync loop. Each live TUI owns one watcher for its immutable
  workspace context. Closing it stops only that watcher, without affecting a
  peer workspace's watcher.
- **Before receiver work.** Before an inbound SMS/email starts LLM work, brain
  checks the latest successful downstream journal row. If it is more than two
  hours old (or missing), brain queues the message, starts a pull, shows
  `syncing brain before receiver message` in the footer, and dispatches only
  after that sync completes. This gate lives at the exact live TUI job-consumption
  boundary, so it delays only that workspace's queued job; the shared server
  does not own it. This is a threshold check at message time, not a two-hour
  timer. Launch detection and retries are finite: brain polls at 250ms, allows
  five seconds for a pull to appear, and tries at most three launches before
  continuing with local state and a visible warning.
  **Under protocol 2** there is no two-hour rule and no gate on a running sync.
  When a live TUI claims a message, it asks the sync runner for one remote
  check (a `Discover` request) and starts the work as soon as that check has
  finished with nothing left to apply, or after three seconds, whichever comes
  first, on whatever is on disk then. A request the runner cannot record starts
  the work at once. No flash or footer line is shown; one log line says which
  way it went.
- **After receiver work.** A completed receiver turn immediately starts a
  push, so files or task rows created by the agent do not wait for the watcher.
  A request to add, create, capture, remember, or track a task is explicitly
  treated as task capture, unless the sender also asks Brain to perform it now.
  Under protocol 2 the turn instead asks the runner to publish (a `Publish`
  request with no paths, so it reconciles); a request that cannot be recorded
  is logged and never holds up the cleanup, since the runner's own capture still
  finds the changes. Every successful downstream sync also reloads the live TUI's task state, so
  newly pulled task rows appear without a manual refresh.

All five are journalled like manual syncs and **coalesce** through a
workspace-UUID lock: concurrent triggers (startup + watcher + receiver gate + a second shell + a
manual `brain sync`) never run two rclone syncs for the same workspace at once.
Different workspaces may sync concurrently. A redundant background
trigger exits silently; a user-run `brain sync` instead *follows* the in-flight
one. All are best-effort: a held lock, an unconfigured brain, or a spawn
failure never crashes the shell. With no configured `sync` block, no automatic
sync runs. `brain sync status` and the command palette's **Show sync status**
action report whether a sync is active.

**The daily-triage nudge waits for the startup sync.** Today's triage may have
been done or skipped on another machine, and that only reaches this machine's
`habits.csv` once the startup sync lands. So on a sync-configured machine,
brain does **not** show the triage modal at open: the shell is usable
immediately, with no modal to dismiss. It waits for the startup sync to finish,
reloads the synced tasks/habits, and only *then* shows the "run today's triage?"
modal — and only if triage is still not done for today. If another machine
already handled it, no modal ever appears. If Help, a palette, or another
captive overlay is open when the sync finishes, Brain keeps the refreshed
decision pending and shows the triage modal as soon as that overlay closes.
With sync unconfigured, the check runs immediately at open as before. Under
protocol 2 the wait is bounded: the nudge is evaluated once a remote check that
finished after the shell opened has nothing left to apply, or after five
seconds, whichever comes first (see "Under protocol 2" above).

**The nudge never waits for the sync.** It is evaluated as soon as the shell
opens, so on a sync-configured workspace it appears immediately rather than after
a pull completes. The post-sync refresh then *reconciles* it: if the synced habits
show today's triage was already completed (on another machine, or by someone else
on a shared workspace) while the nudge is still on screen, Brain withdraws it and
flashes "daily triage was already done on another machine" instead of leaving a
question that has already been answered. If the sync instead reveals outstanding
triage and no nudge is up, it raises one.

**Opting out.** Setting `enable_daily_triage_check=false`
(`brain config set enable_daily_triage_check=false`, portable config that rides
the workspace to every machine) suppresses only the alert. Every shell launched
against the workspace starts with the nudge disabled until the value is set back
to `true`. Brain still arms the post-sync refresh gate, then
strictly reloads portable config, reconciles managed triage policy, and reloads
the task tables after a clean startup sync; it skips only the modal check. The
modal cannot open while suppression remains enabled for the running process.
Mid-session, the command palette's **Disable/Enable daily triage
alert** toggle flips the same state *and saves it*, so a long-running TUI that
spans several days can suppress or restore the nudge without a restart, and the
answer sticks. A failed config write is reported and the running session still
honors the flip. If the
palette restores the alert while startup sync is still pending, Brain defers
the check until synced config, managed policy, and tasks have refreshed. To
disable the nudge permanently instead, clear the `daily_triage_name_pattern`
config variable.

#### Migrating a machine to sync

A short runbook for bringing sync online: once for a new bucket, then once
per machine you want to join it.

1. **One-time: create the bucket.** Before the first machine can connect,
   someone creates a private Backblaze B2 bucket to sync to — Default
   Encryption **enabled** (B2 manages the keys), Object Lock **disabled**, and
   a bucket-scoped application key. This step happens in the Backblaze
   console, outside brain; if you tell `brain sync setup` (below) you don't
   have a bucket yet, it walks you through creating one and waits for you to
   finish before continuing.
2. **Per machine: `brain sync setup`.** On every machine you want on sync —
   including the one that just made the bucket — run `brain sync setup`. It
   confirms `rclone` is installed, collects the B2 bucket name and the
   application key/keyID (either from a bucket you already have, or the
   walkthrough from step 1), writes the `sync` block into that machine's
   `~/.config/brain/env.json` (see [`brain env`](#brain-env) above — this is
   machine-local and never rides into the bucket itself), binds it to the v2
   engine (`"protocol": 2`), and has the workspace's sync runner create the
   store in an empty bucket or join the one already there. A joining machine
   whose files already match the store downloads nothing and reports no
   conflicts; on a brand-new machine with an empty selected root, the join
   brings down everything already in the bucket. Each value can be given as
   a flag (`--b2-bucket`, `--b2-key-id`, `--b2-app-key`); without a terminal,
   values not given as flags come from the existing `sync` block, and setup
   names the flags when one is still missing. If the selected target already
   contains legacy data but no workspace manifest, review the identity summary
   and confirm the adoption. Automation must pass `--adopt-workspace-id <UUID>`
   with the exact local UUID; `--yes` alone is insufficient. On a bucket with
   no manifest yet, the first run stages this workspace's ownership claim and
   asks to be run again; the second run elects it.
3. **Verify the runner.** Run `brain sync status` and confirm it reports
   protocol 2, the runner, and when it last checked the remote.
   Auto-sync is on by default the moment `brain sync setup` finishes — you
   don't need to flip anything else on.
4. **Env auto-migration.** Before a valid schema-v2 registry exists, the legacy
   `~/.config/brain-root` pointer and
   `config.json`'s `markdown_to_pdf_path` are migrated into
   `~/.config/brain/env.json` during the one-time migration path. Once the
   registry is valid, ordinary commands never consult legacy root/config input.
   Migration is a no-op on a brand-new machine with no legacy pointer or config —
   see [`brain env`](#brain-env) above. No manual step needed; it happens
   quietly, before `sync setup` even starts.
5. **Confirm it actually works, across two machines:**
   - An edit, add, or delete on machine A shows up on machine B after each
     machine's next `brain sync` (or automatically, once the triggers above
     are live).
   - `tasks.csv` and `habits.csv` merge silently — editing or completing
     different tasks on both machines keeps both changes.
   - Editing the *same* prose file on both machines at once (before either
     syncs) leaves the newer version current on both and the older one
     listed by `brain sync conflicts`, to restore or dismiss (see
     [Under protocol 2](#under-protocol-2-the-v2-engine)).

Once these five steps check out, the machine is fully onboarded: sync runs
itself from here via the triggers in the previous section.

**A machine already syncing with the legacy engine** needs no step at all.
Installing Brain 0.112.0 or later binds every workspace whose `sync` block is
enabled and complete to the v2 engine on the next command, offline: it adds
`"protocol": 2` and `v2_path`, and the store's `/<v2_path>/**` to `exclude`.
The workspace's runner then builds the store from the legacy bucket, or joins
the one another Mac built, as ordinary background sync work. Sync both Macs
with the legacy engine before upgrading, so the join finds no differences.
Building the store (genesis) first raises the bucket's workspace manifest to
require Brain 0.112.0, so a Mac still on an older Brain refuses to sync
instead of mixing engines, and keeps the original manifest for a downgrade.
It uploads nothing the bucket already holds: a file whose legacy copy has the
same size and SHA-1 (or, without a SHA-1, the same modification time) is
copied inside the bucket instead, and each copy is checked before it counts;
one whose legacy file changed meanwhile is uploaded. Notes and tasks reach the store first;
large files follow in their own lane. Nothing else in the legacy files is
changed. A runner that stops part way resumes where it left off. While it
runs, `brain sync status -w <workspace>` shows a `Migration` row with how
many files are in place and how many were copied or uploaded, and a summary
once the store is built; `<workspace-cache>/sync-v2/migration-report.json`
holds the full report.
Before building or joining the store, Brain tidies the conflict copies the
legacy engine left (`name (conflict <host> <date>).ext` and
`name.__brainconflict__<n>`), once per Mac: a copy whose original beside it
holds exactly the same bytes is deleted, and every other copy, one that
differs, has no original or cannot be read, is kept as an ordinary file
that now syncs to the other Mac like any other. Nothing is deleted unless
the comparison found the bytes equal, and symlinks are never followed. The
`Migration` row counts both; the report lists each kept copy's path.
Joining the store on the second Mac changes nothing in the bucket but that
Mac's own changes, and downloads nothing it already holds: a file with the
same bytes as the store's is adopted as it is, a file only the store has is
installed (never treated as deleted here), and a file only this Mac has is
published as new. A file that differs keeps both versions: the one modified
last is current on both Macs and the other can be restored. The task and
habit tables are merged per field against the version both Macs last
synced with the legacy engine (its baseline on this Mac): a field this Mac
changed since then is kept, a field it did not change takes the other
Mac's value, a task either Mac deleted since then stays deleted, and a task
either Mac added is kept. Only a field both Macs changed keeps both
versions, the newer one current. Without that baseline (a Mac that never
synced with the legacy engine) every differing field counts as this Mac's,
the table changed last wins it, and a task only this Mac had comes back
even if the other Mac had deleted it; syncing with the legacy engine first
avoids that. `brain sync status -w <workspace>` shows how many
files were adopted, installed, published and found differing (and which side
was newer), how many tasks existed only on this Mac, and, when any differ,
points at `brain sync conflicts -w <workspace>`. A
block that already has a `protocol` key keeps it, so `"protocol": 1` keeps a
workspace on the legacy engine by hand (it still gains the exclude).
Downgrading Brain below 0.112.0 reverses the binding: the installer stops each
runner, writes the legacy workspace manifest saved in the store back to the
bucket, and removes `protocol` and `v2_path`; the exclude and the local
engine state stay, and upgrading again binds the same store and raises the
bucket's manifest again on the runner's next start. A workspace that `brain
sync setup` created under the new engine was never synced by the legacy one:
it is unbound with its bucket untouched, and an older Brain cannot sync it.
The downgrade needs the network for each manifest. Each workspace returns on
its own: one whose remote cannot be read, or whose write fails, stays on the
new engine and the others still return; the message names it with the
reason and the workspaces already returned, so fix it and run the downgrade
again. Upgrades and downgrades apply to every Mac together: a Mac on v2 and a
Mac on the legacy engine share no data path. Upgrade the second Mac only once
the first Mac's status shows the store built, and see "Rollout order" in
`docs/sync-engine.md` before a rollback or a `"protocol": 1` pin.

**Optional: syncing your own env.json.** `brain` itself doesn't care how
`~/.config/brain/env.json` gets onto a machine — it just reads a standard XDG
config file. If you want to skip re-running `brain sync setup` by hand on
every new machine, you can track that file privately in your own dotfiles
repo (or similar) and let it carry your bucket + credentials across your
machines. This is entirely optional and outside brain's own sync mechanism.

#### Under protocol 2 (the v2 engine)

A workspace whose `sync` block says `"protocol": 2` (see
[config.md](config.md); setup and, from 0.112.0, the startup migration bind
it) syncs through a background runner per workspace
(see [sync-engine.md](sync-engine.md)). `brain sync` never becomes that
runner: it records a request, starts a detached runner when none is alive,
and follows the request.

- `brain sync` asks for a full pass: a stat-only check of local changes,
  publish, a check of the remote, and installs. `--push` asks for the local
  half only (check local changes and publish), `--pull` for the remote half
  only (check the remote and install). Neither direction ever overrides
  newest-wins; the runner keeps checking the remote in the background
  either way.
- `--if-idle` records the request and returns at once; the runner carries it
  out in the background. Requests always coalesce.
- `--confirm-deletes` publishes the deletions the delete guard held back (a
  pass that would delete more than ten files or rows and more than
  `max_delete_percent` of the workspace).
- It prints one themed line on stderr as each phase begins (checking local
  changes, uploading with a file count and size, checking the remote,
  applying with a count), a progress line at most every 10 s during a long
  transfer, then a summary: revisions published, files applied, paths not
  syncing, conflicts. Stdout stays empty.
- It exits 0 when the request is done. When a pass fails it prints the error
  and that the runner keeps retrying in the background, and exits 1; the
  change still arrives once the remote is reachable, with no further command.
  Ctrl-C stops the following, never the sync.
- `brain sync status` prints the protocol, whether a runner is alive, its
  phase, how long ago it last checked the remote, published and applied,
  revisions waiting to publish, each path that is not syncing with its reason
  (the first 10, then a count), protected paths with their owners, conflicts with the command
  that reviews them, and the transfers in flight. It is read-only: it starts
  no runner and creates no file.
- `brain sync setup` stops a live runner, writes the new block, and follows
  one sync through a fresh runner: the store's `format.json` is created in an
  empty bucket, or checked to name this workspace when it is there. A
  joining Mac whose files already match the store adopts them with no new
  revision and no download. A store of another workspace UUID is refused,
  naming both UUIDs, and the previous block is put back, still excluding
  the store's prefix so a legacy sync never downloads it.
- `brain sync repair` (and the hidden `init`) asks for a full pass followed by
  a remote consistency check: every stream's segments cover what this Mac
  read, this Mac's head is not behind its durable segments (it is written
  again when it is), and every current file's object exists. A missing object
  whose bytes are on this Mac is uploaded again; any other is reported with
  the hint to run repair on a Mac that still has the file.
- **Conflicts.** When two Macs change the same file, task field, row or
  metadata key without seeing each other's change, the newest version is
  current on every Mac and the others stay restorable. No conflict files are
  written. Every value below has a flag; a missing one is asked for in a
  guided picker on a terminal, and without a terminal the command fails and
  names the flag.
  - `brain sync conflicts [<path>] [--row <key> [--field <name>] | --key
    <name>]` lists each conflict: its path, and for a cell its row and field
    or key; the current version with its time and Mac; each restorable
    version with a 12-digit revision id. It reads the ledger read-only.
  - `brain sync conflicts --json` prints `{"version":2,"conflicts":[…]}` (see
    [data-model.md](data-model.md)); the legacy output is a bare array, so a
    reader branches on `version`.
  - `brain sync restore <path> [--revision <id>] [--row <key> --field <name>]
    [--key <name>]` makes a losing version current again on every Mac. The
    revision is a full id or a unique prefix, and may be omitted when the
    conflict has one restorable version. With values missing on a terminal it
    lets you choose the conflict and the version, then confirm.
  - `brain sync conflicts --dismiss <path>` (with the same cell flags) keeps
    the current versions and closes the conflicts on every Mac; `--dismiss
    --all` closes every one; `--dismiss` alone picks one on a terminal.
  - `brain sync resolve` walks each conflict on a terminal, offering restore
    or dismiss, then asks to apply the choices. `brain sync resolve <path>…`
    dismisses those paths' conflicts.
  - Restoring and dismissing are requests the runner serves, so only one
    process writes revisions. The command then follows a sync, so it returns
    once the chosen version is on disk here and published, and reports the
    conflicts left.
  - Each choice names the current version it was made against, and the
    runner refuses it, changing nothing, when the conflict closed or another
    version became current since (`the current version of <path> changed since
    it was reviewed …`). The command fills that in from its own listing; a
    script that reviewed `conflicts --json` first passes the winner's revision
    with `--winner <id>` (full or a unique prefix) on `restore`, or on
    `conflicts --dismiss` naming one conflict, so its choice is checked
    against what it reviewed.
- **In the TUI.** The shell holds the runner open for as long as it runs
  and asks for one remote check as it opens; it starts no legacy watcher,
  periodic pull or startup pull, because the runner owns those jobs. Quitting
  drops that hold and starts nothing; the runner exits on its own once idle.
  The footer reads the runner's status at most every 500 ms: `↻ syncing:
  <phase>` (with a file count and size when known) while a pass runs, and a
  standing warning for a retrying pass (`⚠ sync retrying: <error>`), open
  conflicts (`⚠ 2 sync conflicts`) and paths that are not syncing (`⚠ 1 file
  not syncing`; paths protected while open in an editor are not counted).
  Idle with nothing to report shows nothing. While the shell holds the runner
  open one should always be alive; when none is (it crashed, or failed to
  start) and revisions wait to publish or the shell's task tables changed
  since the last read, the footer warns `⚠ sync stopped with 3 changes
  waiting` and the shell records one `Sync` request, which starts a runner
  (naming the task tables after an edit), at most every 30 s.
  The task tables reload whenever
  the runner installed something (its apply generation rose), which can
  happen during a long upload. **Sync brain now** records a `Sync` request
  and returns; **Show sync status** shows the `brain sync status` report,
  re-read every frame. **Review sync conflicts** opens a captive overlay
  listing each conflict: `j`/`k` move, `Enter` shows its versions, `r`
  restores another version (at once when there is only one), `d` keeps the
  current version, `Esc` closes (or goes back from the versions). A choice
  records the same `Restore` or `Dismiss` request as `brain sync restore` and
  `brain sync conflicts --dismiss`, naming the current version on screen,
  then a `Sync`, and returns without waiting. The overlay says the choice is
  waiting for the sync runner and takes no other choice until the runner has
  served it: a served choice drops its conflict (the overlay closes when none
  is left), and a refused one, for example because another version became
  current meanwhile, keeps the conflict, shows the reason at the top and
  re-reads the list. A long list scrolls with the selection. On a legacy workspace
  the row points at `brain sync resolve`. The daily-triage nudge waits for a
  remote check that finished after the shell opened with nothing left to
  apply, or five seconds, whichever comes first.
- **Editor protection.** A file open in an editor is never replaced by an
  incoming change. Its own edits still capture and publish as usual; the
  incoming change waits as a `protected` path in `brain sync status` and is
  resolved once the protection ends: the newer version is current and the
  other stays restorable as a conflict.
  - `brain sync protect <path> [--owner-pid <pid>]` protects one file. The
    path is relative to the workspace root (an absolute path inside it works
    too). With `--owner-pid` the protection lasts while that process runs,
    judged by its start time so a reused process ID never keeps it; without
    it, until `brain sync unprotect <path>`, which then asks the runner to
    apply the waiting change. Without a path on a terminal each asks for one;
    without a terminal it fails and names the argument. A legacy workspace
    refuses both.
  - On a protocol 2 workspace, a text file the TUI opens in a new iTerm2 tab
    protects itself: the tab's shell runs `brain -w <workspace> sync protect
    --owner-pid $$ <file>`, then `exec`s the editor with the same process ID,
    so the protection ends when the editor exits (the tab closes with it).
    The runner looks at every process protection every 5 s and before each
    pass. A file handed to the system opener is not protected.
  - The palette's **Protect file from sync** and **Stop protecting file** act
    on the highlighted brain-directory file, or ask which file first.
  - `brain sync status` lists each protected path with its owner (`protected
    by hand`, `open in an editor (pid N)`) and whether a change waits for it.
- `setup` is not served under protocol 2 yet (plan unit M5.9).

### `brain check`

A read-only report of what a plain `brain sync` would do, without doing it.
Runs the same `rclone bisync` argv as `brain sync` (bare, `Direction::Both`)
but with `--dry-run` appended, so the normal file lane transfers and writes
nothing. Detected file changes are classified and grouped exactly like the
live sync's detection phase. Before doing remote work, it prints the phase it
is entering: first the rclone dry-run for regular files, then the task/habit
CSV baseline check.

Because `tasks/tasks.csv` and `tasks/habits.csv` are excluded from bisync,
`check` also performs a read-only CSV pass: it compares the cached CSV
baseline with the local CSV for rows to push, fetches the remote CSV with
`rclone copyto` into a temp file, and compares that remote text with the same
baseline for rows to pull. CSV summaries show row deltas as `+A ~C -D rows`
(added, changed, deleted), and a failed remote CSV fetch becomes a warning
instead of a false clean report. If this machine's CSV baseline is missing,
`check` avoids the confusing "everything pushes and pulls" preview: identical
local/remote CSVs report cleanly, and when both sides are non-empty it treats
the remote CSV as a provisional snapshot for local row deltas. The command
never writes local CSVs, remote CSVs, or baselines. It resolves the active task
schema once from `tasks/SCHEMA.json`: inactive workspaces compare by `task_id`,
while active schema-v2 workspaces compare by `task_uuid`. Malformed schema
metadata, CSV records, or duplicate active identities produce a themed warning
that names the baseline/local/remote generation and CSV instead of panicking or
claiming the workspace is in sync.

- Nothing pending on either side: a single `✓ In sync — nothing to push or
  pull.` line.
- Otherwise: a `Changes to push (N):` and/or `Changes to pull (M):` heading
  (only for the side(s) that have pending changes), each followed by grouped
  file summaries (e.g. `2 changes in notes/`) and CSV row summaries
  (e.g. `tasks.csv: +2 ~1 -0 rows`), then a suggestion line naming the right
  follow-up (`brain sync` to push, to pull, or to push and pull). When CSV row
  summaries are present, the report says they are comparisons against this
  machine's cached baseline, not proof that another machine made the change;
  `brain sync` still merges `tasks.csv`/`habits.csv` by id and refreshes the
  baseline.

Like `sync`, `check` is dispatched before the `markdown-to-pdf` prerequisite
gate and needs no configuration beyond what `brain sync setup` already wrote;
run against an unconfigured or baseline-less brain, it prints the same
"not configured" / "no baseline yet" guidance as `brain sync` instead of
erroring.

**Auto-resume (never-miss guarantee).** If rclone reports a missing prior
baseline listing, brain never reports the run as done. It announces the
condition and makes one internal resync attempt before continuing. This is
based on rclone's listing error, not on a missing-rclone run: when rclone is
not installed, brain exits before invoking it and records no sync attempt. If
the resync reports a missing check-access marker, the normal sync then
automatically runs the narrow marker repair and announces that recovery.

**Deletions propagate both ways.** `rclone bisync` mirrors deletes as well as
edits: deleting a file locally removes it from the B2 bucket on the next
sync, and removes it from every other machine the next time *that* machine
syncs. This is guarded by the `--max-delete` safety check (see
[integrations.md](integrations.md)) so a wiped or never-initialized side
can't wipe out the other; short of tripping that guard, delete is a real,
bidirectional operation, not just a local one.

**Generated skills stay on their own machine.** Sync and automatic uploads
exclude the workspace-root `.agents/skills`, `.claude/skills`, `.codex/skills`,
and `.opencode/skills` trees. Their edits do not trigger uploads. Portable
customizations in `.config/extensions` and `.config/plugins` continue to sync,
including nested assets; Brain rebuilds each machine's generated skills from
those sources. Old cloud copies remain untouched and cannot replace local
builds. Handwritten skills placed directly in the generated trees also remain
local; use `.config/plugins` for portable skill sources.

Existing sync baselines are updated automatically by removing only generated
skill entries. Brain retains the original cached listings under
`<workspace-cache>/sync/bisync/skill-output-backups/` before replacing them.
Ordinary note deletion and conflict history remain intact, without a full
resync or a weaker deletion guard. `brain check` filters a disposable copy,
leaving the live listings unchanged.

**Selective sync (optional, off by default).** `sync.exclude` (extra rclone
exclude patterns) and `sync.max_size` (skip files above a size cap) let you
keep large or unwanted paths out of the bucket entirely — e.g. bulky media or
scratch data under a resources directory. Both default to empty, so an
unconfigured brain syncs everything, unchanged from before; see
[config.md](config.md) / [data-model.md](data-model.md) for the fields.

**Keep-both conflicts.** When the same file changed on both sides, rclone
doesn't drop the losing edit: it keeps that copy, and brain renames it to
`name (conflict <host> <date>).ext` alongside the winner, so nothing is
silently lost. Conflict copies are themselves excluded from sync, so they
don't fan out to every machine. `brain sync conflicts` lists them (`--json`
for the structured, agent-consumable form); the `/brain-sync
resolve-conflicts` skill reads that JSON, merges each group into its
canonical file, then clears the copies with `brain sync resolve <original>`.

**Task CSVs merge by their active schema identity, with no conflict copies.** `tasks/tasks.csv` and
`tasks/habits.csv` don't go through the keep-both path above at all. Brain
also excludes `tasks/SCHEMA.json`, so the generic file lane cannot advertise a
new merge identity ahead of its CSVs and baselines. Brain reconciles the CSVs
itself with a
three-way merge (a cached local baseline + your local copy + the remote
copy), writing the merged result back to both sides. Two machines that each
add, complete, delete, or edit different fields on the same task converge
cleanly, so neither file ever produces a `(conflict …)` copy. A side that
marks a task `status=done` always wins that row's status and completed date;
a same-field disagreement otherwise resolves by whichever side's
`last_touched` is more recent. Both `tasks.csv` and `habits.csv` carry that
column; legacy rows without a parseable timestamp fall back to a deterministic
tiebreak, journalled as a soft conflict. After the id-keyed merge, habit rows
get one more guarantee: a recurring habit's next occurrence is a brand-new
row, so if the same occurrence is spawned independently on two machines
before they sync, the two spawns carry different `task_uuid`s and merge as
two unrelated "added" rows — the id-keyed merge has no way to see they're the
same occurrence. A dedup pass collapses any rows sharing the same habit name
and due date back down to one, folding their fields through the same
done-wins and last-touched rules described above, so a sync never leaves
duplicate habit occurrences behind. This never fires on `tasks.csv`, whose
schema carries no recurrence columns. Legacy tables remain keyed by
`task_id`; schema-v2 tables are aligned by column name and keyed by immutable
`task_uuid`. Before reading or merging either remote CSV, Brain fetches and
validates the remote `tasks/SCHEMA.json`. A missing marker or the recognized
pre-v2 marker (with `tasks_csv` and `habits_csv` keyed by `task_id`) means
legacy. Every other present marker must be valid JSON with a typed, supported
schema version and the UUID merge key; malformed, incomplete, wrong-typed,
incompatible, or newer metadata, and a legacy/current mismatch,
refuse the whole lane before publication. A compatibility writer adding or populating that column does not
activate UUID merge identity before `tasks/SCHEMA.json` does so. If distinct
UUIDs claim the same `T###` or `H###`, the smaller
UUID keeps it and the other rows receive deterministic IDs above the greatest
number visible on either side. `blocked_by` chains and project metadata task
lists are rewritten to the final labels; composite `see_also` values are too,
including space-separated and punctuation-wrapped task IDs, without changing
URLs or longer identifiers that merely contain the same characters.
Current-schema output uses one full canonical order for known task columns and
sorts declared forward-compatible columns lexically, so independently migrated
or merged machines serialize byte-stably. Unsupported schema versions, missing identity columns,
legacy rows without `task_id`, or undeclared unknown columns refuse the whole
task/habit operation before any CSV, baseline, metadata, remote, or counter
write. See [data-model.md](data-model.md)
for the merge rules and
[integrations.md](integrations.md) for the transport.

When a configured legacy machine migrates after another machine has already
published schema v2, the migration coordinator uses a dedicated pre-authority
join. It runs the generic rclone lane without the ordinary task CSV lane, then
reconciles the legacy baseline, local legacy rows, and current remote rows by
`task_id` without publishing. Matching rows retain the remote `task_uuid`;
local-only rows receive their deterministic migration UUID during the next
journaled cutover step. Before that join step completes, both local counters
are max-merged with any usable remote counters and floored beyond the exact
joined task and habit display IDs. Missing or malformed counters fall back to
those floors. Replay is byte-stable, the bridge never publishes CSVs or
counters, and schema-last publication remains the only point that can expose
the joined current generation remotely.

The two id counters (`tasks/.tasks_next_id`, `tasks/.habits_next_id`) that say
which id to hand out next are also excluded from bisync and reconciled
separately: take the highest local/remote counter, then raise it beyond the
greatest display ID in the reconciled tables. Push-only sync also applies that
floor locally before another task or habit can be allocated. Neither machine
ever re-hands-out an id the other already used, so there are no id collisions
regardless of which machine synced last.

**Doctor.** `brain tasks doctor` prints one themed report for the selected
workspace. It validates the UUID-scoped session DB and every registry-declared
lifecycle artifact independently. Hook events must contain the current
session-start and session-stop bridge commands; bridge and plugin files must
exactly match Brain's bundled bytes. OpenCode compatibility additionally checks
the configured command's version, required TUI flags, JSON session listing,
generated capability schema, and plugin load in disposable HOME/XDG roots.
Claude compatibility requires a runnable Claude Code 2.1.196 or later whose
version command returns one exact `major.minor.patch (Claude Code)` record,
because receiver observation depends on its `prompt_id` hook field. Older,
malformed, identity-free numeric, noisy, ambiguous, or unavailable configured
Claude commands are reported with an upgrade or `claude_cmd` remediation before
Brain attempts a launch. It reports the rclone probe, and appends the same
redacted requirements matrix used by other status surfaces. Missing rclone with
sync off is informational and does not fail doctor. After the common startup
migration has reconciled lifecycle artifacts, Doctor opens an existing SQLite
database read-only, probes rclone with an explicit no-config path, and never
creates cache, journal, or skill-render state. Hook repair names the exact
installer and selected root.


**Under protocol 2**, `brain check` compares the workspace with the engine's
index instead of running rclone: a stat-only walk names the paths that would
publish (their `lstat` differs from the index, or the index lacks them) and
the tracked paths that are gone (they would publish as deletions), and the
read-only ledger names the paths whose current winner differs from what is
on disk (they would apply). It names how long ago the runner last checked
the remote, since anything that arrived later is not known yet. It hashes
nothing, records nothing, starts no runner and touches no remote.
### `brain persona`

Reads and writes **personas** — content *about the people using this
workspace*, stored beside the config store at
`<brain-root>/.config/personalization.json` (just another brain config, inside
the brain root so it travels with the brain).

A workspace can have several members, so the store holds **one persona per
portable user ID**. Commands address the person at this machine
(`local_user_id`) unless told otherwise. `brain personalize` remains a hidden
alias of `brain persona` so older muscle memory and scripts keep working.

- `brain persona` (bare) — onboarding when the person at this machine has
  nothing set yet: a short, skippable prompt for their name, role, and who they
  work for, then two toggle-checklists for their **project namespaces** and
  **task tags** (all items pre-checked; space toggles, `a` adds
  comma/semicolon-separated new ones). Otherwise prints their current values
  (same as `show`).
- `brain persona show [--user <id>]` — a stable, keyed block (`user:` / `name:`
  / `role:` / `works_for:` / `namespaces:`) for one member. `namespaces:` shows
  the effective set (their list, or the generic defaults when unset).
- `brain persona list` — every member's block, blank-line separated, in user-ID
  order, with the person at this machine marked `(this machine)`. This is what
  the bundled skills read at runtime to learn who they are assisting and who
  else shares the workspace. A member of `users.json` who has personalized
  nothing still appears, with `(unset)` values.
- `brain persona get <user> [<field>]` — everything brain knows about one
  member, or just one field of theirs (`name`, `role`, `works_for`).
- `brain persona set <field>=<value> [--user <id>]` — set and persist one
  member's identity field, leaving every other member's entry untouched. A user
  ID the workspace has never heard of is rejected, naming the members it knows.
- `brain persona edit` — open the raw JSON in `$EDITOR` (edit tag-style
  emoji/labels here; the tag and namespace *sets* are edited with the checklist
  via `brain config set tags|namespaces`, which always edit the local person's).

**Missing personas are collected, not forgotten.** When the person at this
machine has no persona, the *next* `brain` command of any kind runs the short
onboarding prompt before doing its work. With no terminal (a pipe, a script, a
cron run) it instead prints one line naming the command to fix it and continues
— it never blocks or fails the command that triggered it. `brain persona …`
itself and `brain workspace migrate` are the exceptions, since one is already
collecting the answer and the other must not interleave prompts with a
transactional schema change. Other members' missing personas are **never**
prompted for on somebody else's machine; they surface as the `other members' personas` optional feature in `brain workspace status`.

**Legacy stores migrate on read.** The pre-multi-user file was a single unowned
persona. Whichever machine reads it claims it for that machine's local user (the
only person who can truthfully claim it) and the next write persists the keyed
schema.

**Tag styles.** The task renderer's tag → emoji+label mapping is part of a
persona, and the renderer uses the local person's. The binary ships only a tiny
universal default set (`mit`, `personal`, `work`); any other tag renders as its
raw name until a style is added under that persona's `tag_styles`. So the public
binary carries no personal taxonomy.

**Routine mutation refresh respects `skills_auto_sync`.** `persona set`/`edit`,
onboarding, and `config set` run the deterministic render/install pipeline when
that preference is enabled, keeping installed skills aligned with the workspace.

Like `config`, `persona` runs before the `markdown-to-pdf` prerequisite
gate, so it always works. See [config.md](config.md) and
[data-model.md](data-model.md) for the store layout and schema.

### `brain skills`

Manages the **bundled brain skills**: the skills that ship with brain and are
scoped to the selected brain root.

- `brain skills sync` — render each bundled skill into
  `<brain-root>/.agents/skills/<name>`, then link the project-local Claude,
  Codex, and OpenCode skill directories to it. Idempotent; re-run any time.
- `brain skills sync --root <dir>` — install everything under the selected
  **sandbox** root. Used for testing so a run never disturbs another workspace
  or any global frontend registry.

**Sync preserves ownership and recovers interrupted installs.** Brain stages
complete trees before replacing live files and holds a per-workspace install
lock through recovery, publication and success stamping. An interrupted install
restores its previous complete trees and links before publication, or finishes
verification and stamping after publication. Recovery conflicts retain their
backups and journal for investigation. Interrupted artifact cleanup resumes from
verified remaining content; abandoned pre-journal stages are preserved without
blocking later syncs. Oversized recovery state is rejected before staging.

Generated files are tracked by SHA-256 in the workspace cache. Missing files
are repairable; edited generated files, changed file types, unmarked same-name
skills and foreign frontend entries are reported as conflicts. Non-owned extras
inside managed trees survive upgrades. A removed plugin loses only its recorded
generated files and exact local frontend links; any extras remain. Unmarked user
skills and unproven dangling user links are preserved. The three frontend link
targets are relative to the workspace.

On first adoption of old version-marked generated trees, Brain retains complete
verified backups and conservatively preserves unknown references and obsolete
legacy trees. Plugin/core name collisions and unreadable plugin or extension
sources fail without replacing live skills. `--root` requires an existing root;
when that root is a real portable workspace it shares that workspace's install
lock and ownership history, while still using sandbox source directories and
leaving the selected workspace's success stamp untouched.

The skills are embedded in the binary, so a fresh clone needs no extra files.
Optional refresh after a `config`/`persona` change respects `skills_auto_sync`
(default `true`). Mandatory bundled compatibility refresh does not depend on
that preference: startup checks binary version, compatibility revision and the
committed manifest receipt, then verifies managed artifacts. Missing files are
repaired even at the same version; edited owned files are protected conflicts.
Current TUI startup avoids duplicate writes. Every controller launch receives one
verified instruction and extension generation, including selected machine skills.
With optional sync disabled, changed extension sources remain unapplied until
explicit skills sync or mandatory upgrade/repair publishes the complete package.

For a structured repair report:

```sh
brain skills sync --all-workspaces --json
```

`brain skills sync --all-workspaces [--json]` reads the registry without selecting
a default workspace, checks root/manifest identity, and attempts every available
root in canonical-name order. It preserves extension/plugin sources and global
skill registries. Explicit sync considers changed sources even with a current
receipt. Missing registries produce an empty successful report; malformed or
unreadable registries fail. Legacy supported registry schemas normalize in memory.
Missing roots remain absent and pending, and are retried after remounting.

`--all-workspaces` conflicts with an explicit `-w` or `--root`; inherited workspace
selection is ignored. `--json` requires `--all-workspaces` and emits one schema-1
document with `workspaces`, `startup_error`, `logger_error`, and `refresh_error`.
Each named workspace has status `current`, `updated`, `pending_unavailable`,
`deferred`, or `failed`. An unavailable root alone is success. Automatic
compatibility refresh waits up to 30 seconds for an active workspace sync or
skill update; if it still owns the workspace, the row is `deferred` (not a
failure, so the invoking command continues and the next one retries). Explicit
repair keeps its immediate busy semantics and fails with category `sync_busy`. Available-root failures and any
top-level diagnostic make the exit nonzero. Mandatory startup still runs once;
if an earlier hook migration fails, independent skill repair completes and its
truthful outcomes are reported while the machine migration stamp stays unchanged.
Ordinary commands and installer migrations continue to stop at startup failure.
Managed failures identify the workspace name/UUID and a safe category, relative
artifact, and corrective hint. Failed JSON rows add `diagnostic` with `category`,
`stage`, `artifact` and `hint`, while retaining `message`. Categories distinguish
modified managed content, ownership conflicts, core/plugin overrides, target
minimum-version and membership problems, unreadable or invalid sources, an
active sync or skill update (`sync_busy`), and other refresh failures. Source bodies, parser values and target child output are
never diagnostic content. Preserve edits before restoring a modified generated
file; rename conflicting plugins or use the matching extension, then retry.

Bundled knowledge workflows have focused owners:

| Skill | Responsibility |
| --- | --- |
| `projects` | Native project creation/metadata, IP extraction and completion gates, archive task disposition |
| `process-capture` | Inspect every selected input, regroup by idea, route notes/actions, account for failures |
| `organize` | PARA filing, media/notes pairing, retrieval across all buckets, local reindex |
| `brain-sync` | Cloud sync and batched prose-conflict resolution with partial-result reporting |
| `second-brain` | Compatibility routing for existing invocations and heading links |

The catalog also includes `article-summarizer`, `brain-knowledge-capture`,
`contacts`, `brain-skills`, `todo`, and `triage`. Shared workspace guidance owns
actor context and response presentation. Contact results retain their facts;
saved source summaries retain `Summary`, `Executive summary`, `Key points`, and
`Conclusion / key findings` headings without imposing that shape on a reply.

Existing `/second-brain reindex`, `cloud-sync`, `resolve-conflicts`, project,
and capture requests forward to the focused owner. Old task-project reference
paths and heading anchors remain usable by plugins; first-party references use
`projects/references/task-project-link.md`. Routine placement proceeds under
an explicit filing request. Unreadable capture inputs remain accounted for,
never discarded merely to empty the inbox. Plain capture processing does not
complete weekly triage.

Author new workspace skills in `.config/plugins/<name>/SKILL.md`, then run
`brain skills sync`. Edit customization sources, not generated copies.
Existing unmarked user-authored `.agents/skills` directories remain supported
and unchanged. Plugin/core name collisions are reported before publication.
See [config.md](config.md) for customization storage.

Before writing anything, selected or sandbox `brain skills sync` prints the built-skill directory,
the shared registry directory, the number of frontend skill directories it will
fan out to, the extension/plugin source directories it will read, and the prune
step. That
progress trace is default output; `--verbose` remains only for detailed run
logs. Automatic skill refresh after `brain config set` / `brain persona set`
uses the same principle: it prints that installed skills are being refreshed
before writing built copies or registry links.

Installed bundled Brain skills first resolve the selected workspace and read its
`AGENTS.md` if needed. This shared prelude preserves skill frontmatter and has no
channel branches. User plugin prose, scripts, and binary assets keep their relative
layout and receive no bundled-policy prelude.

Ordinary and actor-selected renders use one checked extension projection. Legacy
hook aliases reach their canonical owners once, equal aliases deduplicate, and
conflicting nonempty aliases fail without replacing the previous generation.
Invalid, unreadable, symlinked, or disappearing discovered extension files fail
instead of becoming empty customization. An absent optional extension directory
remains a no-op. Relative resource paths retain their original source directory.
For sandbox `skills sync --root R`, sources in `R/extensions` resolve from
`../../../extensions` relative to the owning installed skill's `SKILL.md` directory,
including when reading its generated references.
Nonempty mixed legacy task context is packaged as the same identified reference
inside each selected task/agenda consumer, including an agenda-only selection.
Handoffs reuse already-loaded context without rerunning completed side effects.

**Customizing skills without forking.** Two mechanisms, both stored with your
brain (synced, never committed to the repo):

- **Extensions** — personalize a *bundled* skill without a new skill. Put a
  `<root>/.config/extensions/<skill>.md` file with `[hook]` sections; the sync
  injects each hook's text at the skill's matching `<!-- brain:ext hook -->`
  marker in the **built copy** (the repo skill is never touched). Content with no
  matching marker is appended as a "Personal extensions" section, so nothing is
  lost. This is how, e.g., the bundled `triage` skill declares
  `triage:daily-open` / `triage:daily-subagents` / `triage:daily-linear` /
  `triage:daily-merge` / `triage:daily-required-outputs` / `triage:weekly-inboxes`
  / `triage:weekly-linear` hooks so a personal extension can bolt an email pass,
  an issue-tracker reconcile, and a cloud in-basket onto the generic core. The
  `triage:daily-subagents` / `triage:daily-merge` pair lets an extension run work
  **in parallel** with daily triage (launched at the start, collected before Step
  9) and fold its output into the run's output. The tab-close is then gated
  generically: the completion signal carries a `require` list of output paths the
  run declared (an extension supplies them at `triage:daily-required-outputs`;
  core supplies none), and the skill-session tab will not close until every one
  exists, so a premature "done" can't kill the session before an extension's
  printable is written. An empty list closes immediately, keeping the generic
  core and any fork identical to the old behavior.
  The bundled `agenda` skill exposes `agenda:after-build` (legacy
  `todo:agenda-after-build`) as a
  generic no-op seam. Any installed extension supplies its own runtime content
  and paths explicitly; core does not discover or name extension artifacts.
- **Plugins** — whole skills you own, in `<root>/.config/plugins/<name>/`. The
  sync installs them alongside the bundled cores, into the same registry and
  frontends.

### Habits and receiver servers

The habits server remains one machine-shared, local-only service. The selected
workspace is explicit in `GET /local/<lease>/w/<ingress>/habits` and
`POST /local/<lease>/w/<ingress>/habits/done`. The exact live lease capability keeps local reads and mutations unavailable on
the provider-facing `/sms` and `/email` paths, which carry no capability and no
workspace at all.
The opaque ingress first resolves through the
shared process's live lease table. Only then does the server reload schema v2,
verify the exact registry workspace and root plus matching portable manifest,
and read or write that workspace's habits CSV. Missing, malformed, unknown,
no-live-TUI, unavailable, or mismatched routes never fall back to the machine
default; the unavailable cases return 503. Receiver enablement gates
provider-facing routes, not local capability-protected habits and triage pages.
Local POST routing and live-lease checks happen before body IO, and local
habits/triage action bodies larger than 16 KiB return 413. A provider POST is
the one exception: its workspace lives in the payload, so its (1 MiB-bounded)
body is read first, under the same connection deadline. TUI links retain the ingress accepted at
registration, while `brain habits -w <workspace>` asks the live shared process
for the exact selected workspace's accepted ingress.

The shared process exposes authenticated `POST /sms` and `POST /email` routes —
two paths for the whole machine, naming no workspace. Brain reads the webhook
body first, takes the destination the provider named (Twilio's `To`, a Resend
payload's `to`/`cc`), and selects the workspace that publishes that number or
address as its own `twilio_from_number` / `resend_from_email`. An address no
registered workspace publishes receives HTTP 200 with `unknown_recipient` for
email, or an empty 404 for SMS. Email recipients must also satisfy the optional
machine-global `resend_recipient_domain` policy before workspace selection.
Two workspaces publishing one address are refused as ambiguous rather than
delivered to a guess. The selected
workspace then serves the request only while it has receiver enablement and a
live TUI lease, resolving its remembered ingress before loading provider
credentials, users, prompt content, or the UUID-scoped state DB. Brain verifies
the Twilio or Resend/Svix signature — against the workspace the message was
addressed to, so holding a peer workspace's credential reaches nothing — then
re-checks the now-authenticated destination against that workspace's own
published address before resolving
the normalized sender through the selected workspace's enabled portable phone
or email identities. Unknown and disabled senders are rejected. Resend
timestamps must be within five minutes. Request bodies and serialized job
frames are capped at 1 MiB. The durable ingress queue accepts at most 64
`queued` rows per workspace; progressed, retrying, failed, and done rows do not
consume queued capacity.
Each Resend received-email or attachment-metadata response is also capped at
1 MiB and ten seconds. Unavailable, ignored, and permanent discarded Resend
events receive HTTP success, except that an exact in-flight unavailable
duplicate receives 503 until the pending admission resolves and remembers its
deferred discard. Invalid signatures remain authentication errors. Receiving
API failures return 502. Email rejections include JSON `ok: false`,
`queued: false`, `error_code`, and `error`, with the same code and message in
the server log. HTTP 200 acknowledges webhook delivery, not acceptance into
the queue. Shared-account events for other apps never cause a retry just
because Brain does not serve their recipients.
Email addresses are matched as bare addresses, so the usual
`Display Name <someone@example.com>` header form authenticates normally and
still reaches the reply thread. An email with no plain-text part is reduced
from HTML to readable text, and any inbound message is capped at 16 KiB with
an explicit truncation notice before it is included in the isolated receiver
run's initial prompt.
Accepted provider IDs are deduplicated durably inside their exact workspace
and channel before queued-capacity rejection, including after shared-process
restart. Process memory excludes only simultaneous duplicates and remembers
verified unavailable Email discards; an unavailable duplicate is deferred
without releasing its in-flight reservation. It is not acceptance authority. SMS
numbers use exact E.164 matching, including the leading `+` and country code. A malformed configured
SMS number produces a persistent yellow warning in the TUI status line. The
former generic `/webhooks/capture` route has been removed.

Each ready TUI registers a validated live lease, heartbeats it, recovers the
shared process after a crash, and unregisters on orderly shutdown. Provider
ingress commits the complete immutable job and
logical conversation to the addressed workspace DB, and only that commit or a
durable dedup hit permits provider success. Disabled, missing, storage-failed,
and full durable-queue targets receive the existing channel-appropriate
unavailable response with no new row. The shared process never launches an
agent or consumes the queue. The TUI's one durable receiver tick is the only
execution consumer.

The shared HTTP boundary admits exactly four active connections with a fixed
worker set and no application request queue. It caps request heads and local
action bodies at 16 KiB, starts every connection with one absolute two-second
parse deadline, and revalidates a captured live route ticket after workspace
filesystem checks. Receiver body plus local provider verification remain in
that phase; successful verification starts one bounded 30-second provider,
handoff, and response phase only if the parse deadline is still open. Brain
reserves the final five seconds for the response, caps durable admission at two
seconds, and revalidates the retained route ticket again immediately before
enqueue. One absolute handoff deadline bounds SQLite configuration, schema
reconciliation, lock waiting, and the acceptance transaction; completion is
checked again before provider success. Byte-by-byte progress and a slow response
drain cannot renew any deadline. Signed ignored email events are logged as
accepted without enqueue, not as rejected requests.
Conflicting `Content-Length`/`Transfer-Encoding`, repeated
or unsupported transfer codings, invalid field names, and malformed bounded
chunk/trailer grammar are rejected. Framing values accept only `SP`/`HTAB` as
optional whitespace; controls, Unicode whitespace, and chunk extensions are
outside the supported safe subset. Route tickets also carry an authority
incarnation: heartbeats preserve it, while disable/re-enable or identical
unregister/re-register transitions cannot revive an earlier ticket. A revision
overflow rejects its whole enablement or replay transition without changing
lease state. Slow or
partial clients therefore cannot grow the thread set, block control requests,
or make a stale lease authoritative.

Inbound messages never take over, focus, type into, submit through, or wait on
the interactive main panel. The one recurring TUI tick keeps at most one live
receiver run for the workspace process, launches it in a background tab with a
dedicated `AgentController` and PTY, and leaves later arrivals durable and
unclaimed. Claude, Codex, OpenCode, and pi use the same launch, lifecycle,
completion, and shutdown facade. Fresh and native-resume prompts are passed in
the isolated controller's initial launch request, never as interactive input to
that controller or the selected main-panel controller. Receiver launch and terminal close never
change the current main view, selected tab, panel visibility, or keyboard
focus; ordinary interactive input remains available on the user's selected
tab. There is no receiver socket, in-memory inbound queue, screen sampling,
panel-activity wait, warm-panel lease, or local-input lock.

Each active tick renews the exact claim, resolves the lifecycle-owned native
session for the isolated receiver tab, and asks that tab's `AgentController`
for one bounded content-free observation. Missing evidence remains pending.
Token-, instance-, session-, and owner-matched newer evidence durably proves
`accepted` and `processing`; one snapshot containing both facts applies them
atomically and advances its revision once. After exact progressing evidence,
each distinct later tool event can advance the same revision stream with a
content-free progress pulse while retaining the first progressing timestamp.
Pulse-only reads cross the same `AgentController` facade and exact state
transaction for Claude, Codex, OpenCode, and pi; unrelated turns, children, prior
sessions, wrong scope, duplicate events, and reordered timestamps cannot renew
the job. Claude binds each pulse to the accepted `prompt_id`, Codex binds it to
the accepted `turn_id`, and OpenCode requires the tool callback's assistant
message to name the accepted root user message as its exact parent. A later
non-marker root prompt revokes eligibility in all three integrations. The same
state transaction requires
that exact session tuple to remain locked and registered to the conversation;
stored observation-session continuity cannot substitute for a current lock.
The poll cursor is rebuilt from the durable revision, current attempt's
boundary timestamps, and current attempt's latest progress evidence on every
tick, so process restart does
not replay a prior boundary. Malformed, unrelated, ambiguous, equal-revision,
or regressed evidence leaves the job unchanged. The producer descriptor-confines
its owner-only cache, observation directory, lock, temporary, and replacement
operations, rejects symlink races, and clamps new timestamps across wall-clock
rollback before validating the constructed snapshot. Producer revision saturation
also preserves the last valid snapshot rather than emitting an unrepresentable
revision. An exact Stop against a trusted saturated accepted or progressing
snapshot is a successful terminal settlement without a snapshot mutation. The
stop bridge may then publish its independently validated completed session and
artifact, while malformed, mismatched, and failed writes remain rejected. A
later producer event cannot repair or replace an untrusted prior
entry: symlinks, non-owner-only files, malformed or truncated JSON, wrong
identity, and ambiguous lifecycle shapes are preserved for the strict App poll
to reject in its stable category.

A committed pulse stores its producer timestamp only as monotonic evidence.
Brain samples fresh local authorization time after validation, renews the
five-minute progress deadline from that time, and clamps it to the immutable
30-minute accepted-work deadline. Renewing the 30-second claim remains only a
writer fence and cannot extend either liveness limit. The recurring durable
reconciler now consumes these bounded facts. Recovery-launch App effects remain
separate work.

The stop bridge settles a completed observation inside its session transaction
before publishing the artifact or completed-session state. The TUI requires
that exact completed session and an exact answer artifact in its atomic answer
transaction, so neither surface is accepted from a partially published stop.
Lifecycle completion without an answer is not terminal: Brain may retain its
accepted or progressing facts, but it keeps the agent run active and FIFO
blocked until the exact artifact exists. When both appear in one tick, all
normalized boundaries plus the revision/session cursor are merged atomically
with the artifact answer. Its producer
timestamp remains the durable terminal evidence time, even if it is later than
the renewed lease. Producer evidence never authorizes completion. After exact
artifact and lifecycle validation, Brain samples a fresh App clock for the
lease check; without a lifecycle completion boundary, that same fresh value is
also the durable completion-time fallback. Artifact-only completion records a
representable terminal cursor at revision one or later and the exact completed
native session, without inventing accepted or progressing timestamps.
The immediate answer transaction validates the exact job, token, owner, live
claim, conversation, instance, registered and actual session, frontend,
actor/channel scope, and lifecycle evidence. It appends one authenticated user
turn and the exact assistant answer to the portable transcript, freezes one
final-answer delivery envelope, replaces the native binding, moves the job to
`answer-ready`, and releases the agent claim. The sender is the canonical
number or mailbox proven by authenticated ingress, including normalized
human-formatted receiver configuration, and is never reread from mutable
environment at completion. Email delivery requires the exact bare lowercase
configured-mailbox syntax, including valid local-part dots and domain labels.
Invalid legacy sender shapes terminalize atomically.
If an email job has no trusted accepted recipient, the same
transaction advances transcript and cleanup authority but persists an
unclaimable terminal authorization outcome instead of leaving the run active.
Malformed acceptance-time recipient or email reply lineage, including a blank
optional Resend message ID, likewise commits a terminal `invalid-request`
outcome. It releases the agent lane, survives restart and duplicate replay, and
never reruns the completed answer. Store and serialization errors still roll
back for retry.
An identical duplicate returns
the existing delivery without another transcript turn or outbox row only when
the persisted completion proof exactly matches the original job, token,
conversation, instance, frontend, actor/channel, registered, actual, and
completed sessions, answer, envelope, rendered turn, and lifecycle cursor.
Later conversation turns or binding changes do not affect that proof; any
conflict fails closed. No provider IO begins in this transaction. After commit,
Brain closes the exact controller and durably opens its cleanup fence. Exact
registration release and exact-instance file removal then retry independently;
file removal may succeed while session release remains pending. Task reload and
the completion push wait for both. Exact controller, session, and artifact
progress remains machine-local and durable until successful, so a later tick or
fresh App retries it without
restoring agent ownership or blocking the next job. Artifact completion, child exit,
lost ownership, and orderly shutdown remove only the exact instance's response,
observation snapshot, and observation lock while preserving durable facts and
unrelated instance files. Every runtime and downgrade removal opens the raw
authorized absolute path from the filesystem root, walks held no-follow
directory descriptors through the cache root and every descendant, and unlinks
through the exact parent descriptor. A symlinked ancestor deletes no outside
file and leaves durable cleanup or downgrade authority available for retry.
Poll diagnostics use one content-free shape containing
only opaque job and instance IDs, frontend, prior phase, observed boundary or
`none`, and a stable category. Child exit or orderly shutdown after `launched`
without terminal evidence never replays the prompt. Each enabled receiver tick
now reconciles stalled work and generic response delivery before restart
controls, executes exact cleanup, persists control acknowledgements and
dropped-job notices, rechecks delivery, and claims a due same-session recovery
before later ordinary FIFO work. Active `answer-ready` and `delivering` rows
with an exact semantic outbox row are not agent FIFO blockers, so an older
delivery cannot starve a later due recovery; incomplete delivery states remain
fail-closed blockers. Response delivery uses a separate
oldest-due claim and bounded provider worker. Acknowledged provider references
finish the job, safe failures schedule bounded retries, and provider-specific
ambiguity becomes either an exact Resend replay or terminal failure. The exact
outbound number or email sender is frozen with the authenticated inbound job, so a config
change cannot retarget later attempts; only provider credentials remain live.
Resend HTTP 5xx and concurrent-idempotency conflicts safely replay the same
delivery key and bytes, while changed-payload conflicts fail terminally.
Twilio HTTP 5xx is terminal ambiguity because retrying could duplicate an SMS.
Curl proxy-resolution, host-resolution, and TCP-connect exits 5, 6, and 7 are
safe pre-provider retries for either provider; timeout and neighboring generic
process failures remain conservative. If Brain cannot construct its provider
worker, it records one definitely-not-accepted transport attempt through this
same bounded retry policy instead of immediately reclaiming the row in a loop.
The same tick reconciles malformed or missing semantic-response authority before
claiming the oldest due row. It records only content-free phase and stable
terminal-reason counts (`retry-exhausted`, `permanent-rejection`,
`ambiguous-acknowledgement`, `idempotency-window-expired`, and
`no-safe-fallback`). `brain receiver status`, bare `brain receiver`, and the TUI
receiver-status action read and theme the same durable snapshot without creating
a database or running a migration. The snapshot also reports agent queue depth,
the oldest active finite phase, the active recovery ordinal and limit, and the
cleanup-gated response count. Missing, unreadable, or not-yet-created peer state
is shown as `unavailable`, never as invented zero work. Delivery counts join
through jobs in the selected workspace, so foreign rows cannot inflate or
invalidate them. BR-18 removes the final
legacy endpoint lifetime representation; receiver liveness and routing use only
the elected server lease. A recovery ordinal appears only while the oldest work
is an active recovery attempt; ordinary work is shown as not active.

### Durable receiver model foundation

Every workspace state database has the active durable receiver job and conversation
model. It preserves immutable accepted inputs,
provider delivery IDs, explicit queued through terminal lifecycle states,
bounded retry metadata, and expiring claim ownership across Brain or machine
restarts. Claims never pop a job from storage. If a consumer crashes, another
owner can replace an eligible proved-pre-spawn or delivery lease. Successful
process spawn is the no-auto-replay boundary. Brain retains the spawned
controller and exact registration as one local capability while it
reauthorizes, resolves the exact `launched` commit, reserves a tab, and performs
the final owner proof. A store error keeps that same capability for a later
tick; an exact visible commit distinguishes the case where the write succeeded.
Proven owner or allocation loss enters shutdown-first cleanup, and neither the
registration nor native-session lock is released until shutdown succeeds.
After shutdown, every successfully spawned recovery uses one atomic exact
cleanup protocol. It either establishes or redrives the same terminal
job/token/instance/session tuple, then releases the registration and lock only
through exact acknowledgement. This remains true after the 30-second writer
claim expires, when a launch write was visible despite a caller error, and when
deadline reconciliation wins first. Incomplete or changed registration,
lifecycle, scope, source, or PID evidence fails closed and keeps the lock.
The same rule applies after launch. If another Brain process terminalizes an
active recovery between this App's reconciliation and its claim renewal or
observation commit, the active controller becomes cleanup-pending authority for
the exact durable tuple. Shutdown, artifact, acknowledgement, and store
failures retain that controller for retry. A live recorded PID, a missing tab,
or a wrong cleanup effect cannot release the session; only the matching exact
acknowledgement can do so. After the owning App exits, a reopened App may finish
the tuple only after proving that exact PID dead, and unrelated registrations
remain unchanged.
Deadline reconciliation can also derive the exact Resume tuple before a launch
observation exists, so repeated shutdown failure never opens the session to a
competing TUI. An orderly shell exit leaves that tuple for dead-PID restart
cleanup instead of releasing it directly.
Schema v10 separately
persists the two-minute launch, 90-second acceptance, five-minute progress,
recovery, and immutable 30-minute accepted-work deadlines. The renewable
30-second claim remains only a writer fence. Exact claims, launch commits,
acceptance, and every exact progress pulse establish or renew the corresponding
lifecycle limits from trusted local authorization time, never from a
future-skewed producer timestamp.

If a receiver frontend exits before accepting a request, Brain retries within
the existing bounded policy. Once retries are exhausted, it finishes exact
local cleanup and sends an unavailable notice without requiring the TUI to
close. An exited receiver tab stays until that cleanup is authorized.

The pure policy can classify a durable snapshot as wait, safe pre-acceptance
requeue, one same-session recovery, terminal failure, or an incomplete legacy
completion state. Recovery count and attempt kind remain separate from the
existing three-attempt launch retry budget. One immediate store transaction
evaluates the oldest blocking snapshot and applies at most one transition. It
safely requeues an unaccepted timeout, persists one accepted stall as an
ownerless due recovery, or terminalizes exhaustion, absolute expiry, missing
native evidence, and legacy completion ambiguity with an immutable
unavailable-notice response. The accepted transition preserves lifetime identity
and first facts, resets only the superseded attempt cursor, binds the exact
observed native session, records an exact cleanup-pending instance/session
fence, and spends the recovery budget before any claim. Recovery discovery
after restart can claim only that persisted attempt, only after exact cleanup
acknowledgement, and only when it is the workspace's globally oldest claimable
or blocking row. An ownerless recovery still terminalizes at its recovery or
absolute deadline after reopen. Every terminalized live run with an exact
instance/session pair preserves and redrives those opaque cleanup identifiers
across later ticks and restarts. Exact acknowledgement then releases
the retained registration and native-session lock from either the due recovery
or any cleanup-fenced terminal failed state, but only while its
registration/session attribution still matches the exact job and durable
conversation. That response remains `cleanup-gated` while the exact cleanup
tuple exists and becomes `ready` in the exact acknowledgement transaction.
Local cleanup remembers
successful shutdown and artifact removal so a later tick can finish the
remaining step before later FIFO work launches. Pre-spawn owner-store failures
also remain distinct from proven owner loss. They clean only the exact
temporary controller and registration, retain cleanup authority if either
operation fails, and then retry the same persisted recovery claim without
replaying inbound content or selecting a different frontend. Ordinary retry recording rejects recovery
attempts; planning, registration, spawn, or shutdown failure for an exact live
recovery owner instead terminalizes with pending-notice intent. Controller
cleanup, native-history inspection, and recovery launch are separate App
effects; every notice uses the generic outbox. An accepted recovery creates a fresh receiver instance
through `AgentController` for the frontend stored in the conversation, validates
and claims only that frontend's exact native session, and sends a bounded
resume-only instruction. It never selects Fresh, replays the inbound message,
stages the original attachments, parses `/new`, or uses the current TUI's
default frontend. Planning, registration, spawn, and shutdown failures use
typed recovery reasons without spending an ordinary launch retry. Automatic
startup repair preserves this authority when
one cleanup identifier is missing only if one fully attributed durable
registration and session row match the job plus the conversation's frontend,
user, channel, and native binding.

An accepted ordinary Fresh fallback can retain a real prior conversation
binding while its launch placeholder rotates to a different lifecycle-native
session. Reconciliation treats that exact three-ID lineage as unsafe for
same-session recovery, preserves the prior binding, and terminalizes with the
fixed unavailable notice. Its cleanup fence names only the observed Fresh run;
exact acknowledgement removes that run's lock and placeholder registration,
including a null or prior-valued registration actual ID, while leaving the prior
session untouched. Restart cleanup repeats the same attribution proof and still
requires the recorded process to be dead. If the exact proof is absent or has
changed, Brain releases nothing and stores no newly derived cleanup tuple, so
the terminal job remains fail-closed without holding FIFO behind an impossible
acknowledgement.

An ordinary claimed run may complete freshness and a durable `/new` control
while receiver intent is disabled, but neither an ordinary nor recovery claim
may start a new process until intent is enabled again. The claim remains
renewed so re-enable continues the same FIFO work.

Terminal notice intent uses the schema-v13 durable response lane. Terminal
recovery freezes one immutable `unavailable-notice` envelope in its source
transaction. Exact cleanup gates provider visibility on the row itself, and
acknowledgement promotes it without replaying the agent. The v12 upgrade maps
the legacy BR-16 pending bit into the same representation and removes its local
lease columns. Storage failure rolls back the migration transaction; only a
deterministic authorization or render failure records the stable no-destination outcome.
`/new` and `/restart` acknowledgements, plus one notice for every dropped job,
commit atomically with their source-job and conversation changes. Final answers,
notices, and acknowledgements share exact claims, provider-result policy, retry
deadlines, and restart reconciliation. A provider outage cannot block later
agent work, and concurrent TUIs cannot claim the same delivery tuple.

Fallback selection is pure and fail-closed. It considers only alternate
destinations frozen at acceptance, excludes the failed provider and attempted
recipients, and chooses at most one short safe notice. Current single-channel
jobs freeze no alternate authority, so they stop rather than consulting later
user or machine configuration. Every terminal outcome persists either
`fallback-planned` or `no-safe-fallback`. A planned notice is inserted in the
same exact transaction as the source terminal transition, remains durable
across restart and concurrent result delivery, and cannot create another
fallback notice if its own provider attempt fails. Once that notice is
acknowledged, its durable relation to the terminal source keeps the job done
through reopen, repeated repair, downgrade, and later re-upgrade without a
resend.

A logical conversation belongs to one workspace, portable user, channel, and
channel-specific key. SMS uses one stable key for that tuple. Email reuses only
verified provider thread lineage; Resend currently supplies no stable verified
thread key, so each new delivery creates an uncertain fresh conversation while
a provider retry resolves to the original durable row. Subject text is never a
merge key. Each conversation stores
Brain-owned markdown and, when available, its frontend plus opaque native
session ID. Brain may resume that ID only with the same frontend. Selecting a
different frontend starts a fresh native session from the portable transcript.
Every raw receiver launch prompt is capped at 36 KiB and begins with the same
two trusted response policies: the task-capture policy, and a link policy that
requires any link in a reply to be written as its full destination URL instead
of a shortened one. Adaptive POSIX quoting keeps a maximally escaped
prompt plus 12 KiB reserved for the configured command, trusted policy, and
options within a 96 KiB shell argument ceiling. `AgentController` also checks
the completed command and rejects it before spawn if it exceeds that ceiling,
leaving margin below 128 KiB single-argument platforms. A resumed ordinary session
relies on its native history and receives only the bounded current authenticated
message and local attachment paths. A fresh ordinary launch also includes the portable
transcript, reserving
up to 8 KiB for its newest context and up to 16 KiB for the current message
before local attachment paths can use the remaining space. Final prompt planning
runs after attachment staging, retains a deterministic prefix of complete
JSON-encoded path records, and never truncates inside a usable path. Oversized
sections carry explicit transcript, message, or attachment omission markers, so
long workspace paths cannot silently erase the conversation or current turn.

BR-12 established the storage contract, BR-13 moved authenticated provider
admission onto it, and BR-14 made the isolated TUI coordinator its sole
execution consumer. Provider success follows durable insert or deduplication;
the shared process still requires a live enabled lease and owns no execution.
BR-15 added acceptance/progress evidence. BR-16 added one accepted same-session
recovery and pending unavailable-notice intent. BR-17 moved every receiver-owned
reply to the durable delivery outbox. BR-18 schema v13 now makes the outbox row
itself express cleanup gating and removes the legacy job representation.

### Steering the receiver from SMS or email

Two messages are read as instructions to brain rather than questions for the
agent. A message counts as a command only when the command is the **entire**
message, ignoring surrounding whitespace and case — `/NeW` and `/new ` both
work, while "what does /new do?" is an ordinary question and gets an ordinary
answer. Both commands acknowledge their sender, because a sender with no screen
cannot otherwise tell an obeyed command from an ignored one.

| Command | Effect |
| --- | --- |
| `/new` | Waits its durable FIFO turn, retires only that logical conversation, and starts a fresh boundary. Later messages in that same conversation use a new agent session; other conversations, channels, and workspaces are unchanged. The literal command never reaches an agent. |
| `/restart` | Durably drops everything unclaimed **ahead of it** and tells each of those senders their message could not be processed and should be resent. The active answer, later arrivals, and unrelated conversations remain intact. The literal command never reaches an agent. |

The two are applied at deliberately different moments. `/restart` takes effect
from durable queued state without waiting for a free panel: a sender restarts
*because* they are stuck behind something, so making the command queue behind
the backlog it clears would leave it useless. It does not interrupt the answer
already in flight, and anything sent *after* the restart is kept, since that is
new work nobody asked to abandon. `/new`, by contrast, waits its turn and is
applied only between messages, because its whole value is *where* the boundary
falls. Running it mid-turn would cut the conversation in the wrong place and
kill an answer someone is already waiting on. Its durable transaction preserves
the retired transcript and binding while moving only later unclaimed work in
that exact logical conversation onto the fresh boundary.

Every outbound SMS is shaped for a medium with no renderer. Brain converts the
agent's answer to plain text before it is posted: headings, emphasis,
strikethrough, code spans and fences, link and image syntax, blockquotes,
horizontal rules, and markdown escapes lose their markers, bullets of any
flavour or depth flatten to one `- ` line each, table rows become
comma-separated cells, and repeated blank lines collapse. A link keeps its label
and, when the target is actually reachable from a phone, the bare URL after it
(`the invoice (https://…)`); a local or relative target is dropped as noise.
Code-span and fenced content is delivered verbatim, and anything that only
looks like markup (`2 * 3`, `snake_case_name`, an unclosed `**`) is left exactly
as written. Stripping happens *before* the 480-character measurement, so
markers never spend the SMS budget or trigger a needless "ask for a longer
reply" truncation. A truncated reply asks for a shorter answer or specific detail
without promising email delivery. The same response shown in the TUI keeps its
markdown.

Email goes the other way. An email client renders HTML, so every reply is sent
as both parts: a readable Markdown-stripped plain-text alternative, and the
original Markdown **rendered** as the HTML part: headings, lists, tables, task
lists, block quotes, code spans and fences, strikethrough, and clickable links,
inside brain's styled card. Markdown is parsed by `pulldown-cmark`, not by
anything brain hand-rolls. Two things are neutralized on the way out, because a
reply quotes message text a stranger wrote: raw HTML in the answer is shown as
the text it looks like rather than passed through as markup, and a link
destination that is not `https:`, `http:`, or `mailto:` is dropped.

SMS receipt messages describe admission accurately: ordinary inbound work is
stored in the durable queue and replies “Received. The message has been queued.”
If that workspace has a live sync, or this message is next and requires a freshness pull, the receipt instead says “Received. I am
currently re-syncing all documents first before I can process requests, I will
let you know once I can work on your message.” Once the frontend records exact
acceptance, Brain sends “Started working on your request.” Launching a process
alone does not count. This works for Claude, Codex, OpenCode, and pi; `/new` and
`/restart` retain their control responses without an agent-start notice.

On a workspace bound to sync protocol 2 the receipt is always “Received. The
message has been queued.” and never mentions sync, whatever a legacy sync record
says: the message never waits for a sync.

When legacy cloud sync is configured, receiver dispatch also applies the
two-hour freshness gate described above (under protocol 2, the three-second
remote check instead). The HTTP acknowledgement remains immediate,
but stale local state is pulled before the queued message reaches the selected
Claude, Codex, OpenCode, or pi frontend. Task-capture language is passed with an
explicit instruction to create the task rather than perform it, unless the
sender asks for immediate execution. After a verified response completes,
Brain starts a push before delivering the reply.

Receiver enablement is persistent workspace intent, separate from process and
lease availability. `brain receiver start`, `brain receiver stop`, startup
`--with-receiver`, and the command palette share one transition and an exact
canonical-name plus UUID registry transaction. A live shared process is
notified by workspace UUID after persistence and reloads the authoritative
record; no process is elected for a short-lived mutation. `brain receiver
status` reports Receiver, TUI, Server, and Accepting independently. An enabled
workspace without a live TUI therefore reports `Accepting no`.
Persistence is the successful mutation boundary. If the optional live refresh
fails, Brain keeps the committed CLI or palette state and shows a warning.
Status requires both persisted intent and an enabled exact live lease before it
reports `Accepting yes`; a live but disabled lease reports `TUI live` and
`Accepting no`.

Bare `brain receiver` answers the machine-wide version of that question. It
opens with the machine's own block — the public base URL and the one webhook URL
per channel built from it, plus the rule that explains why one URL can serve
every workspace — because no URL names a workspace any more. Then, with no `-w`,
one block per registered workspace in registry order; `-w` narrows those blocks
to the one workspace that was asked about while the URL block stays machine-wide.
Each workspace block reports the same four intent-and-liveness rows as
`receiver status`, then the configured email and phone, which are exactly what
route an inbound message to it. An unconfigured value reads `not set`; with no
public base URL the machine block prints no webhook row and names the
machine-wide variable to set, because there is no origin to build one from and
the listing spans every workspace. A workspace whose record
cannot be read reports `unavailable` with its repair command instead of taking
the whole listing down, and a shared process that cannot be asked reports
`live state unavailable` rather than claiming the server is stopped. Selected
`receiver status`, bare `brain receiver`, and the TUI status action use one
content-free durable-work formatter. It reports agent queue depth, oldest active
phase, recovery ordinal and limit, cleanup-gated responses, and counts for `answer-ready`,
`delivering`, `retrying`, `ambiguous`, `failed`, and `done`, followed by stable
terminal-reason counts for retry exhaustion, permanent rejection, ambiguous
acknowledgement, idempotency-window expiry, and no safe fallback. These rows never
include sender, recipient, answer, envelope, transcript, provider response, or
credential material. The TUI flash uses these same finite labels, including
`answer-ready` and every terminal-reason count, rather than a reduced status
vocabulary. The listing prints the receiver's own published addresses; it never prints a
provider credential.

`brain receiver email` and `brain receiver phone` print just that address, on
stdout with no styling, so a script or an agent can consume it directly. Since
routing is by destination, printing the address answers both "where do people
write to this workspace" and "what makes a message arrive here". An unset
address names the variable and both ways to set it, exactly as `receiver url`
does for a missing public base URL, and exits non-zero.

`brain server status`, `brain receiver status -w <workspace>`,
`brain receiver url -w <workspace>`, bare `brain receiver`, and
`brain receiver email` / `brain receiver phone` preserve durable state after
mandatory startup compatibility and selected-workspace readiness have completed.
Those startup gates may migrate machine state or refresh managed skills. The
status observations themselves do not write a diagnostic run log, repair
configuration, create a users transaction lock, refresh skills, write the skill
render stamp, or elect/start/churn the shared process. Receiver
status uses one generation-bound control response for both server and exact
workspace facts. A live control failure is reported, and neither status request
expires leases or changes server lifecycle state. Receiver queue reads use SQLite's
coordinated read-only connection: an existing state database may gain a shared-memory
coordination file or an empty WAL file. These files do not change durable queue,
task, receipt, or configuration data.

Receiver status preserves its four lifecycle rows, then adds receiver, SMS,
and email health for the selected workspace. Persisted receiver intent is the
feature switch. When it is off, both channels are off even if stale provider
fields remain. When intent is on, a channel becomes active from any provider
field or an inbound-enabled portable `users.json` mapping; a malformed or
partial active channel is incomplete. A ready channel requires its complete
machine-local provider fields, the machine-global public URL, and at least one
matching portable inbound mapping. Status never prints provider secrets or sender addresses.

If all TUIs are closed, the final unregister stops the server immediately, so
an inbound text reaches no Brain process and receives no Brain response. If
some other workspace TUI remains live but the target workspace is disabled,
closed, expired, at its 64-row queued capacity, or unable to commit state, the
sender receives one unavailable response and no new row is created. Otherwise
the accepted message is retained in the target workspace DB before success. A
crashed final TUI leaves only its renewable lease; expiry after TTL stops the
process, but already committed jobs survive for the later durable consumer.

- `brain server status` reports process reachability and the live TUI lease
  count only, or says that no process is running. It neither elects a starter
  nor exposes workspace message data and needs no selected workspace.
- `brain server logs` prints the machine-wide infrastructure log, including
  post-commit receiver lifecycle records, or says that no log exists. Receiver
  records use only finite event names, phases, ordinals, counts, delivery state,
  and stable reason codes. They never include actor, workspace, job, prompt,
  answer, envelope, recipient, provider body, credential, root, or path values.
  An unknown durable lifecycle state is rejected instead of being reported as
  failed.
  The command is read-only and workspace-independent.
- `brain server run --generation <uuid> --port <p>` is the hidden blocking
  loop used only by an elected starter. A matching token must already own
`election.lock`; direct or tokenless startup is rejected.

An elected child has a two-second bootstrap window to receive its first live
TUI registration. If the electing TUI disappears before registering, the child
exits and cleans its PID, control socket, and election token instead of becoming
an unowned background daemon.

The habits command may explicitly elect a background server and attach a
browser-only lease; `brain habits kill` removes that lease only when no TUI is
live. The lifecycle layer exposes `connect_or_elect` for long-lived TUI startup
and `connect_or_elect_background` for this habits path. The TUI
registers before launching its agent through one bounded handshake. If the
selected generation exits before registration, the handshake re-enters election
and registers against the winner; authoritative identity rejection is not
retried. Registration compares the normalized TUI-resolved root to the reopened
registry and verifies the live singleton before accepting the lease. A retry
after an accepted response is lost succeeds only when generation, lease,
workspace identity, ingress, root, PID, receiver intent, heartbeat, and expiry
authority are unchanged; competing
registrations remain rejected. The TUI then heartbeats
once per second, re-elects and re-registers after a missing or stale generation,
and unregisters on orderly shutdown. Two workspaces may
hold leases concurrently; the last orderly exit shuts the shared process down.

The shared control protocol carries an exact version in every snapshot. During
an upgrade, a new TUI waits within the existing bounded startup handshake for
older live TUIs to close. If they remain, startup reports a themed instruction
to close every Brain TUI and restart Brain; it never falls back to the removed
workspace endpoint or mutates the older generation's leases.

`brain receiver setup` walks through the selected channel's provider
credentials, the machine's one public base URL (machine-global, so setting it
for one workspace sets it for all), and a portable-user address mapping. It lists
existing people from the selected workspace's `users.json`; the user may choose
one or create a new ID and display name. SMS requires a phone and email requires
an email, each with an explicit inbound-allowed state. Complete noninteractive
flags provide the same channel, provider, user, address, and allowed-state
values. Secrets are hidden while typing and stored only in the selected
machine-registry record. Blank keeps an existing provider value. `/clear` is
accepted as input, but setup rejects the resulting blank when that provider
value is required by a selected channel. Guided and headless setup share the
same HTTPS-origin, channel-requirement, sender-normalization, and redacted-error
validation before writing.
Supplying `--channels` without `--user-id`, as in
`brain receiver setup -w family --channels sms`, keeps the selected channel
and interactively collects the missing portable-user mapping.
The setup output shows the exact `/sms` and/or `/email` URL to enter in the
provider portal, and says that both are machine-wide: the number and address it
just saved are what will route a message to this workspace. Setup and `receiver set` notify only the selected live
lease to reload; they never start or restart a process. Provider,
portable-user, and hook writes form a rollback-bounded setup transaction: any
later failure restores the selected pre-state, leaves peer workspace state
alone, and suppresses reload. The
shared process prefers port `8787` and serves receiver routes only while at
least one TUI lease keeps that process alive. A selected workspace accepts
receiver work only while its own lease is live and enabled; another live
workspace cannot make that route accept. Email body and attachment content is
retrieved through Resend's Receiving APIs; HTML-only messages and attachment
download URLs are preserved for the agent. Subject-only email is valid: when
the plain-text body and readable HTML body are empty, the subject becomes the
agent's prompt, with the same size limit as body text.

`brain habits` elects a background process when none exists, then prints the
local
`/local/<exact-live-lease>/w/<selected-ingress>/habits` URL
before handing it to the system browser. A TUI reuses that process by replacing
the browser-only lease, and **inherits that lease's capability**, so a habits
page already open in the browser keeps loading and marking habits done after
the TUI starts instead of dying with a not-found local route. The inherited
capability lives exactly as long as the TUI lease that took it over.
`brain habits kill` refuses while a TUI is open.

`brain habits revive <fuzzy name>` (alias `brain habits fix`) repairs a **lapsed
habit** — a recurring habit whose every occurrence is `done` with none pending,
so it silently dropped off the agenda (the usual cause is an instance marked
done outside `brain tasks complete`, which skips the spawn-next step). The
query is matched case-insensitively against habit names, tolerating word
reordering: each whitespace token must appear in the name, so
`brain habits fix send team status update` resolves "Send status update to
team". A single match is revived immediately; multiple matches are listed for
interactive selection over `/dev/tty`; no match is reported plainly. Reviving
appends one fresh `not_started` occurrence anchored to the latest scheduled
instance, using the same anchor-to-due recurrence math as completion (the first
occurrence strictly after today). A habit that still has a pending occurrence
is reported healthy and left untouched — the command never creates duplicates.

`brain habits skip <id|fuzzy>` opts out of a habit **for today**, with
cadence-aware semantics (the native port of the old `skip_habit.py`, so nothing
in `/todo` needs to reason it out in-context). It accepts an id (`H43`, `43`) or
a fuzzy name; a task id is rejected with a pointer to `brain tasks complete`.
The rule:

- **Daily habit** (`recur_interval == 1` and `recur_unit == days`) → today's
  occurrence is "handled": it's marked `done` (recording `completed_date=today`)
  and tomorrow's occurrence is spawned, exactly like completion. A daily habit
  is back tomorrow regardless, so "skip today" *is* "today is handled".
- **Non-daily habit** (weekly, monthly, every-N-days, …) → not marked done; its
  `due_date` is deferred to tomorrow (today + 1). It simply reappears tomorrow.
- **`--until YYYY-MM-DD`** (either cadence) → `due_date` is deferred to that day,
  never marked done. Must be strictly after today.

Like every other native mutation, skip keeps the day's agenda in step: a daily
skip is a completion, so the habit leaves the plan and joins Completed today;
any other cadence is a one-day defer, which only drops it from the plan. See
[Keeping the day's agenda in sync](#keeping-the-days-agenda-in-sync).

`brain habits complete-managed-triage <daily|weekly>` completes Brain's managed
triage occurrence **without needing its id**: it marks today's occurrence done
and spawns the next, keyed on the stable `system_key` (which survives
recurrence and renames) rather than an id that changes every cycle. Completing
the same row by id through `brain tasks complete` is equally allowed — only
removing, reviving, and skipping a managed row are refused while
`enable_triage_habits` is on. This is the
deterministic mutation the daily-triage nudge's **Skip** button runs in-process,
now exposed as a first-class CLI so an agent (or you) can do it non-interactively.
It **respects `enable_triage_habits`**: with the feature off it is a pure no-op
that mutates nothing (the day is acknowledged handled), so a fork with the
feature disabled behaves identically.

## Keeping the day's agenda in sync

The day's agenda is a markdown file — `<agenda_markdown_dir>/<YYYY-MM-DD>.md`,
`/tmp` by default — that whoever builds the agenda writes, and that the user
reads (and prints) all day. It is a **snapshot of the CSVs**, not a second
source of truth: the CSVs decide, the agenda reports. So the moment a mutation
lands in a CSV, the snapshot is out of date.

Brain closes that gap itself. **Every native path that writes `tasks.csv` or
`habits.csv` runs the sync**, in-process, right after the write:

| Mutation | What it tells the agenda |
| --- | --- |
| `brain tasks complete`, the tasks view's mark-complete | Completed: drop it from the plan, hand a chunked task's slot to its next chunk |
| The habits browser page's done button | Completed |
| `brain habits skip` on a **daily** habit | Completed (a daily skip marks done and respawns) |
| `brain habits skip` on any other cadence, or with `--until` | Deferred: drop it from the plan |
| `brain habits complete-managed-triage`, the daily-triage nudge's **Skip** | Completed |
| `brain tasks set --status done` | Completed |
| `brain tasks set --due <another day>` | Deferred |
| `brain tasks set` on any other field | Refresh the snapshots only — renaming a task is not a statement that it left today |
| `brain tasks add` | Refresh the snapshots only (a new habit due today joins Today's habits) |
| `brain habits revive` | Refresh the snapshots only, which is provably a no-op: the occurrence it spawns is dated strictly after today |

`brain tasks sync-agenda` exposes the same code to every other mutator, and the
bundled `/todo` mutator scripts (`defer_task.py`, `defer_habit.py`,
`touch_task.py`, `backlog_task.py`) shell out to it rather than carrying a
second copy. Nobody has to remember to rewrite the agenda by hand, and a
freehand rewrite is exactly how sections used to get dropped.

One sync does three things, and nothing else:

1. **The actionable sections lose the mutated id.** The MIT callout, `Suggested
   order`, and `Cut order` drop every line naming it, and the numbered lists are
   resequenced from 1. Sections are matched by heading prefix (`## ❗`,
   `## Suggested order`, `## Cut order`), so the author's exact wording is free.
   On a completed **chunked** task, the next surviving unfinished session in
   the same base title, original total, and project inherits the vacated
   callout line and suggested-order slot (keeping its number and time), so exactly one actionable chunk stays
   visible. Gaps and completed intervening sessions are skipped without renaming
   surviving sessions. An already listed successor is not duplicated. Completion
   also migrates the `mit` tag unless the successor already has it. Duplicate
   family positions or conflicting same-title dependencies fail with
   `ambiguous_chunk_family`; completion writes no CSV change, and agenda sync
   logs the error and leaves the markdown unchanged.
2. **The snapshot sections are re-derived from the CSVs.** `🔁 Today's habits`
   (pending habits with no due date or one on/before today, then today's
   completions, ordered by ideal time, duration, then name) and
   `✅ Completed today` (habits, then tasks, completed on that date) are rebuilt
   from scratch every run — which is what catches a habit flipped to done
   outside this process. A section with nothing to show is removed; a missing
   one is inserted before any appended optional content, never after it.
3. **The printable is regenerated, but only if one already exists.** A CSV
   mutation is not a request for a fresh printout, so no PDF on disk means no
   PDF. When `<agenda_dir>/agenda-<date>.pdf` does exist it must stay current,
   so it is re-rendered from a comment-stripped copy of the markdown (the
   renderer has no concept of HTML, so an unstripped comment would print as
   visible text; the marker stays in the source, where the appendix baker greps
   for it).

**Everything else is reassembled byte-for-byte** — the title, `**Load:**`,
`**Bottom line:**`, and any section Brain has never heard of. The sync is
idempotent: re-running it on an already-accurate agenda writes nothing and
regenerates nothing.

It is also strictly best-effort. The CSVs are already written and committed by
the time the sync runs, so a missing agenda, an unreadable file, or a broken PDF
renderer is logged and swallowed — never a reason to fail a completion that
already succeeded. No agenda for the date at all is the ordinary case, and it
is a clean no-op.

### Prerequisite: `markdown-to-pdf`

Only TUI and task routes cross this prerequisite gate. Workspace, config, env,
sync, persona, skills, server, receiver, habits, check, reindex, version,
help, and the internal server-run route dispatch before it. A gated route fails
fast with a red `❌` error if the `markdown-to-pdf` command cannot be resolved
(it is needed for "Create PDF"). Its path is auto-discovered on first run and
stored as `markdown_to_pdf_path` **in brain env**
(`~/.config/brain/env.json`, not `config.json`); see
[config.md](config.md).

## The `capture/` in-basket

Every workspace root carries a `capture/` directory alongside the four PARA
buckets. It is the **one directory in the workspace the user manages rather
than an agent**: the place they drop a half-written note, a photo, a
screenshot, a PDF, or a whole folder of things without deciding what any of it
is. Brain's guarantees about it are deliberately small:

- **It always exists.** Every command that resolves a workspace ensures it
  (see [Workspace setup on first use](#workspace-setup-on-first-use)), and
  upgrading Brain provisions it for **every registered workspace** at once
  rather than waiting for each one to be selected. A workspace that predates
  the in-basket, or one whose in-basket a tool pruned, gets it back on the
  next invocation.
- **It is searchable.** The brain-directory view walks it like any other
  bucket, and the command palette carries a **Search capture** row that
  rescopes to it alone. Its contents are walked verbatim: spaces, capitals,
  and the user's own nesting are all preserved and matchable.
- **Capturing into it is one command.** The palette's **Create a new capture
  note** row opens a one-line input modal (*New capture note*). Whatever you
  type is the note's `# ` heading verbatim; its filename is that heading
  kebab-cased (*My Note Name* → `my-note-name.md`). The hint under the input
  names the exact title an empty submission would get — the timestamp the
  modal opened at, `YYYY-MM-DD:HH-mm` — so *If left empty the note's title
  will default to the timestamp 2026-09-23:14-05* writes
  `2026-09-23-14-05.md` headed `# 2026-09-23:14-05`. `Enter` writes the file
  into `capture/` and opens it in a new editor tab, exactly as pressing
  `Enter` on a text file in the brain-directory view does; `Ctrl+U` clears
  the line and `Esc` abandons it. A name already in use gains a numeric
  suffix (`notes-2.md`) rather than overwriting what is there, and the new
  note is in the brain-directory entry set immediately, with no manual
  refresh. This is the one thing Brain writes into `capture/`: it creates the
  empty note and steps back out of the way.
- **Nothing else touches it.** Brain neither organizes, renames, nor prunes
  it. Filing its contents is skill work, not CLI work: the bundled
  `process-capture` skill owns the processing pass (read every item, regroup by
  idea rather than by file, then route each one into a PARA bucket or into
  the task system), and `triage weekly` runs that pass alongside the scratch
  notepad so both in-baskets end empty.

## The fuzzy picker

The search panel of the persistent shell (the brain-directory main view). It
collects entries under the bucket roots and renders a filterable, grouped
list.

- **Typing** filters live. Matching is substring-based: every
  whitespace-separated word in the query must appear as a contiguous run
  in the entry. Slug separators (`-`, `_`, `.`) are stripped before
  matching, so `afloat` finds `ann-afloat` and `annafloat` and
  `ann afloat` all hit. See [data-model.md](data-model.md).
- **Grouping**: matches are grouped under section headers (Capture →
  Projects → Areas → Resources → Archive) showing a per-section count.
  Headers occupy a row but aren't selectable. Capture leads because its
  contents are the newest and least filed; Archive trails because its
  contents are retired.
- **Highlights**: matched characters are colored; the highlight offsets
  are mapped back from the normalized string to the original display
  bytes so they line up exactly.
- **Selecting**:
  - `Enter` → **open directly, in place**. Text-like files open in a **new
    iTerm2 tab** (cd'd to the file's directory, then `$VISUAL`/`$EDITOR`/`nvim`;
    on a sync protocol 2 workspace the tab first protects the file from sync
    replacement until the editor exits);
    everything else hands off to the system `open`; a directory reveals in
    Finder. The brain shell stays open in all cases.
  - `Ctrl-Enter` → **reveal in Finder**. Files resolve to their parent
    directory.
- **Command palette**: `Ctrl-p` opens the one command palette as a modal
  overlay for any action `brain` can run; `Esc` closes it back to the picker.
  Its entry rows name the highlighted file or directory, and can copy either
  path to the clipboard. It includes **Sync brain now**, which
  kicks off a nonblocking background `brain sync`, plus **Show sync status**,
  which reports whether a sync is active. It also includes a
  **Show sync status**, which opens a modal tailing the running sync's live
  transcript — the same lines `brain sync` prints to your terminal — and says
  "No sync is running right now." when there is none (an earlier run's log is
  deliberately not offered, since it looks like an answer to "what is happening
  now?"). `j`/`k` scroll, `G` returns to following the tail, `Esc` closes.
  Under protocol 2 the modal shows the `brain sync status` report instead, and
  **Review sync conflicts** opens the conflict review overlay. **Protect file
  from sync** and **Stop protecting file** protect the highlighted file (or
  ask which) from sync replacement, as `brain sync protect` and `unprotect`
  do; a legacy workspace flashes that they need protocol 2. It also
  includes a
  **Disable daily triage alert** / **Enable daily triage alert** toggle (the
  label swaps to name the action it will take) — the runtime counterpart to the
  portable `enable_daily_triage_check` config variable, which it **writes** as
  well as flipping live, so the choice survives a restart and reaches the
  workspace's other machines. Because a TUI can stay open across day
  rollovers, this flips the daily-triage nudge on or off for the current session
  without a persistent config change; enabling it re-checks immediately, so an
  outstanding triage surfaces the modal at once. The palette also carries one
  **Run \<label\>** row per skill session the workspace offers (see "Skill
  sessions" above), **Start new brain session**, **Rename session**, **Close a
  brain session**, **Show main brain session**, and one **Show \<title\>
  session** row per open manual or skill tab. Rename and Close list actionable
  sessions first and disabled sessions last.
- **Cancel**: `Esc` / `Ctrl-c` exits with no action.

See [keybindings.md](keybindings.md) for the complete key table including
movement, paging, and query editing (`Ctrl-u`, `Ctrl-w`, Backspace).

## The directory tree

The brain-directory view's second sub-view. A flat ranked list answers "where
is the thing I can name"; a tree answers "what is *in* here", which is the
question you have once you have landed somewhere and want to see its
neighbours. Both are the same main view, so the three-view cycle is unchanged.

- **Entering it.** `Alt+Enter` on the highlighted search result, or the
  palette's **Explore** row. The tree opens **rooted at the current search
  scope**, expanded along that entry's ancestors, with the entry selected — so
  you arrive looking at the thing you were already pointing at, in context.
  (`Alt+Enter` rather than `Shift+Enter`: see [keybindings.md](keybindings.md)
  and [decisions.md](decisions.md).)
- **Entering it with no cursor.** `Ctrl+E`, or the palette's **Open the file
  explorer at the brain root** row, from either sub-view. It depends on nothing
  you are pointing at: the tree re-roots at the brain root with **every**
  directory collapsed, which is the way in when you do not yet know what you
  are looking for. Unlike `Alt+Enter` it carries no scope, so it re-walks every
  bucket for the one open.
- **Leaving it.** `Alt+Enter` again, or `Esc`. `Esc` here means "back to
  search", not "quit" — the one key whose meaning differs between the two
  sub-views. `Ctrl+C` still quits from either.
- **What it shows.** Exactly the entries the search picker already collected:
  the same scope, the same hidden-file exclusion (until you ask for them), no
  second walk of the disk.
  Entering the tree therefore costs no disk I/O. (Four paths deliberately widen
  past the picker's entries, and only those re-walk: the `../` row, a
  palette-picked Explore target from outside the current scope, `Ctrl+E`, and
  a tree that is showing hidden files — the picker holds none of those.) It
  also means the tree is refreshed the way the list is: `Ctrl+R` re-walks the brain
  directory and rebuilds **both** sub-views from that one walk, so a refresh
  from either side can never leave the other holding a deleted entry. A
  refresh keeps the cursor where it was, unless the walk came back without it
  (you just trashed it), in which case the selection is dropped rather than
  left naming a path that is gone.
- **Rescoping follows.** The palette's *Search capture* / *Search projects* /
  … / *Global search* rows re-walk one bucket (or all of them) into the
  brain-directory view, and the tree moves to the new scope's root with them.
  The palette opens over the tree as readily as over the list, so a rescope
  chosen from the tree changes what the tree is showing.
- **Ordering.** Directories before files, each case-insensitively, so folders
  read as a block at the top of every level.
- **Colour says what a thing is.** Every row is tinted by its kind, so a level
  reads at a glance without anyone parsing extensions: **directories** cyan and
  bold, **scripts and source** green, **notes and markup** plain text, **data
  and config** yellow, **documents and media** purple, **archives** red, and
  anything unrecognised dim. A directory's label also carries a trailing `/`,
  so folders-before-files still reads on a terminal with no colour. A name with
  no extension counts as a note, which is what `README`, `LICENSE`, and most
  bare brain files are (a bare dotfile like `.gitignore` included). The `../`
  row is styled as navigation rather than content. A **hidden** (dotted) row
  keeps its kind's hue and is dimmed on top of it, so the colour still says
  what the thing is while the dimming says it is normally out of sight.
- **Hidden files, when you want them.** `.` toggles them, the conventional
  dotfile key, free here because the tree has no query line. A row is hidden
  when **any** part of its path below the walk root is dotted, so `.obsidian/`
  and the ordinary-looking `notes.md` inside it come and go together rather
  than the directory reappearing to hold its own child. The choice is a
  two-halved toggle: the palette row names the next flip (**Show hidden
  files** / **Hide hidden files**) and writes `show_hidden_files` back to
  portable config, so it survives a restart and reaches the workspace's other
  machines, and `brain config set show_hidden_files=true` starts the shell that
  way. Showing them **re-walks**, because the search picker's entry set holds
  no dotted names at all — and the search sub-view is deliberately left that
  way: this is the tree's state, not the picker's. Hiding them again drops a
  cursor that was sitting on a dotted row rather than leaving it on a node
  nothing draws.
- **The cursor brightens the row, it does not repaint it.** The selected row
  takes the selection background, bold weight, and a **brighter version of its
  own colour** — 12.5% more perceptual lightness, computed in Oklab so the hue
  does not drift — so moving the cursor never costs you what the colour was
  telling you. Brightening rather than bolding is what makes the cursor visible
  on a **directory**, whose base style is already bold. A hidden row stays
  dimmed while highlighted: it is still hidden, and the lift is measured from
  its own dimmed colour, so it brightens relative to itself.
- **Real directories, not sections.** The tree nests every entry under its
  actual parent directory, so what you read is the filesystem, not the search
  view's `Capture` / `Projects` section headers.
- **The `../` row.** When the tree is rooted below the brain root (a scoped
  search), a synthetic `../` row sits at the top. `Enter` on it re-roots the
  tree one level up, re-walking because it deliberately widens past what the
  picker is holding. It disappears at the brain root, and
  the model refuses to return a parent at or above it, so the tree can never
  walk out of the workspace. `Ctrl+G` / `Ctrl+D` skip the row rather than
  acting on it.
- **Acting on a node.** `Enter` opens it exactly as the search sub-view would
  (text → editor tab, blob → system `open`, directory → Finder); `Ctrl+Enter`
  reveals, `Ctrl+G` converts a markdown file to PDF, `Ctrl+D` trashes. These
  are the same `EntryCommand`s the palette runs, resolved against whichever
  sub-view is in front, so the palette's contextual rows name what you are
  pointing at in the tree.
- **Navigating.** `↑`/`↓` (or `Ctrl+K`/`Ctrl+J`), `PgUp`/`PgDn`, `Home`/`End`,
  `→`/`←` to expand and collapse, `Space` to toggle. With no query line to type
  into, the vim keys are free and alias the arrows: `h` collapses, `j` moves
  down, `k` moves up, `l` expands. Shifted, they are about the **level**
  instead: `H` and `L` jump to the first and last row among the selected node's
  own siblings — the children of its parent, at its own depth — where
  `Home`/`End` take the first and last row of the whole visible tree. At the
  top level the `../` row is genuinely the first of that list, so that is where
  `H` lands. **A movement never clears the highlight**: `←` on a top-level row
  has nothing to collapse, and leaves the row selected rather than leaving the
  tree with no cursor at all.

**Explore is a palette command**, listed in every view like every other
command. With an entry in context it reads *Open the explorer on 'atlas'*; with
none it reads *Open the file explorer on a file or directory* and asks
**"Explore which entry?"** through the entry target picker first, then opens the tree on the
chosen path (bringing the brain-directory view forward with it). It accepts a
file or a directory alike, and **the chosen path is always what the tree opens
to and selects**: the root comes from the current search scope when that scope
contains the path, and otherwise from the full bucket set, because the target
picker offers every bucket while the search may be scoped to one. (Entering the
tree with `Alt+Enter`, or on a target the scope already holds, still costs no
disk I/O.) Its gray hint is `[⌥↵]`. Both wordings name the destination, so a
reader who knows they want "the explorer" and not "explore" still finds the
row. The two rows beside it are its cursor-free counterparts: **Open the file
explorer at the brain root** `[^E]`, which needs no target at all, and **Show
hidden files** / **Hide hidden files** `[.]`.

## Create a PDF from markdown

When the highlighted entry is a markdown file (a name ending in `.md`), two
extra affordances appear:

- The **command palette** grows a leading **"Create PDF for '<file>'"** row
  (`[^G]`), default-selected so `Ctrl-p` → `Enter` runs it immediately.
- **`Ctrl-G`** fires it directly, first raising a small green **yes/no
  confirmation modal** ("Would you like to create a PDF for '<file>'?").
  `Enter`/`y` confirm, `n`/`Esc` cancel, `←`/`→`/`Tab` toggle the buttons.
  (The palette row skips the modal — choosing it is already a confirmation.)

Either way, `brain` converts the markdown to a **colocated, same-name PDF**
(`plan.md` → `plan.pdf`, in the same directory) using the user's
`markdown-to-pdf` tool with `--compact`, then opens the result with the system `open`. In the
persistent shell this happens **in place** — the brain shell stays up, and the
search list **auto-refreshes** so the new PDF appears immediately. Any
pre-existing PDF at that exact path is replaced so the output name always
matches the source. Only `.md` is offered (the converter's sole input); the
label elides a long filename to fit the palette. See
[integrations.md](integrations.md) for the tool handoff.

## Delete an entry

When any entry is highlighted (a file **or** a directory), two affordances
appear:

- The **command palette** grows a trailing **"Delete '<file>'"** row (`[^D]`).
  It is deliberately last and never default-selected, so a stray `Ctrl-p` →
  `Enter` can't delete.
- **`Ctrl-D`** opens a small **red** yes/no confirmation modal ("Delete
  '<file>'? It moves to the Trash."). Because deleting is destructive the
  modal **defaults to No**: `Enter` cancels, and deleting takes a deliberate
  `y` (or a toggle to Yes first). `n`/`Esc` cancel. The palette's "Delete" row
  routes through the same modal (the guard is never skipped).

Confirming moves the file or directory to the **Trash** (via Finder, so it's a
recoverable, user-style delete — a `Put Back` away, not an `rm`), then the
search list refreshes so the entry disappears. This happens **in place** and
the shell stays up. The label elides a long filename with the same threshold
as the "Create PDF" row.

## Open tasks

`Ctrl-t` (or palette item "Open tasks") switches to the **tasks main view**,
the ratatui task-management surface backed by the selected root's
`tasks/{tasks,habits}.csv`
(today / MIT / past-due / week / habits views, agenda, triage). It is the
startup default and `brain tasks` opens straight onto it. The tasks view is
in-process — a main view of the same shell, not a separate binary — so the
switch is instant and the brain panel stays open beside it. See
[integrations.md](integrations.md) for the tasks-view shell-outs
(agenda / habits).

## Help and version

`brain --help` / `brain -h` print the clap-generated usage (with the
long-form command descriptions and the TUI key summary). `brain --version`,
`brain -v`, and `brain version` all print the same crate version line:
`brain <semver>`. Version output exits before the startup prerequisite gate.

The crate version in `Cargo.toml` is the single source of truth. Every committed
change bumps it according to SemVer: before v1, additive user-visible features
bump the minor version and compatible fixes/internal changes bump the patch
version. The user will explicitly decide when `brain` is ready for `1.0.0`.

### Workspace setup on first use

`brain -w family` on a machine that has never had `~/family` sets it up instead
of reporting what is missing. `workspace::initialize::initialize_workspace_directory`
runs before readiness for every ordinary command and is idempotent:

1. **The root directory.** Created when missing. If its *parent* is missing too,
   Brain refuses instead: an unmounted volume looks exactly like a missing root,
   and quietly creating an empty workspace over one would read as data loss.
2. **The portable manifest.** Written from the workspace UUID the registry
   record already carries, so joining a machine needs no
   `brain workspace repair --manifest`. Never written over one that already
   exists, so a manifest that just arrived over sync stays authoritative.
3. **The configured sync**, when there is one. The direction is decided once:
   - **This machine has never synced this workspace** → a full **both-ways**
     establish. Content created before sync was configured has never been
     uploaded, and a pull-only run would strand it locally forever.
   - **Already established, but the root is empty** → **pull**; the remote is
     the source of truth.
   - **Otherwise** → nothing extra. The ordinary startup pull and the
     change-triggered push own the steady state, so this costs two filesystem
     checks per command once a workspace is established.
4. **PARA and the task tables**, when the root is still empty afterwards:
   `capture/`, `projects/`, `areas/`, `resources/`, `archive/`, `tasks/`,
   `tasks.csv` and `habits.csv` with their headers, both ID counters at `1`,
   and the two lookup
   CSVs. Existing files are never overwritten, and an explicit
   `enable_triage_habits: false` in portable config is honored rather than
   reset. If sync is configured, the freshly seeded workspace is then pushed.

**On the new sync engine (protocol 2)** step 3 only asks the runner for a
sync and returns, so step 4 cannot wait for it. Brain still writes the task
store at once (header-only tables carry no rows to sync, and the ID counters
and `tasks/SCHEMA.json` are never synced), so task commands work on a joining
machine immediately. Everything else step 4 writes could already be on the
remote, and a default written first would be captured as a newer local edit
and replace it everywhere. So an empty root records that its seed is owed
(`workspace-seed.owed` in the workspace's `sync-v2` cache directory) and the
command says `Joining <name> from its sync…`. A later command seeds it once the
runner has completed its first remote check, nothing is downloading or
installing, and no install waits for a missing object; the absent-only writes
then add only what the remote lacks, and a `Sync` request publishes them.

The access mode Brain adds to `.config/config.json` waits the same way on
every root bound to the new engine: until the workspace's first remote check
has completed, and while a join is still installing what the store holds,
Brain neither creates nor changes it, and the first command after that adds
it if the remote's config has none. On an empty root, the managed
`AGENTS.md` the skill refresh writes also waits, until the seed above is
written, so a joining Mac takes the other Mac's instructions instead of
replacing them. An agent started in that window gets the same instructions,
composed in memory and written nowhere, and the access mode reads as
`unrestricted` until the remote's arrives.

The `capture/` in-basket is the exception to the opt-outs below: it is
ensured **unconditionally**, right after step 1, for every command that
resolves a workspace. It is where the user puts things, so it exists from the
moment the root does, whatever command happened to create the root. Creating
it is one idempotent `create_dir_all` that never touches existing contents.

Two command families opt out of everything past step 1. A **sync** command
(`brain sync`, `sync status`, `check`) owns the network for its own run, and a
**registry-management** command (`workspace rename`/`alias`/`default`/`list`/`migrate`)
is not a request to use a workspace, so neither writes portable config as a side
effect.

### What `brain sync` reports

Sync output names the step, **what it found**, and **what it decided** — a step
name alone leaves a long pause ambiguous between "working" and "nothing to do":

```
Probing the remote workspace identity…
  found: remote belongs to this workspace (dfbc1768-…) → proceeding
Starting rclone sync; live file progress follows…
  found: no files differed between this machine and the remote
Merging task and habit CSVs by row id…
  found: no task or habit rows differed
```

A run that moved files reports the counts (`found: 3 file(s) transferred`); a
failed one names the error count and the verdict (`→ the run is not clean`); a
phase that is skipped says why (`decision: skipping the task/habit merge — the
file sync aborted, so its result cannot be trusted`). The same lines are what the
palette's **Show sync status** modal tails.


Under protocol 2 the lines name the runner's phases as they begin, then one
summary:

```
Checking local changes in family…
Uploading 3 files (14.2 KB)…
Checking the remote…
Applying 2 files (3.1 KB)…
Sync complete: published 1 revision, applied 2 files, 0 paths not syncing, 0 conflicts.
```

A phase too short to be seen between two looks at the status (they are
100 ms apart) is not printed; the lines that are printed always keep this
order.
### Which workspace a command acts on

In precedence order:

1. **`-w` / `--workspace`** — always wins.
2. **`BRAIN_WORKSPACE`** — every process Brain launches (agent panels, lifecycle
   hooks, `reindex` children) receives it, so anything run from inside a
   workspace's session acts on that workspace with no flag. This is what makes
   the bundled skills correct: they call `brain …` without a selector, and inside
   a `family` panel those calls reach `family`. It is inherited by subshells, so
   a subagent in its own shell gets the same answer.
3. **The current directory** — Brain walks up from where you are, the way git
   finds its repository, and selects the workspace whose registered root contains
   it. `cd ~/family && brain sync` syncs `family`; so does running it from
   `~/family/projects/work__thing/notes`. Roots and the working directory are
   compared after resolving symlinks.
4. **The machine default** — a person typing `brain` from somewhere that is not
   inside any workspace.

`BRAIN_WORKSPACE_ID` still validates the outcome: if the resolved workspace's
UUID disagrees with the launching one, the command fails instead of acting on the
wrong brain.

The launching workspace deliberately outranks the current directory. An agent
panel opened for `family` stays on `family` even while it reads files under
another root — otherwise a `cd` inside a session would silently retarget every
command it ran afterwards, and would disagree with the `BRAIN_WORKSPACE_ID` the
panel was launched with.

### Strict workspace selection for Brain's own children

Every child process Brain spawns for its own work carries
`BRAIN_REQUIRE_WORKSPACE=1`, and a process that sees it **refuses to run without
an explicit `-w`/`--workspace`**. A code path that builds a `brain …` command and
forgets the selector then fails loudly instead of quietly operating on whichever
workspace happens to be the default — which, in a two-workspace setup, silently
syncs or mutates the wrong brain.

It applies only to Brain-spawned children. Typing `brain sync` yourself still
uses the default workspace, which is the whole point of having one. The agent
panel is covered by a stronger mechanism already: it receives `BRAIN_WORKSPACE_ID`,
so an agent-issued command that resolves a different workspace fails on identity
rather than on a missing flag.

## Temporary download links

`brain share path/to/paper.pdf` uploads the selected local file when needed and
prints a signed download URL valid for **7 days**. Paths may be absolute or
relative to the command's current working directory and must resolve inside
the selected workspace (`--workspace/-w`). Omitting the path opens a terminal
prompt. Invalid, missing, and out-of-workspace paths produce a clear error.

```sh
brain share ./paper.pdf
brain share /path/to/workspace/resources/paper.pdf --expires "1 hour"
brain share ./resources/book --expires 3d
brain share ./paper.pdf --expires 30min --json
```

Expiration is a positive whole number plus a case-insensitive unit, with
optional whitespace between them. Quote values with spaces at the shell.
Blank and omitted expiration both mean 7 days. Singular and plural units work
regardless of the number (`1 hours` is valid).

| Unit | Accepted tokens |
| --- | --- |
| Seconds | `s`, `sec`, `secs`, `second`, `seconds` |
| Minutes | `m`, `min`, `mins`, `minute`, `minutes` |
| Hours | `h`, `hr`, `hrs`, `hour`, `hours` |
| Days | `d`, `day`, `days` |
| Weeks | `w`, `wk`, `wks`, `week`, `weeks` |
| Months (30 days) | `mo`, `mos`, `month`, `months` |
| Years (365 days) | `y`, `yr`, `yrs`, `year`, `years` |

Backblaze limits direct links to 7 days. Longer durations, including positive
whole months and years, are recognized but rejected with that limit explained.
No duration is silently shortened. Expiry is enforced by Backblaze without a
running Brain process or cleanup job. It cannot remove downloaded copies.

For a directory, Brain writes `<directory>/<directory-name>.zip`. Members are
relative to that directory, and empty subdirectories are retained. An existing
same-named ZIP is replaced only after the new archive completes. The archive
itself, symlinks, special files, and recognized metadata are omitted recursively:

- Brain's `.METADATA.json`, `.config`, agent directories (`.agents`, `.claude`,
  `.codex`, `.opencode`, `.pi`, `.windsurf`), `AGENTS.md`, `CLAUDE.md`,
  `.brain-*` and triage transaction scratch, transaction locks, task/habit ID
  counters, lookup CSVs, and sync check markers.
- Finder/Windows metadata (`.DS_Store`, `._*`, `__MACOSX`, `Thumbs.db`,
  `desktop.ini`, `.localized`, Spotlight, trash, and filesystem event folders).
- Version-control directories, `.cache`, Python caches/bytecode, `node_modules`,
  `.venv`, `.env`/`.env.*`, and editor swap/backup files.

Ordinary JSON files and other hidden user files stay in the ZIP. This is a
known-artifact filter, not a content-based secrets scan. The ZIP remains local
and remote after link expiry; it participates in later ordinary syncs. Explicit
sharing uploads the selected artifact even when an automatic-sync size or
exclude rule would skip it.

The palette always lists **Share a file or directory**. Search and file explorer
selections become **Share '<name>'** and go straight to the expiration modal.
Other views ask for a path first. Empty expiration means 7 days; invalid input
stays editable with an inline error. Sharing shows progress without blocking the
TUI. Success shows the exact expiry and copies the URL to the macOS clipboard;
Enter copies again. Esc cancels or closes. Cancellation can leave a completed
private upload or an excluded `.brain-share-*.tmp` after abrupt interruption,
but does not publish a public bucket or print a successful link.

Sharing requires configured B2 sync, a private bucket, rclone, curl, and a
non-master B2 application key usable through the S3 API with the existing sync
permissions plus download access. Client-side rclone crypt is rejected because
a direct cloud URL cannot decrypt it. Server-side B2 encryption is compatible.
Progress and expiry go to stderr; stdout contains only the URL, or the JSON
result requested by `--json` (unless global `--verbose` is explicitly enabled).

## Native task removal

Native task removal uses a consented plan and the shared grouped
transaction, including dependency and project-reference policy. The service
rechecks immutable identities and before-images immediately before commit;
changed inputs return `stale_plan` without deleting a row. Machine-local durable
operation records support recovery without repeating committed deletion. A
completed resume returns its original receipt, and status is read-only. Preview
refuses pending recovery rather than inspecting partly installed task data.
CLI lifecycle modes expose the same durable operations.

Configured linked-issue cancellation now has durable per-issue progress. All
preflights run before the first cancellation; a partial failure preserves the
local task group and supplies an operation ID. Resume queries uncertain outcomes
and never repeats a confirmed cancellation. Remote success cannot override local
edits, policy changes, actor identity, or changed adapter configuration: local
commit requires the complete original snapshot to match again. After resume
queries provider status and resolves uncertain history, an uncommitted operation can be abandoned while
preserving local rows and the external history. Active executors and unknown
outcomes block abandonment. Status remains a read-only view of saved progress.

### Deterministic removal consent and output

Bundled `/todo`, `/triage`, and task-to-project conversion guidance use native
removal for the exact consented targets. Agents preview, collect dependency and
linked-issue policy choices, then pass `--yes` and the preview fingerprint as
`--expect-plan`. Bulk drops use one batch; the CLI owns task references and
project link cleanup. Failed adapters use native status/resume rather than
agent-tool cancellation, and conversion reports incomplete source removal.
Backlog purge/dedupe retain their specialized commands. Notes and projects
retain their archive workflow.

The following commands show preview, dependency rewiring, keeping linked issues
for a batch, and explicit habit removal:

```sh
brain tasks remove T17 --dry-run --json
brain tasks remove T17 --dependents rewire --yes
brain tasks remove T17 T18 --linked-issue keep --yes --json
brain tasks remove H42 --habit --yes
```

Only the selected rows are removed. `reject` blocks surviving dependents;
`unlink` removes their references to selected rows; `rewire` replaces those
references with surviving prerequisites. There is no recursive cascade deletion.
Habit intent does not expand to completed history, and managed triage habits
remain protected.

Project-reference cleanup scans the metadata directly inside each active or
archived project folder, including projects inside archive grouping folders.
Nested resource and backup metadata inside a project are left untouched
and cannot block removal; malformed project-root metadata still blocks it.

`brain tasks remove T17 --dry-run --json` returns a versioned preview with
its fingerprint, resolved targets, effects, and typed blockers. Targets are
resolved together, deduplicated, and sorted; inherited listing filters and
alternate CSV selectors are rejected. Dry-run needs no consent and does not
change task/habit/project data or invoke an external adapter. Normal bootstrap
maintenance remains outside that task-data guarantee.

A terminal caller receives the concrete preview, fixed choices for omitted
policies when they block execution, and an explicit `yes` confirmation.
`--yes` records consent without choosing policies or bypassing protection.
JSON and nonterminal callers never prompt; apply requires `--yes`.
Confirmation is independent of agent use: a human can preview and confirm
directly, and CLI and TUI execution use the native service.
`--expect-plan HASH` must match the fresh preview, and apply validates the
exact displayed plan against a freshly read date. It cannot be used with dry-run.

`brain tasks remove --resume OPERATION_ID [--json]` resumes the original scope;
`--operation-status OPERATION_ID [--json]` reads saved operation evidence;
`--abandon OPERATION_ID --yes [--json]` closes an eligible uncommitted operation.
These modes reject targets, habit/policy/preview/fingerprint flags; resume and
status also reject `--yes`. Their service paths bypass target selection and the
ordinary mutator session. Status skips selected-workspace readiness/actor repair,
removal transaction recovery, adapters, receiver startup, and operation/task
writes. Mandatory machine migrations and managed-skill compatibility reconciliation
still run first on every non-help/version invocation. Apply/resume/abandon retain
mutation-ready workspace bootstrap.

For example, a saved operation's public status envelope has this shape (the
fingerprint and UUIDs here are synthetic):

```json
{
  "schema_version": 1,
  "kind": "operation",
  "operation_id": "532d1706-e73a-41cd-b3b1-e5e68be88974",
  "phase": "prepared",
  "fingerprint": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "targets": [{
    "csv": "tasks",
    "task_id": "T17",
    "task_uuid": "8eac10ae-dd71-434f-a67d-e041222fb7af",
    "task_name": "Example task"
  }],
  "external": [],
  "receipt": null
}
```

Use the returned `operation_id` for status/resume/abandon. Status reads saved
local evidence; only resume queries uncertain provider outcomes. Partial remote
success cannot be rolled back by a local transaction: an external failure keeps
all local rows and reports `external_pending` plus the operation ID. Resume
preserves acknowledged successes. Abandon closes only an eligible uncommitted
operation and preserves both local rows and recorded external effects; it cannot
undo a committed removal or an already completed remote cancellation.

JSON writes exactly one `schema_version: 1` object to stdout, including with
`--verbose`; human output and diagnostics go to stderr. Kinds are `preview`,
`result`, `error`, and `operation`. Ready previews and committed results exit 0,
validation/consent/stale-plan failures exit 2, and operational failures exit 1.
A committed result with derived-output warnings remains successful and reports
`committed_with_warnings`. Broken syntax retains clap diagnostics and exit 2.
JSON also disables bootstrap readiness/persona prompts; required readiness
failures return promptly without bypassing workspace validation. Removal skips
the startup PDF prerequisite gate: missing PDF tooling cannot prevent a
canonical commit. Derived-output handling reports rendering failures afterward.

After a commit, one batch refresh drops every removed callout from MIT,
Suggested order, and Cut order. Explicit eligible successors inherit the earliest
original slot per section; existing successor callouts win and are preserved.
Introduced successors appear once per section. Cut order only drops entries.
A missing, deferred, backlogged, done, or blocked successor is drop-only, with
no search for a later chunk. Habits and completed history are derived once from
the current CSVs, while unrelated notes and appendices are preserved.

A missing agenda needs no action. Read, snapshot, transformation, write, and
PDF failures become persisted `agenda_refresh_failed` warnings after commit.
An existing printable is retained until a successful renderer produces a
nonempty regular staged file that can replace it atomically. No printable is
created when none existed. An interrupted LocalCommitted refresh retries its
existing printable even if Markdown is already accurate; a saved Complete
receipt returns unchanged without rerendering. Rendering failure cannot undo
canonical removal or add agenda paths to the receipt's canonical `updated` list.

Removal adds no sync tombstones, cascade policy, or CSV merge-policy changes.
The existing three-way task sync keeps its delete-versus-edit reconciliation
rules: deletion against an unchanged row deletes it, while delete versus edit
keeps the edit and records a soft conflict.

### Native removal from the tasks view and backlog maintenance

Ctrl+Backspace and the Remove palette command open a native deletion dialog with
the same task-only picker. No agent frontend is required. The dialog uses rounded
red chrome, padded and wrapped content, highlighted action rows, and one fixed
navigation footer. Cancel is selected by default. Use arrows or Tab to choose an
action and Enter to select it, or press `d` to confirm Delete task directly from
any selected choice. The Delete task row shows `[d]`, and the Remove palette row
advertises the modal shortcut. Typing `y` does not bypass the selection.

The dialog names the task and explains that deletion has no undo. It shows named
changes to related tasks and projects, linked issues that will be canceled, and
any blockers or warnings. Internal fingerprints and CSV update paths stay out of
the interface. When other tasks wait on the selected task, choose whether they
should keep waiting for its prerequisites or stop waiting for it. Those other
tasks are not deleted. Linked-issue choices say whether to leave issues unchanged
or cancel them too, and appear only when relevant. Choosing either kind of option
rebuilds the preview and returns selection to Cancel; it never deletes immediately.
Delete and its `d` shortcut are unavailable while a blocker remains, during
running work, or when recovering a saved operation.

Confirmation uses the captured fingerprint and current date. Once accepted, the
modal closes immediately and its targets disappear from views and target
pickers while the native write waits for ownership. Preview copy says Brain is
checking deletion details and that nothing has been deleted. Stale inputs
restore visibility and require another explicit preview and confirmation.

Completion uses the same FIFO, captures UUID and date when confirmation opens,
and immediately projects done state after confirmation. A persistent saving
indicator stays visible while accepted changes are queued or running. Navigation,
view switches and refreshes remain usable and retain pending effects. Failed
changes remove only their own effect; successful results and later jobs cannot
erase an earlier error or recovery obligation. Agenda and refresh warnings after
a commit keep the saved change visible. Completing an already-done habit
occurrence never creates another next occurrence.

Remove reopens recoverable deletion work. Recovery offers Check progress,
Retry deletion, and Stop trying to delete with the same selection controls.
Stopping requires a second confirmation, defaults to Go back, preserves local
rows, and cannot undo external cancellations. Unknown external outcomes must
first be reconciled. PageUp/PageDown scroll long details without moving action
selection. Settlement preserves surviving task selection or its nearest row,
main view, panel focus, and any newer modal. Errors and warnings remain in the
persistent banner after the originating modal closes.

Normal quit commands, including Ctrl+Q and the palette, wait for accepted task
changes to settle and explain that saving is pending. Read-only previews alone
do not block quit. The queue is local to the running TUI: forced termination can
lose unstarted intents; durable removal receipts retain their existing recovery
guarantees. CLI completion and removal remain synchronous.

Backlog purge and dedupe use the same grouped removal transaction and recovery
records, with no habit opt-in and linked issues kept. Purge rewires dependent
tasks and records all selected tasks' project history and notes together.
Projects resolve from the exact active directory, otherwise one matching
basename under `archive/projects/`; ambiguous archive matches block the batch.
Missing projects produce a warning without creating history or directories.
Invalid history or unreadable, non-UTF-8, or symlink notes block the batch.

Dedupe selects only a unique active twin created after the parked task's parking
date. It substitutes the survivor in structured dependencies, see-also items,
and every exact project task membership, retaining the survivor's forward project
and issue fields. Substitution-created cycles and missing prerequisites block
the batch. Ambiguous twins are skipped; dry-run and report JSON include `skipped`
entries with `task_id`, sorted `survivor_ids`, and `ambiguous_survivor` code.
Existing dry-run and report keys remain available; routine success stays silent.
Empty candidate sets create no operation. Apply and resume never expand the
saved candidate set or choose a different survivor.

### Installing a supported older version

Use a migration-aware standalone installer with the older source checkout:

```sh
BIN_DIR="$HOME/.local/bin" /path/to/current-brain/install.sh \
  --name brain --target-source /path/to/older-brain
```

An old target requires an already installed migration-capable coordinator.
Current profiles support audited 0.101.0, audited 0.105.3, and the coordinator's
exact current version. The installer rejects unknown targets and incompatible
workspace identity, schema, active removal, unresolved receives, or managed ownership
before replacement. Every registered root must be available for downgrade; none
is invented. Upgrades continue to retain missing roots as pending. Available roots
are attempted independently after this downgrade availability check.

With a coordinator at least 0.106.20, installation first prepares interrupted
receives for available workspaces. It attempts one verified pull per incomplete
receive, or reconciles an already completed receive without network access. Clean
workspaces add no network dependency. Active syncs, identity errors, offline
failures and unresolved conflicts stop installation while retaining the installed
executable and recovery evidence. Diagnostics name the workspace, actual cause,
and an exact recovery command using the selected executable path and workspace.
Preparation never invokes destructive repair/resync or changes the machine version
stamp. Preflight remains read-only. Earlier coordinators retain their existing
safe refusal and explicit recovery behavior.

Preflight renders private copies of instructions, config, extensions and plugins
without editing live customization. Apply publishes compatible instructions,
skills, narrow config changes and legacy source projections together before
replacing the executable on either upgrade or downgrade. An apply failure leaves that
executable available for recovery and does not print installation success.
Retry through the current installer after repairing the reported cause.

Close every Brain TUI and wait for running commands to finish before installing.
The current helper holds exclusive invocation ownership through migration,
publication and replacement; active commands or lifecycle evidence cause a clear
retry refusal. Ordinary commands loaded before replacement check their compiled
version against the executable now on disk before proceeding. Help/version remain
available while installation owns the guard. Protected finalization requires a
coordinator at least 0.106.14. For an installed 0.106.0-0.106.13 coordinator, run
the current installer without `--target-source` first, then retry the downgrade;
the refusal prints the exact command for the selected bin directory and name.

Canonical extension files stay present. Downgrade writes supported equivalent
legacy hook blocks with retained before-images and provenance, so later ordinary
old-version `skills sync` retains those additions. Re-upgrade deduplicates identical
mixed definitions, but refuses conflicting old-client edits without overwriting
either source. A narrowed capability selection or hook scope that the old version
cannot represent is an explicit refusal. Unrelated config changes and foreign
files remain intact. The target's existing workspace minimum version is honored.

These capability checks also run before this machine has a package receipt.
Legacy-only and plugin selections retain their meaning; canonical-only selections
must still have an equivalent target representation. Portable modern AGENTS without
local instruction ownership refuses downgrade without changing the document.
Run `brain skills sync --all-workspaces` with the current Brain version, resolve
any reported conflict, then retry the downgrade.

Ordinary files, nested binary references and literal source bytes are preserved.
Source symlinks, special files, reserved render markers, core/plugin collisions
and protected live destinations fail closed. Temporary copies are removed on exit.
The actual target generates the skill bytes. 0.101.0 receives compatibility
revision 0 and 0.105.3 receives revision 1, both with schema-1 ownership manifests.

This guarantee covers the standalone installer transition and refresh. An old
binary's later ordinary startup or explicit sync still has its historical
behavior, including all-root bootstrap and destructive managed-tree replacement.
Already-running historical ordinary CLI processes do not implement the new
invocation guard; only their existing workspace locks coordinate them.
Historical installers fail safely when the installed modern binary detects an
incomplete downgrade protocol. Direct Cargo replacement, manual copying, old
run wrappers and installation managers without this modern handoff are outside
this guarantee.

After a task change saves, sufficiently fresh canonical rows take precedence over
its temporary projection. A later external reopen or restoration becomes visible;
refresh errors keep the saved change projected until fresh evidence arrives.
Contradictory deletion recovery records remain explicitly uncertain and retain
the operation's recovery controls.


### Agenda planning and task-only requests

`/agenda` owns first builds, routine plan revisions, explicit regeneration, and
printable agenda artifacts. `/todo agenda` and `/todo plan-day` forward to it;
`/todo today`, `what`, `next`, and counts keep their task-only meaning and create
no agenda or PDF. Planning resolves `brain env get agenda_markdown_dir` and
`brain config get agenda_dir`, uses real task/habit state and explicit anchors,
calendar occupancy, and cutoff settings. Empty extensions impose no personal
schedule, named mandatory habits, or task-type quota. The existing document
structure and two-page body target remain, with Completed today allowed to spill.

Native task/habit mutations, including keyed managed-triage completion, continue
to synchronize existing Markdown and refresh an existing PDF. A deliberate plan
revision uses the agenda skill; a native mutation does not ask the agent to
rebuild it. Daily/weekly triage keeps its seven hook phases and runtime `require`
gate. Capture and agenda procedures load only when the run actually needs them;
weekly-to-daily chaining begins at the daily opening phase, including maintenance.

Daily triage asks at most one question round. It proposes one plan for every
past-due and chronic-ignore task: today while remaining capacity lasts, spread
across the next five days, or backlog at five or more defers. The user confirms
it with free-form exceptions. At-risk and stale-waiting hits are report-only,
and extension steps add at most one question to the same round. An agenda built
from triage asks nothing. Hard-deadline rows never join a proposed defer, and
their individual review happens inside the round. Native no-penalty defers,
preview-bound removal consent, and deliberate backlog maintenance are unchanged.

Triage always names tasks, with the ID in parentheses as a lookup handle. Plans,
questions, and options use a short name of at most four words, such as
"Defer Alex Kim intro task (T123)". Reports and digests use the full task name.
A bare ID is never the way triage refers to a task.


Agent launches explicitly receive the selected workspace's reconciled `AGENTS.md`
and trusted channel response rules for interactive, SMS, and email requests in
both access modes. This applies to fresh and resumed main/manual/skill tabs and
receiver recovery. Missing or oversized instructions fail before spawn. Existing
frontend instructions are preserved; Claude requires support for disabling prompt
snapshots on resume, and Codex requires bounded native instruction introspection.


### Complete package repair after sync

All skills-sync entry points publish workspace instructions, rendered skills and
compatibility config changes together. The split migrates explicit legacy
allowlists only with positive old-generation evidence; an already-current
portable contract preserves a deliberately narrowed list even on another machine.
An absent receipt alone never expands access. Missing roots remain pending and
one failed root does not prevent repair attempts on the others.

A pull records its in-progress state before receiving portable files. If Brain
stops after instructions arrive but before their sources, ordinary commands and
launches refuse the incomplete generation. `brain sync --pull -w <workspace>`
or `brain sync repair -w <workspace>` finishes one verified receive before startup
resumes. Repair retains its existing baseline safeguards. Failed recovery remains
retryable. A completed receive whose instructions and sources disagree is a
reported conflict, with evidence retained and no automatic repeated pull.
Its diagnostic identifies the actual repair target, such as an invalid extension
or a local receipt write failure, without exposing source contents or parser output.

A workspace on sync protocol 2 has none of the waits above. Its skill installs,
agent launches, startup refreshes, `brain share` and queued skill sessions never
take the workspace sync lock or wait for a running sync, and there is no
interrupted-receive state: each file is installed atomically and the runner
resumes its own installs. When the runner installs extension or plugin sources
from another Mac, it re-renders the skill package once that pass settles, in the
background and under the skills install lock only. A launch that lands while
such a re-render runs waits for it (up to 30 seconds), never for a transfer,
and is never refused because of sync.

A generated-only AGENTS document is setup infrastructure: empty-root PARA and
task initialization still run, and the initial configured pull precedes PARA
creation. Existing user prose is preserved; instruction symlinks are refused.

Preparing another launch for the same actor retains files already selected by the
first. Selected skills use verified content-addressed cache generations; unchanged
generations are reused without writes. The trusted launch catalog allows reading
only its selected definitions and packaged resources, without broadening normal
workspace access or authorizing execution or delivery.


Machine skill declaration mistakes can be repaired with the existing named
`brain env set agent_capabilities.skills=...` or whole-object setter even when
mandatory compatibility refuses ordinary commands. The correction is validated
under the selected workspace identity, saved once, then followed by mandatory
reconciliation. Remaining conflicts still produce failure and preserve user edits.
See [configuration](config.md#repairing-machine-skill-declarations).

Triage resolves the effective `BRAIN_ACTOR_ID` in shared workspaces, including
receiver runs for a member other than this machine's local user. A contact or
task lookup never acquires unrelated workflows merely to format its reply.


### Fully generated workspace instructions

As of 0.106.18, startup and skill synchronization replace the entire workspace
`AGENTS.md` with the core contract plus checked extension contributions. Historical
prefixes, suffixes, and inline edits are not retained. Shared customizations belong
in `.config/extensions/workspace.md` under `[workspace:context]`; workflow details
belong in the owning skill extension. Existing extension sources are preserved.
This also repairs workspaces that already completed the earlier partial migration,
including oversized documents that prevented agent launch.


Skill-session requests, including Yes on the daily-triage nudge and Run daily triage in
the palette, wait when workspace sync owns the launch-preparation lock. Brain reports
that the run is waiting and retries after sync releases ownership. Repeated requests for
the same skill do not start duplicate tabs. Closing Brain discards pending requests;
other launch errors remain visible.


### Pending task deletion during sync

The native Remove dialog reads a speculative, read-only preview without waiting
for sync or another task save. Confirming closes the dialog and hides the selected
task immediately; the status line continues to show the pending task change.
The worker waits for task-store ownership before changing files or linked issues.
It rebuilds the deletion against current data and compares the affected rows,
project edits, relationship labels, integration policy and execution context.
Unrelated task edits survive. Changed deletion consequences cancel the pending
deletion, restore the current task in the UI, and report the cancellation in the
status line. Review and confirm again to delete the changed task.

Preview cancellation does not delete anything. Confirmed pending changes keep
Brain's existing quit guard until settlement. Read errors fail the preview
without making changes. CLI saved-plan removal retains its strict fingerprint
validation; this speculative interaction is specific to the live TUI.
