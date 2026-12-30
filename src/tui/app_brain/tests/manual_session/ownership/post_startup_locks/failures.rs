use super::*;

struct UnavailableWorkspace {
    original: PathBuf,
    held: PathBuf,
}

impl UnavailableWorkspace {
    fn new(app: &App) -> Self {
        let original = app.context.state_db_path().to_path_buf();
        let held = original.with_extension("held");
        std::fs::rename(&original, &held).unwrap();
        std::fs::create_dir(&original).unwrap();
        Self { original, held }
    }
}

impl Drop for UnavailableWorkspace {
    fn drop(&mut self) {
        std::fs::remove_dir(&self.original).unwrap();
        std::fs::rename(&self.held, &self.original).unwrap();
    }
}

#[test]
fn palette_does_not_promise_reuse_when_workspace_reap_fails() {
    let mut fixture = Fixture::new(AgentKind::Claude);
    let stuck = fixture.mine.home().stuck().unwrap().remove(0);
    let unavailable = UnavailableWorkspace::new(&fixture.app);
    fixture.app.clear_stuck_session(stuck);
    recovery::tick_until(&mut fixture.app, |app| {
        app.status.error().is_some()
            || matches!(app.status.flash(), Some(FlashKind::Info(text))
            if text.starts_with("Cleared."))
    });
    assert!(
        fixture
            .app
            .status
            .error()
            .is_some_and(|text| text.contains("workspace"))
    );
    assert!(fixture.app.services.ownership_is_usable());
    drop(unavailable);
    fixture.assert_control();
}

#[test]
fn workspace_maintenance_failure_is_not_machine_record_damage() {
    let mut fixture = Fixture::new(AgentKind::Claude);
    fixture.agent.take();
    let unavailable = UnavailableWorkspace::new(&fixture.app);
    fixture.clock.advance(std::time::Duration::from_secs(30));
    fixture.app.tick_ownership();
    recovery::tick_until(&mut fixture.app, |app| {
        !app.services.ownership_maintenance_pending_for_test()
    });
    assert!(
        fixture
            .app
            .status
            .error()
            .is_some_and(|text| text.contains("workspace"))
    );
    assert!(fixture.app.services.ownership_is_usable());
    drop(unavailable);
    fixture.assert_control();
}

#[test]
fn saved_preparation_refuses_spawn_when_workspace_reap_fails() {
    let mut fixture = Fixture::new(AgentKind::Claude);
    fixture.agent.take();
    let _history = fixture.history(TARGET);
    reject_stale_lock_update(&fixture.app);
    let recording = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_brain_transport(recording.transport());
    fixture.app.open_or_focus_brain(None);
    assert!(recording.launch_specs().is_empty());
    assert!(
        crate::ownership::schema::Record::open(&fixture.mine.home().path, owned::BOOT)
            .unwrap()
            .launch("old-launch")
            .unwrap()
            .is_none(),
        "machine preparation must have cleared the old launch"
    );
    assert!(
        fixture
            .app
            .status
            .error()
            .is_some_and(|text| text.contains("workspace")),
        "{:?}",
        fixture.app.status.error()
    );
    assert!(fixture.app.services.ownership_is_usable());
    fixture.assert_control();
}

pub(super) const SQLITE_REJECTION: &str = "reap denied by test";

pub(super) fn reject_stale_lock_update(app: &App) {
    // Reject only the stale lock update so reads and machine preparation succeed.
    rusqlite::Connection::open(app.context.state_db_path())
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER reject_reap BEFORE UPDATE OF locked_pid ON brain_sessions
             WHEN OLD.agent_session_id = '{TARGET}' AND NEW.locked_pid IS NULL
             BEGIN SELECT RAISE(ABORT, '{SQLITE_REJECTION}'); END;"
        ))
        .unwrap();
}

#[test]
fn refused_switch_stops_honestly_when_workspace_reap_fails() {
    use crate::tui::state::AdmissionPhase;

    let mut fixture = Fixture::new(AgentKind::Claude);
    let recording = TransportRecording::default();
    let tab = fixture.start_switching_tab(&recording);
    switches::run_start(&recording.launch_specs()[0], AgentKind::Claude, TARGET);
    let unavailable = UnavailableWorkspace::new(&fixture.app);
    recovery::tick_until(&mut fixture.app, |app| {
        matches!(
            app.brain.active_phase(tab),
            Some(AdmissionPhase::Closing | AdmissionPhase::Stopped)
        )
    });
    // The note has been decided while the database was unavailable. Restore
    // access so the shutdown worker can independently revoke the tab's grant.
    drop(unavailable);
    recovery::tick_until(&mut fixture.app, |app| {
        app.brain.active_phase(tab) == Some(AdmissionPhase::Stopped)
    });
    let note = fixture
        .app
        .brain
        .admissions()
        .find_by_tab(tab)
        .unwrap()
        .note
        .as_ref()
        .unwrap();
    assert!(note.text.contains("workspace"), "{}", note.text);
    assert!(!note.text.contains("free now"));
    assert!(recording.shutdowns() >= 1);
    assert!(fixture.app.services.ownership_is_usable());
    fixture.assert_control();
}
