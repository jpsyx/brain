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
- **Brain panel** — an optional, interactive agent session in an embedded PTY,
  running this machine's `default_agent_frontend` (Claude unless set), or the
  frontend named by `--claude` / `-cl`, `--codex` / `-cx`, or `--pi` /
  `-pi` for one run, shared by all main views. The panel
  appears whenever at least one session is admitted and hides to full-width
  main-view geometry when zero sessions are open (including when launched with
  `--no-manual-sessions`). Main (`Brain`) renders first when admitted;
  Additional Manual, Skill, and Receiver sessions share the ordered tab strip
  beside it.

Switch main views with `Ctrl+L`/`Ctrl+H` (cycle) or `Ctrl+T` (tasks) /
`Ctrl+B` (brain directory). `Alt+S` opens the keyboard-shortcuts help modal
from either view (the compact footer's `Alt+S  all shortcuts` hint points at
it). Startup follows this machine's `default_tui_view` brain-env value:
`tasks` (the default), `brain_dir`, or `brain_llm`. When the task store is
empty, the main-view side always starts on brain directory; `brain_llm` focuses
Main only when Main was actually admitted (when suppressed by
`--no-manual-sessions` or failed, focus stays on the main view and never moves
to a background receiver).

The rest of this document describes the brain-directory view's picker + brain
panel in detail; the tasks view's behavior mirrors the pre-merge `tasks`
shell.

## The brain panel and the search view

`Alt+H` focuses the active main view and `Alt+L` focuses the brain panel
logically on either saved panel side; the focused panel's border brightens and
the unfocused one dims. On ordinary startup, saved manual sessions restore into
the panel unfocused under `tasks`/`brain_dir` so task navigation works
immediately (while `--no-manual-sessions` skips startup restore and leaves the
main view at full width until a session opens). Main resumes its saved
conversation in that workspace; only its first launch without a saved mapping
scans recent conversations, skipping any the frontend can't reopen, including
one that never got a real exchange, one another live agent is still in, and any
belonging to a background agent you started from the panel. If another Brain
tab holds the saved conversation, Brain names its workspace and tab, keeps the
saved conversation, and offers **Retry failed session**. Once that tab
releases it, retry opens the same conversation. When a saved candidate is
definitely missing or refused before any turn is submitted and ownership
allows a replacement, Brain starts fresh under the same manual identity and explains that
Main's saved conversation could not be reopened; elapsed time or a dead child
alone does not trigger an exit-only fresh retry. An ambiguous or fresh startup
failure cleans up and closes the failed tab (collapsing the panel to full width
if no other tabs remain), leaves the main view usable with a persistent error
banner, and records the target for **Retry failed session**.
`Alt+U` / `Alt+D` scroll the focused panel a half-page
up / down (the brain panel by half its visible rows, the search panel by a page
of its match list): a keyboard-only alternative to the wheel that fires even
while the selected agent has focus or the filter is being typed. macOS
Option-produced equivalents are accepted too, so richer keyboard reporting in
embedded frontends does not strand the scroll binding.

Every live main or additional-tab session sits behind an `AgentController`.
Keyboard, render, scroll, completion, receiver-run, and close paths call semantic
operations on that facade; only the Claude, Codex, and pi adapters know their
commands, input sequences, session rules, and hooks. Whole-shell teardown
explicitly shuts down all controllers before their transports are dropped.

**Closing vs quitting.** Main is a Manual session rendered first when admitted:
explicit Close (`Ctrl+X` or Close picker) or a normal established agent exit
closes Main into reservation (holding its exact native lock until TUI quit
without auto-relaunching) and collapses the panel to full width if it was the
last tab. Reopening Main (`Ctrl+M`, **Message brain**, or **Reopen Main**)
resumes that exact conversation or explains that it could not be reopened and
starts fresh under the same Manual identity. A launch failure leaves the main
view usable with an actionable error banner and records the target for **Retry
failed session**. When the agent is installed but too slow to answer, as on a
busy machine, the banner says so and names that command instead of telling you
to install anything. `Ctrl+X` and the Close picker close any admitted session
(Main, Additional, Skill, or Receiver); closing a Receiver atomically cancels
only that unanswered job and queues one unavailable notice. **Close all manual
sessions (keep saved)** / **Restore manual sessions** toggles the entire manual
set without deleting saved records or disturbing Skill/Receiver tabs.
To **quit `brain`** entirely, press `Ctrl+Q` (or `Esc` / `Ctrl-c` from the
**search** panel).

Manual sessions retain their identity, title, order, and native-session mapping
across shell restarts. Startup restores Main first, then Additional manual
sessions in their saved order. A missing transcript or refused resume starts a
fresh native conversation under the same manual identity. A failed restore
retains its saved record for the next restart, including a child that spawns
successfully but exits during startup. Every manual launch must be observed
alive after its five-second startup grace period before a later exit counts as
normal. An early fresh or ambiguous exit closes the failed tab (retaining its
saved mapping without repeated respawns) and records the failure for **Retry
failed session**, collapsing the panel to full width if no other tabs remain.
Cleanup that only has to wait for a busy lock does not delay the startup-exit
notice for Main or Additional, and finishing it reports nothing more. A store
error while Main is retired can still leave that exit unnamed. Closing an
Additional manual session (including a normal agent exit) removes its saved
mapping; quitting the shell preserves every mapping and releases each exact
manual-session lock after shutting down all controllers.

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
session identity tracked by Claude, Codex, or pi. Neither row has a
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
Main stays free. The builtin is offered only while the workspace's daily-triage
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
Final startup runs on a worker, so ownership contention leaves navigation
responsive. Closing a Skill during this step cancels the run and immediately
retires its completion signal. The tab stays Closing until the worker and any
child settle. The same definition cannot start again during that cleanup.

**Switching tabs.** Cycle with **`Alt+[`** / **`Alt+]`** (previous / next) from
either panel; the panel shows a `1 Brain` · `2 Daily triage` · `3 Email triage` …
strip in projected admission order (`Brain` first when admitted, then additional
tabs). The **command palette** carries **Message brain** `[^M]`, **Start new
brain session**, **Rename session**, **Close a brain session** `[^X]`, **Close
all manual sessions (keep saved)** / **Restore manual sessions**, **Retry failed
session**, **Start a new conversation in this session** `[^N]`, contextual
**Focus Main** / **Reopen Main**, followed by **Show <title> session** rows for
every open tab including receivers (with dimmed `⌥1`..`⌥9` slot hints for
occupied slots 1–9), plus **Next brain tab** / **Previous brain tab**. The Close
picker lists every admitted session in projected order (preselecting the active
tab) plus any waiting skill requests; all rows are closeable, and Receiver rows
show the warning `Cancel this request and notify the sender if unanswered`.
(`Alt+1`..`Alt+9` select occupied slots directly on terminals that support
Alt+digit, while brackets and palette rows work everywhere.)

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
repairing selection to the surviving neighbor (or collapsing the panel to full
width if it was the only tab) with a `✓ <title> complete` flash. If shutdown reports an error, the tab closes and brain reports `session could not close` instead of success. Ownership contention retains the controller for cleanup without a completion flash. The run may also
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
Codex requires the session's rollout on disk, and pi requires its session file.
If any frontend declines to resume a saved Main or Additional session, Brain
checks the saved conversation before starting fresh. An open or protected
conversation stays saved, even when Claude's own live-session list blocks
resume. If you type `/new` (or `/clear`) inside an agent, or press
`Ctrl+N`, the generic lifecycle bridge atomically records the new root-session
ID and updates that Manual session's exact mapping when the frontend emits its
start event. Brain permits one live TUI per workspace UUID:
a second TUI for the same UUID receives a clear
already-running message, while TUIs for different workspace UUIDs may run at
the same time. If the candidate is stale and free, Brain starts a fresh chat
and says so in the status line.
See [integrations.md](integrations.md) and
[data-model.md](data-model.md) for saved mappings and scoped native-session locks.

Claude is selected per run with `--claude` / `-cl`; Codex with `--codex` /
`-cx`; pi with `--pi` / `-pi`. The
selectors may appear before or
after `tasks` and its delegated positionals, stop at `--`, and reject mixed
frontend selection. With no selector, this machine's `default_agent_frontend`
env value decides (`claude` when unset), so `brain env set
default_agent_frontend=codex` makes Codex the default here without changing what
any other machine on the workspace launches.
The adapters use `codex_cmd`, `pi_cmd`, and `claude_cmd` from brain env.
`--open-code` and `-oc` are refused with a line saying Brain 0.124.0 removed
OpenCode support and naming the flags that still work.
Codex
participates in the same frontend/workspace/actor/channel session store but
resumes when the exact session rollout remains on disk and starts fresh when
that rollout is missing. Every
ordinary Brain command refreshes the registry-declared lifecycle artifacts in
all existing configured workspaces before bootstrap, so remote prompts and
completion delivery use the same current protocol. When brain
injects a prompt into an already-open Codex panel, it sends `Tab` as the final
native busy-turn queue key. Claude receives `Enter`. pi receives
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

Claude sessions work with what you set up for Claude itself. In every session,
including replies to texts and emails, Claude follows your own
`~/.claude/CLAUDE.md` and `~/.claude/rules/`. In an unrestricted workspace it
can also use your personal skills and commands and the plugins you installed. A
workspace-only workspace names its skills in `allowed_skills`, so your personal
skills and plugins stay out of it. Changes you make to them show up in the next
session, and nothing a session does writes back to them: a plugin installed or
updated from inside Brain is gone when that session closes. Your own Claude
hooks do not run inside Brain, but hooks that come with a plugin do. Plugins
that your Claude account syncs arrive a few seconds after launch and need
`/reload-plugins`.

Workspace-only launches also resolve portable logical MCP and skill allowlists
against only the selected workspace's machine record. Claude receives selected
MCPs through a cache-local runtime config while preserving the shared login.
Brain reports this selection as strict only when `claude_cmd` is a safely parsed
direct Claude invocation with no conflicting Brain-owned flags; indirect or
shell-ambiguous commands are reported as advisory. Codex receives documented
per-call config overrides, but its inherited
global MCP and skill sources cannot currently be proven excluded. pi has no MCP
mechanism at all, so every requested MCP is reported `unavailable` there rather
than as guidance the agent might follow; its skill selection, by contrast, is
the one Brain can make exact (`--no-skills` plus the rendered selection), and is
reported `strictly-selected` when `pi_cmd` is a safely parsed direct pi
invocation. Selected skill names are trusted guidance for the other two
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
(`<workspace-cache>/state.db`), so it sticks across runs (even while the panel
is hidden, without opening a session). `Alt+H` / `Alt+L` keep their logical
meaning (main view vs. brain panel) on either side.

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

- **Brain sessions.** *Message brain* `[^M]` ensures and focuses Main;
  *Start new brain session* immediately opens a workspace-named Additional
  manual tab; contextual *Focus Main* / *Reopen Main* (`ShowMainBrainSession`);
  *Close all manual sessions (keep saved)* / *Restore manual sessions*;
  *Retry failed session*; *Clear a stuck session*; *Rename session* and
  *Close a brain session* `[^X]`
  open the all-session pickers (every admitted tab and waiting skill is
  closeable in Close); *Start a new conversation in this session* `[^N]`; each
  configured skill-session **Run** row; and a **Show** row per open non-Main tab
  (Additional Manual, Skill, or Receiver) with its occupied 1-based slot hint.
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
  directory* `[^B]`, *Show brain logs*, *Copy current log path*,
  *Search brain logs*, *Open brain logs as text file*,
  *Copy recent brain logs to clipboard*, *Move brain panel to the left / right*
  (the label names the direction it would move), *Focus the brain panel* `[⌥L]`,
  *Focus the main view* `[⌥H]`, *Next / Previous brain tab* `[⌥]` / `[⌥[`].
- **Workspace.** *Open today's agenda* `[^A]`, *Open habits in browser*,
  *Sync brain now*, *Show sync status*, *Review sync conflicts*, *Enable /
  Disable receiver*, *Show
  receiver server status*, *Show receiver logs*, *Disable / Enable daily triage
  alert*, *Show keyboard shortcuts* `[⌥S]`, *Restart brain*, and *Quit brain*
  `[^Q]`. *Restart brain* is always available in the palette (no direct
  shortcut); when a newer binary is installed it names the target version
  (or pending migrations) and cleanly shuts down and `exec`s the newly
  installed binary in place. Running TUIs also check for installed updates on a
  5-second cadence without spawning subprocesses and display a 1-line bottom
  indicator (dim for compatible updates, yellow when breaking migrations wait
  for a restart).

**Copy current log path** and **Search brain logs** are palette-only (no
direct shortcuts) and are listed from every main view. *Copy current log
path* copies the exact file this session is writing right away and shows a
modal with the honest clipboard result. With a single log file it shows the
role, workspace, start time, and the full path on one line. With several
session files (rotated segments plus any session-owned server, runner, or
hook logs) it lists each file newest first with date, time range, role,
workspace, and full path, with the current file selected and badged
`[current]`; you can copy, open in the editor, or view the highlighted file.
The modal is sized to show the full path on one line and wraps only when the
terminal is genuinely too narrow to fit it. *Search brain logs* opens a
live-filtered picker over every retained log in `~/.cache/brain/logs/`:
typed words filter by date (including `today` and `yesterday`), time range,
role, workspace, filename, and PID, and each row shows date, time range,
role, workspace, and size (live runs show `now` and `[active]`) with the full
path of the highlighted file in the footer. Path copies from both modals use
the environment-aware clipboard: `pbcopy` locally on macOS, native tools on
local Linux, and OSC 52 over SSH and inside tmux, with an honest failure
message when no clipboard is available instead of a silent success.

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
| `brain` | Open the persistent shell on this machine's `default_tui_view` target (`tasks` unless set, with brain directory substituted when there are no tasks) and restore saved manual sessions into the optional brain panel on this machine's `default_agent_frontend` (Claude unless set). |
| `brain --no-manual-sessions` | Start the persistent shell for one run without opening saved manual sessions (full-width main view; skills, triage, and enabled receivers remain eligible, and `Ctrl+M` / **Reopen Main** / **Restore manual sessions** can open sessions on demand). Also accepted on delegated `brain tasks` TUI invocations; rejected on non-TUI utility commands and `--no-tui`. |
| `brain --claude` / `brain -cl` | Open the same shell with Claude in the brain panel, whatever this machine's `default_agent_frontend` says. |
| `brain --codex` / `brain -cx` | Open the same shell with Codex in the brain panel. |
| `brain --pi` / `brain -pi` | Select the pi brain-panel adapter. Brain launches pi in the selected workspace with the session id it chose, its own lifecycle extension, and Brain's rendered skills, and delivers completion through the shared controller lifecycle. Selecting two frontends exits with `🔴 Choose one agent frontend: --claude, --codex, or --pi.` |
| `brain env set default_agent_frontend=<claude\|codex\|pi>` | Choose which frontend the brain panel launches on **this machine** when no selector flag is passed. Machine-local, so each machine on a workspace can differ. |
| `brain env set default_tui_view=<tasks\|brain_dir\|brain_llm>` | Choose this machine's TUI startup target. The setting is machine-global across its registered workspaces and never syncs to another machine. |
| `brain --workspace <workspace>` / `brain -w <workspace>` | Select a workspace by canonical name or alias before an ordinary command runs. Omitting it selects the machine default. The option may appear before or after a subcommand or delegated task positional. `--workspace=<workspace>` is equivalent; `--` ends option extraction. |
| `brain tasks [view/date/query] [flags]` | Open the shell on the given tasks view/selector/search. When no explicit view, selector, or search is given, startup still resolves through `startup_destination` (opening the brain directory when `default_tui_view=brain_dir` or when the task store is empty). `--no-manual-sessions` and `--claude` / `-cl`, `--codex` / `-cx`, or `--pi` / `-pi` may be passed before or after `tasks` and its delegated positionals. `--` stops selector extraction. |
| `brain tasks --no-tui …` | Print the resolved task list as plain text (no TUI). |
| `brain tasks complete <id>` | Mark a task or habit complete natively, no TUI. Also re-syncs the day's agenda markdown the completion just invalidated (see [Keeping the day's agenda in sync](#keeping-the-days-agenda-in-sync)). |
| `brain tasks sync-agenda [<id>] [--action done\|defer\|touch] [--date YYYY-MM-DD]` | Re-sync the day's agenda after any task/habit mutation, without mutating anything itself. This is the one implementation of that sync; native completion runs the same code in-process and the bundled `/todo` mutator scripts shell out to it. Omitting the id refreshes only the CSV-derived snapshot sections; `--action` defaults to `touch`, which never edits the plan. |
| `brain tasks add --name <name> --type <type> --priority <p0..p4> [OPTIONS]` | Create a task or habit through native Brain logic, preserving assignment, project/Linear metadata, chunking, validation, and CSV behavior. `--habit` (with `--interval`/`--unit`) creates a recurring habit and accepts `--ideal-time "6:45 AM"` to place it in the habits views' Morning/Afternoon/Evening grouping; `--ideal-time` is rejected for a plain task. `--due` takes any [due-date phrase](#due-date-phrases) and stores the resolved `YYYY-MM-DD`; a phrase Brain cannot read is refused before anything is written. Use `--json` for automation (each created row carries its resolved `due`, or `null`); plain output prints each created ID. |
| `brain tasks set <id> [--name\|--due\|--priority\|--status\|--notes\|--project\|--linear-issue\|--duration\|--ideal-time]` | Edit fields on one existing task or habit by absolute value (aliases: `edit`, `update`). Accepts `t123`/`H43`/a unique fuzzy name; `--due` takes any [due-date phrase](#due-date-phrases), or empty to clear. Deliberately never touches `defer_count`: this is the surface an external tracker mirrors onto, and someone else's reschedule is not the user's slip. A habit row requires `--habit`. Reports each `before → after`; `--json` for automation (it adds a top-level `due`, the row's date after the edit or `null`), and a no-op edit writes nothing. Omitting every field drops a human into an interactive field picker. |
| `brain tasks all --no-tui --linear-issue <ID>` | Find the local task mirroring an issue-tracker identifier (case-insensitive exact match on `linear_issue`). `--linear-issue` is a global filter, so it composes with any view and with `--include-done` / `--include-deferred` to reach closed or parked mirrors. |
| `brain tasks remove <target>... [--habit] [--dependents reject\|unlink\|rewire] [--linked-issue configured\|keep\|cancel] [--dry-run] [--yes] [--expect-plan HASH] [--json]` | Preview or remove an explicit batch (aliases: `rm`, `drop`). Defaults reject surviving dependents and use configured linked-issue policy. Habits require `--habit`; managed triage remains protected. |
| `brain tasks defer <id> <+Nd\|phrase> [--no-count]` | Push a task out, with the defer penalty: `defer_count` climbs, the `mit` tag is shed, and a `p0` drops to `p1`. A task that is `waiting` or `blocked_by` another defers for free, as does `--no-count`. `+Nd` counts from the task's current due date (or today when it has none); any other target is a [due-date phrase](#due-date-phrases). Later chunks of a chunked task cascade forward only when they would otherwise land before it, and never inherit the penalty. |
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
| `brain project list [--status <status>]... [--archived] [--json]` | List every project under `projects/` (and `archive/projects/` with `--archived`) with its status, priority, and due date, headed by a count by status. "Open" is any status other than `done`; `--status` narrows the list and the counts describe exactly what is listed. Read-only: it takes no lock. See [`brain project list`](#brain-project-list). |
| `brain clean [--dry-run]` | Remove tool byproducts (Finder metadata, Python caches, editor scratch) from the workspace root. Idempotent; the pattern list is conservative and closed. |
| `brain stats [--json]` | One cheap, read-only snapshot of the selected workspace: task, habit, project, note, and in-basket counts, plus the task categories in use. Every task count equals what the matching view lists, and file counts are bounded. It takes no lock and contacts no remote. See [`brain stats`](#brain-stats). |
| `brain tasks doctor` | Run the state/hook health check, no TUI. |
| `brain tasks search <q>` | Open the shell with an initial search over all tasks. |
| `brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...` | Find notes by content and by path without the TUI: every word on one line of a note, or all of them in its path, over the buckets and the root `scratch.md`, with `archive/` last. With no terms a person at a terminal is asked. See [`brain search`](#brain-search). |
| `brain config [list\|get\|set]` | Read or change persistent, portable config (see below). |
| `brain env [list\|get\|set]` | Read or change your machine-local brain env. Bare `brain env` (and `env list`) breaks the whole machine down: machine-global values plus one block per registered workspace. `get`/`set` act on the selected workspace only; use `brain env set name=value` for direct or dotted updates, or omit the assignment to choose a variable interactively. |
| *(any ordinary command)* | Before running, Brain makes the selected workspace usable: it **creates the root directory** when this machine has never had it (`env.json` rides between machines, so registering a workspace on one registers it on all), writes the portable manifest from the UUID the registry already holds, pulls from the configured sync, and seeds PARA + the task/habit CSVs + ID counters when there is nothing to pull. See [Workspace setup on first use](#workspace-setup-on-first-use). |
| `brain workspace list` | List every attached workspace in canonical-name order, including default, root, aliases, local-user readiness, receiver state, and portable access mode when present, **followed by each workspace's required/optional feature health**. Add `-w <name>` to report health for that one workspace only. A workspace that still needs setup renders a one-line note naming its repair command instead of failing the listing. |
| `brain workspace {create\|attach\|rename\|alias add\|alias remove\|default\|remove\|repair\|migrate}` | Manage the schema-v2 registry, portable manifest, and coordinated legacy rollout. Omitted human values prompt on `/dev/tty`; every value also has a noninteractive flag or positional form. |
| `brain sync [--push\|--pull] {setup [--b2-bucket <name> --b2-key-id <id> --b2-app-key <key>] [--adopt-workspace-id <UUID>]\|repair\|status\|conflicts\|restore\|resolve\|protect\|unprotect}` | Sync the selected workspace root to its private Backblaze B2 target through the workspace's sync runner. Opt-in per workspace: `setup` configures the record and binds it to the v2 engine, and until then the command only says sync is not set up. `--push` and `--pull` ask for one half of a pass. `conflicts --json` prints structured output, and `restore` and `conflicts --dismiss` choose a conflict's version. `protect <path> [--owner-pid <pid>]` and `unprotect <path>` keep a file open in an editor from being replaced. See [`brain sync`](#brain-sync). |
| `brain share [<path>] [--expires <duration>] [--json]` | Create a temporary private-bucket download link. Relative paths use cwd; directories become filtered ZIPs. See [Temporary download links](#temporary-download-links). |
| `brain check` | Read-only preview of what a `brain sync` would publish, delete and apply, from the sync ledger's index. It contacts no remote. See [`brain check`](#brain-check). |
| `brain reindex [--projects\|--resources\|--tasks]` | Rebuild the derived lookup CSVs (`projects-lookup.csv`, `zotero-lookup.csv`) from the canonical `.METADATA.json` + `notes.md`, and re-apply the task/habit automation rules. Bare `brain reindex` does all three; the flags narrow it. This is the `/organize reindex` and `/todo reindex` operation (see below). |
| `brain persona [show\|list\|get\|set\|edit]` | Read or change one workspace member's persona (identity + tag styles), keyed by portable user ID. Bare `brain persona` runs onboarding when the person at this machine has nothing set, else shows their current values (see below). `brain personalize` is a hidden alias. |
| `brain skills sync [--root <dir>]` | Render + install bundled skills into the selected brain root's `.agents/skills`, then link them into that root's `.claude/skills` and `.codex/skills`, and prune skills brain rendered before but no longer produces. `--root` selects a sandbox workspace (see below). |
| `brain skills sync --all-workspaces [--json]` | Repair every registered root independently, including when the default root is unavailable. JSON is one aggregate document; unavailable roots remain pending. |
| `brain logs [FILE] [--copy]` | Open the selected run log in the system text editor, or copy up to its latest 2,000 lines / 256 KiB. Bare `brain logs` on a terminal opens the interactive log browser; without a terminal it prints a usage hint. Backwards-compatible: an explicit FILE never exports the new invocation's own log. |
| `brain logs path [-w <ws>] [--role <role>] [--all] [--copy] [--json]` | Print the exact log path a live session is writing (PID-verified `active-logs.json` / `server/active-log.json` / `sync-v2/active-log.json`), or the newest finished log when nothing is live. `--all` prints every session file (rotated segments and related server/runner logs); `--copy` also copies the current path. Stdout carries only paths or JSON. |
| `brain logs list [QUERY...] [-w <ws>] [--role <role>] [--days <n>] [--limit <n>] [--json]` (alias `ls`) | List retained logs under `~/.cache/brain/logs/`, newest first (date, time range, role, workspace, size, path). QUERY words filter by date, time range, role, workspace, filename, or PID. Unfiltered on a terminal it opens the interactive browser; filtered, piped, or `--json` prints a table or JSON and exits 1 on no matches. |
| `brain logs search [QUERY...] [same flags as list]` | Same engine, filters, table, `--json` output, and exit codes as `list`. Bare `search` on a terminal opens the interactive browser with its live filter input already focused. |
| `brain logs open <FILE> [--copy]` | Explicit form of `brain logs <FILE> [--copy]`: open FILE in the system text editor, or copy its latest 2,000 lines / 256 KiB. |
| `brain skills status` | Show each selected workspace capability's requested state, machine availability, and separate Claude/Codex/pi enforcement level without printing connection material or credentials. |

After a Brain version update, the first ordinary invocation migrates the core
skills into every registered workspace, even when legacy global skill copies
still exist. Old global files are retained; TUI startup syncs the selected root
before opening the brain panel.
| `brain server {status\|logs}` | Inspect the shared process without starting, stopping, or repairing it (see below). |
| `brain server release [<frontend> <session-id>] [--yes]` | Clear a conversation that an ended TUI still holds, once its agent is proven stopped. See [Clearing a stuck session](#clearing-a-stuck-session). |
| `brain killall` | Stop every running Brain shared server and TUI process on this machine, including receiver-serving server processes. Then stop the agents that ended TUIs left behind, clear their conversations, and name each one that is still protected. It does the second part even when no Brain process is running. |
| `brain habits` | Open today's habits page. Always available: it reuses whatever is already serving (an open TUI's shared server, or an earlier background one) and elects a background server only when nothing is running. A workspace with no route yet registers a background lease of its own, so `brain habits -w family` works while a `brain` TUI is open. |
| `brain habits kill` | Stop a background habits server. It is rejected while any brain TUI is open. |
| `brain --with-receiver` | Persistently enable receiver ingress for the selected workspace before its TUI lease registers, then open the TUI. |
| `brain config set enable_daily_triage_check=false` | Open the TUI without ever showing the daily-triage startup nudge. Portable config, so every machine on the workspace agrees; the palette still toggles it per session. |
| `brain config set show_hidden_files=true` | Open the brain-directory tree with dotted names showing (dimmed). Portable config; the tree's `.` key and the palette's Show / Hide hidden files row flip it and write it back. |
| `brain receiver {setup\|set\|start\|stop\|status\|url\|email\|phone\|logs}` | Configure receiver providers, persistently enable or disable the selected workspace, inspect intent, live availability and the TUI that serves it, print the provider webhook URLs or configured addresses, or read shared-process logs. No receiver command starts or restarts a process. |
| `brain receiver` | Report this machine's one webhook URL per channel (with the public base URL it is built from), then every registered workspace's receiver details: intent, live TUI/server/accepting state, the owning TUI and what it is doing, and the configured email and phone — the addresses that route a message to that workspace. `-w` narrows the workspace blocks to one; the URL block is machine-wide either way. Informational and read-only: an unconfigured value reads `not set` and an unreadable workspace names its repair command rather than failing the whole listing. Provider secrets are never printed. `--json` prints the same workspaces as one object without addresses or URLs. |
| `brain receiver {email\|phone}` | Print the bare address the selected workspace's receiver answers on (`resend_from_email` / `twilio_from_number`), on stdout with no styling, so a script or an agent can read it without parsing a status block. This address is also the **routing key**: it is what selects this workspace out of every workspace sharing the machine's one URL. `-w` picks another workspace. An unset address names the variable and both ways to set it, and exits non-zero. |
| `brain receiver url [--sms\|--email]` | Print the exact webhook URLs to paste into the Twilio/Resend portals. There is **one URL per channel for the whole machine** (`<public-url>/sms`, `<public-url>/email`); nothing in a URL names a workspace, so `-w` cannot change the answer and every workspace's portal gets the same pair. The output says so, alongside the paste-exactly rule. Informational: it reads this machine's machine-global `brain_receiver_public_url`, so it works before receiver ingress is ever enabled or running. Both channels by default. |

`brain tasks mark <id> [as] done` is rewritten to `brain tasks complete <id>`
before clap parses it.

Every run writes brain's diagnostic log to a timestamped file under
`~/.cache/brain/logs/` (directory mode `0700`, files mode `0600`), named
`<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log` where
role is `tui`, `server`, `runner`, `cli`, `migration`, `hook`, or `install`
and workspace is the sanitized workspace slug (`global` before binding or
when no workspace applies). A run that reaches 10 MiB rotates into the next
`__r<part>` segment in the same directory, so one long session can span
several files. Finished logs are cleaned up automatically without ever
blocking the TUI, server, or CLI: files older than 10 days are deleted and
total size is capped at 500 MiB (oldest finished files first), checked on a
6-hour cadence by long-lived processes and in a capped daily check by
short-lived CLI commands. Active files and files touched in the last five
minutes are never deleted.
`--verbose` additionally mirrors that log to stdout and prints the log path at
exit. In the persistent TUI, logs still go to the file but never to stdout;
use the command palette's **Show receiver logs** or **Show brain logs** rows
for a scrollable view that opens at the latest entries. Cycling into the Logs
view with `Ctrl+L` or `Ctrl+H` loads the current run log automatically, and
the view title names the file on display (including a historical file picked
through **Search brain logs**). Brain logs use the same
bounded recent window as clipboard export so days-long runs stay readable.
Reopening a row reloads the file. `g` goes to the beginning and `G` to the latest page; `q` or `Ctrl-C`
returns to tasks. The complete command palette remains available in Logs.
**Copy current log path** copies this session's exact current log path (and
shows every session file when rotation or related server, runner, or hook
logs exist). **Search brain logs** finds any retained log by date, time,
role, or workspace and can view it, open it in the editor, or copy its path.
**Open brain logs as text file** opens this run's actual file in the system's
text editor, outside the TUI. **Copy recent brain logs to clipboard** copies up
to the latest 2,000 lines and 256 KiB of log content, preceded by the Brain
version, source path, and an explicit notice when older content was omitted.
The excerpt retains chronological order and full diagnostic text within that
window. No finite excerpt guarantees every earlier cause; use the complete
file when the failure predates the copied window. Clipboard copies use
`pbcopy` locally on macOS (native tools on local Linux) and OSC 52 over SSH
and inside tmux, and report honestly when copying is unavailable or an
excerpt is too large for OSC 52.
The equivalent CLI commands are `brain logs path` (the live session's exact
path, or the newest finished log), `brain logs list` (alias `ls`) and
`brain logs search` (filterable history, with an interactive browser on a
terminal), `brain logs open <FILE>`, and the backwards-compatible
`brain logs [FILE] [--copy]`. They use an explicit file where one is given,
so they cannot accidentally export the new CLI invocation's own log, and
every form works without a ready workspace so a broken setup can still hand
over its logs.
The log includes command dispatch, normalized
arguments, task CSV paths and mutation results, sync/rclone phases, server
lifecycle decisions, doctor probes, and skill install counts.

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

### `brain project list`

Lists the selected workspace's projects straight from their records:

- **Where:** every `projects/<slug>/.METADATA.json`, plus
  `archive/projects/<slug>/.METADATA.json` with `--archived`. Active projects
  come first, each group ordered by slug.
- **Reading:** a record is read the way the lookup rebuild reads it, so a
  hand-written record missing a field still lists (a missing `due` reads
  `none`). A file that cannot be read as JSON is named on stderr as `skipped:`
  and left out.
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

### `brain stats`

One read-only snapshot of the selected workspace, cheap enough to run before
every agent turn and small enough for a status line. It takes no lock (neither
the sync lock nor the task-store lock), contacts no remote, and changes no workspace data or config. Like every
command it still writes its usual log file under `/tmp`.

| Field | Meaning |
| --- | --- |
| `tasks.open` | What the `all` view lists, minus the backlog: not done, not parked, and not deferred to a later start date |
| `tasks.due_today` | What the `today` view lists that is due today (the rest of that view is past due) |
| `tasks.overdue` | What the `past_due` view lists |
| `tasks.mit` | What the `mit` view lists |
| `tasks.waiting` | Open tasks whose status is `waiting` |
| `tasks.backlog` | What the `backlog` view lists |
| `tasks.types` | Every category on any row of `tasks.csv`, sorted, without `mit`. A caller offers these instead of hardcoding any |
| `habits.due_today`, `habits.done_today` | What the `habits` view lists, and the habits completed today. A fresh workspace seeds two managed triage habits, so `habits.due_today` counts them |
| `projects.open`, `projects.by_status` | Active projects (not archived); open is any status other than `done`. A project record that cannot be read is skipped from every count |
| `notes.<bucket>` | Markdown and text files under `projects/`, `areas/`, `resources/`, `archive/`, and `capture/`, skipping dotted names. Each walk stops after 50,000 entries, so a count past that is a floor. The JSON has no truncation flag, by design of its contract |
| `inbox.capture_items`, `inbox.scratch_lines` | Entries directly in `capture/`, and non-blank lines in the root `scratch.md` |

The themed summary goes to stderr; `--json` prints one object on stdout:

```json
{"workspace": "scratch", "date": "2026-12-06",
 "tasks": {"open": 6, "due_today": 1, "overdue": 1, "mit": 1, "waiting": 0, "backlog": 0,
           "types": ["finance", "personal", "work"]},
 "habits": {"due_today": 3, "done_today": 0},
 "projects": {"open": 2, "by_status": {"done": 1, "in-progress": 1, "not-started": 1}},
 "notes": {"projects": 3, "areas": 2, "resources": 2, "archive": 0, "capture": 0},
 "inbox": {"capture_items": 0, "scratch_lines": 2}}
```

### `brain search`

```
brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...
```

Finds notes by content and by path without the TUI. It walks `projects/`,
`areas/`, `resources/`, `capture/`, `archive/`, and the root `scratch.md`,
skipping dotted names and any file that is not `.md`, `.txt`, or `.csv` (in any
case) or is larger than 1 MiB. A file that cannot be read or is not UTF-8 is
skipped. Like the other read commands it contacts no remote.

- **Matching:** the terms are split into words, and every word must appear,
  ignoring case, on one line, or all of them in the file's workspace-relative
  path (which includes the bucket name, such as `areas/`). A path-only hit is
  reported only when no line of that file matches; it has `line` and `text` set
  to `null`.
- **Order:** by bucket (`projects`, `areas`, `resources`, `capture`,
  `scratch`, then `archive`), then path, then line. `--limit` (default 50, at
  least 1; `--limit 0` is refused) caps the hits printed; `total` still counts
  them all and `truncated` says whether any were left out. `--in` (repeatable)
  searches only the named buckets.
- **Output:** a themed narration line on stderr says what is being searched,
  then a heading (`1 hit for "<query>"` or `N hits for "<query>"`) and
  `path:line  text` rows grouped by bucket, also on stderr; with no match the
  line is `No notes match "<query>".`. With `--json` the narration line still
  goes to stderr and only the human rows are replaced by one stdout object:

```json
{"query": "oil change", "total": 2, "truncated": false, "hits": [
  {"path": "areas/home/car-maintenance.md", "line": 7, "text": "| 2026-09-14 | Oil change | ...", "bucket": "areas"},
  {"path": "resources/cars/oil-change-intervals/notes.md", "line": null, "text": null, "bucket": "resources"}
]}
```

A line is trimmed and, past 200 characters, cut and ended with `...`. The human
rows drop control characters from a note line so a note cannot inject terminal
escapes. With no terms, a person at a terminal is asked for them; anywhere else
the command exits with its usage line. It is not the brain search view: that
view fuzzy-matches names inside the TUI, while this command reads contents.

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
self-healing, and **machine-global**: stored once for the machine rather than per workspace), `claude_cmd`/`codex_cmd`/`pi_cmd` (this machine's functional agent launch commands),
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
  rebuilds them for itself. The `.opencode` names stay excluded for workspaces
  that still use OpenCode on their own.
- A sync whose remote is missing `tasks/SCHEMA.json` **publishes it** rather than
  refusing, provided the remote's task CSVs hold no legacy rows. Remote CSVs that
  genuinely predate the current schema still refuse, naming
  `brain workspace migrate` as the remedy. Whether the remote is legacy is
  decided by what its CSVs contain, never by whether CSV files exist.
- A machine opening a workspace it has never had gets its **task store seeded**
  (both CSVs, both id counters, and the schema document). Under the legacy
  engine the seed came before the first sync. Under protocol 2 it waits for
  first contact with the store (see "On the new sync engine" under
  [Workspace setup on first use](#workspace-setup-on-first-use)). The schema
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
pi lifecycle artifacts in every existing configured workspace. Matching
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
before downgrade. Forward upgrades run live without requiring running Brain
TUIs or the shared HTTP server to stop first: same-epoch upgrades apply
migrations, refresh workspace skills, and swap the binary in place while open
TUIs stay undisturbed and display a subtle bottom update strip. When a future
upgrade increments `RUNTIME_COMPAT_EPOCH` while an older-epoch TUI is open, the
new binary is still installed and migrations are deferred until older TUIs
restart; during that window ordinary CLI commands exit with code `75`
(`EX_TEMPFAIL`) and tell you to run **Restart brain** or `brain killall`, while
`--help`, `--version`, `brain server status`, and `brain killall` stay usable.
Downgrades still require all running Brain TUIs and servers to stop and refuse
while deferred migrations are unsettled. The installer accepts `--name <command>` to select the binary
filename (default `brain`) and `BIN_DIR` to select its directory (default
`$HOME/.local/bin`). Version detection and migrations use that exact named
binary; repeating the invocation replaces it in place. Help exits before tool
checks or writes. Unknown arguments, missing names, and path-like names are
rejected before installation. A compiler older than the selected checkout's
`rust-version` stops the install before the build, naming both versions and
`rustup update`; it never runs that command. The receiver cleanup fence has its own 0.84.8 boundary.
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
prompt uses the adapter's protected prompt argument (after an option
terminator), so option-looking
user or inbound text stays prompt data. `workspace_only` is advisory prompt
enforcement plus best-effort capability filtering, easy to bypass, and not
tenant isolation. It reduces accidents and naive leakage among trusted users.
Real adversarial or sensitive isolation requires an external OS, VM, machine,
or container boundary. Claude, Codex, and pi continue to use the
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

Cross-machine sync of the selected workspace root through a private Backblaze B2 bucket. Brain's own engine (`crates/brain-sync`, see [sync-engine.md](sync-engine.md)) syncs it: every change is a revision, the newest edit is current on every Mac, and the versions it beat stay restorable. One background runner per workspace does the work. The commands ask that runner and report what it did.

Sync is **opt-in**. With no configured `sync` block (see [config.md](config.md)), `brain sync`, `status` and `check` print that cloud sync is not set up yet, and name `brain sync setup` as the next command. `brain sync repair` says it only repairs an existing setup, and names `brain sync setup` too.

| Command | What it does |
| --- | --- |
| `brain sync` | Asks the runner for a full pass: check local changes, publish them, check the remote, install what arrived. It follows the request and prints one line per phase on stderr. |
| `brain sync --push` | Asks for the local half only: check local changes and publish them. |
| `brain sync --pull` | Asks for the remote half only: check the remote and install what arrived. |
| `brain sync --if-idle` | Records the request and returns at once. The background triggers use it. |
| `brain sync --confirm-deletes` | Publishes the deletions the delete guard held back. |
| `brain sync setup` | Checks the bucket identity, saves the credentials, binds the workspace to the v2 engine, and follows one sync that creates the store or joins it. |
| `brain sync status` | Read-only report of the runner, its phase, the last check, publish and install, revisions waiting to publish, paths not syncing, protected paths, conflicts and transfers. |
| `brain check` | Read-only preview of what the next sync would publish, delete and apply. |
| `brain sync repair` | A full pass, then a remote consistency check. Each stream's log is checked by a background listing that shows as a transfer, so a long history never times out. It uploads again any object this Mac still holds and the remote lacks. |
| `brain sync conflicts` | Lists the conflicts. `--json` prints them as a versioned document, and `--dismiss` keeps the current versions. |
| `brain sync restore` | Makes a version that lost a conflict current again, on every Mac. |
| `brain sync resolve` | Walks each open conflict on a terminal, offering restore or dismiss. With paths, it dismisses those paths' conflicts. |
| `brain sync protect` and `unprotect` | Keep incoming changes away from a file while you edit it. See [Editor protection](#editor-protection). |

Every value has a flag. A value that is missing is asked for in a guided picker on a terminal. Without a terminal the command fails and names the flag, so an agent never guesses.

#### Setup

`brain sync setup` connects this machine to a bucket. It asks for the bucket name, the key ID and the application key, or takes them from the flags `--b2-bucket`, `--b2-key-id` and `--b2-app-key`. The application key can instead come from the `BRAIN_B2_APP_KEY` environment variable (`BRAIN_B2_APP_KEY=<key> brain sync setup -w <workspace> --b2-bucket <name> --b2-key-id <id>`), which keeps it out of the process list; the flag wins when both are given. A value given as a flag is not asked for. The Brain log redacts `--b2-key-id` and `--b2-app-key` values in both the `--flag value` and `--flag=value` forms. Without a terminal, a value not given comes from the existing `sync` block, and setup names the flags when one is still missing. The bucket must already exist. If you do not have one, setup prints the steps: a private bucket, Default Encryption enabled, Object Lock disabled, and a bucket-scoped application key. It waits for you before it continues.

Before it saves anything, setup compares the workspace's UUID with the remote manifest:

| Remote | Result |
| --- | --- |
| Empty | The manifest is published under this workspace's UUID, read back and verified. |
| Holds the manifest of this workspace | Setup proceeds. |
| Holds files but no manifest | Setup asks you to confirm the adoption. Automation passes `--adopt-workspace-id <UUID>` with the exact UUID. `--yes` alone does not authorize it. |
| Holds another workspace's manifest, or one that cannot be read | Setup refuses. |

Setup then writes the `sync` block bound to the v2 engine (`"protocol": 2`), stops the workspace's live runner, and follows one sync through a fresh runner. The runner creates the store in an empty bucket, or joins the store already there. A joining Mac whose files already match the store adopts them, with no new revision and no download. If that sync fails, the previous block goes back. A store that belongs to another workspace UUID is refused, naming both UUIDs.

#### Progress and status

A sync prints one line as each phase begins, then one summary. Stdout stays empty.

```
Checking local changes in family…
Uploading 3 files (14.2 KB)…
Checking the remote…
Applying 2 files (3.1 KB)…
Sync complete: published 1 revision, applied 2 files, 0 paths not syncing, 0 conflicts.
```

During a long transfer it prints a progress line at most every 10 seconds. `brain sync --push` ends with `Push complete:` and `brain sync --pull` with `Pull complete:`. A phase too short to be seen between two status reads is not printed.

When a pass fails, the command prints the error and says the runner keeps retrying in the background. It exits 1. The change still arrives once the remote is reachable, with no further command. Ctrl-C stops the following, never the sync.

`brain sync status` prints the protocol, whether a runner is alive, its phase, when it last checked the remote, published and installed, the revisions waiting to publish, each path that is not syncing with its reason (the first 10, then a count), the protected paths with their owners, the conflicts with the command that reviews them, and the transfers in flight. It starts no runner and creates no file.

`brain check` prints what the next sync would do, from the ledger and a stat-only walk of the root. It contacts no remote, so it says when the remote was last checked. Each list shows 20 paths, then a count:

```
What a sync of family would do
  Last checked the remote 10 min ago; what arrived since is not known yet.
  Would publish  22 paths
  Would delete   nothing
  Would apply    nothing
```

#### Conflicts

When two Macs change the same file, task field, row or metadata key without seeing each other's change, the newest version is current on every Mac. The others stay restorable. No conflict copy file is written, and nothing needs merging by hand. A conflict is listed until someone restores a version or dismisses it.

- `brain sync conflicts [<path>] [--row <key> [--field <name>] | --key <name>]` lists each conflict: its path, the row and field or key for a cell, the current version with its time and Mac, and each restorable version with its 12-digit revision id.
- `brain sync conflicts --json` prints `{"version":2,"conflicts":[…]}`. See [data-model.md](data-model.md#conflicts-json).
- `brain sync restore <path> [--revision <id>] [--row <key> --field <name>] [--key <name>]` makes a losing version current again on every Mac. The revision is a full id or a unique prefix. It can be omitted when the conflict has one restorable version.
- `brain sync conflicts --dismiss <path>` keeps the current versions and closes the conflict on every Mac. `--dismiss --all` closes every conflict.
- Restore and dismiss are requests that the runner serves, so only one process writes revisions. The command then follows a sync, so it returns once the chosen version is on disk here and published.
- Each choice names the versions it was made against: the current one, every restorable one, and for a row every version of the row's fields. The runner refuses it, and changes nothing, when any of them changed since the listing the choice was made from, and says to review again. The guided picker and the TUI make the choice from the list they show, so a version that arrives while a person decides is never closed unseen.
- A script that reviewed `conflicts --json` first passes the winner's revision with `--winner <id>` and each loser's with a repeated `--loser <id>` (full or a unique prefix). `restore` and `conflicts --dismiss` of one conflict check them against their own listing and refuse when they differ. Without `--loser`, the restorable versions are taken from the command's own listing, so a version that arrived between the script's review and the command is not caught. A row's field versions are always taken from the command's own listing.

#### Editor protection

A file open in an editor is never replaced by an incoming change. Its own edits still capture and publish. The incoming change waits as a `protected` path in `brain sync status`. Once the protection ends, the newer version is current and the other stays restorable.

- `brain sync protect <path> [--owner-pid <pid>]` protects one file. The path is relative to the workspace root, and an absolute path inside it works too. With `--owner-pid`, the protection lasts while that process runs. The process is judged by its start time, so a reused process ID never keeps it. Without it, the protection lasts until `brain sync unprotect <path>`, which applies the waiting change.
- A text file that the TUI opens in a new iTerm2 tab protects itself. The tab runs `brain -w <workspace> sync protect --owner-pid $$ <file>` and then starts the editor with the same process ID, so the protection ends when the editor exits. A file handed to the system opener is not protected.
- The palette's **Protect file from sync** and **Stop protecting file** act on the highlighted file, or ask which file first.

#### In the TUI

The shell holds the runner open while it runs, and asks for one remote check as it opens. Quitting drops that hold, and the runner exits on its own once it is idle. The shell never waits for a sync.

- The footer reads the runner's status at most every 500 ms: `↻ syncing: <phase>` while a pass runs, `⚠ sync retrying: <error>` for a retrying pass, `⚠ 2 sync conflicts` for open conflicts, and `⚠ 1 file not syncing` for paths that are not syncing. Protected paths are not counted.
- If the runner is not alive while revisions wait to publish or the task tables changed, the footer warns `⚠ sync stopped with 3 changes waiting` and the shell records one `Sync` request, at most every 30 s.
- The task tables reload whenever the runner installed something, so newly pulled rows appear without a manual refresh.
- **Sync brain now** records a `Sync` request and returns. **Show sync status** shows the `brain sync status` report.
- **Review sync conflicts** opens an overlay of the conflicts. `j` and `k` move, `Enter` shows the versions, `r` restores a version, `d` keeps the current one, and `Esc` closes. A choice is recorded as the same request as `brain sync restore` or `brain sync conflicts --dismiss`, naming the versions on screen. The overlay takes no further choice until the runner has served it. A refused choice, for example because a version arrived after the overlay listed it, keeps the conflict, shows the reason and re-reads the list.

#### When sync runs

Nothing runs a sync on a thread of the TUI or of a command. Each trigger submits a request, and the workspace's runner serves it. Requests are durable. Several made during one pass are served together by the next.

- **On open.** Opening a sync-configured shell submits a `Sync` request. The first frame renders at once.
- **When the binding changes.** An open shell re-reads its workspace's `sync` block about every half second: one file check, and a read only when the registry changed. A registry that cannot be read leaves sync as it was. A workspace set up, or switched to protocol 2, while sync was off moves to the new engine at once: the shell holds the runner open and asks for one remote check, and a receiver message takes the new engine's 3-second check. One that gains a legacy block starts the legacy watcher, puller and one pull; the watcher is built in the background, so the shell never pauses for it. Leaving an engine never waits and never overlaps the next one: leaving the legacy engine stops its watcher and puller, and the new engine starts only once no legacy sync is still running; leaving the new engine releases the runner and asks it to stop, and the legacy services, or the new engine again, start only once that runner is gone. Meanwhile the footer and "Sync brain now" say `waiting for the legacy sync to finish` or `waiting for the new engine's runner to stop`, a receiver message starts at once on local state, and a finished answer is carried by the next engine's first sync.
- **While open.** The runner checks the remote on an adaptive schedule: every 5 s for the first 2 minutes after the last activity, every 15 s until 15 minutes, every 60 s until an hour, then every 5 minutes. It reconciles the whole root once an hour while a shell is open.
- **Local edits.** The runner watches the root with the operating system's file events (FSEvents on macOS). Edits under the root settle for `debounce_ms` (default 3000 ms) before they are captured. A burst is one capture, and a capture never waits for a transfer already in flight. `watch=false` turns the watcher off, and the remote is still checked on the schedule above.
- **Receiver messages.** Before a message starts agent work, the shell asks for one remote check and starts the work when that check finishes with nothing left to apply, or after 3 seconds, whichever comes first. Work then runs on what is on disk.
- **After receiver work.** A completed receiver turn asks the runner to publish, so files and task rows the agent created do not wait for the next pass.
- **After a task command.** A task command enqueues one publish request with the two task tables as hints.
- **Exit.** The runner exits after 60 seconds with no shell open, no pass running and no work waiting.

**Nothing waits for sync.** Skill installs, agent launches, shares, startup refreshes and receiver work never take a workspace lock for sync, and never wait for a transfer. `brain sync` and `brain sync setup` are the deliberate exceptions: each follows the request it makes and prints its progress, and Ctrl-C stops only the following. The only wait is a bounded decision: the daily-triage nudge and a receiver message can wait up to 5 s or 3 s for a remote check, then go on with local state. Agent launches may wait for the skills install lock, which is held only for local re-renders. Editor protection is the only thing that holds an incoming change back, and only for the file the person is editing.

**Deletions.** A pass that would delete more than 10 files or rows, and more than `max_delete_percent` (default 50) of the live files and rows, holds its deletions back. The workspace then shows a `delete_guard` row in `brain sync status` with the number held. `brain sync --confirm-deletes` publishes them.

**The daily-triage nudge.** On a sync-configured shell the nudge is decided once a remote check that finished after the shell opened has nothing left to apply, or after 5 seconds, whichever comes first. If another Mac already did today's triage, the nudge does not appear. If the synced habits show today's triage already done while the nudge is on screen, Brain withdraws the nudge and says so in a flash. Setting `enable_daily_triage_check=false` silences the alert for every shell on the workspace.

**Switching sync off.** A `sync` block with `"enabled": false` keeps its protocol 2 binding but syncs nothing: no runner starts, task commands leave no request, the TUI starts no sync, and `brain sync` (and the conflict commands that would ask the runner) say sync is switched off and point to `brain sync setup`. `brain sync status`, `setup`, `conflicts --json`, `protect` and `unprotect` still work.

#### Legacy engine

The legacy `rclone bisync` engine remains only for a workspace pinned with `"protocol": 1`, and for rollback to an older Brain, until it is retired (plan M8). Under protocol 1 the legacy commands, the two-way bisync and its conflict copies work as they did before. Nothing new is built for it. Pinning one Mac to protocol 1 while another Mac runs the new engine is unsafe, because the two engines would sync the same bucket side by side (see [Rollout order](sync-engine.md#rollout-order)).

#### Migrating a machine to sync

A short runbook for bringing sync online: once for a new bucket, then once per machine you want to join it.

1. **One-time: create the bucket.** Create a private Backblaze B2 bucket with Default Encryption **enabled** (B2 manages the keys), Object Lock **disabled**, and a bucket-scoped application key. This happens in the Backblaze console. If you run `brain sync setup` without a bucket, it walks you through the same steps and waits.
2. **Per machine: `brain sync setup`.** Run it on every machine you want on sync, including the one that made the bucket. It writes the `sync` block into that machine's `~/.config/brain/env.json` (see [`brain env`](#brain-env)). The block is machine-local and never goes into the bucket.
3. **Verify the runner.** Run `brain sync status` and confirm that it reports protocol 2, the runner, and when it last checked the remote. Automatic sync is on as soon as setup finishes.
4. **Confirm across two machines.**
   - An edit, add or delete on machine A shows up on machine B within a few seconds of the runner's next check, with no command.
   - Editing the same prose file on both machines at once leaves the newer version current on both, and the older one is listed by `brain sync conflicts`.
   - Tasks edited on both machines merge per field, so both changes survive.
5. **Optional: syncing your own env.json.** `brain` reads `~/.config/brain/env.json` like any XDG config file. You may keep that file in your own private dotfiles to skip setup on a new machine. This is outside Brain's sync.

**A machine already syncing with the legacy engine** needs no step at all. Installing Brain 0.112.0 or later binds every workspace whose `sync` block is enabled and complete, on the next command, offline. It adds `"protocol": 2` and `v2_path`, and the store's `/<v2_path>/**` to `exclude`. The runner then builds the store from the legacy bucket, or joins the one another Mac built, as ordinary background work. Sync both Macs with the legacy engine before upgrading, so the join finds no differences.

Building the store first raises the bucket's workspace manifest to require Brain 0.112.0. A Mac on an older Brain then refuses to sync rather than mixing engines, and the manifest as it was before that raise is kept, so a downgrade can put its minimum back. Each upgrade keeps it afresh, so a rollback can be repeated. The build uploads nothing the bucket already holds: a file whose legacy copy has the same size and SHA-1 (or, without a SHA-1, the same modification time) is copied inside the bucket, and each copy is checked. Notes and tasks reach the store first, and large files follow in their own lane. A runner that stops part way resumes where it left off.

Before building or joining the store, Brain tidies the conflict copies the legacy engine left (`name (conflict <host> <date>).ext` and `name.__brainconflict__<n>`). A copy whose original holds exactly the same bytes is deleted. Every other copy is kept as an ordinary file that syncs like any other. Symlinks are never followed.

Joining on the second Mac changes nothing in the bucket except that Mac's own changes. A file with the same bytes as the store's is adopted as it is. A file only the store has is installed, and never treated as deleted. A file only this Mac has is published as new. A file that differs keeps both versions: the one modified last is current on both Macs, and the other can be restored. Task and habit tables merge per field against the version both Macs last synced with the legacy engine. Without that baseline, every differing field counts as this Mac's, so sync with the legacy engine first.

While it runs, `brain sync status -w <workspace>` shows a `Migration` row with how many files are in place, how many were copied or uploaded, and a summary once the store is built. `<workspace-cache>/sync-v2/migration-report.json` holds the full report. It also shows how many files were adopted, installed, published and found differing, and points at `brain sync conflicts` when any differ.

Downgrading Brain below 0.112.0 reverses the binding. The installer stops each runner, puts back the minimum Brain version the bucket's workspace manifest had before the upgrade, keeping its other fields, and removes `protocol` and `v2_path`. A manifest that no longer requires the new engine's Brain is left alone, so the second Mac's downgrade writes nothing. One a newer Brain raised further refuses that workspace's downgrade when Brain holds a copy of the manifest from before the upgrade. The exclude and the local engine state stay, and upgrading again binds the same store. A workspace that `brain sync setup` created under the new engine was never synced by the legacy one and has no such copy. It is unbound with its bucket untouched, whatever minimum its manifest requires, and an older Brain cannot sync it. Each workspace returns on its own, and the message names any that stays on the new engine, with the reason.

Upgrades and downgrades apply to every Mac together. A Mac on v2 and a Mac on the legacy engine share no data path. Upgrade the second Mac only once the first Mac's status shows the store built. See "Rollout order" in [sync-engine.md](sync-engine.md#rollout-order) before a rollback or a `"protocol": 1` pin.

### `brain check`

A read-only preview of what the next `brain sync` would do. It compares the root with the sync ledger's index in one stat-only walk, so it reads no file's content and contacts no remote. It records nothing and starts no runner.

- **Would publish** lists the paths whose `lstat` differs from the index, or that the index lacks. A new file, or an edit, would publish.
- **Would delete** lists the tracked paths that are gone from disk. They would publish as deletions.
- **Would apply** lists the paths whose current winner, from the ledger, differs from what is on disk. Those would be installed.
- The line under the heading says when the remote was last checked. Anything that arrived since is not known yet.

Each list shows 20 paths, then a count. When nothing differs, every list says `nothing`. Like `sync`, `check` is dispatched before the `markdown-to-pdf` prerequisite gate.

Generated skills stay on their own machine. Sync excludes the workspace-root `.agents/skills`, `.claude/skills`, `.codex/skills` and `.opencode/skills` trees, and their edits do not trigger uploads. Portable customizations in `.config/extensions` and `.config/plugins` still sync, including nested assets. Each machine rebuilds its generated skills from those sources.

**Selective sync (optional, off by default).** `sync.exclude` (extra exclude patterns) and `sync.max_size` (skip files above a size cap) keep large or unwanted paths out of the bucket. Both default to empty, so a workspace with sync configured syncs everything. See [config.md](config.md).
**Doctor.** `brain tasks doctor` prints one themed report for the selected
workspace. It validates the UUID-scoped session DB and every registry-declared
lifecycle artifact independently. Hook events must contain the current
session-start and session-stop bridge commands; bridge and extension files must
exactly match Brain's bundled bytes.
Claude compatibility accepts Claude Code `2.1.345` or later, identically in
`brain tasks doctor` and launch, and only from one exact
`major.minor.patch (Claude Code)` version record. Older,
malformed, identity-free numeric, noisy, ambiguous, or unavailable configured
Claude commands are reported with an upgrade or `claude_cmd` remediation before
Brain attempts a launch. It reports the rclone probe, and appends the same
redacted requirements matrix used by other status surfaces. Missing rclone with
sync off is informational and does not fail doctor. After the common startup
migration has reconciled lifecycle artifacts, Doctor opens an existing SQLite
database read-only, probes rclone with an explicit no-config path, and never
creates cache, journal, or skill-render state. Hook repair names the exact
installer and selected root.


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
  `<brain-root>/.agents/skills/<name>`, then link the project-local Claude
  and Codex skill directories to it. Idempotent; re-run any time.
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
shared process after a crash, and unregisters on orderly shutdown. A waiting
message starts only while the shared server has this TUI registered. If the
server disappears, the message waits until the TUI has registered again, and
that wait costs it no attempt; an answer that is already running continues. The
exception is a job whose agent launch Brain had already issued but not yet
adopted when registration was lost: Brain stops it and, after cleanup, reports
it unavailable, even if registration returns at once. An adopted run and a
committed reply continue. Only
an interrupted answer that Brain is starting again cannot wait longer than its
five-minute recovery window. A quit first stops new messages, then
stops the agents, and unregisters last. Provider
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
unclaimed. Claude, Codex, and pi use the same launch, lifecycle,
completion, and shutdown facade. Fresh and native-resume prompts are passed in
the isolated controller's initial launch request, never as interactive input to
that controller or the selected main-panel controller. Background receiver
admission and terminal close always preserve keyboard focus, the active main
view, modals/filters/scroll, and any existing tab selection: when admitted into
an empty (hidden) panel, `reconcile_brain_after_change` opens the split on the
saved side and selects the receiver as the sole visible tab while keeping
keyboard focus on the main view, and terminal removal of a sole receiver
collapses the panel back to full width; ordinary interactive input remains
available on the user's focused surface. There is no receiver socket, in-memory inbound queue, screen sampling,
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
transaction for Claude, Codex, and pi; unrelated turns, children, prior
sessions, wrong scope, duplicate events, and reordered timestamps cannot renew
the job. Claude binds each pulse to the accepted `prompt_id`, Codex binds it to
the accepted `turn_id`, and pi's extension mints one turn id per accepted prompt
and repeats it for that turn's tools. A later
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
alone does not count. This works for Claude, Codex, and pi; `/new` and
`/restart` retain their control responses without an agent-start notice.

On a workspace bound to sync protocol 2 the receipt is always “Received. The
message has been queued.” and never mentions sync, whatever a legacy sync record
says: the message never waits for a sync.

On a protocol 1 workspace, receiver dispatch also applies the two-hour freshness
gate described above (under protocol 2, one remote check bounded at three
seconds). The HTTP acknowledgement remains immediate,
but stale local state is pulled before the queued message reaches the selected
Claude, Codex, or pi frontend. Task-capture language is passed with an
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

Two more rows name who serves the receiver. `Owner` is `TUI <8 characters>`,
`none` when the workspace has no live TUI, or `unknown` when the ownership
record is lost, damaged or busy (`brain server status` names which) or a TUI's
live lock cannot be checked. `Activity`
is `idle`, `answering an email`, `answering an SMS`, `waiting for the server`
(the server reports no registration for that TUI and workspace), `unknown`
when the registration list is incomplete, or `off`; without an owner it
repeats `none` or `unknown`. The owner comes from a live lock; registration
matches both its TUI ID and workspace ID in the same server generation. If no
owner is found and a live lock cannot be checked, the owner is unknown. The palette's **Show receiver server status**
shows the same as `owner TUI <8 characters>, <activity>`, `owner none` or
`owner unknown`. `brain receiver --json` and `brain receiver status --json`
print these facts as one object (see the data model), for every workspace and
for the selected one. Every other receiver command refuses `--json`.

Bare `brain receiver` answers the machine-wide version of that question. It
opens with the machine's own block — the public base URL and the one webhook URL
per channel built from it, plus the rule that explains why one URL can serve
every workspace — because no URL names a workspace any more. Then, with no `-w`,
one block per registered workspace in registry order; `-w` narrows those blocks
to the one workspace that was asked about while the URL block stays machine-wide.
Each workspace block reports the same intent, liveness and owner rows as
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
workspace facts. A live control failure is reported. Asking the server also
makes it drop leases of TUIs that already timed out, as any request does. A TUI
that is quitting is live but no longer `Accepting`. Receiver queue reads use SQLite's
coordinated read-only connection: an existing state database may gain a shared-memory
coordination file or an empty WAL file. These files do not change durable queue,
task, receipt, or configuration data.

Receiver status preserves its lifecycle, `Owner` and `Activity` rows, then adds receiver, SMS,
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

- `brain server status [--json]` shows the whole computer: whether the shared
  process runs (`running`, `not running` or `running a different version`) and
  its process ID; every live TUI by workspace, with its process ID, Brain
  version, receiver (`off`, or `on` and `idle`, `answering an email`,
  `answering an SMS` or `waiting for the server`) and open sessions (role,
  frontend, session ID or `not known yet`, and `starting`, `running`,
  `stopping` or `closed, kept for this TUI`); and, under `Needs attention`, the
  conversations that an ended TUI still holds, each with why and the
  `brain server release` command that checks it. A TUI that the server does not
  list shows `reconnecting to the server`. A lost, damaged or busy ownership
  record is named in place of the TUI count, and no TUI is shown then; for a
  damaged or lost one the line says to restart this computer. A different
  server version also says to close every TUI. `--json` prints the same facts
  as one object ([data model](data-model.md#server-status-report)).
  Neither form shows a lease, ingress ID, path, address or message text. The
  command reads only: it elects no starter, creates no record and needs no
  selected workspace. A process that is alive but does not answer reads as not
  running. A server that answers but cannot send its list of TUIs, or runs
  another version, reads as running with each TUI's registration unknown, so no
  TUI shows `reconnecting to the server`. If the workspace registry cannot be
  read, unlisted TUIs use receiver-disabled as the fallback; a listed TUI uses
  the server value. Color appears only when stdout is a terminal.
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
registry and verifies the live singleton before accepting the lease. It also
requires the named TUI in this boot's ownership record, with matching workspace
and process and a held live lock. The server reads this record without changing
conversation ownership. A retry
after an accepted response is lost succeeds only when generation, lease,
workspace identity, ingress, root, PID, receiver intent, heartbeat, and expiry
authority are unchanged; competing
registrations remain rejected. The TUI then heartbeats
once per second, re-elects and re-registers after a missing or stale generation,
and unregisters on orderly shutdown. Two workspaces may
hold leases concurrently; the last orderly exit shuts the shared process down.

The shared control protocol carries exact version 4 in every snapshot. Its
registered-TUI listing contains identity, workspace name/ID, PID, receiver intent
and accepting state, without lease capabilities, ingress IDs or paths. A list
that exceeds one frame is marked omitted. Stopping ingress keeps a lease alive
while refusing new receiver messages; it cannot be undone by a heartbeat or a
replayed registration. A TUI that loses its ownership record keeps renewing an
existing lease but cannot elect or join a replacement server. During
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
  sessions" above), **Start new brain session**, contextual **Focus Main** /
  **Reopen Main**, **Close all manual sessions (keep saved)** / **Restore manual
  sessions**, **Retry failed session**, **Clear a stuck session**, **Rename
  session**, **Close a brain
  session**, and one **Show \<title\> session** row per open non-Main tab
  (Additional Manual, Skill, or Receiver) with its 1-based slot hint. **Rename**
  lists actionable Additional Manual sessions first and disabled sessions last;
  **Close** lists every admitted session in projected order plus any waiting
  skill requests with every row closeable and zero disabled rows.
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
3. **The configured sync**, when there is one. Under protocol 2 the command submits a `Sync` request to the workspace's runner and returns, and the runner creates or joins the store. Under the legacy engine (a `"protocol": 1` pin only) the direction was decided once:
   - **This machine has never synced this workspace** → a full **both-ways**
     establish. Content created before sync was configured has never been
     uploaded, and a pull-only run would strand it locally forever.
   - **Already established, but the root is empty** → **pull**; the remote is
     the source of truth.
   - **Otherwise** → nothing extra. The startup pull and the change-triggered
     push own the steady state.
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

Sync output names the phase it is in, in the order the phases run, and then one summary. Each line says what is happening, so a long transfer is never mistaken for a hang:

```
Checking local changes in family…
Uploading 3 files (14.2 KB)…
Checking the remote…
Applying 2 files (3.1 KB)…
Sync complete: published 1 revision, applied 2 files, 0 paths not syncing, 0 conflicts.
```

A `--push` ends with `Push complete:` and a `--pull` with `Pull complete:`. A phase too short to be seen between two status reads is not printed, and the lines that are printed always keep this order. The palette's **Show sync status** modal shows the same report as `brain sync status`.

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

Under the legacy engine, which only a `"protocol": 1` pin still runs, a pull records its in-progress state before receiving portable files. If Brain
stops after instructions arrive but before their sources, ordinary commands and launches refuse the incomplete generation until
`brain sync repair -w <workspace>` finishes one verified receive. A completed receive whose instructions and sources disagree is a
reported conflict, with evidence retained and no automatic repeated pull.

A workspace on sync protocol 2 has no receive state at all. Its skill installs, agent launches, startup refreshes, `brain share` and
queued skill sessions never take the workspace sync lock or wait for a running sync. Each file is installed atomically, and the runner
resumes its own installs. When the runner installs extension or plugin sources from another Mac, it re-renders the skill package once
that pass settles, in the background and under the skills install lock only. A launch that lands while such a re-render runs waits
for it (up to 30 seconds), never for a transfer, and is never refused because of sync.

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


## Live conversation ownership

Brain 0.125.0 installs the ownership hooks automatically. An update can install
the binary while older TUIs are open. Brain names the processes that must
restart and waits to migrate until they close. The next command finishes the
update. Before downgrading, close all TUIs and servers and let a pending
upgrade finish by running any ordinary Brain command. Brain checks the
required hook destinations in every workspace before making replacements.
Startup repairs executable permissions and missing Claude and Codex hook
settings even when the scripts themselves are current. If you replaced a
workspace directory with a symlink, commands work until Brain has to write a
managed file there. It then stops, names the file, and asks you to put the real
directory back. Reformatting `.claude/settings.json` or `.codex/hooks.json` is
enough, since Brain keeps its own formatting. Commands also stop when Brain has
to refresh its skills there, which every upgrade does. That message says
`refresh_failed [prepare_package]`, and the remedy is the same. A downgrade checks
that Brain can remove its ownership files and update the version stamp
before asking leftover agents to stop. If it needs to clear ownership rows,
Brain also checks that it can write to the database and use its journal.
If another reader or writer keeps the database busy during that check,
Brain leaves the agents running. Retry the downgrade once the lock clears.
An empty read-only database can still be removed. On macOS the checks include
whether a guard can see a new stop request and Brain can remove it, and
whether Brain can reopen newly installed files and traverse new directories.
Brain leaves permissions intact. A command that starts no agent can still
run if the first ownership record cannot be created. Once access returns,
startup retries an interrupted first open with a valid unfinished note and
a missing or empty private database.
If Brain cannot prove a leftover agent stopped, it keeps the current hooks and tells you which
conversation is protected. A lost or damaged record requires a computer
restart before downgrading.

Brain records each TUI and every Main, Additional, skill, Email, and SMS launch
in the machine's per-boot ownership record. One TUI per workspace remains the
limit. A known conversation already held by another live TUI is refused with its
workspace and tab title so it can be closed there. Private tab titles and full
release addresses are shown in the error UI but omitted from diagnostic logs.
A lost or damaged original record refuses TUI startup and further agent launches
until the original authority is restored or the computer restarts; Brain never
creates a replacement for that boot. A record whose own ID was changed, removed or
duplicated is lost in the same way, also for a TUI that was already open. Agents
that are running continue and can still be stopped from their tab.
Startup and launches are also refused for unreadable ownership rows and missing or
malformed claim storage.
Status reports damaged claim storage, or a recorded conversation whose claim is
missing, as damaged, and server registration refuses it. An open TUI detects it
during maintenance, holds new receiver work, and keeps existing conversations
protected. Release and recovery recheck the storage before
requesting a leftover-agent stop or clearing rows; damage leaves both untouched.
Fresh Codex and receiver runs require usable claim storage even before their native
conversation ID is known. If a prepared launch loses its exact claim before spawn,
Brain revokes its grant and starts no agent.

Canceling a preparation does not wait for a busy ownership record. Its conversation
stays protected until background cleanup or final quit confirms that the exact
never-started launch can be removed. Cleanup starts on the next available tick;
if the record remains unavailable, retries wait one second after each attempt.

Renaming an open manual tab saves its title and updates the tab immediately, then
updates that same launch's ownership display on a worker. A busy ownership record
does not hold up navigation. Replacing a reserved Main conversation similarly
queues release of its original launch only; other reservations stay protected.

**Show receiver server status** displays `Reading receiver status...` while reading
on a worker, so keys and navigation remain available. A later key, command, or
receiver-intent refresh cancels that pending display. Repeated status requests keep
only the latest request behind the current read.

At startup Brain settles proven leftovers from an ended TUI in this workspace
before starting agents. Saved or newly requested manual and skill tabs show
**Starting…** while their preparation runs alongside recovery. Ordinary and
recovery receiver jobs wait too. Brain also clears claims proven stopped in
other workspaces, without stopping those workspaces' running agents.
Every 30 seconds, and after a server reconnect, a worker checks receipts and
clears proven-stopped claims, then checks for dead locks in this workspace. If
it cannot check those locks, Brain reports the workspace error and retries on
the next maintenance pass. If the ownership record is lost or damaged, the
open TUI reports the problem once and starts no new work; queued messages wait
and pending receiver preparations retain their cleanup resources. The time they
wait counts as no failed attempt. A held
recovery still ends after its five-minute window while the record is lost.
Existing agents can finish their exact already-bound conversation and deliver
its answer. Losing, damaging, or making the authority note unreadable also
blocks open TUIs and running hooks from claiming or switching conversations,
starting agents, clearing claims, requesting leftover-agent stops, or registering
with another server. Checks recover when the original record and its matching
private note are restored; Brain never replaces a lost record during the same boot.

Workspace lock checks in the background log only the operation and failure
stage if they fail.

Email and SMS tabs stay in **Starting…** during the final agent launch,
including a recovery that resumes a saved conversation. You can keep navigating while Brain waits for the ownership record.
Close cancels the selected request and prevents a late result from opening
its tab. If the agent might already have started, Brain keeps the files and
registration until it confirms shutdown. Cleanup can finish after the tab
disappears. A recovery keeps the saved frontend and conversation through
the wait. It never resends the original message. Quit waits for the
outstanding launch first.

After a receiver restart, cleanup of an absent run also checks ownership on a
worker. A busy ownership record leaves the interface responsive and the exact
registration protected until cleanup can finish. Changed registrations and
interrupted cleanup retain their durable fence for retry.


Main and Additional tabs stay in **Starting…** while Brain completes the
ownership checks and starts the agent in the background. You can keep using
the keyboard. Closing a starting tab cancels the launch. If the agent might
already have started, Brain keeps the tab in **Closing** until it can confirm
the stop and finish cleanup. A late result cannot reopen the tab or resend
the initial message.

Closing a manual or Skill session remains responsive while another Brain window
uses the conversation ownership record, or while the agent's own hook or another
process is writing to the workspace database. Brain retains pending cleanup and
finishes it automatically after contention clears; a second close or restart is
unnecessary. Bulk manual close follows the same rule. Actual close failures still
appear in the shared error banner.

If Main's agent has just exited, `Ctrl+M`, **Message brain** or an action
that sends Main a prompt can arrive before Brain has closed the tab. When
the ownership record or workspace database is busy, Brain remembers that request and opens Main
once cleanup succeeds. You can move elsewhere without losing focus when
Main opens. Closing Main, closing all manual sessions or quitting cancels
the request. A tab already marked **Closing** accepts no further requests.
A cleanup error also cancels the request, including a workspace failure that
occurs while the ownership record is busy. Cleanup still retries, but fixing
the failure does not automatically open a replacement conversation.

Active Email/SMS cancellation, committed-answer cleanup, child-exit cleanup, and
already-retained launch failure or recovery cleanup also continue on later ticks
when the ownership record or the launch's grant lock is busy. Navigation remains available. A canceled
notice stays gated until exact cleanup completes, while an already-committed
answer keeps its independent delivery. Final quit waits for ordered cleanup.

If an active Email or SMS run loses its claim or Brain can no longer verify
the run, Brain stops the matching agent. While a stop is pending, the tab
stays visible in Closing and ignores typed input. You can keep navigating.
Brain retries automatically, even if you try to close the tab and that
request fails.

Rejecting an ordinary Email/SMS launch during probing or registration also keeps
navigation responsive when another canceled launch is waiting for ownership
cleanup. The rejected launch starts no agent and keeps its existing retry policy.

Closing Main reserves its conversation until this TUI quits. Reopening resumes
that exact conversation when its frontend evidence exists; starting fresh gives
back the previous claim. A failed reopen gives back its failed machine claim
while keeping the workspace reservation for the next attempt. If a successful
reopen changes the conversation ID just before you close the tab, Brain keeps
the verified new reservation until quit. Renaming an
Additional tab updates its saved and visible title immediately. During a pending
launch, its machine title updates after successful spawn; canceling preparation
returns the unstarted conversation's claim. Ordinary and recovery receiver launches
retain their existing cleanup, durable terminalization, and FIFO protections.

### A refused conversation switch

When a running tab switches into a conversation that another TUI owns, Brain checks the machine ownership record on a worker and stops only the refusing launch. The owning TUI keeps its conversation. A late report cannot stop a replacement launch or a new admission generation. If the report changes before its stop is accepted, Brain checks the current refusal again on a later tick.

| Tab | After confirmed shutdown | Next action |
| --- | --- | --- |
| Main | The tab stays with its exact saved conversation reserved for this TUI | Enter or **Retry failed session** reopens it; Ctrl+X closes the tab |
| Additional manual | The tab, title, order, and saved mapping stay | Enter or **Retry failed session** reopens its saved conversation; Ctrl+X removes it normally |
| Skill | The tab stays with the explanation and no controller | Ctrl+X closes it; Enter does nothing |
| Receiver | Its normal child-exit and bounded recovery policy runs | No stopped-tab reopen action |

If reopening a stopped manual tab fails during launch setup, Brain removes the tab and keeps its saved conversation available through **Retry failed session**. The stopped tab names the workspace and tab that own the conversation. If a leftover owner was proven stopped and cleared, it says to reopen the previous conversation and switch again. If ownership could not be checked, it says, “Brain could not protect this conversation, so it was stopped.” A shutdown that cannot yet confirm exit keeps the tab Closing and retains its controller and claims for retry. Shutdown waits do not block navigation. Text typed immediately after the refused switch can be lost; ordinary typing in the stopped tab is ignored.

The stopped-tab notice displays a tab character in the owner's title as a space.

Before telling you to switch again, Brain also clears eligible dead locks in
the workspace. If it cannot check those locks, the stopped tab explains the
workspace problem and lets you reopen the previous manual conversation.

A workspace database or launch-receipt failure during a conversation switch also stops the affected agent. Acquired claims remain protected until shutdown. The saved conversation stays unchanged when rollback succeeds; if the workspace transition already committed and cannot be compensated, its exact pending binding is retained for recovery. A later successful binding prevents an older failure from stopping the current conversation. Renaming the tab during a switch leaves that outcome unchanged.

### Clearing a stuck session

A session is stuck when its TUI ended and Brain cannot prove that its agent stopped. Its conversation cannot be opened until it is cleared.

```sh
brain server release                          # list them, and choose one in a terminal
brain server release codex <session-id>       # clear one
brain server release codex <session-id> --yes # also stop its agent without asking
```

An agent whose session ID is not known yet is named `launch:<8 characters>`, as the list shows it. The command works for the whole machine and needs no workspace.

| Situation | Result | Exit code |
| --- | --- | --- |
| No arguments, in a terminal | Lists what needs attention and asks which one to clear | That of the choice; 0 if none |
| No arguments, without a terminal | Prints the list and the exact command for each | 2 if there is any, else 0 |
| Nothing to clear, or no such session | Says so | 0 |
| Its TUI is open, or not proven gone | Refuses, and names the workspace and tab | 1 |
| Agent proven stopped | Clears it | 0 |
| Agent running below its guard | Asks, then stops the agent and clears the session. `--yes` skips the question. | 0, or 1 if the agent did not stop |
| Agent running, no `--yes`, and nobody to ask | Stops nothing, and prints the command with `--yes` | 2 |
| Brain has a question, but the terminal cannot be opened or read | Changes nothing, and prints the command for each session, with `--yes` where an agent runs | 2 |
| Only some of the agent's processes remain, or an unproven process has its ID | Refuses. Stable group evidence permits a list marked unverified; changed evidence suppresses the list | 1 |
| Its TUI ended before a process ID was recorded | Refuses: restarting the computer clears it | 1 |
| Process evidence cannot be read or changes during the check | Refuses and asks to retry | 1 |
| The ownership record is lost or damaged | Refuses with the record's message | 1 |

There is no option that clears a session without proof.

**Clear a stuck session** in the command palette does the same. It lists the stuck sessions of the whole machine in a picker, or says "No stuck sessions." Choosing a row that says "still running, choosing it stops it" stops that agent. If another row's agent turns out to run, nothing is stopped and the list opens again with the new state. Each row starts with what choosing it means, then names the session by both ends of its ID, or by `launch:<8 characters>`, and ends with the workspace.

The search takes a moment. If you press any key before the list opens, it stays closed, so that an Enter meant for something else cannot choose a row. Brain then says "Stuck sessions found. Run Clear a stuck session again." A refusal stays in the error banner until `Esc`, or until this command succeeds.

The palette checks dead locks in its workspace before reporting that a
cleared conversation can reopen. It reports a workspace error if that check
fails. Opening a saved conversation checks those locks again after the
machine claim is acquired, so you can retry in the same TUI after an external
`brain server release`.

`brain killall` names what it could not clear in the same way. It suggests no command for a session that only a restart of the computer clears.
