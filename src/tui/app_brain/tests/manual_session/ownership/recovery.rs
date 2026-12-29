use super::*;
use crate::tui::app_ownership::OwnershipWork;

/// Tick until `done`, as the event loop does.
pub(in crate::tui::app_brain::tests::manual_session) fn tick_until(
    app: &mut App,
    done: impl Fn(&App) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done(app) {
        assert!(std::time::Instant::now() < deadline, "timed out");
        app.tick_ownership();
        app.poll_pending_launches();
        std::thread::yield_now();
    }
}

#[test]
fn no_agent_starts_before_recovery_has_finished() {
    for kind in AgentKind::ALL {
        for role in ["main", "additional", "skill"] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, ownership) = test_app_with_ownership(&temporary, kind);
            let (work, finish) = OwnershipWork::waiting_for_test(ownership);
            app.services.set_ownership_work_for_test(work);
            app.brain.use_real_async_workers_for_test();
            let recording = TransportRecording::default();
            match role {
                "main" => {
                    app.brain.replace_brain_transport(recording.transport());
                    app.open_or_focus_brain(None);
                }
                "additional" => {
                    app.brain.replace_manual_transport(recording.transport());
                    app.start_manual_session(name("Taxes"));
                }
                _ => {
                    app.brain
                        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
                    app.brain.replace_session_transport(recording.transport());
                    app.open_triage_tab();
                }
            }
            tick_until(&mut app, |_| owned_launches(&temporary).len() == 1);
            app.poll_pending_launches();
            assert!(app.brain.has_pending_launches());
            assert!(recording.launch_specs().is_empty(), "{kind:?} {role}");
            finish.send(()).unwrap();
            tick_until(&mut app, |app| !app.brain.has_pending_launches());
            assert_eq!(recording.launch_specs().len(), 1, "{kind:?} {role}");
        }
    }
}

#[test]
fn a_waiting_message_is_not_started_before_recovery_has_finished() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let (work, finish) = OwnershipWork::waiting_for_test(ownership);
    app.services.set_ownership_work_for_test(work);
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    let job =
        super::super::super::receiver_durable_support::accept_email_job(&app, &db, "hello", 100);
    let job = job.job_id();
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    let state = |db: &Db| db.receiver_job(job).unwrap().unwrap().state();
    assert_eq!(state(&db), crate::state::ReceiverJobState::Queued);

    finish.send(()).unwrap();
    tick_until(&mut app, |app| app.services.ownership_recovered());
    app.tick_receiver();
    assert_eq!(recording.launch_specs().len(), 1);
}

#[test]
fn a_waiting_message_stays_queued_once_the_record_is_lost() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    let job =
        super::super::super::receiver_durable_support::accept_email_job(&app, &db, "hello", 100);
    let job = job.job_id();
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    std::fs::remove_file(&ownership.record_file().path).unwrap();
    app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    assert_eq!(
        db.receiver_job(job).unwrap().unwrap().state(),
        crate::state::ReceiverJobState::Queued
    );
    tick_until(&mut app, |app| app.status.error().is_some());
    let told = app.status.error().unwrap();
    assert!(told.contains("until you restart this computer"), "{told}");
}

#[test]
fn a_lock_that_recovery_freed_can_be_used_at_once() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let (work, finish) = OwnershipWork::waiting_for_test(ownership);
    app.services.set_ownership_work_for_test(work);
    let scope = interactive_scope(&app);
    let session = crate::agent::AgentSession::new("left-behind").unwrap();
    crate::agent::SessionStore::register(
        &app.services,
        &session,
        "dead-tab",
        i32::try_from(crate::ownership::test_support::ended_pid()).unwrap(),
        &scope,
    )
    .unwrap();
    let free = |app: &App| crate::agent::SessionStore::sessions_by_recency(&app.services, &scope);
    app.tick_ownership();
    assert!(free(&app).is_empty());
    finish.send(()).unwrap();
    tick_until(&mut app, |app| app.services.ownership_recovered());
    assert_eq!(free(&app), ["left-behind"]);
}

#[test]
fn saved_main_and_additional_tabs_wait_for_recovery_for_every_frontend() {
    use super::super::restoration::{persist, saved_record};
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let prior = test_app(&temporary, &cli, kind);
        for record in [
            saved_record("saved-main", "absent-main", "Brain", 0),
            saved_record("saved-extra", "absent-extra", "Saved", 1),
        ] {
            persist(&prior, &record);
        }
        drop(prior);
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let (work, finish) = OwnershipWork::waiting_for_test(mine);
        app.services.set_ownership_work_for_test(work);
        app.brain.use_real_async_workers_for_test();
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());
        app.brain.replace_manual_transport(recording.transport());
        app.restore_manual_sessions();
        tick_until(&mut app, |_| owned_launches(&temporary).len() == 2);
        assert!(recording.launch_specs().is_empty());
        assert_eq!(app.brain.tab_titles(), ["Brain", "Saved"]);
        finish.send(()).unwrap();
        tick_until(&mut app, |app| !app.brain.has_pending_launches());
        assert_eq!(recording.launch_specs().len(), 2, "{kind:?}");
    }
}
