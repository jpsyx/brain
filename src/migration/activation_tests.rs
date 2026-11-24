use std::cell::RefCell;

use super::{FinalSync, activate_with, final_sync};
use crate::sync::v2::quiet::testing::hold_legacy_sync_at;

const WORKSPACE_ID: &str = "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b";

fn id() -> crate::workspace::WorkspaceId {
    crate::workspace::WorkspaceId::parse(WORKSPACE_ID).expect("a UUID")
}

fn paths(home: &std::path::Path) -> crate::workspace::WorkspacePaths {
    crate::workspace::WorkspacePaths::new(home, id())
}

fn block(json: &str) -> crate::sync::config::SyncConfig {
    serde_json::from_str(json).expect("a sync block")
}

#[test]
fn a_v2_activation_stops_the_runner_and_takes_no_sync_lock() {
    let home = tempfile::tempdir().expect("a home");
    let paths = paths(home.path());
    let _legacy = hold_legacy_sync_at(&paths, id());
    let steps = RefCell::new(Vec::new());

    let result = activate_with(
        &paths,
        false,
        || {
            steps.borrow_mut().push("stop");
            Ok(())
        },
        || {
            steps.borrow_mut().push("activate");
            Ok(7)
        },
    );

    assert_eq!(result.expect("activated"), 7);
    assert_eq!(*steps.borrow(), ["stop", "activate"]);
}

#[test]
fn a_legacy_activation_still_needs_the_sync_lock() {
    let home = tempfile::tempdir().expect("a home");
    let paths = paths(home.path());
    let _legacy = hold_legacy_sync_at(&paths, id());
    let steps = RefCell::new(Vec::new());

    let error = activate_with(
        &paths,
        true,
        || {
            steps.borrow_mut().push("stop");
            Ok(())
        },
        || {
            steps.borrow_mut().push("activate");
            Ok(())
        },
    )
    .expect_err("the lock is held");

    assert!(error.to_string().contains("another sync owns"), "{error:#}");
    assert!(steps.borrow().is_empty());
}

#[test]
fn the_final_sync_follows_the_workspace_protocol() {
    assert_eq!(final_sync(&block("{}")), FinalSync::Legacy);
    assert_eq!(final_sync(&block(r#"{"protocol":1}"#)), FinalSync::Legacy);
    assert_eq!(final_sync(&block(r#"{"protocol":2}"#)), FinalSync::Engine);
}
