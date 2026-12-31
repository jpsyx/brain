use super::*;
use crate::ownership::schema::RecordError;
use std::os::unix::fs::OpenOptionsExt as _;

#[test]
fn a_record_lost_during_the_grant_wait_refuses_spawn_and_revokes_the_grant() {
    grant_wait(|home, mine| {
        std::fs::rename(&mine.record_file().path, home.path().join("removed-record")).unwrap();
    });
}

#[test]
fn a_launch_changed_during_the_grant_wait_refuses_spawn() {
    grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute("UPDATE launches SET revision = revision + 1", [])
            .unwrap();
    });
}

#[test]
fn a_replaced_record_during_the_grant_wait_refuses_spawn() {
    grant_wait(|home, mine| {
        let removed = home.path().join("removed-record");
        std::fs::rename(&mine.record_file().path, &removed).unwrap();
        std::fs::copy(removed, &mine.record_file().path).unwrap();
    });
}

#[test]
fn an_identity_lost_during_the_grant_wait_refuses_spawn_and_keeps_cleanup_until_restored() {
    for loss in owned::IdentityLoss::ALL {
        let (home, mine) = grant_wait(|home, _mine| loss.apply(home.path()));
        let before = std::fs::read(&mine.record_file().path).unwrap();
        assert!(
            matches!(mine.maintain(|_| None), Err(RecordError::Lost)),
            "{loss:?}"
        );
        assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);

        owned::restore_identity(home.path());
        assert_eq!(
            states(&home),
            [(Some("a".to_owned()), LaunchState::Spawning)]
        );
        mine.maintain(|_| None).unwrap();
        assert!(states(&home).is_empty());
    }
}

pub(super) fn grant_wait(
    change: impl FnOnce(&tempfile::TempDir, &Ownership),
) -> (tempfile::TempDir, Ownership) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let (controller, recording, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let mut controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let lifecycle = std::path::PathBuf::from(
        &prepared
            .spec
            .environment
            .iter()
            .find(|(key, _)| key == "BRAIN_LIFECYCLE_DIR")
            .unwrap()
            .1,
    );
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(lifecycle.join("grant.lock"))
        .unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    let worker = std::thread::spawn(move || {
        let result = controller.spawn_prepared(prepared);
        (result, controller)
    });
    let end = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while states(&home)[0].1 != LaunchState::Spawning {
        assert!(std::time::Instant::now() < end, "mark spawning timed out");
        std::thread::yield_now();
    }
    // Wait for mark_spawning to leave the ownership mutex before changing it.
    mine.rename("unrelated", "barrier").unwrap();
    assert!(!worker.is_finished());
    assert!(!lifecycle.join("grant.json").exists());
    change(&home, &mine);
    drop(lock);
    let (result, _controller) = worker.join().unwrap();
    assert!(result.is_err(), "{result:?}");
    assert!(!recording.events().contains(&Event::Spawn));
    assert!(!recording.events().contains(&Event::Shutdown));
    assert!(!lifecycle.join("grant.json").exists());
    (home, mine)
}
