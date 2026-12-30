# Keybindings

The merged `brain` shell has **three main views** (tasks, brain-directory
search, and logs) and one app-level **brain panel** (the selected
agent PTY: Claude by default, Codex with `--codex` / `-cx`, or pi with `--pi` /
`-pi`). The selected frontend owns its PTY input translation.
See [glossary.md](glossary.md) for the vocabulary. Startup follows
`default_tui_view` (the **tasks view** by default, or **brain directory** when
the task store is empty); the optional **brain panel** opens when startup
restores saved manual sessions (unfocused under `tasks`/`brain_dir` so `j`/`k`
work immediately) and stays hidden at full width under `--no-manual-sessions`.

## The shortcut-parity invariant

**Every keyboard shortcut has a command-palette row.** ("Hotkey" and "shortcut"
mean the same thing here.) A key that performs an action always runs the same
`Command` its palette row runs (the event loop calls `App::execute_command` or
`App::execute_global_action` rather than reimplementing anything inline), so the
two can never drift apart, and a user whose terminal swallows a chord (see
*Kitty keyboard protocol* below) can always reach the same action from
`Ctrl+P`.

The table in `src/tasks/shortcuts/` records which command each binding runs,
and a guard test fails the build if the palette does not list it. The only
bindings exempt are the ones that are not commands at all: cursor movement
(`j`/`k`, `d`/`u`, `PgDn`/`PgUp`, `g`/`G`), expanding and collapsing a tree node
(`→`/`←`/`Space`, its `h j k l` aliases, and `H`/`L` for the ends of a sibling
list), panel scrolling (`Alt+U`/`Alt+D`), `Esc` dismissing an error
banner, and `Ctrl+P` itself. A second guard test pins that exempt list.

The converse does not hold: plenty of commands are palette-only. The palette is
the parent set.

Keys are resolved in this precedence (see `tui/event_loop/run.rs`):

1. **App-level quit:** `Ctrl+Q` requests exit even while a modal is open; accepted task changes must finish saving first.
2. **Modal overlays:** a captive modal (help, sync log, the command palette,
   the task or entry target picker, confirmation, brain input, session rename
   picker or input, link picker, or assignee filter) consumes the key before any
   panel accelerator.
3. **App-level accelerators:** Esc dismisses a pending error banner before
   reaching a panel. `Ctrl+X` closes the selected admitted session (Main,
   Additional, Skill, or Receiver),
   `Ctrl+N` starts a new conversation, `Alt+S` opens help, `Alt+H/L` moves focus,
   `Alt+[/]` and occupied `Alt+digit` slots switch tabs, and `Alt+U/D` scrolls.
   Main-view focus enables `Ctrl+H/L`, `Ctrl+T/B`, and contextual palette,
   brain-input, and agenda actions. `Ctrl+M` selects Main from either panel.
4. **The brain panel:** when focused, keys forward to the selected agent as bytes.
5. **The active main view:** tasks, brain-search, or logs handlers consume the key.

## App-level (work in either main view)

| Key | Action | Notes |
| --- | --- | --- |
| `Esc` | Dismiss a pending error banner | Applies in Tasks, Brain Search, Logs, and the brain panel. An active modal keeps its own Esc behavior. Without a pending error, normal panel behavior applies. |
| `Ctrl+L` / `Ctrl+H` | Cycle the main view right / left | Cycles tasks, brain search, and logs. Main-panel focus only, so the brain panel keeps Claude's `Ctrl+H` (backspace) etc. when it has focus |
| `Ctrl+T` | Jump to the **tasks** view | Main-panel focus only |
| `Ctrl+B` | Jump to the **brain-directory** view, on its **search** sub-view | Main-panel focus only. Lands on search even from the tree, so it is the way back out; `Ctrl+E` is the jump that names the tree |
| `Ctrl+E` | Jump to the **file explorer**: the brain-directory tree rooted at the brain root, everything collapsed | Main-panel focus only. Depends on no cursor and no scope, so it works from the tasks view as directly as from brain search |
| `Alt+H` / `Alt+L` | Focus the **main view** / **brain panel** | Logical on either saved panel side: `Alt+H` always focuses the active main view and `Alt+L` always focuses the brain panel when visible |
| `Alt+U` / `Alt+D` | Scroll the focused panel a half-page up / down | Brain panel scrolls its scrollback; the main view pages. Fires while the selected agent has focus or a filter is active. Also accepts macOS Option-produced equivalents when richer keyboard reporting surfaces those instead of Alt-modified ASCII |
| `Ctrl+M` | Open or focus Main from either pane (with no text) | Launches or reopens Main if closed, using its saved/reserved conversation when the frontend can reopen it. Needs the kitty protocol to stay distinct from Enter; on legacy terminals without Ctrl+M disambiguation, use `Alt+H`, `Ctrl+P`, and **Message brain** or **Reopen Main** |
| `Ctrl+N` | Start a new conversation in the selected live user session | Runs the selected adapter's semantic new-session action (`/new` plus its native submit) in a live Manual or Skill tab, preserving its handle and title. Refuses Receiver, `Starting`, `Closing`, and empty states without opening Main |
| `Alt+[` / `Alt+]` | Cycle occupied brain-panel tabs (previous / next) | Manual, skill-session, and receiver-run tabs share one projected order (`Brain` first when admitted, then additional tabs in admission order), which also drives `Alt+1`..`Alt+9` slots and the rendered tab strip. At most one receiver-run tab is live in a workspace process, and its insertion never steals focus. The reliable bracket switch resolves as Alt-modified brackets or the macOS Option smart-quote glyphs. On macOS layouts that send an Option-produced glyph (`¡`, `™`, `£`, …), that glyph addresses the same slot; an unoccupied slot selects nothing and the glyph remains ordinary panel input. From either panel |
| `Enter` in a stopped manual tab | Reopen its previous saved conversation through **Retry failed session** `[↵ stopped tab]` | Bare Enter only, with the brain panel focused and no modal; a stopped skill tab ignores it. Normal live input and selection/copy routing keep their existing behavior |
| `Ctrl+X` | Close the selected admitted session (Main, Additional, Skill, or Receiver) | From either panel through the same shared close dispatcher as the Close picker. Closing Main reserves its exact conversation until TUI quit; closing an Additional manual session removes its saved mapping; closing a Skill retires its slot; closing a Receiver cancels only that unanswered job (`Cancel this request and notify the sender if unanswered`). Dead children do not close on `Esc`, `q`, or `Ctrl+C` |
| `Alt+S` | Open the keyboard-shortcuts help modal | Replaces the old bare `?`; bound to `Alt+S` so a literal `?` still types into the brain-search filter. Distinct Meta sequence on every terminal |
| `Ctrl+P` | Open the global command palette | Main-panel focus only, from any main view; in the brain panel it stays the agent's own binding |
| `Ctrl+Q` | Quit brain | Intercepted before modals/panels; works from the brain panel or a modal, but waits while accepted task changes are saving. `0x11`, no kitty protocol needed. The palette's **Quit brain** row leaves through the same door |

**Panel focus vs. view switching** are two different axes: `Alt+H/L` move
*focus* logically between the main view (`Alt+H`) and the brain panel (`Alt+L`)
regardless of saved panel side; `Ctrl+H/L` step left/right to change *which
main view* is shown.

Main's saved resume candidate must retain its frontend evidence: Claude checks
its transcript and live claims, Codex checks its exact on-disk rollout, and
pi checks its exact session file. Missing evidence
starts fresh under the same Manual identity, without selecting another recent
conversation.

There is **one** command palette, shared by every main view. It offers
**Message brain** `[^M]`, **Start new brain session**, **Rename session**,
**Close a brain session** `[^X]`, **Close all manual sessions (keep saved)** /
**Restore manual sessions**, **Retry failed session**, **Clear a stuck
session** (no shortcut), **Start a new conversation in this session** `[^N]`, contextual **Focus Main** / **Reopen
Main** (carrying `⌥1` when Main is admitted), configured skill starts, and
stable **Show \<title\> session** rows for every open tab including receivers
(carrying dimmed `⌥1`..`⌥9` slot hints for occupied slots 1–9). Start
immediately creates an Additional manual session named
`<workspace>-<three random lowercase letters>`.

The Rename and Close pickers accept Up/Down and `Ctrl+K`/`Ctrl+J` navigation.
Rename places actionable Additional manual rows first and disabled rows last;
Main, Skill, and Receiver rows are dimmed and crossed out with a yellow `[not
renameable]` annotation. Close lists all admitted sessions in projected order
(preselecting the active tab) followed by any waiting skill requests without
slot numbers; every row is closeable, and Receiver rows display the yellow
warning `Cancel this request and notify the sender if unanswered`. Revalidating
a stale handle reports `That session has already closed.` without falling
through to a newer occupant. The rename input is prefilled and accepts
printable single-line text, Backspace, and `Ctrl+U` (clear). Enter validates
and saves the trimmed title; invalid input remains visible with an inline
error. The saved title and tab update immediately; the ownership display updates
on a worker for that same launch, without waiting on the machine record. Esc and `Ctrl+C` cancel these modals. Panel accelerators are captive
while a picker or rename input is open; `Ctrl+Q` retains app-level quit with
the same pending-task save guard.
Closing a Manual or Skill session through Ctrl+X or the Close picker, and closing
all manual sessions, can retain pending cleanup when conversation ownership is
busy. Navigation continues and cleanup retries automatically. This pending state
does not show a failure banner; final Quit still waits for ordered cleanup.
The same Close action cancels a Skill whose final spawn is still running on a
worker. Its completion slot retires immediately and its Closing tab remains
until the worker and child settle, while other keys continue to work.
For an ordinary Email or SMS launch, `Ctrl+X` or the Close picker cancels
only the selected job. The tab can show Closing while the launch worker
finishes. A successful cancellation holds the notice until cleanup completes.
Manual launch, persistence, and close errors remain in the shared banner until
Esc acknowledges them. Other keystrokes and view or focus changes preserve the
message, including input received before its first render.

## Tasks view

The tasks view is a vim-style modal list with tabbed sub-views. It is the
startup default.

### Normal mode

| Key | Action |
| --- | --- |
| `j` / `k` / `↓` / `↑` | Next / previous task (accepts a count prefix, e.g. `3j`) |
| `d` / `u` | Half-page down / up |
| `PgDn` / `PgUp` | Full page down / up |
| `g` / `G` (`Home` / `End`) | First / last task |
| `→` / `←` | Expand / collapse the highlighted entry's notes |
| `l` | Toggle the selected entry's notes (preview ↔ full markdown) |
| `Tab` / `Shift+Tab` | Cycle **sub-view** forward / backward (today → mit → past_due → week → habits → backlog → all) |
| `t` `m` `p` `w` `h` `b` `a` | Jump to sub-view (today/mit/past_due/week/habits/backlog/all). Bare letters only. `h` collapses notes instead when the highlighted entry's notes are expanded |
| `/` | Enter search mode (live fuzzy filter) |
| `r` | Reload `tasks.csv` + `habits.csv` |
| `Enter` | Open the task actions modal for the selected entry |
| `Ctrl+D` | Mark the selected task complete (confirm modal). `0x04`, no kitty protocol needed |
| `Ctrl+Backspace` | Preview native removal of the selected task, then confirm in the modal (tasks only). Bare Backspace is a no-op |
| `Ctrl+O` | Open the selected entry's links (Linear issue + notes URLs) |
| `Ctrl+Enter` | Open the task actions modal (mainly for search mode) |
| `Ctrl+P` | Open the global command palette (every command brain has) |
| `Ctrl+Shift+M` | Brain-input modal seeded with the selected task as context |
| `Ctrl+A` | Open today's agenda (offers to generate it when missing) |
| `q` / `Esc` | Quit (Esc clears an active filter first). Also `Ctrl+C` |

`Ctrl+P`, `Ctrl+A`, and `Ctrl+Shift+M` fire from any main view while the main
panel has focus; the task actions modal and the bare-letter keys are tasks-view
only. `Ctrl+Shift+M` with nothing highlighted asks which task, exactly as its
palette row does. Opening today's habits page in the browser is the palette's
**"Open habits in browser"** row (served by the bundled brain server; the old
`Ctrl+H` binding became the cycle-view accelerator).

### Search mode (`/` active)

| Key | Action |
| --- | --- |
| printable char | Append to the query |
| `Backspace` | Delete (empty query → exit search) |
| `Ctrl+U` | Clear the query (empty query → exit search) |
| `Enter` | Exit search mode, keep the filter |
| `Esc` / `Ctrl+C` | Cancel the filter, exit search (does not quit) |
| `Ctrl+Enter` | Open the task actions modal for the selected entry |
| other `Ctrl+<key>` | Falls through to the normal-mode shortcut |

## Brain-directory view

One main view with **two sub-views**: the always-filtering fuzzy **search**
picker (the startup sub-view) and the directory **tree**. `Alt+Enter` moves
between them on the highlighted entry; `Ctrl+H`/`Ctrl+L` and `Ctrl+T`/`Ctrl+B`
still switch *main* views, so the tree adds no fourth entry to that cycle.
`Ctrl+E` jumps straight to the tree from **any** view and is listed with the
app-level bindings above, not here: it carries no cursor and no scope, so
reaching it from the tasks view does not mean pressing `Ctrl+B` first. The two
jumps are a pair, each naming the sub-view it lands on: `Ctrl+B` comes back to
search even when the tree is what is showing. Cycling with `Ctrl+L`/`Ctrl+H` is
deliberately different — it moves between *main* views and leaves the
brain-directory sub-view where you left it.

### Search sub-view

An always-filtering fuzzy picker over the selected workspace's capture,
projects, areas, resources, and archive directories. Every printable key edits
the query.

| Key | Action |
| --- | --- |
| printable char | Append to the query and refilter |
| `Backspace` / `Ctrl+U` / `Ctrl+W` | Delete char / clear / delete word |
| `↑` / `↓` (`Ctrl+K` / `Ctrl+J`) | Move selection |
| `PgUp` / `PgDn` / `Home` / `End` | Page / jump |
| `Enter` | Open the highlighted entry in place (text → editor tab, blob → system open, dir → Finder) — shell stays up |
| `Ctrl+Enter` | Reveal the entry in Finder |
| `Alt+Enter` | **Explore**: switch to the tree sub-view, rooted at the current search scope, expanded along the highlighted entry's ancestors, with it selected |
| `Ctrl+G` | Create a PDF from the highlighted `.md` file (green confirm modal) |
| `Ctrl+D` | Delete the highlighted entry (red confirm modal → Trash) |
| `Ctrl+R` | Refresh the list (re-walk the current scope, keep the query) |
| `Ctrl+P` | Open the global command palette (the same one every view opens) |
| `Esc` / `Ctrl+C` | Quit the shell |

`Tab` / `Shift+Tab` do nothing here (the sub-view axis is `Alt+Enter`, not a
tab cycle). Each direct key above resolves the highlighted path and hands it to
the same `EntryCommand` the palette row runs, so the two can't drift; the PDF /
delete confirm overlays are captive while open.

**Create a new capture note** is a palette-only row (no direct keystroke, so
no gray `[…]` hint). It opens the *New capture note* modal — a captive
one-line input whose hint names the timestamp title an empty submission would
get; `Enter` writes the note into `capture/` and opens it in an editor tab,
`Ctrl+U` clears the line, `Esc` abandons it.

The palette's rescope rows cover every bucket: **Search capture** (the
user-managed in-basket), **Search projects**, **Search areas**, **Search
resources**, and **Search archive**, plus **Global search**, which restores all
five. None of them has a direct keystroke, so none carries a gray `[…]` hint.
Choosing one brings the brain-directory view forward, since the rescope is
otherwise invisible.

### Tree sub-view

The same entries the search sub-view collected, nested under the current search
scope instead of listed flat. It has no query line, so a printable character is
free to be a binding rather than text.

| Key | Action |
| --- | --- |
| `↑` / `↓` (`Ctrl+K` / `Ctrl+J`, `k` / `j`) | Move the selection |
| `PgUp` / `PgDn` / `Home` / `End` | Page / first / last row of the whole tree |
| `H` / `L` | First / last row among the selected node's **siblings** — its own level, inside its own directory |
| `→` / `←` (`l` / `h`) | Expand / collapse the selected node |
| `Space` | Toggle the selected node |
| `.` | Show / hide dotted names (persists to portable config) |
| `Ctrl+E` | Re-root the tree at the brain root with everything collapsed (an app-level jump, listed above) |
| `Enter` | Open the selected entry (text → editor tab, blob → system open, dir → Finder) |
| `Enter` on `../` | Re-root the tree one level up (never above the brain root) |
| `Ctrl+Enter` | Reveal the entry's directory in Finder |
| `Ctrl+G` | Create a PDF from the selected `.md` file (green confirm modal) |
| `Ctrl+D` | Delete the selected entry (red confirm modal → Trash) |
| `Ctrl+R` | Re-walk the brain directory (refreshes **both** sub-views from one walk) |
| `Alt+Enter` | Back to the search sub-view |
| `Esc` | Back to the search sub-view — **not** quit |
| `Ctrl+C` | Quit the shell |
| `Ctrl+P` | Open the global command palette |

`Esc` is the one key that means something different in the two sub-views: in
search it quits the shell, in the tree it backs out to search. The tree is
somewhere you drill into, so `Esc` is how you come back up; `Ctrl+C` remains the
unambiguous quit from either.

`→` / `←` / `Space`, the `h j k l` aliases, and `H` / `L` are the tree's only
bindings with no palette row. They move the cursor, expand, collapse, and
toggle a node, which is navigation rather than a command, so they take the same
declared exemption `j`/`k` and `PgUp`/`PgDn` do. There is no query line here,
so the plain letters are free: `h j k l` alias the arrows, and the shifted
`H` / `L` are about the *level* rather than the tree, where `Home` / `End`
take the first and last visible row overall.

Everything else runs the same `EntryCommand` the search sub-view and the palette
run, on whichever path the tree has selected. The `../` row is the exception: it
carries the directory it re-roots to rather than an entry, so `Ctrl+G` and
`Ctrl+D` skip it rather than acting on it.

**Explore** is also a palette row, so the tree is reachable without the
keystroke and from any main view. With an entry in context it reads *Open the
explorer on 'atlas'*; with none it reads *Open the file explorer on a file or
directory* and asks **"Explore which entry?"** through the entry target picker
first. Both namings say where it goes, so a reader scanning the palette for the
explorer finds it. Its gray hint is `[⌥↵]`.

**`Ctrl+E`** is its cursor-free sibling, listed as *Open the file explorer at
the brain root* `[^E]`. It takes no target at all: it re-roots at the brain
root with everything collapsed, which is the way in when you are not pointing
at anything yet. That is also why it is bound app-level beside `Ctrl+T` /
`Ctrl+B` rather than inside the brain-directory view — a jump that depends on
nothing should not require already being there.

**`.`** is listed as *Show hidden files* / *Hide hidden files*, named for the
flip that will happen next. It is a toggle with two halves, like the receiver
and the daily-triage alert: `brain config set show_hidden_files=true` starts
the shell in that state, and pressing `.` writes the same portable config back
(see [config.md](config.md)). Hidden rows keep their kind's colour and are
dimmed on top of it. The tree re-walks for them, because the search picker's
entry set never holds a dotted name — and the search sub-view keeps it that
way.

## Modals

Shared across the app; a captive modal consumes all input.

- **Help** (`Alt+S`, or the palette's **Show keyboard shortcuts** row) — the
  `shortcuts::ALL` reference, grouped by surface (Navigation, Views, Task
  actions, Brain directory, Brain panel, Search, Global). Sized to the terminal
  (a ~10% gutter, 70–112 columns) so descriptions don't wrap to ribbons.
  `j/k`, `PgUp/PgDn`, `g`, `?`/`q`/`Esc` close.
- **Sync log** (palette: **Show sync status**) — tails the running sync's live
  transcript, re-read every frame. Says "No sync is running right now." when
  there is none; an earlier run's log is not shown. `j`/`k` scroll, `g` jumps to
  the start, `G` returns to following the tail, `PgUp`/`PgDn` page, `q`/`Esc`
  close. Captive over every modal except help. On a protocol 2 workspace it
  shows the `brain sync status` report, re-read every frame, with the same
  keys.
- **Sync conflicts** (palette: **Review sync conflicts**, protocol 2) — lists
  each open sync conflict. `j`/`k` (or arrows) move, `Enter` shows the
  selected conflict's versions, `r` restores another version (at once when
  there is only one, otherwise from the version list), `d` keeps the current
  version, `q`/`Esc` close. In the version list `j`/`k` move, `Enter`/`r`
  restore the highlighted version, `d` keeps the current one, `q`/`Esc` go
  back. Closes itself when no conflict is left. Captive while open. On a
  legacy workspace the row shows a pointer to `brain sync resolve` instead.
- **New capture note** (palette: **Create a new capture note**) — one line to
  name a note for the `capture/` in-basket, with a dim hint naming the
  timestamp title an empty submission gets. `Enter` creates the file and opens
  it in an editor tab, `Ctrl+U` clears, `Esc` cancels. Captive while open.
- **Command palette** (`Ctrl+P`, any main view) — filterable; numbered rows;
  `Enter` runs, `Esc` closes. It takes at most three fifths of the terminal's
  height and scrolls inside that, keeping the selection visible and what's
  behind it as context; the footer shows your position (`31/55`) whenever the
  list is longer than the box.
  It is the **parent set of every command**: task commands, brain-directory
  commands, view switches, session commands, the workspace toggles
  (**Enable/Disable receiver**, **Disable/Enable daily triage alert**),
  **Sync brain now**, **Show sync status**, **Review sync conflicts**,
  **Protect file from sync**, **Stop protecting file**, **Show
  keyboard shortcuts**, **Restart brain**, and
  **Quit brain** are all listed no matter which view is showing. The set never
  changes with app state — only each row's wording does:
  - A command whose target is already highlighted names it: *Mark T123 as
    complete*, *Delete 'plan.md'*.
  - A command whose target is missing reads generically: *Mark a task as
    complete*, *Delete a file or directory*. Running it opens a picker for the
    target first (see below), then does exactly what the named row would.
  The only rows a workspace can lack are the assignment controls (**Add task**,
  **Filter by assignee**, **Reassign**), which a single-member workspace has no
  use for. That is a workspace capability, not app state.
- **Task target picker** (a task command with nothing highlighted) — a
  filterable list of every task (and habit, when the command accepts one),
  matched on ID or name. `Enter` runs the pending command on the chosen row,
  `Esc` abandons it.
- **Entry target picker** (a brain-directory command with nothing highlighted)
  — the same fuzzy picker the brain-directory view uses, boxed as a modal. Type
  to filter, `↑`/`↓` or `Ctrl+K`/`Ctrl+J` to move, `Enter` to run the pending
  command on the chosen path, `Esc` to abandon. A chosen entry that can't
  satisfy the command (a directory for *Copy a file's path*, a non-markdown
  file for *Create a PDF*) is refused with a message rather than acted on.
- **Task actions** (`Enter` on a task): the palette's task rows, already bound
  to that entry, so their labels drop the ID the title carries. Unlike the
  global palette it hides commands the entry can't take — a habit shows no
  defer or remove row — because it is already committed to one row.
- **Confirm** — Yes/No (the daily-triage nudge adds **Skip**, which marks today's
  Morning Triage habit done deterministically in-process — no agent). `y`/`n`/`s`/`Esc`,
  `←`/`→`/`Tab` move, `Enter` resolves.

The receiver palette row has no direct key. Its dynamic label mutates the same
persistent selected-workspace `receiver_enabled` value as `brain receiver
start`, `brain receiver stop`, and startup `--with-receiver`. It never starts or
stops the shared process; live TUI leases own that lifetime. Receiver and server
status probes are read-only: status never expires a lease or advances
shared-process state. **Show receiver server status** has no direct key and reads
on a worker; another key or global action cancels its pending display. Repeated
requests retain only the latest pending query. `brain server release` does
change state, and its counterpart is **Clear a stuck session**. Its picker takes
the palette's own keys: type to filter, `↑`/`↓` move, `Enter` clears, `Esc`
closes.

- **Confirm** — Yes/No (triage adds Skip). `y`/`n`/`Esc`, `←`/`→`/`Tab` move, `Enter` resolves.
- **Brain-input** (`Ctrl+Shift+M`) — compose a seeded message. `Alt+Enter` newline, `Enter` send.
- **Link picker** (`Ctrl+O`, ≥ 2 links) — numbered; digit opens, `Enter` opens highlighted.
- **Assignee filter** (shared-workspace palette row): numbered portable
  members plus **All assignees**; digit or `Enter` applies, `Esc` closes. The
  active member appears below the task-view heading, and task-view `Esc`
  clears it before quitting.

## Kitty keyboard protocol

`run_tui` requests `DISAMBIGUATE_ESCAPE_CODES`. With it, `Ctrl+M`/`Ctrl+Enter`
are distinct from `Enter`, `Ctrl+H`/`Ctrl+L` from Backspace/Tab-family, and
`Ctrl+Shift+M` reports its Shift. Without it (legacy Terminal.app):

- `Ctrl+M` / `Ctrl+Enter` / `Ctrl+Shift+M` collapse to `Enter` → use the palette.
- `Ctrl+H` collapses to Backspace, so **cycle-view-left is unavailable**; use `Ctrl+L` (right) or the palette. `Ctrl+T` / `Ctrl+B` / `Ctrl+L` have no aliasing.
- `Alt+S`, `Alt+U`, `Alt+D`, `Ctrl+D`, `Ctrl+A`, `Ctrl+Q`, `Ctrl+X`, `Ctrl+N` are all reliable (Meta sequence, macOS Option-glyph fallback, or control bytes with no aliasing).

`Alt+Enter` (explore / back to search) is reliable everywhere too, and that is
why the tree is bound to it rather than to `Shift+Enter`. `DISAMBIGUATE_ESCAPE_CODES`
does **not** report Shift on Enter: the kitty protocol's C0-controls table gives
Enter the byte `0xd` for no-modifier, Ctrl, Shift, and Ctrl+Shift alike, so
`Shift+Enter` is byte-identical to a plain `Enter`. Reporting it would need
`REPORT_ALL_KEYS_AS_ESCAPE_CODES`, which stops the terminal sending text at all.
`Alt+Enter` arrives as `ESC 0x0D` on every terminal — the same fact
`keymap::enter_inserts_newline` already relies on for the brain-input modal.

## Protecting a file from sync

`Ctrl+P` always offers **Protect file from sync** and **Stop protecting
file** (sync protocol 2), with contextual **Protect '<name>' from sync** and
**Stop protecting '<name>'** labels for the highlighted search or file
explorer file. Neither has a direct key, so the shortcut table has no row for
them. With nothing highlighted each opens the entry target picker
(**Protect which file from sync?**, **Stop protecting which file?**); a
directory is refused. They run `brain sync protect` / `unprotect` for the file
and flash the result; on a legacy workspace they flash that protection needs
protocol 2. Opening a text file with `Enter` on a protocol 2 workspace
protects it until its editor exits, with no extra key.

## Sharing from the command palette

`Ctrl+P` always offers **Share a file or directory**, with a contextual
**Share '<name>'** label for the highlighted search or file explorer entry.
There is no separate sharing shortcut. Without a highlighted entry, the command
asks for a cwd-relative or absolute path inside the selected workspace, then
asks for an expiration. Blank expiration means **7 days**. Enter advances or
shares; Ctrl+U clears input; Esc/Ctrl+C cancels. Invalid paths and durations stay
in the input modal with an error. During sharing, the modal displays progress;
Esc cancels the child process. The result shows the URL and exact expiry and
copies the link to the clipboard; Enter retries copying and Esc closes it.

All normal quit and restart routes, including contextual Esc/Ctrl+C, the
**Quit brain** palette command, and the palette-only **Restart brain** command
(no direct key), wait while accepted task changes are saving. Read-only deletion
previews alone do not prevent exit or restart.

### Native removal modal

These are captive selection controls after Ctrl+Backspace or the Remove palette
command. Both entry points use the same native dialog. Cancel starts selected;
choosing a dependency or linked-issue option rebuilds the preview and returns to
Cancel. Delete appears only for an unblocked plan with no saved operation.
Recovery uses the same action list, and running work offers only Close.

| Key | Action |
| --- | --- |
| `Up` / `Down`, `Left` / `Right` | Move between the displayed choices |
| `Tab` / `Shift+Tab` | Move to the next / previous choice |
| `Enter` | Select the highlighted choice; only Delete task confirms deletion |
| `d` | Confirm Delete task from any selected choice, only when deletion is available |
| `PageUp` / `PageDown` | Scroll long details without changing the selected choice |
| `Esc` / `Ctrl+C` | Close the modal; running native execution continues |

`d` uses the same Remove command and captured preview as selecting Delete task.
It does nothing while blocked, running, or recovering a saved operation. Accepting deletion closes the modal immediately and hides its targets while saving.
Errors and warnings remain visible in the persistent banner for review.
There are no single-letter policy shortcuts. Recovery offers Check
progress, Retry deletion, and Stop trying to delete. The last opens a second
confirmation with Go back selected, explaining that already canceled linked
issues will stay canceled.


Generate agenda, including the confirmation after Ctrl+A finds no plan, sends the
canonical `/agenda` prompt through the existing brain-panel controller. The prompt
resolves `agenda_markdown_dir` through `brain env get` and `agenda_dir` through
`brain config get`. Opening and generation keep their existing keys and palette
entries; generation does not embed a Markdown directory.


The palette's Run daily triage action and Yes on the daily-triage confirmation both
retain a pending start when sync temporarily prevents skill preparation. The run starts
automatically after sync releases ownership; no second keypress is required.

## Log commands

The palette always lists **Show brain logs**, **Copy current log path**,
**Search brain logs**, **Open brain logs as text file**, and
**Copy recent brain logs to clipboard**, without direct shortcuts or a
required selection. Show reloads the current run log and starts at the latest
page; cycling into Logs with `Ctrl-L` or `Ctrl-H` loads the current run log
automatically when nothing is loaded yet. Open hands the actual file to the
system text editor. Copy recent includes the
latest 2,000 lines, capped at 256 KiB, plus version, source path and omission
context. These commands work from Tasks, Brain Search, Logs and panel focus.

**Copy current log path** opens a captive modal and copies the current log
path right away, showing the honest clipboard result. Its keys are:

| Key | Action |
| --- | --- |
| `j` / `↓` | Select the next session file (multi-file list) |
| `k` / `↑` | Select the previous session file |
| `g` / `G` | Select the first / last session file |
| `1` to `9` | Select session file by number |
| `Enter` or `c` | Copy the highlighted file's path and update the status line |
| `o` | Open the highlighted file in the system text editor |
| `v` | Close the modal and view the highlighted file in the Logs view |
| `Esc`, `q`, or `Ctrl-C` | Close the modal |

**Search brain logs** opens a live-filter modal over `~/.cache/brain/logs/`.
Plain letters always edit the filter (they never trigger commands). Its keys
are:

| Key | Action |
| --- | --- |
| Characters, `Backspace` | Edit the filter query |
| `Ctrl-U` | Clear the filter query |
| `Ctrl-W` | Delete the previous filter word |
| `↑` / `↓`, `Ctrl-K` / `Ctrl-J`, `Ctrl-P` / `Ctrl-N` | Move the selection up / down |
| `PgUp` / `PgDn` | Move the selection by a page |
| `Enter` | Close the modal and view the highlighted file in the Logs view |
| `Ctrl-O` | Open the highlighted file in the system text editor |
| `Ctrl-Y` or `Alt-C` | Copy the highlighted file's full path and show the result in the footer |
| `Esc` or `Ctrl-C` | Close the modal |


### Ownership checks on session actions

Main, Additional and skill launch actions use the
same machine ownership checks from both shortcuts and palette commands. A known
conversation open elsewhere reports its workspace and tab. Rename updates the
recorded Additional title, and Close keeps Main reserved until reopen or TUI quit.
These checks add no shortcut. **Clear a stuck session** is a palette command without a shortcut.
