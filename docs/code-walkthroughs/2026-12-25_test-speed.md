# Faster test and acceptance runs: what changed and what the faster runs still prove

<small>Prepared December 25, 2026</small>

<small>

> <table border="0">
> <tr><th colspan="2">Files</th><th colspan="2">Lines</th></tr>
> <tr><td>Changed (total)</td><td>69</td><td>Insertions (+)</td><td>1,569</td></tr>
> <tr><td>Added</td><td>12</td><td>Deletions (-)</td><td>193</td></tr>
> <tr><td>Deleted</td><td>0</td><td>Net change</td><td>+1,376</td></tr>
> </table>

</small>

## 1. Purpose

Before a milestone of work on Brain is closed, a developer runs the offline test suite, the lint check and two **live acceptance matrices<sup>G9</sup>**, called M1<sup>G8</sup> and M2. A matrix is a fixed list of cases<sup>G4</sup>, grouped into named rows, and most cases drive the real Brain terminal interface and a real agent program against local stand-ins for the model and message providers. M1 mainly checks that agents start and answer without trust prompts; M2 checks the chat panel<sup>G2</sup> and its sessions. Running both matrices took over an hour, and one case failing by chance on a busy machine meant running a whole matrix again, which tended to fail on a different case. A change to documentation alone repeated everything. The offline suite<sup> G12</sup> spent minutes rebuilding after each edit, queueing for the disk and sleeping through fixed delays.

This change:

- Builds tests without link-time optimization, and stops parallel tests waiting in line for the disk to empty its write cache (§4).
- Removes long fixed waits from offline tests<sup> G12</sup>, and makes stopping Brain's background sync 1.5 s faster, for users too (§5).
- Reruns a flaky<sup>G7</sup> live case<sup>G4</sup> alone and records it, and says when the live matrices<sup> G9</sup> can be skipped (§6).
- Runs most live cases<sup>G4</sup> that test retrying a stalled message on a second build of Brain that waits seconds, not minutes (§7).
- In the four matrix rows<sup> G11</sup> that vary three settings, runs every pair of setting values instead of every combination (§8).

## 2. Background technical context

```text
crates/brain-sync/              (changed)
src/skills/reconcile/           (changed)
src/state/receiver/             (changed)
scripts/
├── check_m1_trust.py           (changed)
└── check_m2_sessions.py        (changed)
tests/
├── fixtures/m1/                (changed)
│   ├── evidence.py             (changed)
│   ├── m2_cases.py             (changed)
│   ├── matrix.py               (changed)
│   └── m2_matrix.py            (changed)
└── sync_engine/                (changed)
```

<small>

| Unit | What it is |
| --- | --- |
| `brain-sync` | The sync engine, a separate Rust library that keeps a workspace's<sup>G25</sup> files the same across machines by running the `rclone` program. Brain also uses this library's functions that force a file's data onto the disk. |
| `src/skills/reconcile/` | The code that brings Brain's installed skills<sup>G21</sup> up to date with the running version. An update that Brain starts on its own waits, up to a limit, for another one to finish. |
| `src/state/receiver/` | The saved jobs of the receiver<sup>G15</sup>, the part of Brain that answers incoming text messages and emails. Each job's deadlines and retries are set here. |
| `check_m1_trust.py` | The command that runs the M1<sup>G8</sup> live matrix<sup> G9</sup>, whose row names start with `A`, and checks its results. |
| `check_m2_sessions.py` | The command that runs the M2<sup>G8</sup> live matrix<sup> G9</sup>, whose row names start with `P`. It also validates a saved report from either matrix. |
| `m1` | Test code that both matrices<sup>G9</sup> share despite its name, including the case<sup>G4</sup> lists, the stand-in providers and the report checks. The two commands above call into it. |
| `evidence.py` | Lists M1's<sup>G8</sup> cases<sup>G4</sup>, checks its report rows<sup> G18</sup> and writes the report file. |
| `m2_cases.py` | Lists M2<sup>G8</sup>'s cases<sup>G4</sup>. |
| `matrix.py` | Runs M1's<sup>G8</sup> cases<sup>G4</sup> against a built Brain binary. |
| `m2_matrix.py` | Runs M2<sup>G8</sup>'s cases<sup>G4</sup> against a built Brain binary. |
| `sync_engine` | Offline tests<sup> G12</sup> that run the real Brain and `rclone`, with a local directory standing in for the cloud storage. |

</small>

## 3. Shape of the solution

Nothing here adds test workers. Each part removes build work, a wait, a repeated run or some of the cases<sup>G4</sup>, and the parts act at two places: the offline suite<sup> G12</sup> that cargo runs (§4 and §5), and the two Python runners<sup>G20</sup> that drive the live matrices<sup> G9</sup> (§6 to §8). The two places are independent. The changes to how a shipped Brain behaves are in §5.

A **receiver<sup>G15</sup>** is the part of Brain that takes an incoming text message or email, hands it to an agent and sends the answer back. A **recovery lease<sup> G16</sup>** is a deadline it sets on that agent: when it passes without the expected sign of life, Brain retries or resumes the work. The live cases<sup>G4</sup> that test recovery spend most of their time waiting for these deadlines, which is what §7 shortens. A **case key<sup> G5</sup>** is the name of one case: its row and that case's settings, such as `A03:pi:email:forced-failure`.

```mermaid
%%{init: {'flowchart': {'wrappingWidth': 420}}}%%
flowchart TD
  dev["Developer closing<br/>a milestone"]
  offline["Offline suite: cargo test<br/>with the fast-test profile"]
  scope["scripts/gate_scope.py: can this diff<br/>change what the live matrices observe?"]
  runners["M1 and M2 runners list case keys<br/>(every pair of values for three-variable rows)"]
  sched["Shared scheduler runs the cases,<br/>then reruns each failure alone"]
  pick{"Is there a test-lease build,<br/>and does this case wait<br/>for a recovery lease?<br/>(two such cases<br/>always answer no)"}
  leased["Test-lease build:<br/>waits cut to seconds"]
  shipped["Release build:<br/>the shipped waits"]
  report["Report file: one row per case,<br/>naming the binary it ran"]
  dev -- "first" --> offline
  dev -- "then asks" --> scope
  scope -- "needed" --> runners
  runners --> sched
  sched --> pick
  pick -- "yes" --> leased
  pick -- "no" --> shipped
  leased --> report
  shipped --> report
```

> *Only the live side has a choice of binary. Every case<sup>G4</sup> that does not wait for a lease<sup>G16</sup> still runs on the release build<sup> G17</sup>, and so do two that do wait (§7.2).*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **M1<sup>G8</sup>, M2** | The two live acceptance matrices<sup>G9</sup>. |
> | **needed** | The script's answer that the change can affect what the live matrices<sup> G9</sup> observe. |

## 4. Test builds skip link-time work, and test processes skip the disk cache flush

This section is about the offline suite<sup> G12</sup>. It covers two costs of `cargo test`: building the test programs, and waiting for the disk.

### 4.1 A `fast-test` cargo profile for tests

**File: `Cargo.toml`**

```toml
[profile.fast-test]
inherits = "release"
lto = "off"
codegen-units = 16
incremental = true
strip = false
```

The shipped `release` profile optimizes the whole program at link time, and cargo repeats that step for every test binary. The new profile turns off link-time optimization, splits each crate into 16 compilation units and compiles incrementally. `run.sh` and `install.sh` still build `release`.

One test support file builds a helper program with a nested `cargo build`. It used to ask for `release` or nothing, which under the new profile would have paid for a second, optimized build. It now reads the profile from the directory the running test binary sits in, such as `target/fast-test/deps` (`profile_of` in `crates/brain-sync/tests/support/example.rs`).

### 4.2 Tests no longer wait for the disk to empty its write cache

On macOS a durable write<sup> G6</sup> (`F_FULLFSYNC`) waits for the drive to empty its whole write cache, and the drive does this for one caller at a time. Parallel tests therefore queued behind each other. Brain already had a switch for this, the variable `BRAIN_TEST_PLAIN_FSYNC`, which `.cargo/config.toml` sets for processes cargo runs and which downgrades the write to a plain `fsync`. Three things escaped it: some production writes called the standard library's `sync_all` directly, the sync engine called `fcntl_fullfsync` directly when it installed downloaded files, and test fixtures that clear a child process's environment dropped the variable.

**File: `crates/brain-sync/src/durable.rs`**

```rust {2-4}
pub(crate) fn flush_drive(fd: &impl AsFd) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    if !plain_fsync() {
        return rustix::fs::fcntl_fullfsync(fd).map_err(io::Error::from);
    }
    rustix::fs::fsync(fd).map_err(io::Error::from)
}
```

The sync engine now flushes the drive through `flush_drive`, shown above. The writes that called `sync_all` now call `sync_durably` in the same module, which checks the same variable. The test fixtures that start Brain set the variable again after clearing the environment. An upgrade or downgrade also runs the other Brain binary with a cleared environment to refresh the installed skills<sup>G21</sup>; that code now passes the variable on when it is set. Without the variable, which only cargo and these fixtures set, the flush is the same one as before. A new test, `tests/module_structure/durable_writes.rs`, fails if any source file under `src/` or `crates/brain-sync/src/` other than this module mentions `sync_all`, `sync_data` or `fcntl_fullfsync`, so the next offline run catches a new direct call. Nothing checks that a new fixture sets the variable.

## 5. Offline tests no longer sit through fixed delays, and rclone is stopped by signal

This section continues the offline suite<sup> G12</sup> with time spent asleep. Its first part also changes shipped Brain.

### 5.1 Brain stops its own rclone process with `SIGTERM`

Brain syncs a workspace<sup>G25</sup> through a background process, the **sync runner<sup> G22</sup>**. It starts `rclone` as a child process that stays running to take requests (the rclone daemon<sup> G14</sup>), and stops it on the way out. The stop used rclone's<sup>G13</sup> `core/quit` request, and rclone sleeps 1.5 s after answering it. Every sync runner stop paid that, in tests and for users.

**File: `crates/brain-sync/src/remote/daemon/lifecycle.rs`**

```rust {2-4}
fn terminate(child: &mut Child) -> io::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    kill_process(Pid::from_child(child), Signal::TERM).map_err(io::Error::from)
}
```

The guard matters because a child that has already exited and been collected no longer owns its process id, and the signal could reach an unrelated process. After the signal, the rest of the stop is unchanged: wait up to 3 s, then kill. The signal applies only to the child this sync runner<sup> G22</sup> started. An rclone<sup>G13</sup> left behind by a crashed sync runner is not a child, so it is still asked to quit through `core/quit`.

The repository's sync engine notes state that rclone<sup>G13</sup> runs the same cleanup on `SIGTERM` as on `core/quit`, including removing partial files. That is a claim about rclone which no test in this change checks. What is tested is that discarding the daemon<sup>G14</sup>'s handle stops it in under a second, and that a child which exited during startup is not signalled.

### 5.2 Sync tests that keep a transfer in progress use a faster speed limit, some with a larger file

Several tests need an upload to stay in flight while they do something else, so they throttle rclone<sup>G13</sup>. The shared helper that holds an upload now sends 32 MiB at 256 KiB/s, instead of 4 MiB at 4 KiB/s. The other tests that hold one large file keep it at 4 MiB and raise the limit to 32 KiB/s. Either way the transfer would take about two minutes, where it used to take about 17. The repository's testing notes give the reason: rclone's limiter hands out about 1 MiB at a time, so at 4 KiB/s every small transfer behind the held one waited minutes for its turn. The test that kills a sync runner<sup> G22</sup> during a download uses 200 notes; each grows eightfold so that download still lasts about 47 s. Test teardown also stops all sync runners at once instead of one after another.

### 5.3 Tests shorten two 30 s waits: for a task-removal program and for another skill installation

When a user removes a task, Brain can run a configured program, a tracker adapter<sup> G24</sup>, to update the linked item in an outside issue tracker. Tests that make this program time out now set its timeout to 4 s with the existing setting. When Brain updates its installed skills<sup>G21</sup> on its own (at startup, before some agent launches, or after synced files arrive), it waits up to 30 s for another such update to finish. The command `brain skills sync` does not wait: it is refused at once. The 30 s wait had no setting, so shipped code now reads one variable.

**File: `src/skills/reconcile/lock.rs`**

```rust
fn wait_budget(requested: Option<&OsStr>) -> Duration {
    requested
        .and_then(OsStr::to_str)
        .and_then(|value| value.parse().ok())
        .map_or(WAIT, |ms| Duration::from_millis(ms).min(WAIT))
}
```

`BRAIN_TEST_SKILL_WAIT_MS` is read by every Brain, including an installed one. The `min` means it cannot lengthen the 30 s wait. It can shorten it to nothing: the waiting loop checks the deadline before its first attempt to take the lock, so with a value of `0` the wait times out even when nothing else holds the lock. A skill<sup>G21</sup> update at startup is then put off to a later run, and an agent launch that uses this wait fails. The variable also shortens one other wait: in a workspace<sup>G25</sup> still on the old sync engine, a skill update that Brain starts on its own can first wait, up to the same 30 s, for a running sync of that workspace to finish.

## 6. A flaky live case is rerun alone, and a script says when the matrices are needed

This section starts the live side. It answers how many times a matrix<sup>G9</sup> has to run.

### 6.1 The M1 and M2 matrix commands share one scheduler that runs and reruns cases

Both matrix<sup>G9</sup> runners<sup>G20</sup> now pass `run_cases`, in `tests/fixtures/m1/schedule.py`, groups of case keys<sup> G5</sup> called batches. Each batch says how many of its cases<sup>G4</sup> may run at once, and one batch finishes before the next starts. `run_cases` prints a line as each case finishes, turns a crash inside one case into one failed report row<sup> G18</sup>, and on Ctrl+C drops the cases that have not started. The report file is written after all cases, so an interrupted run leaves none.

```mermaid
stateDiagram-v2
  state "Queued" as queued
  state "Running in its batch" as running
  state "Passed" as passed
  state "Failed in its batch" as first
  state "Rerunning alone" as rerun
  state "Passed, marked flaked with<br/>the first failure's reason" as flaked
  state "Failed" as failed
  [*] --> queued
  queued --> running: a worker is free
  running --> passed: passes
  running --> first: fails or crashes
  first --> rerun: the run has<br/>5 failures or fewer
  first --> failed: the run has more<br/>than 5 failures
  rerun --> flaked: 3 passes in a row
  rerun --> failed: any one rerun fails
  passed --> [*]
  flaked --> [*]
  failed --> [*]
```

> *A flaked<sup>G7</sup> case<sup>G4</sup> counts as passed, but its report row<sup> G18</sup> never looks like a first-time pass.*

**File: `tests/fixtures/m1/schedule.py`**

```python {6-11}
def _rerun(
    ...
) -> Record:
    ...
    record = failure
    for attempt in range(1, RERUNS + 1):
        _, record, seconds = _run_guarded(run_one, key)
        ...
        if not _passed(record):
            return record
    return {**record, "flaked": {"first_reason": first_reason, "consecutive_passes": RERUNS}}
```

`RERUNS` is 3 and the limit on failed cases<sup>G4</sup> is 5. With 5 failures, each of the 5 is rerun; with 6, none is, on the reasoning that that many failures at once are not chance. The code that checks a finished report (the report validator<sup> G19</sup>) rejects a `flaked` entry that lacks a reason or claims fewer than 3 passes, and both a run and a later validation print each flaked<sup>G7</sup> case. Home directory paths in the first reason are replaced with `~`, because the validators reject a report row<sup> G18</sup> that leaks one.

Both runners<sup>G20</sup> also accept named cases<sup>G4</sup>. M1<sup>G8</sup> gains `--cases` and refuses a value that names no case. M2 already had `--cases`: there an empty string is refused, but a value made only of commas or spaces is treated as no selection and runs all 88 cases. `main` behaves the same way with its 115 cases. This is a known gap, recorded in the repository's plan and left for later as BR-49.

One M1<sup>G8</sup> detail: the directory of supported agent versions (`--supported-dir`) is stored per thread, so the runner<sup>G20</sup> now sets it inside each case<sup>G4</sup>, which may run on a scheduler thread.

### 6.2 `gate_scope.py` says whether the live matrices must run again

`scripts/gate_scope.py <base>` takes the last commit whose matrices<sup>G9</sup> passed and compares it with `HEAD`.

**File: `scripts/gate_scope.py`**

```python {4-8}
def paths_needing_matrices(repo: pathlib.Path, base: str, head: str) -> list[str]:
    """The changed paths that can change what the live matrices observe."""
    changed = _git(repo, "diff", "--name-only", "--no-renames", "-z", base, head)
    return sorted(
        path
        for path in changed.split("\0")
        if path and not _is_docs(path) and not _is_version_bump(repo, base, head, path)
    )
```

Two kinds of change do not by themselves require a new matrix<sup>G9</sup> run. Documentation means anything under `docs/`, or a Markdown file at the repository root. A version bump means `Cargo.toml` or `Cargo.lock` at the root whose only difference is the version line of the `brain` package. Markdown under `skills/` and `templates/` is not exempt, because it is compiled into the binary. `--no-renames` lists a source file moved into `docs/` under its old path too, so the move counts.

The script compares two commits, so uncommitted edits are not considered. It exits 0 for both answers: a person or agent has to read the printed verdict, and nothing enforces it.

## 7. Most live recovery cases run on a build with shorter waits

This section removes another cost of the live matrices<sup> G9</sup>: cases<sup>G4</sup> asleep until a lease<sup>G16</sup> expires.

### 7.1 A compile-time feature shortens the receiver's recovery waits

**File: `src/test_leases.rs`**

```rust
const ENABLED: bool = cfg!(feature = "test-leases");
...
pub const fn lease_ms(shipped: u64, test: u64) -> u64 {
    if ENABLED { test } else { shipped }
}
```

The `test-leases` cargo feature is off by default. A Brain built without it holds no variable, setting or flag that shortens a recovery wait.

| Wait | Shipped | Test-lease build |
| --- | --- | --- |
| For the agent to accept an incoming message's job | 90 s | 15 s |
| For an accepted job to make progress | 300 s | 30 s |
| Before the retry, once a launch or acceptance deadline has passed | 5 s | 1 s |
| For the agent process to launch | 120 s | unchanged |
| Total work limit for one job | 30 min | unchanged |
| Retries of a failed answer delivery | 60 s, 5 min, 30 min | unchanged |

Such a build also writes `brain-build: test-leases` to its run log, which puts that text inside the binary. The runners<sup>G20</sup> use the text to tell the two files apart.

### 7.2 The runners check both binaries and record which one ran

A runner<sup>G20</sup> takes the release binary<sup> G17</sup> as `--brain` and, optionally, the other as `--lease-brain`. `Builds.verified` in `tests/fixtures/m1/lease_build.py` refuses a `--brain` that contains the text, a `--lease-brain` that does not, and two binaries reporting different versions. It compares version strings, not commits, so a test-lease build<sup> G23</sup> made from uncommitted edits at the same version is accepted.

**File: `tests/fixtures/m1/lease_build.py`**

```python
def uses_test_leases(case_key: str) -> bool:
    ...
    if case_key in CANARIES:
        return False
    parts = case_key.split(":")
    if parts[0] == "A03":
        return parts[-1] in A03_LEASE_SCENARIOS
    return parts[0] == "P13" or (parts[0] == "P15" and parts[-1].endswith("-recovery"))
```

In a case key<sup> G5</sup>, `A03:pi:email:forced-failure` is row A03 with the Pi agent, over email, in the forced failure scenario. This rule sends 15 of the 144 cases<sup>G4</sup> in the two matrices<sup>G9</sup> (the counts after §8's reduction) to the test-lease build<sup> G23</sup>: 7 in M1<sup>G8</sup> and 8 in M2. Row P14 also waits, for a delivery retry, and is left on the shipped schedule because that schedule is what it checks.

The **canaries<sup>G3</sup>** are two recovery cases<sup>G4</sup> that always run on the release binary<sup> G17</sup>: `A03:claude:sms:interrupted-recovery`, which waits out the progress lease<sup>G16</sup>, and `A03:codex:sms:pre-accept-retry`, which waits out the acceptance lease and retry delay. Without them, a run that uses the test-lease build<sup> G23</sup> would never wait out the shipped deadlines.

Each report row<sup> G18</sup> carries the SHA-256 of the binary that ran it, as before, but the value can now differ between rows of one report. A row from the test-lease build<sup> G23</sup> lists `test-lease-build` among its simulated parts. Validation<sup>G19</sup> with `--lease-binary-sha256` checks each row against the build that case<sup>G4</sup> should have used, in both directions.

## 8. Four matrix rows run every pair of values instead of every triple

This section reduces how many cases<sup>G4</sup> exist. It is independent of §6 and §7.

Rows A03 (M1<sup>G8</sup>) and P01, P02 and P11 (M2) each combine three variables, such as the agent, the main view Brain shows (tasks, search or logs), and the side of the window the agent chat panel<sup>G2</sup> sits on. They now run a set in which every two values of different variables still meet in some case<sup>G4</sup>, known as pairwise<sup>G1</sup> or all-pairs testing [1]. No screenshot of the panel or the views is shown, because this change alters no screen and a capture would need a live terminal and agent.

**File: `tests/fixtures/m1/pairs.py`**

```python {5-9}
def all_pairs(axes: Axes) -> list[tuple[str, ...]]:
    ...
    # The last of the shortest axes, so the frontends stay fully combined.
    shortest = min(range(3), key=lambda axis: (len(axes[axis]), -axis))
    return [
        tuple(values[at] for values, at in zip(axes, position, strict=True))
        for position in product(*(range(len(values)) for values in axes))
        if position[shortest] == (sum(position) - position[shortest]) % len(axes[shortest])
    ]
```

Each variable has a list of values. Every value of the two longer lists is combined with every value of the other. For each such combination, the value from the shortest list is picked by adding the other two values' positions in their lists and wrapping around at the shortest list's end. For P01 (3 agents, 3 main views, 2 panel<sup>G2</sup> sides) that keeps 9 of 18 cases<sup>G4</sup>:

| Agent | `tasks` view | `search` view | `logs` view |
| --- | --- | --- | --- |
| Claude | left | right | left |
| Codex | right | left | right |
| Pi | left | right | left |

Each cell is the panel<sup>G2</sup> side that case<sup>G4</sup> runs with. Every agent meets both sides, and so does every view. What is lost is, for example, Claude on the `tasks` view with the panel on the right: a fault needing all three at once is now unseen by that row.

| Row | Cases before | Cases now |
| --- | --- | --- |
| A03 | 24 | 12 |
| P01 | 18 | 9 |
| P02 | 24 | 12 |
| P11 | 12 | 6 |

M1<sup>G8</sup> goes from 68 to 56 cases<sup>G4</sup> and M2 from 115 to 88. A report produced under the old lists no longer validates, since its keys differ.

## 9. Interface changes

No screen in Brain changes, and no product database or file format changes. A Brain user can notice only the shorter sync runner<sup> G22</sup> stop of §5.1. For developers, the two runners<sup>G20</sup> gain `--lease-brain` (§7.2), M1<sup>G8</sup> gains `--cases` (§6.1) and no longer accepts `--matrix` and `--row` together, validation<sup>G19</sup> gains `--lease-binary-sha256` and `FLAKE:` lines, and there is a new script. Its output, run against the commit whose matrices<sup>G9</sup> last passed, with only documentation and a version bump after it:

```text
$ scripts/gate_scope.py f30cfb7d
live matrices: not needed (only docs and Brain's version changed)
```

Progress lines go to stderr in this shape (illustrative values):

```text
[1/88] PASS P01:claude:tasks:left 9.4 s
[2/88] FAIL P01:claude:search:right 30.0 s: <reason>
```

## 10. Decisions

- **Tests get their own `fast-test` cargo profile, and the shipped profile is untouched.** The rejected alternative was making `release` faster, which would give up link-time optimization in what users install. The cost is that the offline suite<sup> G12</sup> in a milestone's checks now runs only under `fast-test`, no longer under the shipping profile (`docs/testing.md`, "The milestone gate", step 1; `AGENTS.md`). The lint check still uses `--release`, and the live matrices<sup> G9</sup> still run the release binary<sup> G17</sup> for every case<sup>G4</sup> that is not sent to the test-lease build<sup> G23</sup> (§7.2). The BR-48 task file (`docs/product-manager/tasks/BR-48-profile-and-accelerate-release-cargo-build-and-test-loop.md`) asked for a fast loop for development and a final `--release` verification gate, documented; this change documents `fast-test` for the final offline suite too. A fault that appears in `release` and not under `fast-test` would reverse this.
- **A compile-time cargo feature shortens the waits before the receiver<sup>G15</sup> retries or resumes a stalled message.** An environment variable was rejected because it would exist in every shipped binary and anything able to set it could weaken recovery; scaling the whole clock was rejected because it would also scale the provider and process timeouts the cases<sup>G4</sup> rely on. A difference in behavior between the two builds beyond the waits would reverse this. One other difference already exists: the test-lease build<sup> G23</sup> is compiled with the `fast-test` profile, so without link-time optimization.
- **Two recovery cases<sup>G4</sup> stay on the release binary<sup> G17</sup> with its real waits.** Shortening all of them would leave no live proof of the shipped values. The cost is that these two take their full time, about five minutes for the interrupted one. The repository's plan for this work records no evidence that would reverse this choice.
- **A failed case<sup>G4</sup> is rerun alone, up to a limit of 5 failed cases.** Rerunning a whole matrix<sup>G9</sup> until it passes was rejected because it hides the flake<sup>G7</sup> and costs up to an hour. A recorded flake that turns out to be a repeatable product fault would argue for stricter rules.
- **The four matrix rows<sup> G11</sup> that vary three settings run every pair of setting values, not every combination.** All triples were rejected on cost: they would add 39 live cases<sup>G4</sup>, which the repository's plan estimates at about 13 minutes for one run of both matrices<sup>G9</sup>. A defect that only shows under one dropped triple would reverse it for that row.
- **Brain's background sync process stops the rclone<sup>G13</sup> process it started with a signal, not through rclone's `core/quit` request.** Keeping `core/quit` costs 1.5 s on every stop. Partial files or other leftovers after a signal that `core/quit` would have removed would reverse this.
- **Tests shorten the 30 s wait for another skill<sup>G21</sup> installation with a variable that cannot lengthen it.** The repository's decision notes accept a variable here, unlike for leases<sup>G16</sup>, because Brain already handles running out of this wait: an update at startup is put off, and an agent launch fails with a message to retry. §5.3 shows that a zero value goes further than a shorter wait. The repository's plan for this work records no evidence that would reverse this choice.
- **Documentation and version-only changes reuse the last matrix evidence<sup> G10</sup>.** Rerunning for every commit was rejected: one such commit cost about 3.6 hours. The repository's plan for this work records no evidence that would reverse this choice.

The repository's plan for this work, `docs/superpowers/plans/2026-12-25-test-speed.md`, records the results on one Mac: the matrix<sup>G9</sup> pair fell from 74.1 to 38.3 minutes and the whole `cargo test` command, which took between 19 and 23 minutes, now takes 7.

## 11. Deliberately not handled

- No additional test workers, and no resuming a stopped matrix<sup>G9</sup> run.
- The delivery retry delay keeps its real value; the plan records one failure when it was cut to 5 s, with the cause not investigated.
- M2<sup>G8</sup> still runs 74 of its 88 cases<sup>G4</sup> one after another, and row A01 keeps every combination (24 of M1's cases, plus 3 cases that restart Brain from its command palette, the searchable list of commands opened with `Ctrl+P`).
- Whether M2<sup>G8</sup> should refuse a `--cases` value that names no case<sup>G4</sup> is not settled: see open question 12.3. Today a value made only of commas or spaces runs all 88 cases, as it does on `main` with its 115 (§6.1).
- `gate_scope.py` advises only; no hook or runner<sup>G20</sup> calls it.
- The runners<sup>G20</sup>' build check does not tie either binary to the commit recorded in the report (§7.2). Nothing tied `--brain` to that commit on `main` either.

## 12. Open questions

These choices are not settled. Merging this change as it is chooses the option marked "No action required".

1. **Should the second Brain binary, built only for testing with shorter waits, be compiled with the same optimization settings as the Brain that users install?**
   - **Recommendation:** Keep it on `fast-test`. The two profiles differ in link-time optimization, compilation units, incremental compilation and symbol stripping, which change speed and size and not what the code is written to do. The canaries<sup>G3</sup> and every case<sup>G4</sup> that does not wait for a lease<sup>G16</sup> still run on the release build<sup> G17</sup>.
     - **No action required.** The documented command in `docs/testing.md` already builds the test-lease build<sup> G23</sup> with `fast-test`.
   - **Alternative:** Build it with `release`, so that the cargo feature is the only difference. With a test-lease build<sup> G23</sup> given to a runner<sup>G20</sup>, no forced failure case<sup>G4</sup> of row A03, no receiver<sup>G15</sup> recovery case of row P15 and no case of row P13 runs live on the release build<sup> G17</sup>. The cost is a second build with link-time optimization, in its own target directory.
     - **Required before merging:** The author changes the build command to `--profile release` and the binary path to `target/test-leases/release/brain` in `docs/testing.md` (`The test-lease build`) and in Appendix A. The runners<sup>G20</sup> need no change, because they tell the builds apart by the text inside the file.
2. **Should a test variable still be able to make an installed Brain give up on a skill<sup>G21</sup> update before trying it once, as `BRAIN_TEST_SKILL_WAIT_MS=0` does?**
   - **Recommendation:** Keep it. Only one test sets the variable, to 300, so a person would have to set a variable named `BRAIN_TEST_...` on purpose, and installed Brain already reads two others of that kind, `BRAIN_TEST_PLAIN_FSYNC` and `BRAIN_TEST_SERVER_STARTUP_GATE`.
     - **No action required.** With `0`, Brain puts off its own skill<sup>G21</sup> update at every startup that needs one. In a workspace<sup>G25</sup> on the new sync engine every agent launch also fails, with a message to retry after an active updater finishes, although none is running.
   - **Alternative:** Ignore a value under a floor, such as 100 ms, and wait the full 30 s. The test keeps its speed-up. A floor avoids changing the rule, pinned by an existing test, that an expired wait never takes the lock.
     - **Required before merging:** The author changes `wait_budget` in `src/skills/reconcile/lock.rs` and its test, bumps the version, and reruns the offline suite<sup> G12</sup>, lint and both matrices<sup>G9</sup>, since `scripts/gate_scope.py` counts any change under `src/`.
   - **Alternative:** Leave the variable out of installed builds, for example behind a cargo feature as the short leases<sup>G16</sup> are. Nothing in a user's environment could then change the wait, but the test would need its own feature build or wait 30 s again.
     - **Required before merging:** The author changes `src/skills/reconcile/lock.rs` and `tests/workspace_setup_startup.rs`, bumps the version, and reruns the offline suite<sup> G12</sup>, lint and both matrices<sup>G9</sup>.
3. **Should the M2<sup>G8</sup> live test command refuse a `--cases` value that names no case<sup>G4</sup>, instead of running every case, before this change merges?**
   - **Recommendation:** Leave it for now. `scripts/check_m2_sessions.py` behaves this way on `main` too, and the mistake can only run more cases<sup>G4</sup> than asked, so no report claims coverage it lacks. Fixing it now changes a file under `scripts/`, which the new gate rule answers with another run of both matrices<sup>G9</sup>.
     - **No action required.** A value made only of commas or spaces still runs all 88 cases<sup>G4</sup>.
   - **Alternative:** Fix it now, so that M2<sup>G8</sup> matches M1. The edit is a few lines; the cost is a run of both matrices<sup>G9</sup>, which the repository's plan records at 38.3 minutes.
     - **Required before merging:** The author makes `scripts/check_m2_sessions.py` stop with `--cases names no case`, adds a test, bumps the version and reruns both matrices<sup>G9</sup>.

## 13. Sources

[1] D. R. Kuhn, D. R. Wallace, and A. M. Gallo, "Software fault interactions and implications for software testing," *IEEE Trans. Softw. Eng.*, vol. 30, no. 6, pp. 418-421, 2004. https://doi.org/10.1109/TSE.2004.24

<div style="page-break-before: always"></div>

## Appendix A. Manual testing

<small>

1. From the repository root, build the release binary<sup> G17</sup>, the `m2_screen` helper, which the live runners<sup>G20</sup> use to read the terminal's screen, and the test-lease build<sup> G23</sup>. The last has its own target directory so nothing can install or run it by mistake.

   ```sh
   cargo build --release --locked --bin brain --example m2_screen
   cargo build --profile fast-test --locked --bin brain --features test-leases --target-dir target/test-leases
   ```

2. Confirm only the second build holds the marker text. The first command prints `0` and the second a number above zero.

   ```sh
   grep -c -a 'brain-build: test-leases' target/release/brain
   ```

   ```sh
   grep -c -a 'brain-build: test-leases' target/test-leases/fast-test/brain
   ```

3. Check the shipped waits, then the shortened ones. Each command reports one passing test.

   ```sh
   cargo test --profile fast-test --lib only_a_test_lease_build_shortens
   ```

   ```sh
   cargo test --profile fast-test --features test-leases --target-dir target/test-leases --lib only_a_test_lease_build_shortens
   ```

4. With `rclone` on the `PATH`, check that a dropped daemon<sup>G14</sup> stops quickly. One test passes. Without `rclone` it also passes but checks nothing; add `-- --nocapture` to see its skip line.

   ```sh
   cargo test --profile fast-test -p brain-sync --test daemon_local a_dropped_daemon
   ```

5. Check the flush guard.

   ```sh
   cargo test --profile fast-test --test module_structure only_the_durable_write_module
   ```

6. Run the offline tests<sup> G12</sup> of the scheduler, pair selection, build checks and scope script. The run ends with `OK`.

   ```sh
   python3 -B -m unittest discover -s tests/fixtures/m1
   ```

7. Ask the scope script about the whole branch. It prints `needed`, the number of changed paths that count, and the first ten of them.

   ```sh
   python3 -B scripts/gate_scope.py main
   ```

8. Run one live case<sup>G4</sup> on the test-lease build<sup> G23</sup>. It needs Pi on the `PATH`, a directory holding the supported Claude and Codex versions (see `docs/testing.md`) and a results path outside the repository that does not exist yet. Expect a `[1/1] PASS P13:pi:sms` line.

   ```sh
   python3 -B scripts/check_m2_sessions.py --cases P13:pi:sms --brain target/release/brain --lease-brain target/test-leases/fast-test/brain --supported-dir <supported-tools-dir> --results <outside-repo.jsonl>
   ```

9. Give the test-lease build<sup> G23</sup> as the release binary<sup> G17</sup>. The run stops with `--brain is a test-lease build` before any case<sup>G4</sup> starts.

   ```sh
   python3 -B scripts/check_m2_sessions.py --cases P13:pi:sms --brain target/test-leases/fast-test/brain --supported-dir <supported-tools-dir> --results <outside-repo-2.jsonl>
   ```

</small>

<div style="page-break-before: always"></div>

## Appendix B. Glossary

<small>

| Term | Meaning |
| --- | --- |
| **G1** All pairs (all-pairs, pairwise) | A way of picking test cases<sup>G4</sup> so that every two values of different settings appear together in at least one case, without running every full combination. |
| **G2** Brain panel (panel, panel side) | The part of Brain's terminal screen that holds a live chat with an agent. It sits to the left or right of the main view. |
| **G3** Canary (canaries) | One of two live cases<sup>G4</sup> that always run on the release build<sup> G17</sup>, so the real waiting times are still tested. |
| **G4** Case | One test in a live matrix<sup> G9</sup>: one row run with one choice of agent and other settings. |
| **G5** Case key | The name of one case<sup>G4</sup>, made of its row and settings joined by colons. |
| **G6** Durable write | Saving data and waiting until it is safely on the disk, so a power cut cannot lose it. |
| **G7** Flake (flaky) | A test failure that does not happen again when the same test is rerun, often because the machine was busy. |
| **G8** M1 (M2) | The two live matrices<sup> G9</sup>. M1 rows start with A and M2 rows start with P. |
| **G9** Matrix (live matrix, matrices, live matrices) | A fixed list of test cases<sup>G4</sup>, most of which drive the real Brain interface and a real agent program, with stand-ins for the model and message providers. |
| **G10** Matrix evidence | The reports from a passing run of the live matrices<sup> G9</sup>, tied to the commit they ran on. |
| **G11** Matrix row | A named group of cases<sup>G4</sup> in a live matrix<sup> G9</sup>, such as A03, that check one behavior across several settings. |
| **G12** Offline suite (offline tests) | The tests `cargo test` runs, which need no real agent program or outside service. |
| **G13** rclone | A separate program that Brain runs to copy a workspace's<sup>G25</sup> files to and from cloud storage. |
| **G14** rclone daemon (daemon) | The rclone<sup>G13</sup> process that stays running in the background and takes requests from Brain's sync runner<sup> G22</sup>. |
| **G15** Receiver | The part of Brain that takes an incoming text message or email, gives it to an agent and sends the answer back. |
| **G16** Recovery lease (lease, leases) | A deadline the receiver<sup>G15</sup> sets on an agent. If the expected sign of life has not arrived by then, Brain retries or resumes the work. |
| **G17** Release build (release binary) | Brain compiled with full optimization, as users install it. |
| **G18** Report row | One line of a live matrix<sup> G9</sup>'s report file, giving the result of one case<sup>G4</sup>. |
| **G19** Report validator (validator, validators, validation) | The check that reads a finished report and rejects missing, malformed or inconsistent results. |
| **G20** Runner (live runner, matrix runner) | One of the two Python commands that runs a live matrix<sup> G9</sup> and writes its report. |
| **G21** Skill | A packaged set of instructions that Brain installs for the agent programs to use. |
| **G22** Sync runner | The background process, one per workspace<sup>G25</sup>, that syncs the workspace's files. |
| **G23** Test-lease build | A second Brain binary, built only for testing, in which some receiver<sup>G15</sup> recovery waits last seconds instead of minutes. |
| **G24** Tracker adapter | A configured program that Brain runs when a task is removed, to update the linked item in an outside issue tracker. |
| **G25** Workspace | One of the user's Brain folders, with its own files, tasks and settings. |

</small>
