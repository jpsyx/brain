use super::*;
use crate::tui::app_ownership::test_support::poll_refusal;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
enum Role {
    Main,
    Additional,
    Skill,
    Email,
    Sms,
}

fn start(app: &mut App, recording: &TransportRecording, role: Role) -> BrainTab {
    match role {
        Role::Main => {
            app.brain.replace_brain_transport(recording.transport());
            assert!(app.open_or_focus_brain(None));
            BrainTab::Main
        }
        Role::Additional => {
            app.brain.replace_manual_transport(recording.transport());
            app.start_manual_session(name("Saved"));
            BrainTab::Session(active_additional(app))
        }
        Role::Skill => {
            app.brain.replace_session_transport(recording.transport());
            app.brain
                .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
            app.open_triage_tab();
            app.effective_brain_tab().unwrap()
        }
        Role::Email | Role::Sms => {
            use super::super::super::receiver_durable_support::{accept_email_job, accept_sms_job};
            app.receiver.record_intent(true);
            let db = Db::open(app.context.workspace()).unwrap();
            let accept = if matches!(role, Role::Email) {
                accept_email_job
            } else {
                accept_sms_job
            };
            accept(app, &db, "refusal publication", 100);
            app.brain.replace_receiver_transport(recording.transport());
            app.tick_receiver();
            BrainTab::Session(app.brain.receiver_run_observations()[0].id)
        }
    }
}

fn judgment(app: &mut App) -> impl Fn(&mut App) + use<> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(apply) = poll_refusal(app) {
            return apply;
        }
        assert!(
            Instant::now() < deadline,
            "current refusal was never judged"
        );
        std::thread::yield_now();
    }
}

fn assert_live(app: &App, tab: BrainTab, recording: &TransportRecording) {
    assert_eq!(app.brain.active_phase(tab), Some(AdmissionPhase::Live));
    assert!(!app.brain.is_refused_stopping(tab));
    assert!(
        app.brain
            .admissions()
            .find_by_tab(tab)
            .unwrap()
            .note
            .is_none()
    );
    assert_eq!(recording.shutdowns(), 0);
    assert!(
        app.brain
            .watched_launches()
            .iter()
            .any(|(found, _)| *found == tab)
    );
}

fn finish(app: &mut App, tab: BrainTab, recording: &TransportRecording) {
    tick_until(app, |app| !app.brain.is_refused_stopping(tab));
    assert_eq!(recording.shutdowns(), 1);
    assert!(app.shutdown_agent_controllers().is_empty());
}

#[test]
fn a_replaced_refusal_after_poll_is_judged_again_for_every_role_and_frontend() {
    for frontend in AgentKind::ALL {
        for role in [
            Role::Main,
            Role::Additional,
            Role::Skill,
            Role::Email,
            Role::Sms,
        ] {
            let mut fixture = beside_an_owner(frontend);
            let app = &mut fixture.app;
            let recording = TransportRecording::default();
            let tab = start(app, &recording, role);
            refuse(app, tab);
            let launch = app.brain.watched_launches()[0].1.clone();
            let old_report = launch.refusal().unwrap();
            let stale = judgment(app);
            let path = launch.lifecycle_dir.join("binding-refused.json");
            let bytes = std::fs::read(&path).unwrap();
            let replacement = launch.lifecycle_dir.join("next-refusal.json");
            std::fs::write(&replacement, &bytes).unwrap();
            std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::rename(replacement, &path).unwrap();
            assert_eq!(std::fs::read(path).unwrap(), bytes);
            assert_ne!(launch.refusal().unwrap(), old_report);

            stale(app);
            assert_live(app, tab, &recording);
            assert_eq!(owned_launches(&fixture.temporary).len(), 2);
            let current = judgment(app);
            current(app);
            assert!(app.brain.is_refused_stopping(tab), "{frontend:?} {role:?}");
            assert_eq!(app.brain.active_phase(tab), Some(AdmissionPhase::Closing));
            current(app);
            finish(app, tab, &recording);
        }
    }
}

#[test]
fn a_removed_refusal_after_poll_does_not_suppress_a_later_publication() {
    for frontend in AgentKind::ALL {
        let mut fixture = beside_an_owner(frontend);
        let app = &mut fixture.app;
        let recording = TransportRecording::default();
        let tab = start(app, &recording, Role::Main);
        refuse(app, tab);
        let stale = judgment(app);
        let launch = app.brain.watched_launches()[0].1.clone();
        std::fs::remove_file(launch.lifecycle_dir.join("binding-refused.json")).unwrap();
        stale(app);
        assert_live(app, tab, &recording);
        assert!(poll_refusal(app).is_none());
        refuse(app, tab);
        judgment(app)(app);
        assert!(app.brain.is_refused_stopping(tab));
        finish(app, tab, &recording);
    }
}

#[test]
fn a_changed_admission_after_poll_does_not_suppress_its_current_refusal() {
    for frontend in AgentKind::ALL {
        let mut fixture = beside_an_owner(frontend);
        let app = &mut fixture.app;
        let recording = TransportRecording::default();
        let tab = start(app, &recording, Role::Main);
        refuse(app, tab);
        let stale = judgment(app);
        let previous = app.brain.admissions().handle_for_tab(tab).unwrap();
        let current = app
            .brain
            .admissions_mut()
            .advance_main_generation()
            .unwrap();
        assert_ne!(current, previous);
        stale(app);
        assert_live(app, tab, &recording);
        judgment(app)(app);
        assert!(app.brain.is_refused_stopping(tab));
        assert_eq!(app.brain.admissions().handle_for_tab(tab), Some(current));
        finish(app, tab, &recording);
    }
}
