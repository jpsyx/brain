//! The rehearsal (plan unit M6.6, design 6): the migration run on
//! copy-on-write clones of a workspace, against a local remote seeded as
//! the legacy engine left the bucket. Opt-in: `BRAIN_REHEARSAL_ROOT` names
//! the workspace root, which is only read, through clones. Everything else
//! lives in a scratch directory on the root's volume, removed at the end.
//!
//! The record is counts and durations only; no file name from the root is
//! printed, except pending paths, in the terminal only. See "Rehearsal" in
//! `docs/sync-engine.md`.

#[path = "rehearsal/categorize.rs"]
mod categorize;
#[path = "rehearsal/content.rs"]
pub mod content;
#[path = "rehearsal/digest.rs"]
mod digest;
#[path = "rehearsal/macs.rs"]
mod macs;
#[path = "rehearsal/record.rs"]
mod record;
#[path = "rehearsal/scratch.rs"]
mod scratch;
#[path = "rehearsal/synthetic.rs"]
mod synthetic;

use std::path::PathBuf;
use std::time::Instant;

use brain_sync::client::Phase;

use super::legacy::{genesis_done, join_done, migration};
use super::support::{Mac, WORKSPACE, World, status, sync_block};
use digest::{Digest, Rules, compare, digest};
use macs::{SHOW_PATHS, Source, Start, conflict_count, run, seed_remote};
use record::{await_done, line, pending, secs};

const SYNC: [&str; 3] = ["-w", WORKSPACE, "sync"];

#[test]
#[ignore = "opt-in: writes a synthetic root where BRAIN_REHEARSAL_GENERATE says"]
fn rehearsal_generates_a_synthetic_root() {
    let Some(target) = std::env::var_os("BRAIN_REHEARSAL_GENERATE") else {
        eprintln!("note: BRAIN_REHEARSAL_GENERATE is unset; no synthetic root written");
        return;
    };
    synthetic::generate(&PathBuf::from(target));
}

#[test]
#[ignore = "opt-in: reads the workspace BRAIN_REHEARSAL_ROOT names; see docs/sync-engine.md"]
fn rehearsal_migrates_a_clone_of_the_workspace() {
    let Some(root) = std::env::var_os("BRAIN_REHEARSAL_ROOT") else {
        eprintln!("note: BRAIN_REHEARSAL_ROOT is unset; nothing to rehearse");
        return;
    };
    let root = std::fs::canonicalize(root).expect("BRAIN_REHEARSAL_ROOT exists");
    let source = Source::open(&root);
    let parent =
        std::env::var_os("BRAIN_REHEARSAL_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let Some(world) = World::cloning_in(&parent) else {
        return;
    };
    scratch::require_same_volume(&source.root, world.dir());
    let rclone = brain_sync::remote::daemon::find_rclone().expect("rclone");
    scratch::preflight(world.dir(), &rclone);

    let a = macs::mac(&world, "mac-a", &source, &Start::Clone);
    let b = macs::mac(&world, "mac-b", &source, &Start::Clone);
    seed_remote(&world, &source);

    let rules = genesis(&world, &a);
    let left = digest(&a.root, &rules(&a));
    line(&format!(
        "Mac A: {} synced files, {} MiB, {} entries left out",
        left.files.len(),
        left.bytes() / (1024 * 1024),
        left.left_out
    ));
    let (new, resized) = digest::changed_from(&left, &source.root);
    line(&format!(
        "Mac A: its start-up wrote {new} synced files the root lacks and resized {resized}"
    ));
    third_mac(&world, &source, &a, &left, &rules);
    second_mac(&world, &a, &b);

    let (_, took) = run(&world, &a, &SYNC, "a no-change brain sync on A");
    line(&format!("no-change brain sync on A: {}", secs(took)));
    pending("Mac A", &a);
    line("done: C equals A in content, B joined with nothing installed, differing or conflicting");
}

/// Binds Mac A and runs its genesis. Returns how to find the paths it
/// syncs under any Mac's root.
fn genesis(world: &World, a: &Mac) -> impl Fn(&Mac) -> Rules {
    run(world, a, &["workspace", "list"], "an ordinary command on A");
    let block = sync_block(a);
    assert_eq!(block["protocol"], 2, "the start-up binds A");

    let started = Instant::now();
    let (_, command) = run(world, a, &SYNC, "brain sync on A (genesis)");
    line(&format!(
        "genesis: brain sync on A returned after {}",
        secs(command)
    ));
    await_done("A's genesis is done", a, || genesis_done(a));
    line(&format!(
        "genesis: done {} after brain sync started",
        secs(started.elapsed())
    ));
    let report = migration(a).expect("A's migration report");
    assert_eq!(report.mode, "genesis");
    record::genesis(&report);
    pending("Mac A", a);
    move |mac: &Mac| Rules::new(&block, &mac.root, &mac.state)
}

/// Mac C, an empty root, joins and settles; its tree must equal A's in
/// content. A metadata document or a claimed table laid out otherwise is
/// counted as layout only (decision R, `content`).
fn third_mac(
    world: &World,
    source: &Source,
    a: &Mac,
    left: &Digest,
    rules: &impl Fn(&Mac) -> Rules,
) {
    let c = macs::mac(world, "mac-c", source, &Start::Empty);
    let started = Instant::now();
    // A new Mac's first command creates its empty task store, which the
    // join fills: an absent table is invalid, never empty (C19).
    let today = ["-w", WORKSPACE, "tasks", "today", "--no-tui"];
    run(world, &c, &today, "an ordinary command on C");
    run(world, &c, &SYNC, "brain sync on C (join of an empty root)");
    await_done("C's join is done and C is idle", &c, || {
        join_done(&c) && {
            let now = status(&c);
            now.phase == Phase::Idle && now.outbox == 0 && now.transfers.is_empty()
        }
    });
    line(&format!(
        "Mac C: joined and settled in {}",
        secs(started.elapsed())
    ));
    if let Some(joined) = migration(&c).and_then(|report| report.join) {
        line(&format!(
            "Mac C: {} adopted, {} installed, {} published, {} differing",
            joined.adopted,
            joined.installed,
            joined.published,
            joined.differing.len()
        ));
        record::join_differing("Mac C", &joined.differing, &a.root, &c.root);
    }
    pending("Mac C", &c);

    let right = digest(&c.root, &rules(&c));
    let differences = compare((left, &a.root), (&right, &c.root));
    line(&format!(
        "Mac C against A: {}",
        differences.summary(left.files.len())
    ));
    for (group, paths) in [
        ("differing", &differences.differing),
        ("layout only", &differences.layout_only),
        ("only on A", &differences.only_left),
        ("only on C", &differences.only_right),
    ] {
        record::categories(
            &format!("Mac C against A, {group}"),
            paths,
            &a.root,
            &c.root,
        );
    }
    let shown = !differences.equal_in_content() || !differences.layout_only.is_empty();
    if shown && std::env::var_os(SHOW_PATHS).is_some() {
        eprintln!("---- TERMINAL ONLY: where C and A differ ----");
        for (side, paths) in [
            ("only on A", &differences.only_left),
            ("only on C", &differences.only_right),
            ("differing", &differences.differing),
            ("layout only", &differences.layout_only),
        ] {
            for path in paths {
                eprintln!("  {side} {path}");
            }
        }
    }
    assert!(
        differences.equal_in_content(),
        "C's tree differs from A's in content; set {SHOW_PATHS}=1 to see where, in the terminal"
    );
    assert_eq!(conflict_count(world, &c), 0, "C has no conflicts");
}

/// Mac B, a clone like A, joins: everything adopted, nothing installed,
/// published or differing, and no conflict.
fn second_mac(world: &World, a: &Mac, b: &Mac) {
    let started = Instant::now();
    let (_, command) = run(world, b, &SYNC, "brain sync on B (join)");
    await_done("B's join is done", b, || join_done(b));
    line(&format!(
        "Mac B: brain sync returned after {}, joined in {}",
        secs(command),
        secs(started.elapsed())
    ));
    let joined = migration(b)
        .and_then(|report| report.join)
        .expect("B's join report");
    line(&format!(
        "Mac B: {} adopted, {} installed, {} published, {} differing, {} task rows only here",
        joined.adopted,
        joined.installed,
        joined.published,
        joined.differing.len(),
        joined.local_rows
    ));
    record::join_differing("Mac B", &joined.differing, &a.root, &b.root);
    pending("Mac B", b);
    let conflicts = conflict_count(world, b);
    line(&format!("Mac B: {conflicts} conflicts"));
    assert!(joined.adopted > 0, "B adopted the store's files");
    assert_eq!(
        (
            joined.installed,
            joined.published,
            joined.differing.len(),
            joined.local_rows
        ),
        (0, 0, 0, 0),
        "B adopts everything: nothing installed, published or differing"
    );
    assert_eq!(conflicts, 0, "B has no conflicts");
}
