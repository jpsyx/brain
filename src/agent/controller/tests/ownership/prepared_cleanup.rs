use super::*;

fn locked_record(mine: &Ownership) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn
}

#[test]
fn discarded_preparation_cleanup_outlives_its_controller_and_retries_during_upkeep() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let writer = locked_record(&mine);
    drop(prepared);
    drop(controller);
    drop(writer);
    mine.maintain(|_| None).unwrap();
    assert!(states(&home).is_empty());
    let (_retry, result) = start(&mine, child_transport(true), SessionRole::Main, resume("a"));
    assert!(matches!(result, Err(AgentError::Transport(_))));
}

#[test]
fn failed_mark_spawning_cleanup_survives_the_busy_record_until_shutdown() {
    let home = tempfile::tempdir().unwrap();
    let (controller, recording, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let mut controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let writer = locked_record(&mine);
    assert!(controller.spawn_prepared(prepared).is_err());
    assert!(!recording.events().contains(&Event::Spawn));
    drop(writer);
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
    assert!(controller.prepare_launch(&launch).is_ok());
}

#[test]
fn a_quiescent_controller_retries_discarded_preparation_cleanup() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let mut controller = controller.with_ownership(Some(mine.clone()));
    controller.shutdown().unwrap();
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let writer = locked_record(&mine);
    drop(prepared);
    drop(writer);
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn a_new_claim_retries_discarded_preparation_cleanup() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let writer = locked_record(&mine);
    drop(prepared);
    drop(writer);
    assert!(controller.prepare_launch(&launch).is_ok());
}

#[test]
fn deferred_never_spawned_cleanup_does_not_clear_advanced_or_foreign_rows() {
    for foreign in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let (controller, _, workspace, actor) = controller();
        let mine = owner(&home, "brain");
        let other = owner(&home, "family");
        let controller = controller.with_ownership(Some(mine.clone()));
        let launch =
            request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
        let prepared = controller.prepare_launch(&launch).unwrap();
        let writer = locked_record(&mine);
        drop(prepared);
        if foreign {
            writer
                .execute(
                    "UPDATE launches SET tui_id = ?1",
                    [other.tui_id().to_string()],
                )
                .unwrap();
        } else {
            writer
                .execute(
                    "UPDATE launches SET state = 'spawning', revision = revision + 1",
                    [],
                )
                .unwrap();
        }
        writer.execute_batch("COMMIT").unwrap();
        let before = Record::open(home.path(), owned::BOOT)
            .unwrap()
            .contents()
            .unwrap();
        mine.maintain(|_| None).unwrap();
        assert_eq!(
            Record::open(home.path(), owned::BOOT)
                .unwrap()
                .contents()
                .unwrap(),
            before
        );
    }
}

#[test]
fn deferred_preparation_cleanup_never_writes_a_replacement_record() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let writer = locked_record(&mine);
    drop(prepared);
    drop(writer);
    let removed = home.path().join("removed-record");
    std::fs::rename(&mine.record_file().path, &removed).unwrap();
    std::fs::copy(removed, &mine.record_file().path).unwrap();
    let before = std::fs::read(&mine.record_file().path).unwrap();
    assert!(mine.maintain(|_| None).is_err());
    assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
}

#[test]
fn stopped_controller_finishes_while_abandoned_cleanup_waits_for_the_original_record() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let mut controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let removed = home.path().join("removed-record");
    std::fs::rename(&mine.record_file().path, &removed).unwrap();
    drop(prepared);

    let shutdown = controller.shutdown();
    std::fs::rename(removed, &mine.record_file().path).unwrap();
    mine.maintain(|_| None).unwrap();

    assert!(shutdown.is_ok(), "{shutdown:?}");
    assert!(states(&home).is_empty());
    assert!(controller.prepare_launch(&launch).is_ok());
}

#[test]
fn abandoned_preparation_retry_cannot_skip_an_active_childs_shutdown() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (mut controller, result) = start(
        &mine,
        child_transport(false),
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    let launch = request(
        Arc::clone(&controller.workspace),
        controller.actor.clone(),
        resume("b"),
    )
    .with_session_role(SessionRole::Additional, "B");
    let prepared = controller.prepare_launch(&launch).unwrap();
    let writer = locked_record(&mine);
    drop(prepared);
    let shutdown = controller.shutdown();
    let stopped = !controller.transport.is_alive();
    drop(writer);
    controller.shutdown().unwrap();
    assert!(shutdown.is_err());
    assert!(
        stopped,
        "an unrelated busy preparation must not skip child cleanup"
    );
    assert!(states(&home).is_empty());
}
