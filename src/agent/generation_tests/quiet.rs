//! Plan unit M5.6: a workspace on protocol 2 never waits for, or is refused
//! by, the legacy sync. Each test holds the legacy `sync.lock` for its whole
//! length and leaves a `receiving` row in the legacy journal.
use super::*;
use crate::agent::AgentError;
use crate::skills::install_transaction::{InstallIdentity, LockedInstall};
use crate::sync::v2::quiet::testing::{bind_v2, hold_legacy_sync, still_receiving};
use std::time::Duration;

#[test]
fn prepare_launch_succeeds_while_the_legacy_lock_is_held() {
    let home = tempfile::tempdir().unwrap();
    let workspace = workspace(home.path());
    let _v2 = bind_v2(&workspace);
    let _legacy = hold_legacy_sync(&workspace);

    let generation = crate::skills::generation::prepare_launch(&workspace)
        .expect("a launch never waits on the legacy sync");
    assert_ne!(generation.instructions.len(), 0);
}

#[test]
fn render_capabilities_succeeds_while_the_legacy_lock_is_held() {
    let home = tempfile::tempdir().unwrap();
    let workspace = workspace(home.path());
    let _v2 = bind_v2(&workspace);
    let request = request(&workspace);
    let plan = request.access_policy().capability_plan().unwrap().clone();
    let generation = crate::skills::generation::prepare_launch(&workspace).unwrap();
    let _legacy = hold_legacy_sync(&workspace);

    let report = crate::skills::generation::render_capabilities(
        &generation,
        &workspace,
        request.actor(),
        &plan,
    )
    .expect("rendering never waits on the legacy sync");
    assert!(report.rendered_dir.join("custom/SKILL.md").is_file());
}

#[test]
fn skills_sync_succeeds_while_the_legacy_lock_is_held() {
    let home = tempfile::tempdir().unwrap();
    let workspace = workspace(home.path());
    let _v2 = bind_v2(&workspace);
    let _legacy = hold_legacy_sync(&workspace);

    crate::skills::install::sync_workspace(&workspace, &crate::skills::real_sources(&workspace))
        .expect("install::sync_identity never waits on the legacy sync");
    assert!(
        workspace
            .root()
            .join(".agents/skills/todo/SKILL.md")
            .is_file()
    );
}

#[test]
fn an_interrupted_legacy_receive_does_not_block_a_v2_workspace() {
    let home = tempfile::tempdir().unwrap();
    let workspace = workspace(home.path());
    let _v2 = bind_v2(&workspace);
    let _legacy = hold_legacy_sync(&workspace);

    request(&workspace)
        .prepare_instructions()
        .expect("no receive state applies to a v2 workspace");
    assert!(
        still_receiving(&workspace),
        "the legacy journal is left alone"
    );
}

#[test]
fn a_busy_install_lock_delays_a_launch_but_never_refuses_it() {
    let home = tempfile::tempdir().unwrap();
    let workspace = workspace(home.path());
    let _v2 = bind_v2(&workspace);
    let _legacy = hold_legacy_sync(&workspace);
    let identity = InstallIdentity::workspace(&workspace).unwrap();
    let (held, holding) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let locked = LockedInstall::acquire(&identity).expect("the install lock");
        held.send(()).expect("the test is waiting");
        // A hold, not a measurement: local work keeps the lock a moment.
        std::thread::sleep(Duration::from_millis(300));
        drop(locked);
    });
    holding
        .recv_timeout(Duration::from_secs(30))
        .expect("the holder took the install lock");

    let prepared = request(&workspace).prepare_instructions();
    holder.join().expect("the holder");
    prepared.expect("a launch waits for local skill work and then proceeds");
}

#[test]
fn a_legacy_workspace_still_gets_sync_busy() {
    let home = tempfile::tempdir().unwrap();
    let workspace = workspace(home.path());
    let _legacy = hold_legacy_sync(&workspace);

    let refused = request(&workspace).prepare_instructions();
    assert!(
        matches!(refused, Err(AgentError::WorkspaceSyncBusy)),
        "a legacy sync still owns its workspace"
    );
    assert!(still_receiving(&workspace));
}

#[test]
fn concurrent_in_process_prepare_launch_on_legacy_workspace_does_not_hit_sync_busy() {
    let home = tempfile::tempdir().unwrap();
    let workspace = std::sync::Arc::new(workspace(home.path()));
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));

    let handles: Vec<_> = (0..4)
        .map(|_| {
            let ws = std::sync::Arc::clone(&workspace);
            let bar = std::sync::Arc::clone(&barrier);
            std::thread::spawn(move || {
                bar.wait();
                for _ in 0..3 {
                    request(&ws)
                        .prepare_instructions()
                        .expect("concurrent in-process launch preparation must not race on sync.lock");
                }
            })
        })
        .collect();

    for handle in handles {
        handle.join().expect("worker thread panicked");
    }
}
