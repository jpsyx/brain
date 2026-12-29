use super::*;
use crate::agent::{AgentError, AgentTransport, InputSequence, LaunchSpec};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

struct GatedShutdown {
    inner: Box<dyn AgentTransport>,
    entered: SyncSender<()>,
    finish: Receiver<()>,
}
impl AgentTransport for GatedShutdown {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.inner.spawn(spec)
    }
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.inner.send(input)
    }
    fn snapshot(&self) -> String {
        self.inner.snapshot()
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.entered.send(()).unwrap();
        self.finish.recv_timeout(Duration::from_secs(5)).unwrap();
        self.inner.shutdown()
    }
}

#[test]
fn refused_shutdown_waits_off_the_event_loop_and_keeps_cleanup_custody() {
    let mut fixture = beside_an_owner(AgentKind::Claude);
    let app = &mut fixture.app;
    let recording = TransportRecording::default();
    let (entered, started) = sync_channel(1);
    let (finish, wait) = sync_channel(1);
    app.brain.replace_manual_transport(Box::new(GatedShutdown {
        inner: recording.transport(),
        entered,
        finish: wait,
    }));
    app.start_manual_session(name("Waiting"));
    let tab = BrainTab::Session(active_additional(app));
    let handle = app.brain.admissions().handle_for_tab(tab).unwrap();
    refuse(app, tab);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let before = Instant::now();
        app.tick_ownership();
        assert!(
            before.elapsed() < Duration::from_millis(500),
            "UI waited for shutdown"
        );
        if started.try_recv().is_ok() {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(app.brain.admissions().handle_for_tab(tab), Some(handle));
    assert_eq!(app.brain.active_phase(tab), Some(AdmissionPhase::Closing));
    app.focus_tasks();
    app.poll_pending_launches();
    assert_eq!(recording.shutdowns(), 0);
    assert_eq!(owned_launches(&fixture.temporary).len(), 2);
    finish.send(()).unwrap();
    tick_until(app, |app| note(app, tab).is_some());
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert_eq!(recording.shutdowns(), 1);
}

#[test]
fn stale_refusal_does_not_stop_a_reopened_generation() {
    let mut fixture = beside_an_owner(AgentKind::Claude);
    let app = &mut fixture.app;
    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    app.open_or_focus_brain(None);
    let old = app.brain.watched_launches()[0].1.clone();
    refuse(app, BrainTab::Main);
    app.tick_ownership();
    app.close_main_session();
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    app.open_or_focus_brain(None);
    for _ in 0..100 {
        app.tick_ownership();
        std::thread::yield_now();
    }
    assert_eq!(second.shutdowns(), 0);
    assert!(
        app.brain
            .watched_launches()
            .iter()
            .all(|(_, launch)| launch.nonce != old.nonce)
    );
}

#[test]
fn late_refused_shutdown_never_restores_a_replaced_or_missing_admission() {
    for remove in [false, true] {
        let mut fixture = beside_an_owner(AgentKind::Claude);
        let app = &mut fixture.app;
        let recording = TransportRecording::default();
        let (entered, started) = sync_channel(1);
        let (finish, wait) = sync_channel(1);
        app.brain.replace_brain_transport(Box::new(GatedShutdown {
            inner: recording.transport(),
            entered,
            finish: wait,
        }));
        app.open_or_focus_brain(None);
        let old = app
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Main)
            .unwrap();
        refuse(app, BrainTab::Main);
        tick_until(app, |_| started.try_recv().is_ok());
        if remove {
            app.brain.admissions_mut().remove(old);
        } else {
            app.brain
                .admissions_mut()
                .advance_main_generation()
                .unwrap();
        }
        finish.send(()).unwrap();
        tick_until(app, |app| !app.brain.is_refused_stopping(BrainTab::Main));
        assert!(
            app.brain.main_controller().is_none(),
            "late controller was restored"
        );
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(
            app.brain.main_controller().is_none(),
            "quit restored a stale controller"
        );
        assert_eq!(recording.shutdowns(), 1);
    }
}

#[test]
fn orderly_quit_settles_a_pending_receiver_refusal_before_receiver_cleanup() {
    use super::super::super::receiver_durable_support::{accept_email_job, accept_sms_job};
    for kind in AgentKind::ALL {
        for accept in [accept_email_job, accept_sms_job] {
            let mut fixture = beside_an_owner(kind);
            let app = &mut fixture.app;
            app.receiver.record_intent(true);
            let db = Db::open(app.context.workspace()).unwrap();
            let accepted = accept(app, &db, "pending refused receiver", 100);
            let recording = TransportRecording::default();
            let (entered, started) = sync_channel(1);
            let (finish, wait) = sync_channel(1);
            app.brain
                .replace_receiver_transport(Box::new(GatedShutdown {
                    inner: recording.transport(),
                    entered,
                    finish: wait,
                }));
            app.tick_receiver();
            let active = app.receiver.active_durable_run().unwrap();
            let tab = BrainTab::Session(active.tab_id);
            let attribution = active.attribution.clone();
            let before = db.receiver_job(accepted.job_id()).unwrap().unwrap();
            let correlation = app
                .services
                .locked_session_for_instance(attribution.instance(), attribution.scope());
            let artifact = app
                .context
                .workspace()
                .paths()
                .responses_dir()
                .join(format!("{}.json", attribution.instance()));
            std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
            std::fs::write(&artifact, "partial response").unwrap();
            refuse(app, tab);
            tick_until(app, |_| started.try_recv().is_ok());
            assert!(artifact.exists());
            assert_eq!(recording.shutdowns(), 0);
            finish.send(()).unwrap();
            app.shutdown_receiver_runtime();
            assert!(app.shutdown_agent_controllers().is_empty());
            assert!(
                app.brain.receiver_run_observations().is_empty(),
                "receiver tab survived quit"
            );
            assert!(app.brain.admissions().find_by_tab(tab).is_none());
            assert!(!artifact.exists());
            assert_eq!(recording.shutdowns(), 1);
            assert_eq!(db.receiver_job(accepted.job_id()).unwrap().unwrap(), before);
            assert_eq!(
                app.services
                    .locked_session_for_instance(attribution.instance(), attribution.scope(),),
                correlation
            );
        }
    }
}

#[test]
fn quit_preserves_receiver_custody_and_files_when_refused_shutdown_fails() {
    use super::super::super::receiver_durable_delivery::ScriptedDeliveryExecution;
    let mut fixture = beside_an_owner(AgentKind::Claude);
    let app = &mut fixture.app;
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    super::super::super::receiver_durable_support::accept_sms_job(app, &db, "keep custody", 100);
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("still running");
    recording.fail_next_shutdown("still running at quit");
    app.brain.replace_receiver_transport(recording.transport());
    app.tick_receiver();
    let active = app.receiver.active_durable_run().unwrap();
    let tab = BrainTab::Session(active.tab_id);
    let artifact = app
        .context
        .workspace()
        .paths()
        .responses_dir()
        .join(format!("{}.json", active.attribution.instance()));
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(&artifact, "partial response").unwrap();
    let admission = app.brain.admissions().find_by_tab(tab).unwrap().clone();
    let delivery = ScriptedDeliveryExecution::acknowledged();
    let start_notice = ScriptedDeliveryExecution::acknowledged();
    app.services
        .replace_receiver_delivery_execution(Box::new(delivery.clone()));
    app.services
        .replace_receiver_start_execution(Box::new(start_notice.clone()));
    app.brain.begin_refused_stop(admission.clone());
    app.shutdown_receiver_runtime();
    assert_eq!(delivery.cancellation_count(), 1);
    assert_eq!(start_notice.cancellation_count(), 1);
    assert!(artifact.exists(), "files removed before the child stopped");
    assert_eq!(app.shutdown_agent_controllers().len(), 1);
    assert!(app.brain.is_refused_stopping(tab));
    assert_eq!(owned_launches(&fixture.temporary).len(), 2);
    assert_eq!(
        app.brain.admissions().handle_for_tab(tab),
        Some(admission.handle)
    );
    assert!(app.shutdown_agent_controllers().is_empty());
    assert_eq!(recording.shutdowns(), 3);
    assert_eq!(owned_launches(&fixture.temporary).len(), 1);
}

#[test]
fn a_missing_admission_keeps_failed_refusal_cleanup_until_retry_succeeds() {
    let mut fixture = beside_an_owner(AgentKind::Claude);
    let app = &mut fixture.app;
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("still running");
    recording.fail_next_shutdown("still running at quit");
    app.brain.replace_brain_transport(recording.transport());
    app.open_or_focus_brain(None);
    let record = app
        .brain
        .admissions()
        .find_by_tab(BrainTab::Main)
        .unwrap()
        .clone();
    app.brain.begin_refused_stop(record.clone());
    app.brain.admissions_mut().remove(record.handle);
    assert_eq!(app.shutdown_agent_controllers().len(), 1);
    assert!(app.brain.main_controller().is_none());
    assert_eq!(owned_launches(&fixture.temporary).len(), 2);
    assert!(app.shutdown_agent_controllers().is_empty());
    assert!(app.brain.main_controller().is_none());
    assert_eq!(recording.shutdowns(), 3);
    let launches = owned_launches(&fixture.temporary);
    assert_eq!(launches.len(), 2);
    assert!(launches.iter().any(|row| row.launch_nonce != "other"
        && row.state == crate::ownership::model::LaunchState::Reserved));
}
