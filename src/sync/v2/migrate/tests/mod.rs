//! The runner's mode and genesis, Brain's part (plan unit M6.2), on the
//! engine's in-memory remote with a legacy tree. `rollback.rs` raises the
//! manifest again after a downgrade, with a real engine.

mod raise;
mod recording;
mod rollback;

use brain_sync::genesis::{GenesisState, LedgerState};
use brain_sync::remote::Remote;
use brain_sync::testing::MemoryRemote;

use super::{Mode, from_ledger, from_remote};
use crate::startup_migration::SYNC_ENGINE_VERSION;
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};
use crate::workspace::{WorkspaceId, WorkspaceManifest};

pub(super) const ID: &str = "e806258e-491a-436d-9db4-a5ca9903e0d4";

/// `migrate::prepare` for a workspace whose root is empty: whether the
/// engine opens with legacy reuse.
pub(super) fn prepare(
    remote: &dyn Remote,
    state: &std::path::Path,
    workspace: WorkspaceId,
    name: &str,
) -> anyhow::Result<bool> {
    let root = tempfile::tempdir().expect("a workspace root");
    let baselines = root.path().join("no-baselines");
    super::prepare(remote, root.path(), state, &baselines, workspace, name)
        .map(|prepared| prepared.legacy_reuse)
}
const OTHER: &str = "0f6c2f0a-5b0d-4c8e-9d1a-2b3c4d5e6f70";

pub(super) fn id() -> WorkspaceId {
    WorkspaceId::parse(ID).expect("a workspace UUID")
}

/// A legacy manifest as an older Brain wrote it.
pub(super) fn legacy_manifest(workspace: &str) -> Vec<u8> {
    format!(
        "{{\n  \"schema_version\": 1,\n  \"workspace_id\": \"{workspace}\",\n  \"receiver_ingress_id\": \"7a0c1d2e-3f40-4152-8637-48596a7b8c9d\",\n  \"minimum_brain_version\": \"0.108.3\"\n}}\n"
    )
    .into_bytes()
}

pub(super) fn legacy_remote(manifest: &[u8]) -> MemoryRemote {
    let remote = MemoryRemote::new();
    remote.seed_legacy(WORKSPACE_MANIFEST, manifest, 1_763_500_000_000);
    remote.seed_legacy("notes/a.md", b"a note\n", 1_763_500_000_000);
    remote
}

pub(super) fn store_copy(remote: &MemoryRemote) -> Option<Vec<u8>> {
    remote.object(LEGACY_MANIFEST)
}

pub(super) fn remote_manifest(remote: &MemoryRemote) -> WorkspaceManifest {
    let bytes = remote.legacy()[WORKSPACE_MANIFEST].clone();
    WorkspaceManifest::parse(&bytes, env!("CARGO_PKG_VERSION")).expect("a valid manifest")
}

#[test]
fn the_ledger_decides_before_the_remote() {
    let state = |contacted, genesis| LedgerState { contacted, genesis };
    assert_eq!(
        from_ledger(&state(false, GenesisState::Running)),
        Some(Mode::Resume)
    );
    assert_eq!(
        from_ledger(&state(true, GenesisState::Running)),
        Some(Mode::Resume)
    );
    assert_eq!(
        from_ledger(&state(true, GenesisState::Done)),
        Some(Mode::Ordinary)
    );
    assert_eq!(
        from_ledger(&state(true, GenesisState::None)),
        Some(Mode::Ordinary)
    );
    assert_eq!(from_ledger(&state(false, GenesisState::None)), None);
}

#[test]
fn a_first_contact_takes_its_mode_from_the_remote() {
    assert_eq!(from_remote(false, true), Mode::Genesis);
    assert_eq!(from_remote(false, false), Mode::Fresh);
    assert_eq!(from_remote(true, true), Mode::Join);
    assert_eq!(from_remote(true, false), Mode::Join);
}

#[test]
fn genesis_keeps_raises_and_saves_the_legacy_manifest() {
    let original = legacy_manifest(ID);
    let remote = legacy_remote(&original);
    let state = tempfile::tempdir().expect("a state directory");

    let reuse = prepare(&remote, state.path(), id(), "family").expect("genesis prepares");

    assert!(reuse, "the engine opens with legacy reuse");
    assert_eq!(
        std::fs::read(state.path().join(LEGACY_MANIFEST)).expect("the kept copy"),
        original
    );
    assert_eq!(store_copy(&remote), Some(original));
    let raised = remote_manifest(&remote);
    assert_eq!(raised.minimum_brain_version(), SYNC_ENGINE_VERSION);
    assert_eq!(raised.workspace_id(), id());
    let mut legacy = remote.legacy();
    legacy.remove(WORKSPACE_MANIFEST);
    assert_eq!(
        legacy.into_keys().collect::<Vec<_>>(),
        vec!["notes/a.md".to_owned()],
        "nothing else in the legacy tree changes"
    );
}

#[test]
fn a_raised_manifest_resumes_from_the_kept_copy() {
    let original = legacy_manifest(ID);
    let remote = legacy_remote(&original);
    let state = tempfile::tempdir().expect("a state directory");
    assert!(prepare(&remote, state.path(), id(), "family").expect("the first attempt"));
    remote.remove(LEGACY_MANIFEST);
    let raised = remote.legacy()[WORKSPACE_MANIFEST].clone();

    assert!(prepare(&remote, state.path(), id(), "family").expect("a later attempt"));

    assert_eq!(store_copy(&remote), Some(original.clone()));
    assert_eq!(remote.legacy()[WORKSPACE_MANIFEST], raised);
    assert_eq!(
        std::fs::read(state.path().join(LEGACY_MANIFEST)).expect("the kept copy"),
        original
    );
}

#[test]
fn a_lost_kept_copy_is_taken_from_the_store() {
    let original = legacy_manifest(ID);
    let remote = legacy_remote(&original);
    let first = tempfile::tempdir().expect("a state directory");
    assert!(prepare(&remote, first.path(), id(), "family").expect("the first attempt"));
    let raised = remote.legacy()[WORKSPACE_MANIFEST].clone();
    let lost = tempfile::tempdir().expect("another state directory");

    assert!(prepare(&remote, lost.path(), id(), "family").expect("a later attempt"));

    assert_eq!(
        std::fs::read(lost.path().join(LEGACY_MANIFEST)).expect("the kept copy"),
        original
    );
    assert_eq!(remote.legacy()[WORKSPACE_MANIFEST], raised, "left alone");
    assert_eq!(store_copy(&remote), Some(original));
}

/// A manifest as this Brain writes it: its minimum already requires the
/// new engine.
fn current_manifest() -> Vec<u8> {
    serde_json::to_vec_pretty(
        &WorkspaceManifest::new(id())
            .with_minimum_brain_version(env!("CARGO_PKG_VERSION"))
            .expect("this version"),
    )
    .expect("JSON")
}

/// `brain sync setup` on an empty bucket writes the manifest with its own
/// version, and maybe its ownership claims: an older Brain already refuses
/// it, and there is no original, so nothing is migrated.
#[test]
fn a_new_setup_without_an_original_builds_a_fresh_store() {
    let current = current_manifest();
    let remote = MemoryRemote::new();
    remote.seed_legacy(WORKSPACE_MANIFEST, &current, 1_763_500_000_000);
    remote.seed_legacy(".config/workspace-claims/a.json", b"{}", 1_763_500_000_000);
    let state = tempfile::tempdir().expect("a state directory");

    let reuse = prepare(&remote, state.path(), id(), "family").expect("a fresh store");

    assert!(!reuse, "no migration: the engine creates a fresh store");
    assert_eq!(
        remote.legacy()[WORKSPACE_MANIFEST],
        current,
        "not rewritten"
    );
    assert_eq!(store_copy(&remote), None, "no original to save");
    assert!(!state.path().join(LEGACY_MANIFEST).exists());
}

/// A populated legacy tree whose manifest was raised by a migration whose
/// original is lost: failing is the only way not to lose the rollback.
#[test]
fn a_populated_legacy_tree_without_an_original_fails_clearly() {
    let current = current_manifest();
    let remote = legacy_remote(&current);
    let state = tempfile::tempdir().expect("a state directory");

    let error = prepare(&remote, state.path(), id(), "family").expect_err("no original");

    let text = format!("{error:#}");
    assert!(text.contains("already requires"), "{text}");
    assert!(text.contains(LEGACY_MANIFEST), "{text}");
    assert!(
        text.contains("finish the migration on the Mac that started it"),
        "{text}"
    );
    assert_eq!(remote.legacy()[WORKSPACE_MANIFEST], current, "left alone");
    assert_eq!(store_copy(&remote), None);
}

#[test]
fn a_manifest_of_another_workspace_is_refused_and_left_alone() {
    let theirs = legacy_manifest(OTHER);
    let remote = legacy_remote(&theirs);
    let state = tempfile::tempdir().expect("a state directory");

    let error = prepare(&remote, state.path(), id(), "family").expect_err("another workspace");

    assert!(format!("{error:#}").contains(OTHER), "{error:#}");
    assert_eq!(remote.legacy()[WORKSPACE_MANIFEST], theirs);
    assert_eq!(store_copy(&remote), None);
    assert!(!state.path().join(LEGACY_MANIFEST).exists());
}

#[test]
fn a_store_or_an_empty_legacy_tree_prepares_nothing() {
    let state = tempfile::tempdir().expect("a state directory");
    let fresh = MemoryRemote::new();
    assert!(!prepare(&fresh, state.path(), id(), "family").expect("a fresh store"));
    assert!(fresh.keys().is_empty() && fresh.legacy().is_empty());

    let joined = legacy_remote(&legacy_manifest(ID));
    put(&joined, brain_sync::layout::FORMAT, b"{}");
    assert!(!prepare(&joined, state.path(), id(), "family").expect("a join"));
    assert_eq!(
        remote_manifest(&joined).minimum_brain_version(),
        SYNC_ENGINE_VERSION,
        "a join raises the legacy manifest too"
    );
    assert_eq!(store_copy(&joined), Some(legacy_manifest(ID)));
}

/// Writes `bytes` at `key` in the store.
pub(super) fn put(remote: &MemoryRemote, key: &str, bytes: &[u8]) {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let src = dir.path().join("put");
    std::fs::write(&src, bytes).expect("a file");
    let job = remote
        .start_put(&src, key, brain_sync::PutMode::Overwrite)
        .expect("a put");
    assert_eq!(remote.job(job), Ok(brain_sync::JobState::Done));
}

/// Both a genesis and a join tidy the legacy conflict copies before the
/// engine opens, and the cleanup writes nothing to the remote.
#[test]
fn a_genesis_and_a_join_tidy_legacy_copies_first() {
    let joined = legacy_remote(&legacy_manifest(ID));
    put(&joined, brain_sync::layout::FORMAT, b"{}");
    for remote in [legacy_remote(&legacy_manifest(ID)), joined] {
        let root = tempfile::tempdir().expect("a workspace root");
        let state = tempfile::tempdir().expect("a state directory");
        std::fs::write(root.path().join("a.md"), b"a note\n").expect("an original");
        let copy = root.path().join("a (conflict mac-b 2026-10-01).md");
        std::fs::write(&copy, b"a note\n").expect("an identical copy");
        let other = root.path().join("b (conflict mac-b 2026-10-01).md");
        std::fs::write(&other, b"no original\n").expect("a copy without an original");

        let baselines = root.path().join("no-baselines");
        super::prepare(
            &remote,
            root.path(),
            state.path(),
            &baselines,
            id(),
            "family",
        )
        .expect("prepared");

        assert!(!copy.exists(), "the identical copy is removed");
        assert!(other.is_file(), "the other copy is kept");
        assert_eq!(
            super::legacy_copies::read(state.path())
                .expect("the record")
                .map(|tidied| tidied.removed),
            Some(1)
        );
        assert!(
            !remote
                .legacy()
                .keys()
                .chain(remote.keys().iter())
                .any(|key| key.contains("(conflict ")),
            "the cleanup writes nothing to the remote"
        );
    }
}

/// The runner rewrites the migration report for a genesis and a join, and
/// not for a fresh store, where none can start.
#[test]
fn a_join_reports_and_a_fresh_store_does_not() {
    let root = tempfile::tempdir().expect("a workspace root");
    let report = |remote: &MemoryRemote| {
        let state = tempfile::tempdir().expect("a state directory");
        let baselines = root.path().join("no-baselines");
        super::prepare(
            remote,
            root.path(),
            state.path(),
            &baselines,
            id(),
            "family",
        )
        .expect("prepared")
    };
    let joined = legacy_remote(&legacy_manifest(ID));
    put(&joined, brain_sync::layout::FORMAT, b"{}");
    assert_eq!(
        report(&joined),
        super::Prepared {
            legacy_reuse: false,
            join_base: None,
            report: true
        }
    );
    assert_eq!(
        report(&legacy_remote(&legacy_manifest(ID))),
        super::Prepared {
            legacy_reuse: true,
            join_base: None,
            report: true
        }
    );
    assert_eq!(
        report(&MemoryRemote::new()),
        super::Prepared {
            legacy_reuse: false,
            join_base: None,
            report: false
        }
    );
}

/// A join merges its tables against the legacy engine's baselines, staged
/// in the state directory; a later start of an unfinished join finds them.
#[test]
fn a_join_stages_the_legacy_baselines() {
    let root = tempfile::tempdir().expect("a workspace root");
    let state = tempfile::tempdir().expect("a state directory");
    let baselines = root.path().join("baselines");
    std::fs::create_dir_all(&baselines).expect("the baselines");
    std::fs::write(baselines.join("tasks.csv"), "base\n").expect("a baseline");
    let joined = legacy_remote(&legacy_manifest(ID));
    put(&joined, brain_sync::layout::FORMAT, b"{}");

    let prepared = super::prepare(
        &joined,
        root.path(),
        state.path(),
        &baselines,
        id(),
        "family",
    )
    .expect("prepared");

    let base = prepared.join_base.expect("a staged base");
    assert_eq!(
        std::fs::read(base.join("tasks/tasks.csv")).expect("the staged baseline"),
        b"base\n"
    );
    assert!(prepared.report && !prepared.legacy_reuse);
}
