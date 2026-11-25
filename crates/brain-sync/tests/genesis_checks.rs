//! What keeps a genesis safe (plan unit M6.2, unit review): a copy is
//! checked against the listing entry it matched before its blob counts as
//! remote, the legacy listing is a job that never blocks a step and is tried
//! again when it fails, and a pass that could not read the root does not
//! end the genesis. On the in-memory remote; tests wait for conditions.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use brain_sync::Work;
use brain_sync::genesis::GenesisState;
use brain_sync::testing::MemoryRemote;
use support::genesis::{first_mac, holds, mirrored_notes, progress, tally};
use support::replica::{LIVENESS, Replica, T0, wait_until};
use support::slots::{object_key, step};

const PLAN: &str = "notes/plan.md";
const V1: &str = "the plan, v1\n";
const V2: &str = "the plan, v2\n";

/// Steps `mac` until its copy of [`PLAN`] runs, held by the remote.
fn copy_held(mac: &mut Replica, remote: &MemoryRemote) {
    remote.hold(&object_key(V1));
    wait_until(|| {
        step(mac)
            .transfers
            .iter()
            .any(|transfer| transfer.upload && transfer.label == PLAN)
    });
}

#[test]
fn a_copy_of_a_legacy_file_that_changed_is_uploaded_instead() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    a.write(PLAN, V1, T0);
    remote.seed_legacy(PLAN, V1.as_bytes(), T0);
    copy_held(&mut a, &remote);

    // The legacy file changes after it was listed: same size, same time.
    remote.seed_legacy(PLAN, V2.as_bytes(), T0);
    remote.release(&object_key(V1));
    a.sync();

    assert!(holds(&remote, V1), "the object holds the file's own bytes");
    assert_eq!(remote.counts().copies, 1);
    assert_eq!(remote.counts().object_puts, 1);
    let done = progress(&a);
    assert_eq!(done.state, GenesisState::Done);
    assert_eq!(done.copied_by_hash, tally(0, 0));
    assert_eq!(done.uploaded, tally(1, 13));
    assert_eq!(
        remote.legacy()[PLAN],
        V2.as_bytes(),
        "the legacy tree is left alone"
    );
}

#[test]
fn a_copy_without_a_hash_is_checked_by_its_source_time() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    a.write(PLAN, V1, T0);
    remote.seed_legacy_unhashed(PLAN, V1.as_bytes(), T0);
    copy_held(&mut a, &remote);

    remote.seed_legacy_unhashed(PLAN, V2.as_bytes(), T0 + 1_000);
    remote.release(&object_key(V1));
    a.sync();

    assert!(holds(&remote, V1));
    assert_eq!(progress(&a).uploaded, tally(1, 13));
    assert_eq!(progress(&a).copied_by_time, tally(0, 0));
}

#[test]
fn the_legacy_listing_never_blocks_a_step() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 3);
    remote.hold("legacy:");

    wait_until(|| {
        step(&mut a)
            .transfers
            .iter()
            .any(|transfer| !transfer.upload && transfer.label.contains("legacy"))
    });
    for _ in 0..5 {
        assert!(!step(&mut a).settled, "the listing still runs");
    }
    assert_eq!(remote.counts().copies, 0);
    assert_eq!(remote.counts().object_puts, 0);
    assert_eq!(progress(&a).listed, None);

    // A stop is answered at once: the listing is cancelled, not waited for.
    a.engine.shutdown();
    remote.release("legacy:");
    a.sync();

    assert_eq!(remote.counts().copies, 3);
    assert_eq!(remote.counts().object_puts, 0);
    assert_eq!(
        remote.counts().legacy_lists,
        2,
        "the cancelled listing ran again"
    );
    assert_eq!(progress(&a).listed, Some(3));
}

#[test]
fn a_failed_listing_is_tried_again_without_failing_a_step() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 3);
    remote.fail_jobs("legacy:", 1);

    // The failed listing leaves its slot without failing the step.
    wait_until(|| {
        let report = a.engine.step(&Work::all()).expect("no step fails");
        remote.counts().legacy_lists == 1 && !report.transfers.iter().any(|t| !t.upload)
    });
    assert_eq!(progress(&a).listed, None);
    a.clock.advance(60_000);
    a.sync();

    assert_eq!(remote.counts().legacy_lists, 2);
    assert_eq!(remote.counts().copies, 3);
    assert_eq!(progress(&a).state, GenesisState::Done);
}

#[test]
fn an_unreadable_root_does_not_end_genesis() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 2);
    let root = a.root();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).expect("lock the root");

    let settled = a.engine.run_until_settled(&Work::all(), LIVENESS);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).expect("unlock the root");

    settled.expect("the pass settles");
    assert_eq!(
        progress(&a).state,
        GenesisState::Running,
        "nothing was captured"
    );
    a.sync();
    assert_eq!(progress(&a).state, GenesisState::Done);
    assert_eq!(remote.counts().copies, 2);
    assert_eq!(remote.counts().object_puts, 0);
}
