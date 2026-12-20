use super::*;
use super::receiver_durable_support::{ReceiverClock, accept_email_job};

#[test]
fn receiver_admits_starting_tab_at_probe_entry_without_stealing_focus_or_input() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = accept_email_job(&app, &db, "probe admission check", 100);
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    // Tick 1: claims and enters Probing (async worker in flight).
    app.tick_receiver();

    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert!(
        app.brain.any_panel_visible(),
        "receiver must admit a Starting tab immediately at probe entry"
    );
    assert_eq!(app.brain.tab_titles(), vec!["Receiver · Email".to_owned()]);
    assert!(
        recording.launch_specs().is_empty(),
        "no transport spawn should have occurred while still probing"
    );
    assert!(recording.inputs().is_empty());

    // Disabling receiver while probing aborts probe and retires the unattached Starting tab.
    app.receiver.record_intent(false);
    app.tick_receiver();
    assert!(
        !app.brain.any_panel_visible(),
        "aborted probe must retire its unattached Starting receiver tab"
    );
    assert!(recording.launch_specs().is_empty());
    let _ = (accepted, sms_actor());
}

#[test]
fn sms_receiver_derives_sms_title_and_attaches_same_admitted_tab_id() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock));
    let db = Db::open(app.context.workspace()).unwrap();
    let mut job = receiver_job(&app, sms_actor(), Channel::Sms, "sms admission check");
    job.received_at_unix_ms = 100;
    let identity = crate::state::ReceiverConversationIdentity::sms(
        app.context.workspace().id(),
        job.actor.user_id().clone(),
    );
    let _accepted = db.accept_receiver_job(&job, &identity).unwrap();
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    app.tick_receiver();

    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert!(app.brain.any_panel_visible());
    assert_eq!(app.brain.tab_titles(), vec!["Receiver · SMS".to_owned()]);
    assert_eq!(recording.launch_specs().len(), 1);
    assert_eq!(app.brain.receiver_run_observations().len(), 1);
}
