# Sync engine cut-over runbook

This runbook moves the owner's two Macs from the legacy `rclone bisync`
engine to the new sync engine, one workspace at a time. Mac A is the first
Mac and builds the store. Mac B is the second Mac and joins it. Run every
section for each synced workspace. `<workspace>` is its name as
`brain workspace list` shows it, and `<root>` is its folder, the `root` line
under that name.

Background: `docs/sync-engine.md`, sections "Migration", "Rollout order" and
"Rehearsal". The table at the end says how each command here was checked.

**Rules for the whole cut-over**

- Every `brain sync -w <workspace> ...` command names its workspace with `-w <workspace>`.
- Keep the order. Mac B upgrades only after Mac A's status says `store built`.
- While Mac A's genesis runs, run no `brain` command on Mac B that selects
  the workspace, by `-w <workspace>` or because it is the default workspace,
  not even `brain env set`. On a new-engine Mac that has not joined yet, such
  a command runs a one-time setup sync whose runner joins the unfinished
  store. This matters once Mac B already runs the new version, for example
  for a workspace unpinned after the install (section 7).
  `brain sync status -w <workspace>` is the exception; it starts nothing.
- Never pin one Mac to the legacy engine while the other runs the new one.
- Nothing in this runbook changes a bucket setting.

## 1. Before

Do this on both Macs, before anything is installed.

| Step | Mac | Action | Expect |
| --- | --- | --- | --- |
| 1.1 | A and B | Quit Brain (close every Brain window and TUI). | No Brain window open. |
| 1.2 | A and B | `brain --version` | `brain <old version>`, for example `brain 0.110.1`. Write it down: it is the rollback target. Both Macs should show the same version. |
| 1.3 | A | Save the source of that version for a rollback (see the command below the table). Do it while the checkout still matches step 1.2. | A directory holding that version's `Cargo.toml`, whose `version` line equals step 1.2. |
| 1.4 | A | `brain sync -w <workspace>` | Ends with `sync complete.` |
| 1.5 | B | `brain sync -w <workspace>` | Ends with `sync complete.` |
| 1.6 | A | `brain sync -w <workspace>` | `found: no files differed between this machine and the remote`, `found: no task or habit rows differed`, `sync complete.` |
| 1.7 | B | `brain sync -w <workspace>` | The same three lines as step 1.6. If either Mac still transfers files or merges rows, go around again until both report nothing to do. |
| 1.8 | A | In the Brain checkout you will install from (the cut-over commit): `grep '^version' Cargo.toml` | `version = "0.112.<n>"`, `0.112.65` or later. An older checkout must not be installed: before `0.112.65` a second rollback restored the first manifest ever saved. |
| 1.9 | A and B | List old conflict copies: `find "<root>" -path "<root>/.agents" -prune -o -name '*(conflict *)*' -print` | Nothing. Otherwise settle each one first (keep the right version under the original name, delete the copy), then repeat steps 1.4 to 1.7 so both Macs hold the result. The legacy engine never synced these copies, so each Mac can hold its own; the join publishes Mac B's as new files and the genesis uploads Mac A's. |
| 1.10 | A and B | List symbolic links: `find "<root>" \( -name .git -o -name node_modules -o -name .cache -o -path "<root>/.agents/skills" -o -path "<root>/.claude/skills" -o -path "<root>/.codex/skills" -o -path "<root>/.opencode/skills" \) -prune -o -type l -print` | Nothing, or only links the workspace's `sync.exclude` already covers. Otherwise exclude each link with the commands below, on both Macs. The legacy engine skipped links silently; the new one does not sync them and lists each under `Not syncing` until it is excluded. Links in the pruned folders need nothing: those folders are never synced. |

Step 1.3 command, run in the Brain checkout you installed from:

```sh
mkdir -p <rollback dir>
git archive HEAD | tar -x -C <rollback dir>
grep '^version' <rollback dir>/Cargo.toml
```

Step 1.10 commands, on each Mac. `<link path>` is a path `find` printed, without
the `<root>` part at its start, so it begins with `/`:

```sh
brain env get sync.exclude -w <workspace>
```

It prints a JSON list, or says the value is unset. Set the whole list in one
command: the printed patterns (the items inside the brackets) plus one per
link, or only the links when it was unset:

```sh
# When the list was set:
brain env set 'sync.exclude=[<printed patterns>,"<link path>"]' -w <workspace>
# When it was unset:
brain env set 'sync.exclude=["<link path>"]' -w <workspace>
```

Then run `brain env get sync.exclude -w <workspace>` again. It must print a
JSON list holding each link. A plain string means the value did not parse;
fix it before going on.

Why step 1.4 to 1.7 matter: the join on Mac B merges task tables against the
legacy engine's last baseline. Without a clean legacy sync on both Macs, a
task deleted on one Mac can come back on the other.

## 2. Install on the first Mac

Mac A only. Mac B stays closed and on the old version.

| Step | Action | Expect |
| --- | --- | --- |
| 2.1 | In a Brain checkout at the cut-over commit: `./install.sh` | `Checking interrupted workspace receives before installation preflight…`, then `Migrating and publishing brain <new version> before replacement…`, then `installed brain -> <bin dir>/brain`. |
| 2.2 | `brain --version` | `brain <new version>` (`0.112.65` or later, as step 1.8). |
| 2.3 | Start the genesis: open Brain with `brain -w <workspace>`. Without a terminal UI, `brain sync -w <workspace> --if-idle` does the same. Do not type a plain `brain sync -w <workspace>` here: it follows the whole genesis (about 21 min in the rehearsal) before it returns. | `--if-idle` prints `Queued a sync of <workspace>; the sync runner carries it out in the background.` |
| 2.4 | `brain sync status -w <workspace>` while it runs | `Runner running (pid …)` and `Migration building the new store: <n> of <m> files in place (<c> copied, <u> uploaded), started …`. Right at the start it can read `0 of 0 files`, until the first capture finishes. |
| 2.5 | `brain sync status -w <workspace>` again, until it changes | `Migration store built <when>: <n> files copied server-side (<h> by hash, <t> by time), <u> uploaded (<size>)`. |

**How long it takes.** The rehearsal on a clone of the real workspace (about
145 GB, 7,685 files) built the store in 1,251.8 s, about 21 minutes. That run
used a local remote. On real B2 it takes far longer: at the owner's cut-over
(2026-12-06) 84 files took 2 minutes and 6,691 files (153 GB) took 2 h 59
min, most of it in server-side copies of large videos, several minutes each.
The first capture of the large workspace alone took about 8 minutes, during
which the status reads `0 of 0 files`. The status line shows when it
started, and `store built <when>` once it is done.

**Brain stays usable throughout.** The genesis runs in the background
runner. The TUI opens, and agent sessions and daily triage start, while it
runs (`tests/sync_engine/never_blocks.rs`). Task commands work as usual.

**What the genesis does to the bucket.** It copies each file into the new
store server-side when the legacy copy matches, so almost nothing is
uploaded. It raises the legacy workspace manifest's minimum to Brain 0.112.0
and keeps the original in the store. From this moment a Mac on an older Brain
is refused (section 4).

## 3. Check the first Mac

Mac A, once step 2.5 shows `store built`.

| Step | Action | Expect |
| --- | --- | --- |
| 3.1 | `brain sync status -w <workspace>` | `Not syncing nothing`, `Conflicts none`, `Waiting 0 revisions to publish`. |
| 3.2 | Read the `Migration` row of the same status | `store built …: <n> files copied server-side (<h> by hash, <t> by time), <u> uploaded`. Expect `<u>` near 0: only files Brain wrote during the install are uploaded. A line `legacy conflict copies: …` counts the old conflict copies it removed or kept. |
| 3.3 | `brain sync -w <workspace>` | `Sync complete: published 0 revisions, applied 0 files, 0 paths not syncing, 0 conflicts.` |
| 3.4 | `brain sync repair -w <workspace>` | `Repair complete: checked <n> stream(s) and <m> file objects.` and no line starting `Missing from the remote`. |
| 3.5 | `brain sync conflicts -w <workspace>` | `No sync conflicts in <workspace>.` |

If 3.1 lists paths under `Not syncing`, each line says why. Fix the cause
(for example a file still open in an editor) before Mac B upgrades.

## 4. Install on the second Mac

Mac B, only after Mac A's status shows `store built`.

Until Mac B upgrades, its legacy sync is refused with
`remote workspace manifest is invalid or incompatible: workspace requires Brain 0.112.0 or newer; this is Brain <old version>`.
That is expected. It stays refused until Mac B upgrades or Mac A rolls back.

| Step | Action | Expect |
| --- | --- | --- |
| 4.1 | In the same Brain checkout: `./install.sh` | The same three lines as step 2.1. |
| 4.2 | Open Brain with `brain -w <workspace>`, or run `brain sync -w <workspace> --if-idle`. A plain `brain sync -w <workspace>` also works but waits for the whole join (about 7 minutes in the rehearsal). | The join starts in the background. |
| 4.3 | `brain sync status -w <workspace>` until the row says `joined` | `Migration joined the store <when>: <n> adopted, 0 installed, 0 published as new, 0 differing`. The row can appear a second or two after the join ends: run the status again. |
| 4.4 | Same status | `Not syncing nothing`, `Conflicts none`. |

**Everything must be adopted.** Mac B holds the same files as the store, so
the counts must be `0 installed, 0 published as new, 0 differing`, with no
`task rows only here`.

**If the row lists differing files** it reads, for example,
`1 differing (0 newer here, 1 newer in the store)`, with the line
`both versions are kept; review them with brain sync conflicts -w <workspace>`
under it. Nothing is lost: the newer version is current and the other is
kept on every Mac.

| Step | Action | Expect |
| --- | --- | --- |
| 4.5 | `brain sync conflicts -w <workspace>` | `<n> sync conflict(s) in <workspace>`, then each path with a `current` line and one line per restorable version (revision ID, time, which Mac, size). |
| 4.6 | To keep the current version: `brain sync conflicts -w <workspace> --dismiss <path>` | `Done: <path> published; 0 conflicts left.` The conflict closes on every Mac. |
| 4.7 | To bring the other version back: `brain sync restore -w <workspace> <path> --revision <ID>` | `Done: <path> published; 0 conflicts left.` That version becomes current on every Mac when they next sync. `--revision` may be left out when there is one restorable version. |

## 5. Check both

Keep Brain open on both Macs.

| Step | Mac | Action | Expect |
| --- | --- | --- | --- |
| 5.1 | A | Edit and save a note in the workspace. | |
| 5.2 | B | Open the same note. | A's edit is there within 15 s (measured on real B2: about 6 s on a small store). Each Mac polls every 5 s for 2 minutes after its last activity, then every 15 s up to 15 minutes, every 60 s up to an hour, and every 5 minutes after that, so an edit after a quiet spell can take up to one poll interval longer. A Brain older than the M8 download fix (0.112.77) also spent about 1.3 s per 1,000 stored objects listing the store before each file download. |
| 5.3 | B | `brain tasks add --name "<task name>" --type personal --priority p2 -w <workspace>` | Prints the new task's ID, for example `T2`. |
| 5.4 | A | `brain tasks search "<task name>" --no-tui -w <workspace>` | The task from step 5.3. |
| 5.5 | A and B | `brain sync status -w <workspace>` | `Not syncing nothing`, `Conflicts none`, `Waiting 0 revisions to publish`. |

## 6. Rollback

**When to use it.** A file lost or overwritten without a conflict, conflicts
you did not cause, a status that never settles, or Brain unusable. Roll back
both Macs, never one. A rollback is possible until the legacy files are
deleted from the bucket (section 8).

**What it needs.** The network: the rollback reads the workspace manifest
saved in the store at the last upgrade and puts its minimum Brain version
back into the bucket's manifest. The source saved in step 1.3. Brain closed
on both Macs.

**What is kept.** Every edit made under the new engine. The legacy engine
picks them up as ordinary local changes. The store stays in the bucket
untouched, and so does each Mac's `<cache>/sync-v2/` state, so upgrading
again later rejoins without a new genesis.

**What it restores.** The bucket's workspace manifest gets back the minimum
Brain version it had just before the most recent upgrade, and keeps every
other field as it is now. A rollback can be repeated any number of times:
each upgrade saves the manifest as it is then.

**Do not use `./install.sh --target-source <rollback dir>`** for this. It
stops with `Error: target version has no audited skill refresh profile`
before it changes anything. Use the steps below.

On Mac A, then on Mac B:

| Step | Action | Expect |
| --- | --- | --- |
| 6.1 | Quit Brain. | No Brain window open. |
| 6.2 | `brain --version`, then `command -v brain` | `brain <new version>`: the version for step 6.3. Then the installed binary's path, such as `/Users/<you>/.local/bin/brain`. If it prints an alias or a function instead, write that path in place of `$(command -v brain)` in step 6.3. |
| 6.3 | `brain __migrate --from-version <new version> --to-version <old version> && rm "$(command -v brain)"` | `Stopping the sync runner of <workspace>…` (when one ran), `Reading the saved workspace manifest of <workspace> from its sync store…`, on the first Mac only `Restoring the remote workspace manifest of <workspace>…` (the second Mac finds the manifest restored and writes nothing), and, when the manifest changed while the new engine ran, `Keeping the other changes to the remote workspace manifest of <workspace> since the upgrade; only its minimum Brain version goes back.`, then `✓ <workspace> is back on the legacy sync engine.` The new binary is then gone; it can be rebuilt from its checkout. |
| 6.4 | `cd <rollback dir> && ./install.sh` | `Migrating and publishing brain <old version> before replacement…`, then `installed brain -> <bin dir>/brain`. |
| 6.5 | `brain --version` | `brain <old version>` |

Step 6.3 is one command line on purpose. Between the downgrade and removing
the binary, any run of the new binary (a `brain` typed by habit, a shell
hook, an agent) would silently bind the workspace to the new engine again.
The `&&` removes the binary only when the downgrade succeeded, so a failed
downgrade leaves the new version installed and still bound.

Then the legacy syncs, once both Macs are rolled back:

| Step | Mac | Action | Expect |
| --- | --- | --- | --- |
| 6.6 | A | `brain sync -w <workspace>` | `sync complete.` It may transfer files and merge rows: these are the edits made under the new engine. |
| 6.7 | B | `brain sync -w <workspace>` | `sync complete.` |
| 6.8 | A | `brain sync -w <workspace>` | `found: no files differed between this machine and the remote`, `found: no task or habit rows differed`, `sync complete.` |

If step 6.3 fails it names each workspace that stays on the new engine and
why, and the binary stays. Fix the cause, for example the network, and run
step 6.3 again. A workspace that failed is left bound and untouched.

**If step 6.3 refuses with** `the remote workspace manifest of <workspace>
requires Brain <v>, newer than the sync engine; no older Brain can sync it,
so it stays on the new engine`: a Brain newer than the cut-over version
raised the bucket's minimum on purpose, and no rollback target can sync that
workspace. Step 6.3 then fails for it and the new binary stays, as above;
the other workspaces return as usual. Do not change the manifest by hand and
do not go on to step 6.4: that workspace cannot return to the legacy engine.
Ask before going further.

**If step 6.6 is refused with** `remote workspace manifest is invalid or
incompatible: workspace requires Brain <v> or newer; this is Brain <old
version>`, where `<v>` is older than 0.112.0: the bucket's manifest was
edited by hand while the new engine ran, to a minimum below 0.112.0 but
newer than the rollback target. Step 6.3 never writes a manifest that does
not require the new engine's Brain, so it wrote nothing for that workspace
(no `Restoring` line) and still succeeded, and now no Mac can sync it: the
old Brain is refused and the new binary is gone. Do not change the manifest
by hand and do not run step 6.7. Ask before going further.

**A Mac that never ran the new version.** The rollback leaves the store
exclude (`/brain-sync-v2/**`) in each upgraded Mac's `sync` block. A Mac that
never upgraded has no such exclude. Once Mac A rolls back, that Mac's legacy
sync is allowed again and would download the whole store as files. So if
Mac B never upgraded: upgrade it first (section 4), then roll back both. Do
not run a legacy sync on it before that.

### Upgrading again after a rollback

Both Macs on the legacy engine, after a rollback. The order of
`docs/sync-engine.md`, "Rollout order", applies again.

| Step | Mac | Action | Expect |
| --- | --- | --- | --- |
| 6.9 | A and B | Section 1 again, steps 1.1 and 1.4 to 1.10. | Both legacy syncs report nothing to do. |
| 6.10 | A | `./install.sh` in the checkout of step 1.8, then `brain sync -w <workspace>` | `Sync complete: …`. It rejoins the kept store, with no new genesis, and publishes what changed while on the legacy engine. Its runner start saves the bucket's manifest as it is now, so a change made on the legacy engine (for example a minimum raised by hand) survives the next rollback. |
| 6.11 | A | `brain sync status -w <workspace>` | `Not syncing nothing`, `Conflicts none`. |
| 6.12 | B | `./install.sh`, then `brain sync -w <workspace>` | `Sync complete: …` |
| 6.13 | A | `brain sync -w <workspace>` | `Sync complete: …, 0 conflicts.` |
| 6.14 | A and B | `brain sync status -w <workspace>` | `Not syncing nothing`, `Conflicts none`, `Waiting 0 revisions to publish`. |

## 7. Staying on legacy by hand

`"protocol": 1` in a workspace's `sync` block keeps a Mac on Brain 0.112.0 or
later on the legacy engine. It is for a pause, not a rollback.

| Step | Mac | Action | Expect |
| --- | --- | --- | --- |
| 7.1 | A and B | Quit Brain. | |
| 7.2 | A and B | `brain env set sync.protocol=1 -w <workspace>` | `set sync.protocol = 1` |
| 7.3 | A and B | `brain --version`, then `brain __migrate --from-version <new version> --to-version <new version>` | Stops a runner that is still serving the new engine: `Stopping the sync runner of <workspace>…` when one was running. The pin does not stop a running runner by itself. |
| 7.4 | A, B, A | `brain sync -w <workspace>` | Legacy output ending `sync complete.` |

To return to the new engine, quit Brain on both Macs first, then on both:
`brain env set sync.protocol=2 -w <workspace>`, then `brain sync -w <workspace>`
on A, on B, and on A again. Each Mac publishes what changed while it was
pinned. Expect `0 conflicts`. A Brain left open switches too, but only once
its running legacy sync has finished; its footer says
`waiting for the legacy sync to finish` until then.

A workspace pinned before it was ever cut over (a canary order, where the
install moves one workspace and another waits) has no store yet. On both
Macs, run steps 1.1 and 1.4 to 1.10 for it. Then run
`brain env set sync.protocol=2 -w <workspace>` on both Macs. That command
runs while the workspace is still pinned, so it starts no runner, and no Mac
stays pinned while the other runs the new engine. Go on with section 2 from
step 2.3 on Mac A, then section 3 on Mac A. Until Mac A's status says
`store built`, run no other command on Mac B that selects the workspace (see
the rules at the top); then go on with section 4 from step 4.2 on Mac B.

**Limits**

| Limit | Why |
| --- | --- |
| Pin every Mac, at the same time. Never one Mac while another is on the new engine. | The raised minimum does not block a pinned 0.112 Mac, so the two engines would sync the same bucket side by side. |
| Stop the runner (step 7.3) before the first legacy sync. | A runner started before the pin keeps serving the new engine and publishing edits until it exits. |
| It works only on Brain 0.112.0 or later. | An older Brain ignores `protocol` and is refused by the raised remote manifest anyway. |
| The remote manifest stays raised. | A Mac on an older Brain stays refused. Only a rollback (section 6) restores the original. |
| A pinned Mac has the legacy engine's behavior. | Full bisync passes, the sync lock, conflict copies, and waits while a sync runs. |

## 8. After a clean period

**Clean** means, on both Macs, over several days of normal use:

- No conflicts the owner did not cause (`brain sync conflicts -w <workspace>`).
- No pending paths (`brain sync status -w <workspace>` shows `Not syncing nothing`).
- `brain sync repair -w <workspace>` reports nothing missing.

Then, as two separate pieces of work, each only on the owner's request:

| Work | What it does | Undo |
| --- | --- | --- |
| Retirement (plan M8, part B) | Deletes the legacy engine's code from Brain on a new branch. The rollback route (`down`) stays while the legacy files remain in the bucket. | Ordinary revert. |
| Deleting the legacy files from the bucket (plan unit M8.4) | A planned command, `brain sync retire-legacy-remote -w <workspace>`. It does not exist in this build. It will refuse unless a repair passed in the last 24 hours, and keep `brain-sync-v2/` and `.config/`. | None. Afterwards no Mac can return to the legacy engine. |

### B2 housekeeping already in place

Every publish overwrites `brain-sync-v2/heads/<stream>.json`. B2 keeps each
superseded version as a hidden file, so old head versions pile up. The owner
already added one lifecycle rule to each production bucket, `pablo-brain` and
`family-brain` (both with an empty `b2_path`), with no other rules before:

```json
{
  "fileNamePrefix": "brain-sync-v2/heads/",
  "daysFromUploadingToHiding": null,
  "daysFromHidingToDeleting": 1
}
```

It hides nothing that is current. It deletes a superseded head version one
day after it was hidden. Store objects and segments are never overwritten,
so the rule never touches them. This runbook changes no bucket settings.

| Task | How |
| --- | --- |
| Check it, read-only | `b2 bucket get pablo-brain` and `b2 bucket get family-brain`, then read `lifecycleRules`. Or, in the B2 web console: Buckets, the bucket, Lifecycle Settings. |
| Undo it | Set the bucket's lifecycle rules to `[]` (the command below). |

The b2 CLI 4.7.1 crashes on `--lifecycle-rules` under Python 3.14 (a
pydantic problem), so the rule was applied with `b2sdk`, and an undo goes the
same way. With the key ID and application key in `B2_APPLICATION_KEY_ID` and
`B2_APPLICATION_KEY`, run it with the b2 CLI's own Python, which ships
`b2sdk`. Its path is the first line of the `b2` script, after `#!`:
`head -1 "$(command -v b2)"`.

```sh
<b2 python> -I -c '
import os, sys
from b2sdk.v2 import B2Api, InMemoryAccountInfo
api = B2Api(InMemoryAccountInfo())
api.authorize_account("production", os.environ["B2_APPLICATION_KEY_ID"], os.environ["B2_APPLICATION_KEY"])
bucket = api.get_bucket_by_name(sys.argv[1])
print(bucket.lifecycle_rules)              # read-only check
# bucket.update(lifecycle_rules=[])        # undo: remove every lifecycle rule
' <bucket>
```

## How each command was checked

Every command was run with `HOME` and `XDG_CONFIG_HOME` pointed at scratch
directories, never against a real home directory. "Two-Mac scratch run"
means: two scratch Macs, an rclone shim aliasing the B2 remote to a local
directory as the system test harness does, the old Brain 0.110.1 built from
`main` and installed with its own `install.sh`, a workspace synced by the
legacy engine, then this branch installed with the real `./install.sh`.

| Section | Commands | Checked by |
| --- | --- | --- |
| 1 | `brain --version`, legacy `brain sync -w <workspace>` | Two-Mac scratch run on Brain 0.110.1 (the no-change output is quoted from it). `git archive` export: the same run built the old Brain from such an export. |
| 2 | `./install.sh`, `brain sync -w <workspace> --if-idle`, both `Migration` lines | Two-Mac scratch run; `tests/sync_engine/migration.rs` (`status_shows_migration_progress`). Opening the TUI starts the genesis: `tests/sync_engine/never_blocks.rs` (`opening_the_tui_starts_a_genesis_while_its_agent_stays_usable`). |
| 3 | `brain sync status -w <workspace>`, `brain sync -w <workspace>`, `brain sync repair -w <workspace>`, `brain sync conflicts -w <workspace>` | Two-Mac scratch run. |
| 4 | Refusal of the old Brain, `./install.sh` on B, the join line | Two-Mac scratch run; `tests/sync_engine/rollback.rs` (`a_mac_left_on_the_old_version_refuses_to_sync`). Differing files and the conflicts hint: `tests/sync_engine/join.rs`. `brain sync conflicts -w <workspace>`, `--dismiss` and `restore`: the scratch run, on a conflict made by editing one note on both Macs. |
| 5 | Note edit, `brain tasks add`, `brain tasks search` | Two-Mac scratch run: the note arrived in 9 s with both runners alive, the task in 4 s. The 15 s budget on real B2: `docs/sync-engine.md`, "Measured performance". |
| 6 | `brain __migrate` down chained with `rm "$(command -v brain)"`, old `./install.sh`, legacy syncs. The flags `--from-version` and `--to-version` of the hidden `__migrate` are `cli::InternalMigrationArgs`, the same `install.sh` passes. | Two-Mac scratch run: both Macs back on 0.110.1, the remote manifest restored, every edit kept, the store unchanged by the legacy syncs. `tests/sync_engine/rollback.rs`. The `--target-source` refusal was seen in the same run. Repeated rollbacks: `tests/sync_engine/rollback_repeat.rs` (`a_second_rollback_keeps_a_legacy_interval_change`, `the_second_mac_down_writes_nothing`); the refusal and the kept fields: `tests/startup_migration/sync_engine/` (`down_refuses_a_remote_manifest_raised_above_the_engine`, `down_puts_back_only_the_minimum`). A minimum below 0.112.0 is never written: `down_never_writes_a_remote_manifest_below_the_engine` in the same directory. Upgrading again: `tests/sync_engine/rollback.rs` (`upgrading_again_after_a_rollback_converges`). |
| 7 | `brain env set sync.protocol=1 -w <workspace>`, the runner stop, legacy syncs, `sync.protocol=2` | Two-Mac scratch run on 0.112. The run also showed a runner started before the pin publishing a new edit to the store. |
| 1.9, 1.10, 7 (a workspace never cut over) | `find` for conflict copies and links, `brain env get` and `set sync.exclude`, unpinning both Macs before the genesis | The owner's cut-over of two workspaces on two Macs (2026-12-06). It also showed the rule at the top: a `brain env set` on Mac B during the genesis joined the unfinished store. |
| 8 | `b2 bucket get` syntax | `b2 bucket get --help` (b2 CLI 4.7.1). Not run against the production buckets: the CLI here is authorized for another bucket only. The `b2sdk` calls were checked offline against `b2sdk` 2.12.0 signatures, not run against the buckets. `brain sync retire-legacy-remote -w <workspace>` does not exist yet. |
