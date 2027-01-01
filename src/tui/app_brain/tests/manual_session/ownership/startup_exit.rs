//! An agent that exits during startup is named even while its cleanup must wait.

use std::time::{Duration, Instant};

use super::*;

const NOTICE: &str = "Claude unavailable: exited during startup";

#[derive(Clone, Copy, Debug)]
enum Held {
    WorkspaceWriter,
    RecordWriter,
}

impl Held {
    fn take(self, app: &App, mine: &crate::ownership::handle::Ownership) -> rusqlite::Connection {
        match self {
            Self::WorkspaceWriter => workspace_writer(app.context.state_db_path()),
            Self::RecordWriter => record_writer(mine),
        }
    }
}

#[test]
fn a_main_startup_exit_is_named_while_the_workspace_writer_is_held() {
    startup_exit_with_pending_cleanup(SessionRole::Main, Held::WorkspaceWriter);
}

#[test]
fn a_main_startup_exit_is_named_while_the_record_writer_is_held() {
    startup_exit_with_pending_cleanup(SessionRole::Main, Held::RecordWriter);
}

#[test]
fn an_additional_startup_exit_is_named_while_the_workspace_writer_is_held() {
    startup_exit_with_pending_cleanup(SessionRole::Additional, Held::WorkspaceWriter);
}

#[test]
fn an_additional_startup_exit_is_named_while_the_record_writer_is_held() {
    startup_exit_with_pending_cleanup(SessionRole::Additional, Held::RecordWriter);
}

/// The runtime loop can poll readiness between the exit and the next tick.
#[test]
fn an_additional_startup_exit_seen_first_by_readiness_is_named_once() {
    for held in [None, Some(Held::WorkspaceWriter), Some(Held::RecordWriter)] {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
        let _clock = super::super::test_clock(&mut app);
        let recording = TransportRecording::default();
        app.brain.replace_manual_transport(recording.transport());
        app.start_manual_session(name("Taxes"));
        let writer = held.map(|held| held.take(&app, &mine));
        recording.set_alive(false);

        app.poll_pending_launches();

        assert_eq!(app.status.error(), Some(NOTICE), "{held:?}");
        assert_eq!(app.status.alert(), None, "{held:?}");
        app.status.dismiss_error();
        app.tick_manual_sessions();
        drop(writer);
        settle(&mut app);
        app.tick_manual_sessions();
        assert_no_notice(&app, &format!("{held:?}"));
        assert_eq!(recording.shutdowns(), 1, "{held:?}");
    }
}

#[test]
fn an_accepted_main_reopen_reports_no_startup_exit() {
    for held in [Held::WorkspaceWriter, Held::RecordWriter] {
        let case = format!("reopen {held:?}");
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
        let _clock = super::super::test_clock(&mut app);
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());
        assert!(app.open_or_focus_brain(None));
        let bound = owned_launches(&temporary)[0].native_id.clone().unwrap();
        let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        let writer = held.take(&app, &mine);
        recording.set_alive(false);

        assert!(app.open_or_focus_brain(None), "{held:?}: reopen refused");
        app.tick_manual_sessions();
        assert_no_notice(&app, &case);
        drop(writer);
        settle(&mut app);
        app.tick_manual_sessions();

        assert_no_notice(&app, &case);
        assert_eq!(recording.shutdowns(), 1, "{held:?}");
        assert_eq!(replacement.launch_specs().len(), 1, "{held:?}");
    }
}

fn startup_exit_with_pending_cleanup(role: SessionRole, held: Held) {
    let main = role == SessionRole::Main;
    let case = format!("{role:?} {held:?}");
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let _clock = super::super::test_clock(&mut app);
    let recording = TransportRecording::default();
    if main {
        app.brain.replace_brain_transport(recording.transport());
        assert!(app.open_or_focus_brain(None));
    } else {
        app.brain.replace_manual_transport(recording.transport());
        app.start_manual_session(name("Taxes"));
    }
    let original = owned_launches(&temporary).remove(0);
    let saved = saved_mappings(&app);
    assert!(!saved.is_empty(), "{case}");
    let writer = held.take(&app, &mine);
    recording.set_alive(false);

    app.tick_manual_sessions();

    let (notice, other) = if main {
        (app.status.alert(), app.status.error())
    } else {
        (app.status.error(), app.status.alert())
    };
    assert_eq!(notice, Some(NOTICE), "{case}");
    assert_eq!(other, None, "{case}: a second notice");
    assert!(app.brain.has_retained_cleanups(), "{case}: custody lost");
    app.status.dismiss_error();
    app.status.clear_alert();
    app.tick_manual_sessions();
    app.poll_pending_launches();
    assert!(app.brain.has_retained_cleanups(), "{case}: custody lost");
    assert_no_notice(&app, &case);

    drop(writer);
    assert_eq!(
        owned_launches(&temporary)[0].launch_nonce,
        original.launch_nonce,
        "{case}"
    );
    settle(&mut app);
    app.tick_manual_sessions();

    assert_no_notice(&app, &case);
    assert_eq!(recording.shutdowns(), 1, "{case}: not exactly one stop");
    mine.maintain(|_| None).unwrap();
    assert!(owned_launches(&temporary).is_empty(), "{case}");
    assert_eq!(saved_mappings(&app), saved, "{case}");
}

fn saved_mappings(app: &App) -> Vec<(String, String)> {
    app.services
        .manual_sessions(&interactive_scope(app))
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.id.as_str().to_owned(),
                row.agent_session.as_str().to_owned(),
            )
        })
        .collect()
}

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.brain.has_retained_cleanups() {
        app.poll_pending_launches();
        assert!(Instant::now() < deadline, "cleanup did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn assert_no_notice(app: &App, case: &str) {
    assert_eq!(app.status.error(), None, "{case}");
    assert_eq!(app.status.alert(), None, "{case}");
}
