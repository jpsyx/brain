//! The legacy manifest raised again after a rollback (plan unit M6.2, unit
//! review, C21): every runner start, whatever its mode, makes the legacy
//! remote manifest require the new engine before the engine opens, and a
//! genesis that a rollback interrupted lists the legacy tree again. With a
//! real engine on the in-memory remote.

use std::path::Path;
use std::time::{Duration, Instant};

use brain_sync::genesis::{GenesisState, progress};
use brain_sync::testing::MemoryRemote;
use brain_sync::{Digest, Engine, EngineConfig, SystemClock, Work, layout};
use sha2::{Digest as _, Sha256};

use super::{ID, id, legacy_manifest, legacy_remote, prepare, remote_manifest, store_copy};
use crate::startup_migration::SYNC_ENGINE_VERSION;
use crate::sync::v2::remote::WORKSPACE_MANIFEST;

/// The note `legacy_remote` holds, at the same path in the workspace.
const NOTE: &[u8] = b"a note\n";
const LIMIT: Duration = Duration::from_secs(30);

fn open(dir: &Path, remote: &MemoryRemote, legacy_reuse: bool) -> Engine {
    let config = EngineConfig {
        workspace: brain_sync::WorkspaceId(uuid::Uuid::parse_str(ID).expect("a UUID")),
        root: dir.join("root"),
        state_dir: dir.join("state"),
        staging_dir: dir.join("staging"),
        hardware: "hw-a".to_owned(),
        actor: "member".to_owned(),
        excludes: Vec::new(),
        max_size: None,
        max_delete_percent: brain_sync::config::DEFAULT_MAX_DELETE_PERCENT,
        large_threshold: brain_sync::config::DEFAULT_LARGE_THRESHOLD,
        legacy_reuse,
        join_base: None,
        log: brain_sync::log::noop_sink(),
    };
    Engine::open(
        config,
        Box::new(remote.clone()),
        Vec::new(),
        Box::new(SystemClock),
    )
    .expect("the engine opens")
}

/// A workspace whose note the legacy tree holds too.
fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a Mac");
    std::fs::create_dir_all(dir.path().join("root/notes")).expect("the root");
    std::fs::write(dir.path().join("root/notes/a.md"), NOTE).expect("the note");
    dir
}

fn genesis_state(dir: &Path) -> Option<GenesisState> {
    progress(&dir.join("state"))
        .expect("the progress")
        .map(|progress| progress.state)
}

#[test]
fn every_start_raises_a_lowered_manifest_again() {
    let original = legacy_manifest(ID);
    let remote = legacy_remote(&original);
    let dir = workspace();
    let state = dir.path().join("state");
    assert!(prepare(&remote, &state, id(), "family").expect("genesis"));
    let mut engine = open(dir.path(), &remote, true);
    engine
        .run_until_settled(&Work::all(), LIMIT)
        .expect("genesis settles");
    drop(engine);
    assert_eq!(genesis_state(dir.path()), Some(GenesisState::Done));

    // A downgrade put the original manifest back; then Brain is upgraded.
    remote.seed_legacy(WORKSPACE_MANIFEST, &original, 1_763_500_000_000);
    let reuse = prepare(&remote, &state, id(), "family").expect("an ordinary start");

    assert!(!reuse);
    assert_eq!(
        remote_manifest(&remote).minimum_brain_version(),
        SYNC_ENGINE_VERSION
    );
    assert_eq!(store_copy(&remote), Some(original));
}

#[test]
fn a_rollback_during_a_genesis_drops_its_stale_listing() {
    let original = legacy_manifest(ID);
    let remote = legacy_remote(&original);
    let dir = workspace();
    let state = dir.path().join("state");
    assert!(prepare(&remote, &state, id(), "family").expect("genesis"));
    let held = layout::object(&Digest(Sha256::digest(NOTE).into()));
    remote.hold(&held);
    let mut engine = open(dir.path(), &remote, true);
    let deadline = Instant::now() + LIMIT;
    while progress(&state)
        .expect("progress")
        .and_then(|p| p.listed)
        .is_none()
    {
        assert!(Instant::now() < deadline, "the legacy tree is never listed");
        engine.step(&Work::all()).expect("a step");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(engine);
    assert_eq!(genesis_state(dir.path()), Some(GenesisState::Running));

    remote.seed_legacy(WORKSPACE_MANIFEST, &original, 1_763_500_000_000);
    let reuse = prepare(&remote, &state, id(), "family").expect("a resumed genesis");

    assert!(reuse, "the genesis resumes");
    assert_eq!(
        remote_manifest(&remote).minimum_brain_version(),
        SYNC_ENGINE_VERSION
    );
    assert_eq!(
        progress(&state).expect("progress").and_then(|p| p.listed),
        None,
        "the listing taken before the rollback is dropped"
    );
    remote.release(&held);
    let mut engine = open(dir.path(), &remote, false);
    engine
        .run_until_settled(&Work::all(), LIMIT)
        .expect("genesis settles");
    assert_eq!(remote.counts().legacy_lists, 2, "listed again");
    assert_eq!(genesis_state(dir.path()), Some(GenesisState::Done));
}
