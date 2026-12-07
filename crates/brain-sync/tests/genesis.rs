//! Genesis with server-side reuse (plan unit M6.2, design 5 and D6): the
//! first runner on the first Mac builds the store from a legacy-synced
//! bucket, copying each object the legacy tree already holds instead of
//! uploading it. Most tests run on the in-memory remote with a legacy
//! namespace; the last two run through an rclone daemon on a local
//! directory. The large threshold is 1 KiB, and tests wait for conditions,
//! never for time.

mod support;

use std::collections::BTreeMap;
use std::path::Path;

use brain_sync::genesis::{self, GenesisState};
use brain_sync::ledger::GenesisPhase;
use brain_sync::remote::Remote;
use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon, find_rclone};
use brain_sync::testing::MemoryRemote;
use brain_sync::{Digest, Work, layout};
use sha2::{Digest as _, Sha256};
use support::genesis::{first_mac, holds, mirrored_notes, note, progress, table, tally};
use support::lagging::{cursor, far_ahead};
use support::replica::{Replica, T0, fetch, upload, wait_until, workspace};
use support::slots::{large, object_key, step};
use support::tables::{TABLE, base, fields};

#[test]
fn identical_legacy_files_are_copied_not_uploaded() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 50);

    a.sync();

    let counts = remote.counts();
    assert_eq!(counts.copies, 50);
    assert_eq!(counts.object_puts, 0);
    assert!((0..50).all(|n| holds(&remote, &note(n).1)));
    let done = progress(&a);
    assert_eq!(done.state, GenesisState::Done);
    assert_eq!(done.copied_by_hash.files, 50);
    assert_eq!(done.copied_by_time, tally(0, 0));
    assert_eq!(done.uploaded, tally(0, 0));
    assert_eq!(done.files.files, 50);
    assert!(done.finished_ms.is_some());

    let mut b = Replica::new(Box::new(remote), workspace(1), "hw-b");
    b.sync();
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn a_file_that_differs_from_its_legacy_copy_is_uploaded() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    a.write("same.md", "the same text\n", T0);
    remote.seed_legacy("same.md", b"the same text\n", T0);
    a.write("edited.md", "the new text\n", T0);
    remote.seed_legacy("edited.md", b"the old text\n", T0);

    a.sync();

    assert_eq!(remote.counts().copies, 1);
    assert_eq!(remote.counts().object_puts, 1);
    assert!(holds(&remote, "the same text\n"));
    assert!(holds(&remote, "the new text\n"));
    let done = progress(&a);
    assert_eq!(done.copied_by_hash, tally(1, 14));
    assert_eq!(done.uploaded, tally(1, 13));
}

#[test]
fn an_entry_without_a_hash_matches_by_size_and_time() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    a.write("timed.md", "same time\n", T0);
    remote.seed_legacy_unhashed("timed.md", b"same time\n", T0);
    a.write("moved.md", "a later edit\n", T0 + 5_000);
    remote.seed_legacy_unhashed("moved.md", b"a later edit\n", T0);

    a.sync();

    assert_eq!(remote.counts().copies, 1);
    assert_eq!(remote.counts().object_puts, 1);
    assert!(holds(&remote, "same time\n") && holds(&remote, "a later edit\n"));
    let done = progress(&a);
    assert_eq!(done.copied_by_time, tally(1, 10));
    assert_eq!(done.copied_by_hash, tally(0, 0));
    assert_eq!(done.uploaded, tally(1, 13));
}

#[test]
fn a_failed_copy_falls_back_to_an_upload() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 2);
    remote.fail_copies(1);

    a.sync();

    assert_eq!(remote.counts().copies, 1);
    assert_eq!(remote.counts().object_puts, 1);
    assert!(holds(&remote, &note(0).1) && holds(&remote, &note(1).1));
    let done = progress(&a);
    assert_eq!(done.state, GenesisState::Done);
    assert_eq!(done.copied_by_hash.files + done.uploaded.files, 2);
}

#[test]
fn tables_and_small_files_publish_while_a_large_copy_is_held() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    let big = large("big");
    a.write("big.bin", &big, T0);
    remote.seed_legacy("big.bin", big.as_bytes(), T0);
    a.write("small.md", "small\n", T0);
    remote.seed_legacy("small.md", b"small\n", T0);
    a.write(TABLE, &base(), T0);
    remote.hold(&object_key(&big));

    wait_until(|| {
        step(&mut a);
        a.engine.ledger().outbox().expect("the outbox").len() == 1
    });

    assert!(holds(&remote, "small\n"), "the small file is in the store");
    assert!(!holds(&remote, &big), "the large copy is still held");
    let mut b = Replica::with_tables(Box::new(remote.clone()), workspace(1), "hw-b", table());
    b.sync();
    assert_eq!(b.read("small.md").as_deref(), Some("small\n"));
    assert_eq!(fields(&b), fields(&a), "the table reached the store");
    assert_eq!(progress(&a).state, GenesisState::Running);

    remote.release(&object_key(&big));
    a.sync();
    assert_eq!(remote.counts().copies, 2);
    assert_eq!(remote.counts().object_puts, 0);
    assert!(holds(&remote, &big));
    assert_eq!(progress(&a).state, GenesisState::Done);
}

#[test]
fn genesis_resumes_after_a_crash_without_repeating_copies() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 50);
    wait_until(|| {
        a.engine.step(&Work::all()).expect("a step");
        remote.counts().copies >= 25
    });
    let copied = remote.counts().copies;
    assert!(copied < 50, "the crash comes half way");

    // A crash: the engine is gone without cancelling its jobs.
    a.reopen(Box::new(remote.clone()));
    a.sync();

    let counts = remote.counts();
    assert_eq!(counts.copies, 50, "the second run copied only the rest");
    assert_eq!(counts.object_puts, 0);
    assert_eq!(counts.legacy_lists, 1, "the listing is kept");
    assert!((0..50).all(|n| holds(&remote, &note(n).1)));
    let done = progress(&a);
    assert_eq!(done.state, GenesisState::Done);
    assert_eq!(done.copied_by_hash.files, 50);
}

#[test]
fn the_legacy_namespace_is_not_modified() {
    let remote = MemoryRemote::new();
    let mut a = first_mac(Box::new(remote.clone()));
    mirrored_notes(&a, &remote, 5);
    a.write("edited.md", "the new text\n", T0);
    remote.seed_legacy("edited.md", b"the old text\n", T0);
    remote.seed_legacy_unhashed("timed.md", b"same time\n", T0);
    a.write("timed.md", "same time\n", T0);
    remote.seed_legacy("only-in-legacy.md", b"gone locally\n", T0);
    let before: BTreeMap<String, Vec<u8>> = remote.legacy();

    a.sync();

    assert_eq!(remote.legacy(), before);
}

#[test]
fn a_ledger_that_already_made_contact_never_starts_a_genesis() {
    let remote = MemoryRemote::new();
    let mut a = Replica::new(Box::new(remote.clone()), workspace(1), "hw-a");
    a.sync();
    mirrored_notes(&a, &remote, 3);

    a.reopen_with(Box::new(remote.clone()), |config| {
        config.legacy_reuse = true;
    });
    a.sync();

    assert_eq!(remote.counts().copies, 0);
    assert_eq!(remote.counts().legacy_lists, 0);
    assert!(
        genesis::progress(&a.dir.path().join("state"))
            .expect("read the progress")
            .is_none()
    );
}

#[test]
fn a_genesis_that_ends_while_it_lists_never_keeps_the_listing_slot() {
    let remote = MemoryRemote::new();
    let mut b = first_mac(Box::new(remote.clone()));
    mirrored_notes(&b, &remote, 2);
    remote.hold("legacy:");
    // Repair uploads the blobs genesis holds back for its listing, so the
    // outbox empties and genesis ends with the listing still running.
    b.engine.request_repair();
    wait_until(|| {
        b.engine.step(&Work::all()).expect("a step");
        b.engine.ledger().genesis_phase().expect("read the phase") == Some(GenesisPhase::Done)
    });

    let a = far_ahead(&remote, "hw-x");
    let a_stream = a.engine.ledger().stream();
    remote.release("legacy:");
    wait_until(|| {
        b.engine.step(&Work::all()).expect("a step");
        cursor(&b, a_stream) == 70
    });
    b.sync();
    assert_eq!(b.read("n69.md").as_deref(), Some("69\n"));
}

// Through an rclone daemon on a local directory: the legacy tree is the
// directory, the store its `brain-sync-v2` subdirectory.

fn local_daemon(remote_dir: &Path, state: &Path) -> Option<RcloneDaemon> {
    let Some(rclone) = find_rclone() else {
        eprintln!("skipping: rclone not on PATH");
        return None;
    };
    std::fs::create_dir_all(remote_dir).expect("the remote directory");
    let legacy = remote_dir.to_str().expect("a UTF-8 directory").to_owned();
    let spec = DaemonSpec {
        rclone,
        env: Vec::new(),
        fs: format!("{legacy}/brain-sync-v2"),
        legacy_fs: Some(legacy),
        state_dir: state.to_path_buf(),
        log: brain_sync::log::noop_sink(),
    };
    Some(RcloneDaemon::start(spec).expect("start the rclone daemon"))
}

fn object_file(remote_dir: &Path, content: &str) -> std::path::PathBuf {
    let digest = Digest(Sha256::digest(content.as_bytes()).into());
    remote_dir
        .join("brain-sync-v2")
        .join(layout::object(&digest))
}

#[test]
fn genesis_through_a_daemon_copies_by_hash_and_lists_only_the_legacy_tree() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let remote_dir = dir.path().join("remote");
    let Some(daemon) = local_daemon(&remote_dir, &dir.path().join("daemon")) else {
        return;
    };
    let mut a = first_mac(Box::new(daemon));
    for n in 0..5 {
        let (path, text) = note(n);
        a.write(&path, &text, T0);
        let legacy = remote_dir.join(&path);
        std::fs::create_dir_all(legacy.parent().expect("a parent")).expect("a directory");
        std::fs::write(legacy, &text).expect("a legacy file");
    }

    a.sync();

    let done = progress(&a);
    assert_eq!(done.state, GenesisState::Done);
    assert_eq!(done.copied_by_hash.files, 5, "{done:?}");
    assert_eq!(done.uploaded, tally(0, 0));
    assert_eq!(done.listed, Some(5), "the store's own keys are not listed");
    for n in 0..5 {
        let (path, text) = note(n);
        assert_eq!(
            std::fs::read_to_string(object_file(&remote_dir, &text)).expect("an object"),
            text
        );
        assert_eq!(
            std::fs::read_to_string(remote_dir.join(path)).expect("legacy"),
            text
        );
    }
}

#[test]
fn the_daemon_reads_and_writes_the_legacy_tree() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let remote_dir = dir.path().join("remote");
    let Some(daemon) = local_daemon(&remote_dir, &dir.path().join("daemon")) else {
        return;
    };
    let manifest = ".config/workspace.json";
    assert_eq!(daemon.stat_legacy(manifest).expect("stat"), None);

    let src = dir.path().join("manifest");
    std::fs::write(&src, b"{\"v\":1}\n").expect("a file");
    let job = daemon.start_put_legacy(&src, manifest).expect("a put");
    wait_for(&daemon, job);
    let entry = daemon
        .stat_legacy(manifest)
        .expect("stat")
        .expect("present");
    assert_eq!(entry.size, 8);
    assert_eq!(
        std::fs::read(remote_dir.join(manifest)).expect("written"),
        b"{\"v\":1}\n"
    );

    let dest = dir.path().join("fetched");
    let job = daemon.start_get_legacy(manifest, &dest).expect("a get");
    wait_for(&daemon, job);
    assert_eq!(std::fs::read(&dest).expect("fetched"), b"{\"v\":1}\n");

    upload(&daemon, "format.json", b"{}");
    let job = daemon.start_list_legacy().expect("a listing");
    wait_for(&daemon, job);
    let listed = daemon.legacy_listing(job).expect("the listing");
    let keys: Vec<&str> = listed.iter().map(|entry| entry.key.as_str()).collect();
    assert_eq!(keys, vec![manifest], "the store is left out");
    assert!(listed[0].sha1.is_some(), "a local remote has SHA-1");

    let job = daemon
        .start_copy_from_legacy(manifest, "objects/aa/copied")
        .expect("a copy");
    wait_for(&daemon, job);
    assert_eq!(fetch(&daemon, "objects/aa/copied"), b"{\"v\":1}\n");
}

fn wait_for(remote: &dyn Remote, job: brain_sync::JobId) {
    wait_until(|| match remote.job(job).expect("poll a job") {
        brain_sync::JobState::Running { .. } => false,
        brain_sync::JobState::Done => true,
        brain_sync::JobState::Failed(text) => panic!("the job failed: {text}"),
    });
}
