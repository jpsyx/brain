use std::path::PathBuf;

use brain_sync::config::{DEFAULT_LARGE_THRESHOLD, DEFAULT_MAX_DELETE_PERCENT};
use brain_sync::ledger::Board;

use super::*;

fn rules(root: &Path) -> SkipRules {
    SkipRules::new(&EngineConfig {
        workspace: brain_sync::WorkspaceId(uuid::Uuid::from_u128(1)),
        root: root.to_path_buf(),
        state_dir: PathBuf::from("/state"),
        staging_dir: PathBuf::from("/state/staging"),
        hardware: "hw".to_owned(),
        actor: "member".to_owned(),
        excludes: vec![".git/**".to_owned(), "node_modules/**".to_owned()],
        max_size: None,
        max_delete_percent: DEFAULT_MAX_DELETE_PERCENT,
        large_threshold: DEFAULT_LARGE_THRESHOLD,
        legacy_reuse: false,
        join_base: None,
        log: brain_sync::log::noop_sink(),
    })
}

fn rel(path: &str) -> RelPath {
    RelPath::new(path).expect("a relative path")
}

#[test]
fn the_watcher_skips_a_skipped_directorys_own_path() {
    let dir = tempfile::tempdir().expect("a root");
    let root = dir.path();
    std::fs::create_dir_all(root.join(".git/objects")).expect(".git");
    std::fs::create_dir_all(root.join("notes")).expect("notes");
    std::fs::write(root.join("notes/a.md"), "a").expect("a note");
    std::fs::write(root.join("node_modules"), "a file, not the directory").expect("a file");
    let rules = rules(root);

    assert!(watch_skips(&rules, root, &rel(".git")));
    assert!(watch_skips(&rules, root, &rel(".git/objects")));
    assert!(watch_skips(&rules, root, &rel(".git/HEAD")));
    assert!(
        watch_skips(&rules, root, &rel("old/.git")),
        "a path already gone is matched as a directory"
    );
    assert!(!watch_skips(&rules, root, &rel("notes")));
    assert!(!watch_skips(&rules, root, &rel("notes/a.md")));
    assert!(
        !watch_skips(&rules, root, &rel("node_modules")),
        "a regular file is matched as a file, as capture matches it"
    );
}

#[test]
fn an_overflow_requests_a_reconcile() {
    let dir = tempfile::tempdir().expect("a state directory");

    request_reconcile(dir.path());

    let rows = Board::open(dir.path())
        .expect("the ledger")
        .open_requests(0)
        .expect("the requests");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, RequestKind::Reconcile.as_str());
}

#[test]
fn a_workspace_on_the_legacy_protocol_has_nothing_to_serve() {
    let home = tempfile::tempdir().expect("a home");
    let workspace = WorkspaceContext::new(
        home.path(),
        crate::workspace::WorkspaceId::new(),
        crate::workspace::WorkspaceName::parse("family").expect("a name"),
        &home.path().join("family"),
        "pablo",
        home.path(),
    )
    .expect("a context");

    run(&workspace, &SyncConfig::default()).expect("nothing to do");

    assert!(!super::super::client::state_dir(&workspace).exists());
}

#[test]
fn a_switched_off_protocol_2_block_takes_no_runner_lock() {
    let home = tempfile::tempdir().expect("a home");
    let workspace = WorkspaceContext::new(
        home.path(),
        crate::workspace::WorkspaceId::new(),
        crate::workspace::WorkspaceName::parse("family").expect("a name"),
        &home.path().join("family"),
        "pablo",
        home.path(),
    )
    .expect("a context");
    let sync: SyncConfig = serde_json::from_value(serde_json::json!({
        "enabled": false, "b2_bucket": "fixture", "protocol": 2
    }))
    .expect("a sync block");

    run(&workspace, &sync).expect("nothing to do");

    assert!(!super::super::client::state_dir(&workspace).exists());
}

#[test]
fn a_second_runner_finds_the_lock_held() {
    let dir = tempfile::tempdir().expect("a state directory");
    let _held = brain_sync::runner::try_lock(dir.path(), "test")
        .expect("the lock")
        .expect("free");

    assert!(
        acquire(dir.path(), &brain_sync::log::noop_sink())
            .expect("a look")
            .is_none()
    );
}
