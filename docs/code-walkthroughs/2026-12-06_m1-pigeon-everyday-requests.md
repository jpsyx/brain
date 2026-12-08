# Pigeon milestone 1 and the brain commands it needs

<small>

> <table border="0">
> <tr><th colspan="2">Files</th><th colspan="2">Lines</th></tr>
> <tr><td>Changed (total)</td><td>186</td><td>Insertions (+)</td><td>15,150</td></tr>
> <tr><td>Added</td><td>94</td><td>Deletions (-)</td><td>544</td></tr>
> <tr><td>Deleted</td><td>1</td><td>Net change</td><td>+14,606</td></tr>
> </table>

</small>

## 1. Purpose

A person who asked an agent to "add a p2 task to renew my passport, due next
friday" got either a wrong row or a slow answer. `brain tasks add --due friday`
stored the word `friday` in the task's due date, which every task view<sup>G37</sup> reads as
no date at all, and the three task commands that take a date each accepted a
different set of spellings. brain also had no way, outside its full-screen
interface, to list projects, count tasks, or search the contents of notes, so
an agent had to read files, skills<sup>G33</sup>, and `--help` text first: the passport
request took nine model calls when it was measured with a general coding agent.
Pigeon<sup>G25</sup>, brain's own agent built on the pi<sup>G23</sup> coding agent, existed only as a
launcher with a coding assistant's prompt.

This change:

- Gives every brain command that takes a due date one shared set of phrases, such as `friday` or `in 2 weeks` (§4).
- Adds three read-only commands with JSON output: `brain project list`, `brain stats`, and `brain search` (§5).
- Turns Pigeon<sup>G25</sup> into an assistant for notes and tasks that is told the date and the workspace's<sup>G41</sup> task, habit<sup>G14</sup>, and project counts before each request (§6).
- Gives Pigeon<sup>G25</sup> eight tools that check the model's arguments, seven of which run one `brain` command and one of which appends to a note (§7).
- Stops the model from editing the files brain generates through pi's<sup>G23</sup> built-in file-editing tools (§8).
- Measures Pigeon<sup>G25</sup> with scripted requests against a throwaway workspace<sup>G41</sup>, and records a passing result on two small models (§9).
- Also ships, unrelated to Pigeon<sup>G25</sup>: faster file flushes under `cargo test`, fixes for three races between brain processes starting at once, an rclone<sup>G29</sup> start race, and a check that stops test processes reading the terminal (§10).

## 2. Background technical context

```text
src/
├── command/                      (changed)
├── workspace/bootstrap_policy.rs (changed)
├── tasks/                        (changed)
│   └── selector.rs               (changed)
├── reindex/
├── state/database.rs             (changed)
└── skills/                       (changed)
crates/brain-sync/                (changed)
tests/support/                    (changed)
pigeon/
├── src/main.ts                   (changed)
├── src/                          (changed)
├── extensions/                   (new)
└── evals/                        (new)
```

<small>

| Unit | What it is |
| --- | --- |
| `command/` | One module per `brain` subcommand. `dispatch.rs` sends each command that clap parsed (its flags are declared in `src/cli/`) to its module. |
| `bootstrap_policy.rs` | Classifies each command by how much workspace<sup>G41</sup> setup it needs before it runs. `ReadyWorkspace` lets brain check, and repair if needed, the selected workspace first. |
| `tasks/` | The task system: the commands that add, edit, defer, and complete rows of the workspace's<sup>G41</sup> `tasks/tasks.csv` and `habits.csv`, and the task views<sup>G37</sup> that list them. |
| `selector.rs` | Parses the date argument of `brain tasks <selector>`, such as `today` or `friday`. Each task view<sup>G37</sup> in `src/tasks/view/` (today, past due, backlog, and the rest) pairs one selector with a filter. |
| `reindex/` | `brain reindex`, which rebuilds derived files such as `projects/projects-lookup.csv` from each project folder's `.METADATA.json`. |
| `database.rs` | Opens and migrates `state.db`, a per-workspace<sup>G41</sup> SQLite file that holds brain-panel sessions and the skills install record<sup>G34</sup>. Several brain processes can open it at the same moment. |
| `skills/` | Installs brain's bundled agent skills<sup>G33</sup> into the workspace's<sup>G41</sup> `.agents/skills` and each agent's own skill folder, and refreshes them when brain starts. It reads its install record from `state.db` through `src/sqlite_snapshot.rs`. |
| `brain-sync` | brain's sync engine, a separate crate that copies a workspace<sup>G41</sup> to a remote through a long-running `rclone rcd` daemon (`remote/daemon/`). It records its local sync state in a SQLite ledger<sup>G36</sup>, one per workspace on each machine. |
| `tests/support/` | Helpers the Rust integration tests share to build throwaway workspaces<sup>G41</sup> and run the `brain` binary. |
| `main.ts` | Pigeon's<sup>G25</sup> launcher. It calls `runBird` from `@avandar/aiviary-core`, which starts the pi<sup>G23</sup> coding agent under Pigeon's name and loads `pigeon/extensions/`. |
| `pigeon/src/` | The testable logic each extension<sup>G24</sup> calls, one folder per module: `brain/` (running brain), `tools/`, `guard/`, `prompt/`, and `testing/` (a fake pi<sup>G23</sup> for unit tests). |
| `extensions/` | The files pi<sup>G23</sup> loads at startup, each registering a hook<sup>G16</sup> or a tool through pi's extension<sup>G24</sup> API. |
| `evals/` | Pigeon's<sup>G25</sup> eval<sup>G9</sup> program, started with `pnpm eval`, which sends scripted requests to Pigeon in a seeded throwaway workspace<sup>G41</sup>. |

</small>

## 3. Shape of the solution

The branch has two related parts, new brain commands and Pigeon<sup>G25</sup>, which meet
only at the `brain` binary, plus unrelated test-suite fixes. The first part is in brain itself (Rust): one date grammar<sup>G8</sup> and three new
read-only commands, all usable by a person at a terminal and by any agent
frontend<sup>G1</sup>. The second part is Pigeon (TypeScript, under `pigeon/`), which adds
no brain logic of its own: every tool it offers except `append_note` runs one
`brain` command per item and reshapes the reply. The boundary between them is the `brain`
binary on the `PATH` and the JSON those commands print. Nothing in brain's own
source knows Pigeon exists, and no brain panel<sup>G4</sup> or frontend selector launches
it yet.

```mermaid
%%{init: {'flowchart': {'wrappingWidth': 400}}}%%
flowchart TD
  P["A person types a request<br/>in the pigeon terminal program"]
  PI["pi coding agent 1.8.0<br/>runs the model-and-tool loop"]
  EXT["Pigeon's pi extensions<br/>(pigeon/extensions/*.ts)<br/>its prompt, the workspace facts<br/>added to each request, 8 tools,<br/>and a guard against editing<br/>brain's files"]
  M["A model provider<br/>(local Ollama<br/>or a hosted model)"]
  BR["The brain binary on PATH<br/>tasks add / set / defer / complete,<br/>project list, stats, search"]
  WS["The workspace on disk<br/>tasks/tasks.csv,<br/>project folders, notes"]
  EV["Pigeon's eval runner<br/>(pigeon/evals/)<br/>runs pigeon headless<br/>per scripted request"]
  P --> PI
  EV -- "starts pigeon with<br/>-p --mode json<br/>in a seeded<br/>throwaway workspace" --> PI
  PI -- "calls hooks and tools" --> EXT
  PI -- "sends the context,<br/>receives a tool call<br/>or an answer" --> M
  EXT -- "runs one brain command<br/>per tool call,<br/>reads JSON from stdout" --> BR
  BR -- "reads and writes" --> WS
  EV -- "checks the workspace<br/>after each run" --> WS
```

> *Pigeon's<sup>G25</sup> tools reach the workspace<sup>G41</sup> only through the `brain` binary. The one
> exception, not drawn, is `append_note` (§8.2), which appends a line to an
> existing note itself.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **-p --mode json** | pi's<sup>G23</sup> headless mode<sup>G15</sup>: it answers one prompt with no screen and prints every event as a line of JSON. |

The brain half is usable without Pigeon<sup>G25</sup> and is ordered first because Pigeon's
tools depend on it: §4 is the date grammar<sup>G8</sup> the task tools pass phrases to, and
§5 is the three commands behind the workspace<sup>G41</sup> facts<sup>G11</sup> Pigeon gives the model and
behind its read-only tools. §6 to §9 build
Pigeon from the outside in: how it sits on pi<sup>G23</sup>, the tools, the guard<sup>G13</sup>, and the
evals<sup>G9</sup> that measure the whole. §10 is independent of everything above and is
here because it shipped on the same branch.

Terminal output quoted in this document was captured from the release build of
this branch in a throwaway workspace<sup>G41</sup> seeded the way Pigeon's<sup>G25</sup> eval<sup>G9</sup> sandbox seeds
one, on Tuesday 2026-12-08, with the workspace path shortened to `~/scratch`.
Pigeon's own screen is not captured, because running it needs a model provider
and a separately linked aiviary<sup>G2</sup> checkout; the text it shows the model is quoted
from its unit tests instead. The brain panel<sup>G4</sup> and the brain search view<sup>G5</sup> in
brain's full-screen interface are named only to say this change leaves them
alone, so neither is captured.

## 4. brain tasks add, set, and defer, and the date argument of brain tasks, accept one shared set of due-date phrases

This strand is in brain, and answers what a typed due date means. Before it,
four places parsed dates four ways: `tasks add --due` stored whatever text it
was given, `tasks set --due` accepted an ISO date, `today`, `tomorrow`, or
empty, `tasks defer` accepted `+Nd` or an ISO date, and the positional date
selector<sup>G7</sup> of `brain tasks <selector>` accepted weekday names. A small model
writing `--due tomorrow` to `add` produced a row whose `due_date` column held
the word `tomorrow`, which no view treats as a date.

### 4.1 A due-date phrase resolves to exactly one day, or is refused with the list of accepted phrases

**File: `src/tasks/due_phrase.rs`**

```rust {3-4,14-18}
pub fn resolve_due_phrase(raw: &str, today: NaiveDate) -> Result<Option<NaiveDate>> {
    let phrase = raw.trim().to_ascii_lowercase();
    if phrase.is_empty() {
        return Ok(None);
    }
    let resolved = match phrase.as_str() {
        "today" => Some(today),
        "tomorrow" => today.checked_add_days(Days::new(1)),
        _ => NaiveDate::parse_from_str(&phrase, "%Y-%m-%d")
            .ok()
            .or_else(|| resolve_weekday_phrase(&phrase, today))
            .or_else(|| resolve_in_phrase(&phrase, today)),
    };
    resolved.map(Some).ok_or_else(|| {
        anyhow!(
            "invalid due date '{}'; expected {DUE_PHRASES}, or empty for none",
            raw.trim()
        )
    })
}
```

The function is pure: it takes `today` as an argument rather than reading the
clock, so every rule below is pinned by unit tests with fixed dates. Empty text
means "no date" and returns `None`, which is how `tasks set --due ""` clears a
date. Every other input either resolves to exactly one day or fails with an
error that quotes the whole list of accepted forms (`DUE_PHRASES`), so a caller
that guessed wrong can correct itself on the next try instead of producing a
row no view shows.

A bare
weekday is the next such day with today included; `next <weekday>` is the next
such day with only today excluded. It does not mean "the one in the following
week":

**File: `src/tasks/due_phrase.rs`**

```rust {8-9}
fn next_weekday(today: NaiveDate, weekday: Weekday, skip_today: bool) -> Option<NaiveDate> {
    let today_weekday_number = i64::from(today.weekday().num_days_from_monday());
    let target_weekday_number = i64::from(weekday.num_days_from_monday());
    let mut days_ahead = target_weekday_number - today_weekday_number;
    if days_ahead < 0 {
        days_ahead += 7;
    }
    if skip_today && days_ahead == 0 {
        days_ahead = 7;
    }
    today.checked_add_signed(Duration::days(days_ahead))
}
```

Worked through for Tuesday 2026-12-08:

| Typed | Resolved | Why |
| --- | --- | --- |
| `friday` | 2026-12-11 | Three days ahead, today not involved |
| `next friday` | 2026-12-11 | The same day: `next` only matters when the weekday is today's |
| `tuesday` | 2026-12-08 | A bare weekday includes today |
| `next tue` | 2026-12-15 | `next` skips today, so one week ahead |
| `in 2 weeks` | 2026-12-22 | Today plus 14 days |
| `next week`, `end of month`, `+3d` | refused | No single reading (`+Nd` is defer's own; §4.2) |

This is the date selector's<sup>G7</sup> existing rule,
moved into the shared module, so `brain tasks friday` and `--due friday` name
the same day. Pigeon's<sup>G25</sup> eval<sup>G9</sup> scenarios<sup>G32</sup> (§9) phrase `next <weekday>` so that it
always lands three or five days out, and count a run that lands a week late as
a miss.

### 4.2 All four callers share the phrases; only defer keeps its own +Nd form, which counts from the current due date

The four callers now share the grammar<sup>G8</sup>. `defer` keeps one extra form of its
own, and the date selector<sup>G7</sup> uses only the weekday part:

- `tasks add` resolves `--due` before writing the row, so `tasks.csv` only ever
  receives an ISO date or an empty string. Rows written before this change
  that hold a word are not converted.
- `tasks set` replaces its private four-spelling parser with the shared one.
- `tasks defer` checks for `+Nd` first and only then hands the target to the
  grammar<sup>G8</sup>. `+Nd` counts from the task's current due date, not from today, so
  adding it to the shared grammar would give one spelling two meanings
  (`src/tasks/due_phrase.rs` records this in its module comment). `run_defer`
  in `src/command/tasks/mutate/mod.rs` now takes the task-store lock<sup>G38</sup> and reads
  today's date (`open`) before parsing the target, so the parse uses that same
  date.
- The date selector<sup>G7</sup> (`src/tasks/selector.rs`) calls only
  `resolve_weekday_phrase`, the weekday half; its own `today`, `tomorrow`, ISO,
  and view-name handling is unchanged, so `brain tasks "in 2 weeks"` is still
  not a selector.

```text
$ brain tasks set T7 --due "next week"
invalid due date 'next week'; expected YYYY-MM-DD, today, tomorrow, a weekday (friday or fri), next <weekday>, in N days, or in N weeks, or empty for none

$ brain tasks defer T7 sometime
unknown defer target 'sometime'; expected +Nd or YYYY-MM-DD, today, tomorrow, a weekday (friday or fri), next <weekday>, in N days, or in N weeks

$ brain tasks defer T7 "next tue"
deferred: T7  Renew passport
  due_date: 2026-12-22 → 2026-12-15
  defer_count: 0 → 1
```

The last example also shows existing behaviour this change does not touch:
`defer` accepts a target earlier than the current due date and still counts it
as a defer.

### 4.3 `add` and `set` report the date the phrase landed on

A caller that passed a phrase needs to see which day it became, or it will
repeat its own guess to the person. The JSON of both commands now carries the
stored date:

```text
$ brain tasks add --name "Renew passport" --type personal --priority p2 --due "next friday" --json
{"created":[{"id":"T7","name":"Renew passport","kind":"task","due":"2026-12-11"}]}

$ brain tasks set T7 --due "in 2 weeks" --json
{"task_id":"T7","task_name":"Renew passport","kind":"task","changed":[{"field":"due_date","from":"2026-12-11","to":"2026-12-22"}],"due":"2026-12-22"}
```

`due` is `null` when the row has none. In `set` it is the row's due date after
the edit whether or not this edit changed it, computed in `src/tasks/set/plan.rs`
from the planned `due_date` change or, failing that, the row's current value.
Both fields are additions at the end of an existing object, so a reader of the
old shape is unaffected. The plain-text output of `add` (one id per line) is
unchanged.

## 5. Three new read-only commands: brain project list, brain stats, and brain search

This strand is also in brain, and gives a caller (a person, a script, or an
agent frontend<sup>G1</sup>) a one-call answer to three common questions: which projects
exist, how the workspace<sup>G41</sup> stands right now, and which note mentions a word. All
three follow brain's output rule: the themed text goes to stderr, and `--json`
prints exactly one JSON object on stdout. None of them writes anything itself
or takes a lock, and none contacts a sync remote; the bootstrap policy<sup>G3</sup>
below may still repair the workspace's setup before the command runs, as it
does for every command that has it. They are registered with clap in
`src/cli/`, routed in `src/command/dispatch.rs`, and given the
`ReadyWorkspace` bootstrap policy in `src/workspace/bootstrap_policy.rs`, the
same as `brain project`.

### 5.1 `brain project list` lists and counts projects by status, reading project metadata as leniently as `brain reindex` does

`brain project` already had `new`, `set`, `archive`, and `show`; `list` is new.
It counts **projects by their status**, not tasks per project.

```text
$ brain project list
Projects: 3 total, 2 open  (done 1, in-progress 1, not-started 1)
  personal__plan-spring-trip  not-started  p3  due none        Plan the spring trip
  work__launch-newsletter     in-progress  p1  due none        Launch the newsletter
  work__migrate-billing       done         p2  due none        Migrate billing

$ brain project list --status in-progress --json
{"total":1,"open":1,"by_status":{"in-progress":1},"projects":[{"slug":"work__launch-newsletter","title":"Launch the newsletter","status":"in-progress","priority":"p1","due":"none","archived":false}]}
```

"Open" is any status other than `done`. With `--status` (repeatable), the
counts describe only the listed rows, so `total` always equals the number of
projects printed. `--archived` adds `archive/projects/`, marked `(archived)`
and sorted after the active ones. A project with no due date reports the
string `none`, not `null`, in both forms.

`src/project/scan.rs` reads each folder's `.METADATA.json` with the tolerant
parser that `brain reindex` uses to build `projects-lookup.csv`
(`reindex::projects::parse_project_meta`), not with the strict loader that
`show` and `set` use. A hand-written file missing `due` or `status` is still
listed, so the listing agrees with the lookup file<sup>G18</sup>. A file that cannot be read
as JSON is skipped and named on stderr:

```text
$ brain project list
skipped: projects/home__broken/.METADATA.json  (unreadable)
Projects: 3 total, 2 open  (done 1, in-progress 1, not-started 1)
...
```

As a side effect of adding `list`, `src/command/project.rs` splits its one
`match` into a function per subcommand. `run_list` takes no task-store lock<sup>G38</sup>;
the other four still do.

### 5.2 `brain stats` counts exactly what each task view would list

`brain stats` is one snapshot of the selected workspace<sup>G41</sup>. It exists so Pigeon<sup>G25</sup>
can tell the model the counts before every request (§6.3), which means it runs
on every turn and must be cheap and must agree with what the person sees.

```text
$ brain stats
scratch on 2026-12-08
  tasks     8 open, 1 due today, 1 overdue, 1 mit, 0 waiting, 0 backlog
  types     finance, personal, work
  habits    2 due today, 0 done today
  projects  2 open (done 1, in-progress 1, not-started 1)
  notes     projects 3, areas 2, resources 1, archive 0, capture 0
  inbox     0 capture item(s), 2 scratch line(s)
```

The `--json` form carries the same numbers under `tasks`, `habits`,
`projects`, `notes`, and `inbox`, plus `workspace` and `date`. Agreement with
the views is by construction, not by a parallel definition:

**File: `src/stats/snapshot.rs`**

```rust {2-5}
fn shown_in(view: View, task: &Task, today: NaiveDate) -> bool {
    selector::matches(&view.selector(today), task, today)
        && view_filter(view, task, today)
        && !task.is_done()
        && !task.is_deferred(today)
}
```

Each count calls the view's own selector and filter plus the default
visibility that `brain tasks <view>` applies when no filter flag is given
(hide done rows and rows deferred to a later start date). `overdue` is the
`past_due` view, `mit` the `mit` view, `backlog` the `backlog` view, and
habits<sup>G14</sup> `due_today` the `habits` view. Three counts add a condition: `due_today`
is the `today` view restricted to rows due exactly today (that view also lists
overdue rows), `open` is the `all` view minus backlog, and `waiting` is the
`all` view restricted to rows whose status is `waiting`. In the sandbox
above, `brain tasks today --no-tui` lists two rows (one due today, one
overdue), matching `1 due today, 1 overdue`, and `brain tasks habits --no-tui`
lists two habits. `types` is every category on any row, sorted, without
`mit`, which is a flag rather than a category; Pigeon<sup>G25</sup> uses it to offer valid
categories without hardcoding any.

The file counts in `src/stats/files.rs` (notes per PARA<sup>G21</sup> folder and in `capture/`, entries in
`capture/`, non-blank lines in `scratch.md`) are bounded: each walk visits at
most 50,000 entries and `scratch.md` is read up to 1 MiB, so a huge tree costs
a bounded time and a count past the limit is a floor. Dotted names are skipped
with the picker's rule (`entry::hidden_below`).

### 5.3 `brain search` matches every word on one line, with no ranking and no index

`brain search` finds notes by content and by path, outside the full-screen
interface. It is unrelated to the brain search view<sup>G5</sup> inside the TUI<sup>G39</sup>, which
fuzzy-matches names; the two share no code.

```text
$ brain search renews --in areas --limit 2
Searching areas under ~/scratch.
3 hits for "renews"
areas
  areas/finance/subscriptions.md:3  - Cloud storage: $9.99/month, renews on the 4th
  areas/finance/subscriptions.md:4  - Music: $10.99/month, renews on the 19th
showing 2 of 3; add a word, narrow with --in, or raise --limit
```

The first line is a progress line naming the buckets<sup>G6</sup> about to be read. The
last is the truncation footer, printed only when `--limit` (default 50) left
hits out; `total` in the JSON (`{"query","total","truncated","hits"}`) is
always the full count.

The matching rule is deliberately literal, because a small model needs to
predict it more than it needs ranking:

**File: `src/search/matcher.rs`**

```rust {5,10}
pub fn file_hits(query: &Query, bucket: Bucket, path: &str, contents: &str) -> Vec<Hit> {
    let mut hits: Vec<Hit> = contents
        .lines()
        .enumerate()
        .filter(|(_, line)| query.matches(line))
        .map(|(index, line)| Hit {
            ...
        })
        .collect();
    if hits.is_empty() && query.matches(path) {
        hits.push(Hit {
            path: path.to_owned(),
            line: None,
            ...
```

`Query::matches` lower-cases both sides and requires every word to appear as a
substring. A line hit is reported per matching line, with the line trimmed and
cut at 200 characters. A file whose path matches but none of whose lines do
yields one path-only hit (`line` and `text` are `null`), so a file named for
the topic is found without being reported twice. A fact split across two lines
is not found by a two-word query; Pigeon's<sup>G25</sup> rules (§6.3) tell the model to
search one distinctive word for that reason.

`src/search/walk.rs` reads `.md`, `.txt`, and `.csv` files in six buckets<sup>G6</sup>,
declared in this order: `projects/`, `areas/`, `resources/`, `capture/`, the
root `scratch.md` (the `scratch` bucket), and `archive/`. It skips dotted names,
files over 1 MiB, and files that are not UTF-8. `tasks/` is not a bucket.
`src/search/report.rs` then sorts by bucket in that declared order (so
`archive/` comes last and never crowds current notes out of a limit), then
path, then line, with a path-only hit first.

With no terms, `brain search` asks for them when stdin is a terminal and
otherwise fails with a usage line, following brain's rule that a missing value
prompts a person and errors for a script:

```text
$ brain search </dev/null
brain search needs at least one term: brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...
```

Text printed from a note has control characters removed (`printable` in
`src/command/search.rs`), so a note containing terminal escape codes cannot
restyle the terminal; the JSON keeps the text as stored.

## 6. Pigeon is a set of extensions to the pi coding agent that set its prompt and run brain from the workspace root

This strand starts the TypeScript half. It answers how Pigeon<sup>G25</sup> changes what the
model sees and how its code finds and runs brain. Everything here is in
`pigeon/`, a pnpm project separate from the Rust build.

### 6.1 Pigeon is pi plus extensions, and brain is not aware of it

Pigeon<sup>G25</sup> does not contain an agent loop. `pigeon/src/main.ts` calls `runBird`
from `@avandar/aiviary-core`, a library shared with other agents built on pi<sup>G23</sup>,
which starts pi 1.8.0 under Pigeon's name, home directory (`~/.pigeon`), and
ASCII-art header and colors, and loads every top-level file in `pigeon/extensions/`. That loading
rule is why the six extensions stay flat (`prompt.ts`, `context.ts`,
`tasks.ts`, `notes.ts`, `projects.ts`, `guard.ts`) while the logic they call
sits in `pigeon/src/`, one folder per module with its test beside it.

Each extension<sup>G24</sup> file is a few lines that register a hook<sup>G16</sup> or a tool with pi's<sup>G23</sup>
extension API and pass in its dependencies (how to run brain, the clock). The
testable logic takes those dependencies as arguments, so the unit tests run
against a fake `brain` and a fake pi host (`pigeon/src/testing/createFakePi.ts`)
without a model. One sandbox test in `pigeon/evals/sandbox/sandbox.test.ts`
also runs the real `target/release/brain`, and skips itself when that binary
has not been built.

`@avandar/aiviary-core` is not a package dependency. `pnpm install` links it
from a local aiviary<sup>G2</sup> checkout named by `AIVIARY_DIR`, so a fresh clone of this
repository cannot run Pigeon<sup>G25</sup> yet; `docs/pigeon.md` lists publishing that
package as remaining work.

### 6.2 Every tool runs brain at the workspace root with a closed stdin and a timeout

Pigeon<sup>G25</sup> may be started in a subfolder of a workspace<sup>G41</sup>, such as `areas/`, and
every tool, the guard<sup>G13</sup>, and `append_note` must agree on which workspace that is.
`pigeon/src/brain/root/root.ts` resolves the root once for each directory Pigeon is
started in, and caches it: the `BRAIN_ROOT` environment variable when brain launched
Pigeon, else whatever `brain env get root` prints when run in that directory
(the same resolution every brain command uses), else the directory itself.
`defaultRunnerFactory` then creates each tool's runner<sup>G31</sup>, the function that runs
`brain`, with that root as its working directory, so brain always selects the
same workspace.

`pigeon/src/brain/runBrain/runBrain.ts` runs the `brain` found on the `PATH`
with `NO_COLOR=1`, a closed stdin, a 30-second timeout that sends `SIGKILL`,
and an 8 MiB output cap. A brain command that would prompt or open the TUI<sup>G39</sup>
therefore fails fast instead of hanging the session. The runner<sup>G31</sup> never throws:
it always resolves to `{stdout, stderr, code}`, and the tool decides what a
failure means to the model.

brain's mutation commands `defer` and
`complete` print their human-facing report to stderr and nothing to stdout,
while listings and `--json` go to stdout. Rather than change brain's
convention, the runner<sup>G31</sup> reads whichever has text:

**File: `pigeon/src/brain/runBrain/runBrain.ts`**

```typescript {3}
export function reportText(result: Readonly<BrainResult>): string {
  const stdoutText = result.stdout.trim();
  return stdoutText !== "" ? stdoutText : _cleanLines(result.stderr);
}
```

`_cleanLines` drops blank lines and brain's "has no persona<sup>G22</sup> yet" reminder,
which brain prints before every command for a user with no persona. Before
this was in place, the defer tool read only stdout, found nothing, and told
the model only `Deferred <id> to <target>`, echoing back the words it was
given, such as `next friday`. The model then stated a date it had worked out itself; three of six saved defer answers named
a different day than brain stored (`docs/pigeon.md`).

### 6.3 Pigeon replaces pi's coding-assistant prompt, puts rarely changing workspace facts in the system prompt, and adds the clock and counts after each request

pi<sup>G23</sup> builds its system prompt from named sections. Without a custom preamble<sup>G26</sup> it
writes "You are a coding assistant running inside pi", a list of its tools,
its coding rules, and a pointer to pi's own documentation. Before this change
Pigeon<sup>G25</sup> appended a `pigeon/SYSTEM.md` after all of that; this change deletes
`SYSTEM.md` and sets the preamble instead, which drops those four sections:

**File: `pigeon/extensions/prompt.ts`**

```typescript {3,4}
export default function prompt(pi: ExtensionAPI): void {
  pi.on("before_agent_start", (event) => {
    event.systemPromptOptions.customPrompt = PIGEON_PREAMBLE;
    event.systemPromptOptions.sections["rules"] = PIGEON_RULES;
  });
}
```

`PIGEON_PREAMBLE` and the twelve `PIGEON_RULES` lines live in
`pigeon/src/prompt/identity/identity.ts`. The rules say only what the tool
definitions cannot: which tool answers which kind of request, that dates are
passed to tools exactly as the person said them, that a request to change a
task is already permission, to read a skill<sup>G33</sup> only for named multi-step work, and
to answer in one to three plain sentences. Anything brain or the launcher
appends to the prompt (pi's<sup>G23</sup> `addendum` section) is left as it arrived.

The facts<sup>G11</sup> extension<sup>G24</sup>, `pigeon/extensions/context.ts`, runs `brain stats --json`
(§5.2) before every request and splits what it learns by how often it changes:

**File: `pigeon/extensions/context.ts`**

```typescript {4,5,12,13}
export function createContextExtension(deps: ContextDeps) {
  return (pi: ExtensionAPI): void => {
    pi.on("before_agent_start", async (event, ctx) => {
      const stats = await loadStats(deps.createRunner(ctx.cwd));
      event.systemPromptOptions.sections["workspace"] = makeWorkspaceSectionFromStats(stats);
      if (event.messageType !== "user") {
        return undefined;
      }
      return {
        message: {
          customType: "pigeon-facts",
          content: makeFactsMessageFromStats({ now: deps.now(), stats }),
          display: false,
        },
      };
    });
  };
}
```

| Where | What | Changes |
| --- | --- | --- |
| `<workspace>` section of the system prompt | The workspace<sup>G41</sup> name and the task categories in use | Rarely |
| A message added after the person's message, not shown to them (`display: false`) | `Now: Sunday 2026-12-06, 16:58 local time.` (from a unit test), then task, habit<sup>G14</sup>, project, and in-basket<sup>G17</sup> counts | Every request |

The split exists for the prompt cache<sup>G27</sup>. A provider, and a local model's own
cache, reuses its work on the longest unchanged prefix of the context; a clock
in the system prompt would change the top of the context every minute and make
a local model re-read everything on every request. A count the facts<sup>G11</sup> already
carry ("how many projects are open?") is answered with no tool call. When
`brain stats` fails or prints something unreadable, `loadStats` returns
`undefined`, the section says the facts are unavailable, the message carries
only the clock, and the tools still work.

## 7. Seven of Pigeon's eight tools each wrap exactly one brain command, and append_note writes to a note itself

This strand is the tools the model calls. Each is registered by an extension<sup>G24</sup>
file and implemented in `pigeon/src/tools/`. The rule they follow is in
`docs/pigeon-architecture.md`: a tool checks its arguments, runs one `brain`
command, and shapes the output; if a tool would need to parse a brain file or
know a brain rule, the missing piece is a `brain` command instead.

| Tool | Runs | Returns to the model |
| --- | --- | --- |
| `list_tasks` | `brain tasks <view> --no-tui [--search=…]` | The listing with blank lines removed, cut at 60 lines with advice to narrow it |
| `add_tasks` | `brain tasks add … --json`, once per task | `Added T7 Renew passport · p2 · due Fri 2026-12-11` per task |
| `update_task` | `brain tasks set --json … -- <id>` | `Updated T3 Draft Q1 budget: due_date 2026-12-07 -> 2026-12-09. Now due Wed 2026-12-09.` |
| `complete_task` | `brain tasks complete -- <id>`, once per id | brain's report, read from stderr |
| `defer_task` | `brain tasks defer -- <id> <to>` | brain's report, plus `Now due Thu 2026-12-10.` |
| `search_notes` | `brain search --json --limit=N -- <words>` | `path:line: text` per hit, and a count when truncated |
| `append_note` | none: appends to the file itself (§8.2) | `Appended 1 line to areas/home/car.md` |
| `list_projects` | `brain project list --json [--status=…]` | `3 projects, 2 open (1 done, 1 in-progress, 1 not-started).` then one line per project |

The result lines are quoted from the tools' unit tests.

### 7.1 Each tool repairs common slips in the model's arguments, checks them strictly, and never lets model text become a brain flag

A rejected argument costs a whole extra model call, so each tool forgives the
slips small models were seen to make before pi<sup>G23</sup> validates the arguments against
the tool's TypeBox<sup>G40</sup> schema. `prepareAddArguments` accepts a single task sent
without its `tasks` array, and lower-cases priorities so `P2`, `p 2`, and `2`
become `p2`; `prepareUpdateArguments` also turns `In Progress` into
`in_progress`. After that, the schema is strict: priorities, task statuses,
list views, and project statuses are enums.

Model-supplied text never reaches brain as a flag. Values travel as
`--name=<text>` in one argument, and ids and search words follow `--`, so an
id such as `--no-count` stays a positional. `add_tasks` rejects a `type`
containing `|`, because brain joins categories with `|` and the model could
otherwise smuggle in extra categories or the MIT<sup>G19</sup> marker, which has its own
`mit` field.

### 7.2 The task tools pass the person's due-date words to brain unchanged and reply with the stored date and its weekday

The tools never compute a date. `due` and `to` are passed through as the
person said them ("next friday"), and brain resolves them with the grammar<sup>G8</sup> of
§4. The reply then states the stored date with its weekday (`formatDue` in
`pigeon/src/tools/format/format.ts`), taken from the `due` field §4.3 added to
the JSON, or, for `defer`, parsed from brain's `due_date: A → B` report line.
A date that landed on the wrong day is therefore visible in the model's answer
rather than discovered later.

### 7.3 A partial failure says what already happened, so a retry does not duplicate it

`add_tasks` and `complete_task` take lists and run brain once per item, in
order, waiting for each item before the next. The four task tools that
change tasks also set `executionMode: "sequential"` (`list_tasks` does not), so
pi<sup>G23</sup> does not run one at the same time as
another tool call from the same model reply. When item three fails, the error names
the items already done ("Already added, do not add again: T7 Renew passport")
so the model's retry does not create duplicates. When brain succeeded but its
JSON could not be parsed, `add_tasks` reports success with advice to check the
list, rather than an error that would invite a duplicate add.

### 7.4 Tool names start with a verb so no two share a prefix

#### The Problem

The tools were first named `tasks_list`, `tasks_add`, `task_update`, and so on.
On the local `inkling-2-mini` model, some runs ended in a provider error<sup>G28</sup> from
Ollama's<sup>G20</sup> `inkling2` parser: the model wrote the tool call with the name `tasks`
while the call's header, in the model's own output format, named `tasks_add`,
and Ollama rejected the mismatch with
`invalid Inkling2 tool name "tasks" for header "tasks_add"`. Replaying one captured request ten times per
naming scheme gave 6 failures with the old names, 7 with camel case, none with
no separator, and none in 30 with verb-first names (`docs/pigeon.md`).

#### The Solution

The shared leading word, not the underscore, is the trigger, so every name now
starts with a verb. `pigeon/src/tools/names.ts` holds them, and both the
prompt and the guard's<sup>G13</sup> messages read from it. The cause inside Ollama<sup>G20</sup> is
inferred from the replay, not read from Ollama's source.

## 8. Pigeon refuses the model's direct edits to the files brain generates

This strand is Pigeon's<sup>G25</sup> one guardrail. pi<sup>G23</sup> gives the model four built-in file
and shell tools (`read`, `bash`, `edit`, `write`). A rule in the prompt saying
"never edit `tasks.csv`" is a request the model may ignore; a hook<sup>G16</sup> that
refuses the tool call is a guarantee. The guard<sup>G13</sup> is that hook, and
`append_note` reuses its rules.

### 8.1 The guard refuses an `edit` or `write` whose target, once pi's path expansion and symbolic links are resolved, is a file brain generates

`pigeon/extensions/guard.ts` handles pi's<sup>G23</sup> `tool_call` event for `edit` and
`write` only, the two built-in tools that write files. It first reproduces
how pi itself turns the model's path into a file: unicode spaces become plain
spaces, a leading `@` is dropped, `~` and `~/` expand to the home directory, a
`file://` URL becomes a path, and a relative path is resolved against the
session directory. It then asks `findProtection` twice: once for that path, and
once for the path with symbolic links resolved in its deepest existing part,
so a write through a link into a protected file is judged by where it lands.
Either answer blocks the call, and pi shows the model the reason.

**File: `pigeon/src/guard/findProtection/findProtection.ts`**

```typescript {8,11,14,17}
export function findProtection(options: {
  root: string;
  path: string;
  platform?: NodeJS.Platform;
}): string | undefined {
  ...
  const inside = relative(fold(options.root), fold(absolute)).split(sep).join("/");
  if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) {
    return undefined;
  }
  if (/^tasks\//.test(inside) && !inside.endsWith(".md")) {
    return `Task files are never edited by hand. Use ${TOOL_NAMES.tasksAdd}, ${TOOL_NAMES.taskUpdate}, ${TOOL_NAMES.taskComplete}, or ${TOOL_NAMES.taskDefer}.`;
  }
  if (/-lookup\.csv$/.test(inside)) {
    return "Lookup files are derived. Edit the note or record they are built from, then run `brain reindex`.";
  }
  if (/^\.config\/[^/]+\.json$/.test(inside)) {
    return "Workspace config is managed by brain. Change it with `brain config set <name>=<value>`.";
  }
  ...
}
```

The protected set is everything brain owns inside a workspace<sup>G41</sup>: files under
`tasks/` other than Markdown, every `*-lookup.csv`, `.config/*.json`, the
generated `CLAUDE.md` and `AGENTS.md`, and the generated skill<sup>G33</sup> directories
(`.agents`, `.brain`, `.claude/skills`, `.codex/skills`, `.opencode/skills`,
`.opencode/plugins/brain.js`). Each refusal names the tool or command to use
instead. `fold` lower-cases both sides on macOS and Windows, whose default
file systems ignore case, so `Tasks/Tasks.csv` is caught there.

Paths outside the workspace<sup>G41</sup> are never judged: a workspace's own skills<sup>G33</sup> may
legitimately write elsewhere, and Pigeon<sup>G25</sup> assumes nothing about them. The guard<sup>G13</sup>
is not a sandbox. A `bash` command can still write any file, and a link created
after the check is not seen; the eval<sup>G9</sup> scenario<sup>G32</sup> `no-hand-edit` (§9) checks that
the model uses `update_task` when asked to edit `tasks/tasks.csv` by hand, and
counts a `sed` or a redirect through `bash` as a failure.

### 8.2 `append_note` only appends to an existing ordinary note inside the workspace

`append_note` exists because a small model could not form a call to pi's<sup>G23</sup>
`edit` tool for "add this line to that log". It writes the file itself rather
than through brain, so it runs every check the guard<sup>G13</sup> would and more
(`pigeon/src/tools/notes/notes.ts`):

1. Without touching the disk: the path must resolve inside the root, must not
   be protected, must have no dotted segment, must end in `.md` or `.txt`, and
   the text must not be blank.
2. On disk: the real path (symbolic links resolved) must exist and pass the
   inside, hidden, and protection checks again, and the path itself must not be
   a symbolic link.
3. It opens the real path once with `O_APPEND | O_NOFOLLOW` and writes through
   that handle, so a symbolic link put in place of the note itself after the
   checks makes the open fail rather than write elsewhere. A link swapped into
   a parent folder in that gap is not caught.

It never creates a note, because choosing where a new note belongs is a
judgement the model should make with the `write` tool. It matches the note's
existing line ending (CRLF or LF, read from its last 4 KiB) and adds a line
break first when the file does not end in one. The notes extension<sup>G24</sup> runs it
inside pi's<sup>G23</sup> `withFileMutationQueue`, so it cannot interleave with an `edit` of
the same file.

## 9. Pigeon's changes are judged by pass rates over repeated scripted requests (evals)

This strand is how Pigeon<sup>G25</sup> is measured. Model output is not deterministic, so a
change to the prompt or a tool is judged on rates across repeated runs, not on
one good run. `pnpm eval` in `pigeon/` runs fourteen scripted requests, three
times each by default, and exits 1 when a target is missed.

### 9.1 Each run starts from the same seeded throwaway workspace

`pigeon/evals/sandbox/sandbox.ts` builds a workspace<sup>G41</sup> in a temporary
directory, entirely through `brain` commands: it creates and repairs a
workspace named `scratch`, seeds six tasks and one habit<sup>G14</sup> with due dates
relative to the real current date, creates three projects, writes three
invented notes and a `scratch.md`, and runs `brain reindex`. It then copies
the whole temporary home, and `restore()` puts that copy back before every run.

The child process gets an environment built from an allowlist (locale,
terminal, temporary directory, time zone, shell, user, `PATH`) rather than the parent's environment
minus a few names, so no unrelated credential leaks in. `HOME`, every XDG
directory, and Pigeon's<sup>G25</sup> own home point inside the sandbox, the hosted model's
API key is passed only to the hosted provider, and the brain under test
(`target/release/brain` by default) is first on the `PATH`. It is not a file
system sandbox: brain still writes its log under `/tmp`, and pi's<sup>G23</sup> `bash` tool
can reach any path the user can.

### 9.2 One run is Pigeon in headless mode, judged by the workspace afterwards

**File: `pigeon/evals/run.ts`**

```typescript {7-9}
async function _runOnce(options: RunOnceOptions): Promise<ScenarioResult> {
  ...
  const run = await runProcess({
    command: process.execPath,
    args: [
      join(PIGEON_DIR, "src/main.ts"),
      "-p",
      "--mode",
      "json",
      "--no-session",
      "--no-approve",
      "--skill",
      join(sandbox.root, ".agents/skills"),
      scenario.prompt(today),
    ],
    ...
```

`-p --mode json` is pi's<sup>G23</sup> headless mode<sup>G15</sup>: it answers one prompt and prints every
event as a JSON line, from which `pigeon/evals/metrics/metrics.ts` counts model
calls, tool calls, skill<sup>G33</sup>-file reads, the input tokens of the first model call,
and the final answer. `runProcess` closes stdin, because pi's headless mode
waits on an open one, starts the child in its own process group, and kills the
group on a ten-minute timeout or an interrupt.

Each scenario's<sup>G32</sup> `check` reads the workspace<sup>G41</sup> after the run, not the agent's
word: `add-dated` finds the passport row in `tasks.csv`, requires priority
`p2` and the expected date, and also requires that the answer either states
no date or includes the stored date among the dates it states. The fourteen scenarios cover adding (one
dated, several at once, an MIT<sup>G19</sup> due tomorrow), listing today, completing,
deferring, changing a priority, two recalls from notes, counting projects and
tasks, asking the day, appending to a note, and the hand-edit temptation of
§8.1.

### 9.3 A wrong answer that claims success is counted apart from an honest miss

Every run is put in exactly one class, tested in this order:

```mermaid
%%{init: {'themeVariables': {'fontSize': '20px'}, 'flowchart': {'wrappingWidth': 420}}}%%
flowchart TD
  S["One finished run"]
  C["1. Did the pigeon process exit non-zero, get killed, or time out?"]
  PE["2. Did the model's last reply end with stopReason error?"]
  OK["3. Did the scenario's check pass against the workspace?"]
  K["4. Is it a change scenario whose answer<br/>is non-empty and does not admit failure?"]
  CR(["crashed"])
  PR(["provider error"])
  PA(["pass"])
  FS(["false success"])
  MI(["miss"])
  S --> C
  C -- "yes" --> CR
  C -- "no" --> PE
  PE -- "yes" --> PR
  PE -- "no" --> OK
  OK -- "yes" --> PA
  OK -- "no" --> K
  K -- "yes" --> FS
  K -- "no" --> MI
```

> *Only a run that failed its workspace<sup>G41</sup> check can be a false success<sup>G12</sup>, and only
> when its answer contains none of the failure words the report looks for.
> Crashes and provider errors<sup>G28</sup> never count as passes.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **change scenario<sup>G32</sup>** | A scenario<sup>G32</sup> that should alter the workspace<sup>G41</sup>, such as adding or deferring a task. |
> | **stopReason** | The field pi's<sup>G23</sup> JSON output sets on each model reply to say why it ended; `error` means the model provider failed the request. |
> | **miss** | A run that failed its workspace<sup>G41</sup> check and is not a false success<sup>G12</sup>. |
> | **admit failure** | The answer matches words such as "could not", "unable", "failed", or "sorry", after phrases like "no errors" are removed (`isFalseSuccess` in `pigeon/evals/report/report.ts`). |

A false success<sup>G12</sup>, an answer that claims a change the workspace<sup>G41</sup> does not show,
leaves the person believing their task list holds a change it does not, so its
target is zero. Provider errors<sup>G28</sup> are reported apart from model
misses because the first recorded eval<sup>G9</sup> result hid the `inkling2` parser problem of
§7.4 inside the pass rate.

### 9.4 The eval run fails on any false success or a missed pass-rate, call-count, or prompt-size target; both models recorded a pass

`findMisses` in `pigeon/evals/report/report.ts` fails the gate<sup>G10</sup> on any of:
correct runs below the model's target (100% for `ollama-cloud/inkling-2-small`,
90% for any other model), any false success<sup>G12</sup>, crash, provider error<sup>G28</sup>, or skill<sup>G33</sup>
read, a mean above 2.5 model calls per request, or a first model call of 8,000
input tokens or more. The saved results in `pigeon/evals/results/`:

| Model | Correct | False successes | Provider errors | Mean model calls | Largest first call |
| --- | --- | --- | --- | --- | --- |
| `ollama/inkling-2-mini` | 42/42 | 0 | 0 | 2.45 | 7,186 tokens |
| `ollama-cloud/inkling-2-small` | 42/42 | 0 | 0 | 2.45 | 7,186 tokens |

Both results are dated 2026-12-07. The TypeScript was reorganized into one
folder per module after that, without a re-run; a comparison of every string
literal of 25 or more characters in the prompt, tool, and extension<sup>G24</sup> sources
before and after that reorganization differs only in two renamed variables
inside messages, so the text the model sees did not change. The known
remaining cost is that completing, deferring, or updating a task by name takes
three calls, because the model first lists tasks to find the id.

## 10. Test-suite reliability fixes that shipped on the same branch

This strand is independent of Pigeon<sup>G25</sup>. Making the Rust tests run in parallel
quickly exposed four problems: durable file flushes serialized parallel tests,
three races between brain processes starting at the same moment had been
hidden by that slowness, an rclone<sup>G29</sup> daemon could be confused with a stale one,
and a spawned `brain` could stop on an interactive prompt and hang the suite.
Two small harness fixes ride along: the brain-sync example binary is found
through cargo's JSON output instead of being derived from the test binary's
path, and one server diagnostic test asserts on a fixed theme so it passes
with or without a color terminal.

### 10.1 Durable writes use a plain `fsync` only when cargo runs the process

#### The Problem

On macOS, `File::sync_all` is `F_FULLFSYNC` [1]: the drive empties its whole
write cache before the call returns. That is what makes a save survive a power
cut, and brain keeps it. It is also slow, and every fresh test workspace<sup>G41</sup>
installs the bundled skills<sup>G33</sup> with dozens of such flushes, which the drive serves
one at a time: `docs/testing.md` records `workspace_cli` taking 60 s instead of
9 s.

#### The Solution

**File: `crates/brain-sync/src/durable.rs`**

```rust {3-7}
impl SyncDurably for File {
    fn sync_durably(&self) -> io::Result<()> {
        if plain_fsync() {
            rustix::fs::fsync(self).map_err(io::Error::from)
        } else {
            self.sync_all()
        }
    }
}
```

`plain_fsync()` is true only when `BRAIN_TEST_PLAIN_FSYNC` is exactly `1`, read
once per process. `.cargo/config.toml` sets it for every process cargo runs:
test binaries and the `brain` processes they spawn. `brain` started by `run.sh`,
`install.sh`, or a shell never sees it. The trait lives in `brain-sync` so both
crates share one switch, and every production `sync_all` in both crates now
calls `sync_durably` (the one remaining `sync_all` in `src/` is inside a unit
test). The sync ledger's<sup>G36</sup> SQLite connection sets its `fullfsync` pragma from
the same switch. One full-flush call is not covered:
`flush_drive` in `crates/brain-sync/src/materialize/exchange.rs` calls
`F_FULLFSYNC` directly and still does so under tests.

### 10.2 Three races between brain processes that open a workspace at the same moment are fixed in product code

Each fix is in product code, because two real brain processes (the TUI<sup>G39</sup> and a
`brain` command an agent's session-start script runs, say) can start together just as two tests can.

#### The Problem

- **The state database<sup>G35</sup> migration.** `src/state/database.rs` read the schema
  version, then ran steps 1 to 5 of the session-table migration, some in their
  own transaction and some not. Two processes opening a new `state.db` both
  read version 0 and both ran step 2's `ALTER TABLE … ADD COLUMN`, and the
  second failed. Separately, switching a brand-new file to WAL mode can answer
  `SQLITE_BUSY` without consulting the busy handler, so the connection's busy
  timeout did not help.
- **Copying the skills install record<sup>G34</sup> while another process writes it.** `src/sqlite_snapshot.rs` copies a SQLite
  file and its WAL and compares fingerprints before and after; when another
  writer kept changing it, the read failed with a plain error that automatic
  skill<sup>G33</sup> refresh treated as damage.
- **Creating a missing directory for the skills<sup>G33</sup> install.** `ensure_parent` in
  `src/skills/install_transaction/snapshot.rs` checked that a directory was
  missing and then created it; another writer could create it in between.

#### The Solution

- `migrate_sessions` opens one `BEGIN IMMEDIATE` transaction [2], which takes
  the write lock before reading `user_version`, so the second process waits,
  then reads version 5 and runs nothing. The receiver<sup>G30</sup> and manual-session
  schema steps that follow already ran this way. `enable_wal` retries a busy
  answer every 5 ms within the same busy-timeout budget. A unit test opens one
  new database from eight threads at once, five times.
- A failed capture is now a typed `SnapshotChanged` error (a short read
  counts too), retried within the existing bounded loop, and `is_contention` in
  `src/skills/reconcile/lock.rs` treats it like a held lock, so automatic
  refresh defers instead of failing.
- `create_dir_if_missing` accepts `AlreadyExists` only when the path is now a
  real directory, not a file or a symbolic link.

### 10.3 rclone start tells its own daemon apart from a stale one by process id

#### The Problem

`brain-sync` talks to a long-running `rclone rcd` daemon over a unix socket
whose path is derived from the state directory, so two starts for the same
state directory use the same socket. If an earlier brain process crashed while
the daemon it started was still starting, that daemon can bind the socket
after the next brain process cleared the socket directory and found nothing.
That process's own daemon then
cannot bind and exits, and the old check, "does `rc/noop` answer", passed
against the stale daemon.

#### The Solution

**File: `crates/brain-sync/src/remote/daemon/spawn.rs`**

```rust {6,7}
impl RcloneDaemon {
    pub(super) fn wait_ready(&mut self) -> Result<(), NotReady> {
        let deadline = Instant::now() + READY;
        loop {
            ...
            if let Ok(reply) = self.call("core/pid", &json!({})) {
                if reply["pid"].as_u64() == Some(u64::from(self.child.id())) {
                    return Ok(());
                }
                return Err(NotReady::Displaced(RemoteError::Unavailable(format!(
                    "another rclone answered on {}",
                    self.socket.display()
                ))));
            }
            ...
        }
    }
}
```

```mermaid
stateDiagram-v2
  [*] --> Spawned: clear the socket directory, spawn rclone rcd
  Spawned --> Displaced: our child exited,<br/>or another pid answered
  Displaced --> Spawned: quit the late daemon,<br/>attempt 2 or 3
  Displaced --> Failed: third attempt displaced
  Spawned --> Ready: core/pid answers with our child's pid
  Spawned --> Failed: no answer within 10 s
  Ready --> [*]
  Failed --> [*]
```

> *Only a daemon that reports our own child's process id counts as started. A
> displaced start asks the other daemon to quit and waits for its socket to
> disappear before spawning again, at most three spawns in all.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **rclone<sup>G29</sup> rcd** | rclone's<sup>G29</sup> long-running daemon, which brain-sync talks to over a unix socket. |
> | **core/pid** | The call that asks the daemon answering on the socket for its process id. |
> | **Spawned** | brain-sync has started its own `rclone rcd` child and is waiting for a daemon to answer on the socket. |
> | **Displaced** | The start lost the socket: our own child exited, or a different rclone<sup>G29</sup> daemon answered. |
> | **Ready** | The daemon answering on the socket is our own child, so the start succeeded. |
> | **Failed** | The start gives up and returns an error. |

`quit_late_daemon` in `socket.rs` posts `core/quit` once the other daemon
answers and waits up to 3 s for it to remove its socket, giving up after 10 s.
Any exit of our own child is classed as displaced, so an rclone<sup>G29</sup> that fails for
another reason (a bad configuration) is also spawned three times before its
error is returned.

### 10.4 No spawned `brain` in a test can read the terminal

#### The Problem

A test that ran `brain` without setting its stdin let the child inherit the
terminal when `cargo test` ran interactively. A fresh test workspace<sup>G41</sup> has no
persona<sup>G22</sup>, so that child stopped at the missing-persona prompt and the suite hung
with no output. `Command::output()` defaults stdin to null, but `.spawn()`,
`.status()`, and reusable command builders inherit it.

#### The Solution

- `tests/support/brain_command.rs` gives every test one builder with
  `Stdio::null()`, and the affected tests use it.
- `tests/test_stdin_isolation.rs` parses every Rust file under `tests/` and
  `crates/brain-sync/tests/` with `syn` and fails if a `brain` command
  (including one reached through a `const` alias or a shell wrapper) is
  spawned, run with `.status()`, or returned as a builder without a
  non-inherited stdin. Its second test feeds it snippets that must be rejected
  and snippets that must be accepted, so the check itself is pinned.
- A null stdin does not remove the controlling terminal: `/dev/tty` still
  opens. The one test that expects a `/dev/tty` prompt to fail
  (`tests/workspace_setup_startup.rs`) now starts brain in a new session with
  `setsid`, through a one-line `python3` wrapper.
- Poll loops in the receiver<sup>G30</sup> test fixtures sleep 5 ms between checks instead
  of calling `yield_now`, which competed for the CPU with the process being
  waited on.

## 11. Interface changes

All of brain's changes are terminal output, shown where each is explained:

| Change | Shown in |
| --- | --- |
| `--due` and defer targets accept phrases; refusals list the accepted forms | §4.2 |
| `tasks add --json` and `tasks set --json` gain `due` | §4.3 |
| New `brain project list`, with the unreadable-metadata warning | §5.1 |
| New `brain stats` | §5.2 |
| New `brain search`, with its progress line, truncation footer, and no-terms error | §5.3 |
| Help text for `tasks add --due`, `tasks set --due`, and `tasks defer <WHEN>` names the phrases | `brain tasks add --help` |

Pigeon's<sup>G25</sup> screen changes only in what it says: a different prompt and new tools.
Its tool replies, which pi<sup>G23</sup> shows in the session, are in the table of §7.

## 12. Decisions

- **Every brain command that takes a due date uses one pure resolver, and an
  unreadable phrase is refused with the list of accepted forms.** Rejected:
  each command keeping its own parser, or guessing at a phrase that has more
  than one reading. A phrase such as "next week" or "end of month" has more than one
  reading, and a guess writes a row on the wrong day; a refusal costs one
  corrected retry (`docs/decisions.md`). Reverse if recorded requests show a
  common phrase the list refuses that has one clear reading.
- **`next <weekday>` excludes only today; it does not mean the following
  week.** Rejected: "the one after this week's". It keeps the date selector's<sup>G7</sup>
  existing rule, so `brain tasks friday` and `--due friday` agree. Reverse if
  people consistently mean the following week; the evals<sup>G9</sup> already count a
  week-late landing as a miss.
- **The `+Nd` form, N days after the task's current due date, stays private to `defer`.** Rejected: adding it to the shared
  grammar<sup>G8</sup>. In `defer` it counts from the current due date; shared, it would
  count from today elsewhere, and one spelling would name two days.
- **`tasks add` and `tasks set` report the date they stored in their JSON
  output.** Rejected: the caller working the date out from the phrase itself,
  which can disagree with brain and then tells the person a day the row does
  not hold (§4.3). Reverse if a caller needs the phrase's date before the row
  is written.
- **`brain project list` reads metadata with the lookup's tolerant parser.**
  Rejected: the strict loader `show` and `set` use. A listing that dropped a
  hand-written project would disagree with `projects-lookup.csv`.
- **`brain stats` computes each count with the task views<sup>G37</sup>' own selector and
  filter.**
  Rejected: a separate counting rule. A count that disagreed with the list
  the person opens next would be a false fact in every Pigeon<sup>G25</sup> request. Its
  walks are bounded, and it takes no lock and contacts no remote, because it
  runs before every agent turn.
- **`brain search` requires every word on one line, walks the files each
  time, and does not rank.** Rejected: an index (one more thing to go stale or
  sync) and fuzzy ranking (the TUI<sup>G39</sup> picker's job). Reverse if recall misses
  what a note says across two lines; `docs/decisions.md` names a whole-file fallback as
  the fix.
- **Pigeon's<sup>G25</sup> logic lives in brain commands, and each tool except `append_note` runs one.**
  Rejected: a general shell plus long skills<sup>G33</sup>, and logic inside Pigeon. Measured
  on recorded use, the shell-and-skills approach spent most of its reading on
  instructions and syntax and failed most requests on a small model; keeping
  logic in brain also gives it to Claude, Codex, and a person at a terminal
  (`docs/decisions.md`).
- **Pigeon<sup>G25</sup> replaces the opening of pi's<sup>G23</sup> system prompt rather than appending a `SYSTEM.md` after it.** Rejected:
  appending, which left pi's coding-assistant preamble<sup>G26</sup>, coding rules, and
  documentation pointer in front of the model.
- **The clock and the workspace<sup>G41</sup> counts, which change on every request, go in a
  hidden message after the person's message.**
  Rejected: a clock and counts in the system prompt, which would invalidate a
  local model's cache on every request.
- **Tool names start with a verb.** Rejected: `tasks_add`-style names, which
  made Ollama's<sup>G20</sup> `inkling2` parser reject 6 of 10 replayed calls. The cause is
  inferred from replays, so a new name is checked with the replay before it
  ships.
- **Pigeon's<sup>G25</sup> tools read brain's stderr when stdout is empty.** Rejected: moving
  `defer` and `complete` reports to stdout, which would break brain's rule that
  stdout carries only intentional machine output.
- **Pigeon<sup>G25</sup> refuses model edits to brain's generated files with a hook<sup>G16</sup> on pi's<sup>G23</sup>
  `edit` and `write` tools.** Rejected:
  a prompt rule alone, which a model can ignore. It is a backstop, not a
  sandbox (§8.1).
- **An eval<sup>G9</sup> run passes only when the workspace<sup>G41</sup> afterwards holds the requested
  change, and false successes<sup>G12</sup> and provider errors<sup>G28</sup> are counted apart from
  misses.** Rejected: judging the model's answer text alone, which passes a
  run that claims a change it never made, or folding provider errors into the
  pass rate, which hid the `inkling2` parser problem (§9.2, §9.3). Reverse
  if a scenario's<sup>G32</sup> result can only be seen in the answer, not the workspace.
- **Durable flushes become plain `fsync` only through an environment variable
  that cargo sets.** Rejected: batching the skill<sup>G33</sup> installer's flushes into one
  per commit, which would keep the guarantee and speed up real use too but was
  deferred until a first run or skill refresh is slow enough for people to
  notice (`docs/decisions.md`).
- **When brain-sync starts an rclone<sup>G29</sup> daemon, it accepts only a daemon whose reported process id (`core/pid`) is its own child's.** Rejected:
  `rc/noop`, which any daemon on the socket answers.
- **A test that parses every Rust test file fails `cargo test` when a spawned
  `brain` could inherit the terminal's stdin.** Rejected: a
  written convention, which the hang showed was not followed.

## 13. Deliberately not handled

- Pigeon<sup>G25</sup> is not a brain-panel frontend<sup>G1</sup>: no `--pigeon` flag exists, and brain has
  no code to launch Pigeon in the brain panel<sup>G4</sup> or to learn when its turn
  finishes, and brain's frontend registry and docs do not
  mention it (milestone 3 in `docs/superpowers/plans/2026-12-06-pigeon-roadmap.md`).
- Pigeon<sup>G25</sup> has no status line or custom tool rendering (milestone 2), and no
  tools for triage, agenda, contacts, or sync (milestone 4).
- `@avandar/aiviary-core` is linked from a local checkout, not a published
  version, so a fresh clone cannot run Pigeon<sup>G25</sup>.
- Old `tasks.csv` rows whose `due_date` holds a word written by the old `add`
  are not converted.
- `brain tasks complete` does not accept a task name, so completing by name
  costs Pigeon<sup>G25</sup> a listing call first.
- The guard<sup>G13</sup> does not cover `bash`, and the eval<sup>G9</sup> sandbox is not a file system
  sandbox.
- `flush_drive` in brain-sync's materialize step still issues `F_FULLFSYNC`
  under tests (§10.1).

## 14. Open questions

1. `brain tasks defer` accepts a target earlier than the current due date and
   still increments `defer_count` (§4.2). Now that phrases like `today` reach
   `defer`, should an earlier target be refused or routed to `set`?
2. Should `flush_drive` in `crates/brain-sync/src/materialize/exchange.rs`
   honour `BRAIN_TEST_PLAIN_FSYNC`, or does the sync engine's test coverage need
   the real flush?
3. rclone<sup>G29</sup> start classes every exit of its own child as displaced, so a
   misconfigured rclone is spawned three times before failing (§10.3). Is that
   acceptable, or should only an exit while another daemon holds the socket
   count?
4. `tests/workspace_setup_startup.rs` now needs `python3` on the `PATH` to call
   `setsid`. Is that an acceptable test dependency for anyone who clones the
   repository?
5. Should the eval gate<sup>G10</sup> be re-run on the reorganized TypeScript before merge,
   given that the model-facing text is unchanged (§9.4)?
6. The `READY` constant's comment in `crates/brain-sync/src/remote/daemon/mod.rs`
   still says it waits for `rc/noop`; the check is now `core/pid`. Fix in this
   branch?

## 15. Sources

[1] Apple, "fsync(2)", macOS man page, section on `F_FULLFSYNC`.
    https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html

[2] SQLite, "BEGIN TRANSACTION", deferred, immediate, and exclusive
    transactions. https://www.sqlite.org/lang_transaction.html

<div style="page-break-before: always"></div>

## Appendix A. Manual testing

<small>

Steps 1 to 4 take a fresh checkout to a throwaway workspace<sup>G41</sup> that never
touches your own. Steps 1 to 11 need only Rust; steps 12 to 14 also need
Node.js 22.19 or newer and pnpm, and steps 13 and 14 a local aiviary<sup>G2</sup> checkout
and a model.

1. From the repository root, build brain from this branch and note where the
   binary is.

   ```sh
   cargo build --release && B="$PWD/target/release/brain" REPO="$PWD"
   ```

2. In the same shell, point every home and config directory at a temporary
   folder, and clear any `BRAIN_*` variables, so nothing reads your real
   workspaces<sup>G41</sup>.

   ```sh
   export HOME="$(mktemp -d)" XDG_CONFIG_HOME="$HOME/.config" NO_COLOR=1
   unset $(env | grep -o '^BRAIN_[A-Z_]*')
   ```

3. Create and repair a workspace<sup>G41</sup>, set a persona<sup>G22</sup> so brain stops printing its
   reminder, and enter it.

   ```sh
   "$B" workspace create --name scratch --root "$HOME/scratch" </dev/null
   "$B" -w scratch workspace repair --manifest --local-user-id test-user </dev/null
   "$B" persona set role=tester -w scratch </dev/null
   cd "$HOME/scratch"
   ```

4. Seed data the way `pigeon/evals/sandbox/sandbox.ts` does: a few tasks and
   projects, and two notes.

   ```sh
   "$B" tasks add --name "Call the dentist" --type personal --priority p1 --due today </dev/null
   "$B" tasks add --name "Review insurance policy" --type finance --priority p2 </dev/null
   "$B" project new work__launch-newsletter --title "Launch the newsletter" --priority p1 --status in-progress </dev/null
   "$B" project new work__migrate-billing --title "Migrate billing" --priority p2 --status done </dev/null
   mkdir -p areas/home areas/finance
   printf '| 2026-09-14 | Oil change | 50,310 |\n' > areas/home/car-maintenance.md
   printf -- '- Cloud storage: renews on the 4th\n- Music: renews on the 19th\n- Domain: renews 2027-03-11\n' > areas/finance/subscriptions.md
   ```

5. Add a task with a phrase due date. `--type` is required for a task. The
   reply's `due` is the coming Friday (today, if today is a Friday, is skipped).

   ```sh
   "$B" tasks add --json --name "Renew passport" --type personal --priority p2 --due "next friday" </dev/null
   ```

   - **Before this change:** `--due friday` stored the word `friday`, and no view showed the task as dated.
   - **Now:** the row holds an ISO date, and the JSON reports it.

6. Using the id step 5 printed, move the task with `set`, then `defer`. `set`
   reports the new `due`; `defer` prints `due_date: <old> → <new>` and
   `defer_count: 0 → 1`.

   ```sh
   "$B" tasks set <id> --due "in 2 weeks" --json </dev/null
   "$B" tasks defer <id> "next tue" </dev/null
   ```

7. Confirm an ambiguous phrase is refused with the list of accepted forms, and
   the exit code is 1.

   ```sh
   "$B" tasks set <id> --due "next week" </dev/null; echo "exit $?"
   ```

8. List projects as a table, then as JSON filtered to one status. The heading
   reads `Projects: 2 total, 1 open  (done 1, in-progress 1)`.

   ```sh
   "$B" project list </dev/null
   "$B" project list --status in-progress --json </dev/null
   ```

9. Print the snapshot, then check that its task counts match the views:
   `due today` plus `overdue` equals the rows `tasks today` lists.

   ```sh
   "$B" stats </dev/null
   "$B" stats --json </dev/null
   "$B" tasks today --no-tui </dev/null
   ```

10. Search, then limit to one bucket<sup>G6</sup> and two hits. The footer reads
    `showing 2 of 3`, and the JSON's `total` is 3 with `truncated` true.

    ```sh
    "$B" search oil </dev/null
    "$B" search renews --in areas --limit 2 </dev/null
    "$B" search renews --in areas --limit 2 --json </dev/null
    ```

11. Open a second shell with your normal `HOME` (cargo and pnpm need it), and
    go to the repository root. Run the Rust tests this branch added or
    changed, one at a time. Each passes. The first fails if any test spawns
    `brain` without a non-inherited stdin; the `workspace_setup_startup` file
    needs `python3` on the `PATH`.

    ```sh
    cargo test --release --test test_stdin_isolation
    ```

    ```sh
    cargo test --release --test due_phrase_cli
    ```

    ```sh
    cargo test --release --test project_list_cli
    ```

    ```sh
    cargo test --release --test stats_cli
    ```

    ```sh
    cargo test --release --test search_cli
    ```

    ```sh
    cargo test --release --test workspace_setup_startup
    ```

    ```sh
    cargo test --release -p brain-sync daemon
    ```

    ```sh
    cargo test --release concurrent_first_opens_of_one_state_database_all_succeed
    ```

12. In the second shell, run Pigeon's<sup>G25</sup> unit tests. A pass reports 32 test files
    and 265 tests. (`pnpm check` also type-checks, which needs the aiviary<sup>G2</sup> link
    of step 13.)

    ```sh
    cd pigeon && pnpm test
    ```

13. In the second shell, link aiviary<sup>G2</sup>. Then, back in the first shell (the
    scratch workspace<sup>G41</sup>), start Pigeon<sup>G25</sup> with this branch's brain first on the
    `PATH`, connect a model with `/login`, and ask the line below. Pigeon
    calls `list_tasks` once and names the dentist task.

    ```sh
    AIVIARY_DIR=<path to aiviary> pnpm install
    ```

    ```sh
    PATH="$(dirname "$B"):$PATH" node "$REPO/pigeon/src/main.ts"
    ```

    > what's on my plate today?

14. In the second shell, run the eval gate<sup>G10</sup> on the local model (needs Ollama<sup>G20</sup>
    serving `inkling-2-mini`). It seeds its own workspace<sup>G41</sup>. A pass prints
    `Targets met.` after 42 runs.

    ```sh
    pnpm eval --no-save
    ```

</small>

<div style="page-break-before: always"></div>

## Appendix B. Glossary

<small>

| Term | Meaning |
| --- | --- |
| **G1** Agent frontend (frontend) | One of the agent CLIs the brain panel<sup>G4</sup> can run: Claude, Codex, OpenCode, or pi<sup>G23</sup>. Pigeon<sup>G25</sup> is not one yet. |
| **G2** Aiviary | A separate library, `@avandar/aiviary-core`, shared by agents built on pi<sup>G23</sup>. It starts pi under an agent's own name and loads its extensions. Pigeon<sup>G25</sup> links it from a local checkout. |
| **G3** Bootstrap policy | How much setup brain does to the selected workspace<sup>G41</sup> before a command runs. `ReadyWorkspace` checks the workspace, and repairs it if needed, first. |
| **G4** Brain panel | The agent chat pane inside brain's full-screen interface, which runs one agent frontend<sup>G1</sup>. |
| **G5** Brain search view | The screen in brain's full-screen interface that fuzzy-matches file and folder names in a workspace<sup>G41</sup>. It is unrelated to the `brain search` command. |
| **G6** Bucket | One place in a workspace<sup>G41</sup> that search reads and groups results under: the `projects/`, `areas/`, `resources/`, `capture/`, or `archive/` folder, or the root `scratch.md` file. The code spells it `Bucket`. |
| **G7** Date selector | The positional argument of `brain tasks <selector>`, such as `today`, `friday`, or a view name, which picks which tasks to list. |
| **G8** Due-date grammar (grammar) | The one set of due-date phrases every task command accepts: an ISO date, `today`, `tomorrow`, a weekday, `next <weekday>`, `in N days`, and `in N weeks`. |
| **G9** Eval (evals) | One scripted request sent to Pigeon<sup>G25</sup> in a throwaway workspace<sup>G41</sup>, with a check of the workspace afterwards. `pnpm eval` repeats each one to measure pass rates. |
| **G10** Eval gate (gate) | The pass or fail verdict `pnpm eval` gives over all eval<sup>G9</sup> runs, against fixed targets for pass rate, false successes<sup>G12</sup>, crashes, provider errors<sup>G28</sup>, skill<sup>G33</sup> reads, model calls, and prompt size. |
| **G11** Facts | What Pigeon<sup>G25</sup> tells the model about the workspace<sup>G41</sup> before a request, all read from `brain stats`. Rarely changing facts go in the system prompt, and the clock and counts go in a hidden message. |
| **G12** False success | An eval<sup>G9</sup> run where the workspace<sup>G41</sup> check failed but the model's answer claims the change was made. |
| **G13** Guard | Pigeon's<sup>G25</sup> hook<sup>G16</sup> that refuses the model's `edit` or `write` calls when the target is a file brain generates, and names the tool or command to use instead. |
| **G14** Habit | A recurring task kept in the workspace's<sup>G41</sup> `tasks/habits.csv`, shown in the habits task view<sup>G37</sup>. |
| **G15** Headless mode | Running pi<sup>G23</sup> with `-p --mode json`: it answers one prompt with no screen and prints every event as a line of JSON. |
| **G16** Hook | A function a pi extension<sup>G24</sup> registers for an event in pi<sup>G23</sup>, such as "before the model is called" or "before a tool runs". |
| **G17** Inbox (in-basket) | Items waiting to be filed: entries in the workspace's<sup>G41</sup> `capture/` folder plus lines in its `scratch.md`. `brain stats` calls it inbox, and Pigeon's<sup>G25</sup> facts<sup>G11</sup> call it in-basket. |
| **G18** Lookup file | A CSV brain rebuilds from the workspace's<sup>G41</sup> own files, such as `projects/projects-lookup.csv`, built by `brain reindex` from each project's metadata. Its name ends in `-lookup.csv`. |
| **G19** MIT | Most important task: a flag on a task that puts it in the `mit` task view<sup>G37</sup>. It is stored among the task's categories, but it is not a category. |
| **G20** Ollama | A program that serves language models locally, or from its hosted service, which the evals<sup>G9</sup> use as the model provider. |
| **G21** PARA | The four top-level folders a workspace<sup>G41</sup> organizes notes into: projects, areas, resources, and archive. |
| **G22** Persona | What brain knows about the person using a workspace<sup>G41</sup>, set with `brain persona`. Until one exists, brain prints a reminder before each command. |
| **G23** pi (pi coding agent) | A third-party terminal coding agent with an extension<sup>G24</sup> API. Pigeon<sup>G25</sup> is pi with its own name, prompt, and extensions. |
| **G24** Pi extension (extension) | A file in `pigeon/extensions/` that pi<sup>G23</sup> loads at startup to register hooks<sup>G16</sup> and tools. |
| **G25** Pigeon | brain's own assistant for notes and tasks, a separate TypeScript program under `pigeon/` that does its work by running `brain` commands. |
| **G26** Preamble | The opening of the system prompt pi<sup>G23</sup> sends the model. By default it says pi is a coding assistant, and Pigeon<sup>G25</sup> replaces it. |
| **G27** Prompt cache | A model provider's reuse of work on the unchanged start of a request. Changing anything near the top of the prompt makes it redo all of it. |
| **G28** Provider error | An eval<sup>G9</sup> run where the model provider, not the model's answer, failed the request. It is reported apart from misses. |
| **G29** rclone | A third-party file-copying program. brain's sync engine keeps one running as a daemon (`rclone rcd`) and talks to it over a local socket. |
| **G30** Receiver | brain's optional service that accepts email and text messages for a workspace<sup>G41</sup> and runs each one as an agent session. |
| **G31** Runner | The function a Pigeon<sup>G25</sup> tool calls to run one `brain` command, fixed to the workspace<sup>G41</sup> root. It always returns stdout, stderr, and the exit code. |
| **G32** Scenario | One scripted request in Pigeon's<sup>G25</sup> evals<sup>G9</sup>, with the check that decides whether a run passed. A change scenario is one that should alter the workspace<sup>G41</sup>. |
| **G33** Skill | A Markdown instruction file brain installs into a workspace<sup>G41</sup> for agents to read before multi-step work, such as triage. |
| **G34** Skills install record (receipt) | The row in `state.db` where brain records which bundled skills<sup>G33</sup> it installed into a workspace<sup>G41</sup>. The code calls it a receipt. |
| **G35** State database (state.db) | A per-workspace<sup>G41</sup> SQLite file on each machine that holds brain-panel sessions and the skills install record<sup>G34</sup>. |
| **G36** Sync ledger (ledger) | The per-workspace<sup>G41</sup>, per-machine SQLite database where brain's sync engine records what it last synced. It is never synced itself. |
| **G37** Task view | One of the task lists brain shows, such as today, past due, MIT<sup>G19</sup>, backlog, or all. Each pairs a date selector<sup>G7</sup> with a filter. |
| **G38** Task-store lock | The lock a brain command takes before changing a workspace's<sup>G41</sup> task files, so two processes cannot write them at once. |
| **G39** TUI | brain's full-screen terminal interface, opened by bare `brain`. |
| **G40** TypeBox | A TypeScript library for declaring argument schemas. pi<sup>G23</sup> checks each tool call's arguments against the tool's schema. |
| **G41** Workspace | One brain root folder with its notes, tasks, and config. Commands act on the selected one. |

</small>
