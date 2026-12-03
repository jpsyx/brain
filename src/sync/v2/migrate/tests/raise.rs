//! Each raise keeps the manifest it found (M7.6 B3, spec 2.2): a first
//! raise keeps a copy, raises, then saves it in the store (C21); a re-raise
//! refreshes the store's copy and the kept copy before it raises.

use brain_sync::testing::MemoryRemote;

use super::recording::Recording;
use super::{ID, id, legacy_manifest, legacy_remote, put, remote_manifest, store_copy};
use crate::startup_migration::SYNC_ENGINE_VERSION;
use crate::sync::v2::migrate::manifest::{Raise, ensure_raised, save_if_absent};
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};

const RAISE: &str = "legacy:.config/workspace.json";

/// The fixture's legacy manifest with its minimum set to `minimum`.
fn with_minimum(minimum: &str) -> Vec<u8> {
    String::from_utf8(legacy_manifest(ID))
        .expect("UTF-8")
        .replace("0.108.3", minimum)
        .into_bytes()
}

fn requires_engine(bytes: &[u8]) -> bool {
    crate::workspace::WorkspaceManifest::parse(bytes, env!("CARGO_PKG_VERSION"))
        .is_ok_and(|manifest| manifest.requires_at_least(SYNC_ENGINE_VERSION))
}

/// A remote raised once from the fixture's manifest, then lowered to
/// minimum 0.111.0 as a downgrade and a hand edit would leave it.
fn raised_then_lowered(state: &std::path::Path) -> (MemoryRemote, Vec<u8>) {
    let memory = legacy_remote(&legacy_manifest(ID));
    assert_eq!(
        ensure_raised(&memory, state, id()).expect("the first raise"),
        Raise::Raised
    );
    let lowered = with_minimum("0.111.0");
    memory.seed_legacy(WORKSPACE_MANIFEST, &lowered, 1_763_500_000_000);
    (memory, lowered)
}

#[test]
fn a_first_raise_saves_the_copy_after_raising() {
    let original = legacy_manifest(ID);
    let memory = legacy_remote(&original);
    let state = tempfile::tempdir().expect("a state directory");
    let remote = Recording::new(&memory, state.path());

    assert_eq!(
        ensure_raised(&remote, state.path(), id()).expect("raised"),
        Raise::Raised
    );

    let writes = remote.writes();
    let keys: Vec<&str> = writes.iter().map(|written| written.key.as_str()).collect();
    assert_eq!(keys, [RAISE, LEGACY_MANIFEST]);
    assert_eq!(
        writes[0].kept.as_deref(),
        Some(original.as_slice()),
        "kept before the raise"
    );
    assert!(
        requires_engine(&writes[1].manifest),
        "nothing under the store before the raise (C21)"
    );
    assert_eq!(store_copy(&memory), Some(original));
}

#[test]
fn a_re_raise_refreshes_both_copies_before_raising() {
    let state = tempfile::tempdir().expect("a state directory");
    let (memory, lowered) = raised_then_lowered(state.path());
    let remote = Recording::new(&memory, state.path());

    assert_eq!(
        ensure_raised(&remote, state.path(), id()).expect("raised again"),
        Raise::Raised
    );

    let writes = remote.writes();
    let keys: Vec<&str> = writes.iter().map(|written| written.key.as_str()).collect();
    assert_eq!(keys, [LEGACY_MANIFEST, RAISE], "the store's copy first");
    assert_eq!(
        writes[0].manifest, lowered,
        "saved while the remote was still unraised"
    );
    assert_eq!(
        writes[1].kept.as_deref(),
        Some(lowered.as_slice()),
        "kept before the raise"
    );
    assert_eq!(store_copy(&memory), Some(lowered.clone()));
    assert_eq!(
        std::fs::read(state.path().join(LEGACY_MANIFEST)).expect("the kept copy"),
        lowered
    );
    assert_eq!(
        remote_manifest(&memory).minimum_brain_version(),
        SYNC_ENGINE_VERSION
    );
}

#[test]
fn a_re_raise_that_fails_leaves_nothing_to_restore() {
    let state = tempfile::tempdir().expect("a state directory");
    let (memory, lowered) = raised_then_lowered(state.path());
    let remote = Recording::new(&memory, state.path()).failing_raise();

    ensure_raised(&remote, state.path(), id()).expect_err("the raise is refused");

    // The saved copy equals the unraised remote, which `down` never writes.
    assert_eq!(store_copy(&memory), Some(lowered.clone()));
    assert_eq!(memory.legacy()[WORKSPACE_MANIFEST], lowered);
    assert!(!requires_engine(&lowered));
}

#[test]
fn an_already_raised_manifest_writes_no_copy() {
    let memory = legacy_remote(&with_minimum(SYNC_ENGINE_VERSION));
    let state = tempfile::tempdir().expect("a state directory");
    let remote = Recording::new(&memory, state.path());

    let raise = ensure_raised(&remote, state.path(), id()).expect("checked");

    assert!(matches!(raise, Raise::Already { .. }), "{raise:?}");
    assert_eq!(remote.writes(), Vec::new());
    assert!(!state.path().join(LEGACY_MANIFEST).exists());
}

#[test]
fn genesis_recovery_never_replaces_a_saved_copy() {
    let state = tempfile::tempdir().expect("a state directory");
    let memory = legacy_remote(&legacy_manifest(ID));
    ensure_raised(&memory, state.path(), id()).expect("the first raise");
    // Another Mac raised since and saved a fresher copy; this Mac's kept
    // copy is the older one.
    let fresher = with_minimum("0.111.0");
    put(&memory, LEGACY_MANIFEST, &fresher);

    save_if_absent(&memory, &state.path().join(LEGACY_MANIFEST)).expect("nothing to save");

    assert_eq!(store_copy(&memory), Some(fresher));
}
