use super::*;

struct BusyRecordSpawn {
    path: std::path::PathBuf,
    lock: Arc<Mutex<Option<rusqlite::Connection>>>,
}

impl AgentTransport for BusyRecordSpawn {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        let conn = rusqlite::Connection::open(&self.path).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        *self.lock.lock().unwrap() = Some(conn);
        Err(AgentError::Transport("spawn failed".to_owned()))
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }
    fn snapshot(&self) -> String {
        String::new()
    }
    fn is_alive(&self) -> bool {
        false
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}

#[test]
fn a_failed_spawns_busy_release_remains_pending_until_shutdown_retries_it() {
    failed_spawn_release_retries(SessionRole::Additional);
}

#[test]
fn a_failed_main_record_release_retry_releases_instead_of_reserving() {
    failed_spawn_release_retries(SessionRole::Main);
}

fn failed_spawn_release_retries(role: SessionRole) {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let lock = Arc::new(Mutex::new(None));
    let transport = Box::new(BusyRecordSpawn {
        path: mine.record_file().path.clone(),
        lock: Arc::clone(&lock),
    });
    let (mut controller, result) = start(&mine, transport, role, resume("a"));
    assert!(result.is_err());
    assert!(
        controller.has_pending_cleanup(),
        "release errors must not discard the lease"
    );
    assert!(controller.active_bundle.is_none());
    drop(lock.lock().unwrap().take());
    assert_eq!(states(&home).len(), 1);
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
    assert!(!controller.has_pending_cleanup());
}

#[test]
fn a_stopped_agents_busy_release_blocks_another_spawn_and_retries() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (mut controller, result) = start(
        &mine,
        child_transport(false),
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(matches!(
        controller.shutdown(),
        Err(AgentError::OwnershipUnavailable(_))
    ));
    assert!(controller.has_pending_cleanup());
    assert!(controller.active_bundle.is_none());
    assert!(!controller.transport.is_alive());
    drop(conn);
    let request = request(
        Arc::clone(&controller.workspace),
        controller.actor.clone(),
        resume("b"),
    )
    .with_session_role(SessionRole::Additional, "B");
    assert!(controller.launch(&request).is_err());
    assert_eq!(states(&home).len(), 2);
    mine.maintain(|_| None).unwrap();
    assert_eq!(states(&home).len(), 1);
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn a_lost_record_does_not_hold_a_stopped_controller_open() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (mut controller, result) = start(
        &mine,
        child_transport(false),
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    std::fs::rename(&mine.record_file().path, home.path().join("removed-record")).unwrap();
    controller.shutdown().unwrap();
    assert!(!controller.has_pending_cleanup());
    assert!(controller.active_lease.is_none());
    assert!(!controller.transport.is_alive());
}
