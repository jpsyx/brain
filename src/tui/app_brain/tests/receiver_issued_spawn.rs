//! Exercise the actual ordinary launch tick, including its next input event.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::ownership_gates::join_preparation;
use super::receiver_durable_support::{ReceiverClock, accept_email_job, accept_sms_job};
use super::*;
use crate::state::{ReceiverAcceptance, ReceiverJobState, ReceiverSessionBinding};
use crate::tui::state::AdmissionPhase;

#[test]
fn ordinary_fresh_final_spawn_keeps_the_next_key_responsive_with_a_writer() {
    final_spawn_matrix(false, Some(false));
}

#[test]
fn ordinary_resumed_final_spawn_keeps_the_next_key_responsive_with_a_writer() {
    final_spawn_matrix(true, Some(false));
}

#[test]
fn ordinary_fresh_final_spawn_keeps_the_next_key_responsive_with_the_record_mutex() {
    final_spawn_matrix(false, Some(true));
}

#[test]
fn ordinary_resumed_final_spawn_keeps_the_next_key_responsive_with_the_record_mutex() {
    final_spawn_matrix(true, Some(true));
}

#[test]
fn ordinary_final_spawn_without_contention_preserves_exact_launch_and_admission() {
    final_spawn_matrix(false, None);
    final_spawn_matrix(true, None);
}

fn final_spawn_matrix(resumed: bool, contention: Option<bool>) {
    let mut blocked = Vec::new();
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            if !final_spawn(kind, channel, resumed, contention) {
                blocked.push(format!("{kind:?}/{channel:?}"));
            }
        }
    }
    assert!(
        blocked.is_empty(),
        "ordinary final spawn blocked the next key: {blocked:?}; resumed={resumed}, contention={contention:?}"
    );
}

fn final_spawn(kind: AgentKind, channel: Channel, resumed: bool, contention: Option<bool>) -> bool {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, kind);
    app.brain.use_real_async_workers_for_test();
    app.receiver.record_intent(true);
    app.services
        .replace_receiver_sync_runtime(Box::new(ReceiverClock::new()));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = match channel {
        Channel::Email => accept_email_job(&app, &db, "issued receiver request", 100),
        Channel::Sms => accept_sms_job(&app, &db, "issued receiver request", 100),
    };
    let native = AgentSession::new(uuid::Uuid::new_v4().to_string()).unwrap();
    if resumed {
        seed_history(&app, &db, &accepted, kind, &native);
    }
    let _claude = (resumed && kind == AgentKind::Claude)
        .then(|| ClaudeTranscript::create(app.context.workspace().root(), native.as_str()));
    let _pi =
        (resumed && kind == AgentKind::Pi).then(|| PiSession::create(&temporary, native.as_str()));
    let codex_sessions = temporary.path().join("codex-sessions");
    if resumed && kind == AgentKind::Codex {
        let day = codex_sessions.join("9999/12/31");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(
            day.join(format!(
                "rollout-9999-12-31T00-00-00-{}.jsonl",
                native.as_str()
            )),
            "{}\n",
        )
        .unwrap();
    }
    let _codex = (resumed && kind == AgentKind::Codex)
        .then(|| crate::agent::override_codex_sessions_dir_for_test(&codex_sessions));
    let transport = TransportRecording::default();
    app.brain.replace_receiver_transport(transport.transport());
    app.tick_receiver();
    join_preparation(&mut app, false, false);
    app.tick_receiver();
    join_preparation(&mut app, true, false);
    let handle = app.brain.projected_handles()[0];
    let original = owned_launches(&temporary).remove(0).launch_nonce;
    assert!(transport.launch_specs().is_empty());
    let deadline = Instant::now() + Duration::from_secs(10);
    let writer = contention.map(|_| {
        let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        writer
    });
    let maintenance = (contention == Some(true)).then(|| {
        let mine = mine.clone();
        std::thread::spawn(move || mine.maintain(|_| None))
    });
    if maintenance.is_some() {
        while !mine.record_locked_for_test() {
            assert!(
                Instant::now() < deadline,
                "maintenance did not take the record"
            );
            std::thread::yield_now();
        }
    }
    let (input, handled) = mpsc::channel();
    let release = writer.map(|writer| {
        std::thread::spawn(move || {
            let responsive = handled.recv_timeout(Duration::from_secs(1)).is_ok();
            writer.execute_batch("ROLLBACK").unwrap();
            responsive
        })
    });

    app.tick_receiver();
    if contention == Some(false) && transport.launch_specs().is_empty() {
        while !mine.record_locked_for_test() {
            assert!(
                Instant::now() < deadline,
                "spawn did not reach the held writer"
            );
            std::thread::yield_now();
        }
    }
    app.tick_receiver();
    app.focus_tasks();
    crate::tui::event_loop::update_application(
        &mut app,
        &crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
            KeyCode::Char('/'),
            crossterm::event::KeyModifiers::NONE,
        )),
    );
    assert!(app.tasks.is_searching());
    let _ = input.send(());
    let responsive = release.is_none_or(|release| release.join().unwrap());
    if let Some(maintenance) = maintenance {
        maintenance.join().unwrap().unwrap();
    }
    while app.receiver.active_durable_run().is_none() {
        app.tick_receiver();
        assert!(Instant::now() < deadline, "ordinary spawn did not attach");
        std::thread::yield_now();
    }
    let active = app.receiver.active_durable_run().unwrap();
    assert_eq!(active.claim.job().id(), accepted.job_id());
    if resumed {
        assert_eq!(active.attribution.registered_session(), &native);
    }
    assert_eq!(transport.launch_specs().len(), 1);
    assert!(
        transport.launch_specs()[0]
            .command
            .contains("issued receiver request")
    );
    assert!(transport.inputs().is_empty());
    assert_eq!(app.brain.projected_handles(), [handle]);
    assert_eq!(
        app.brain.active_phase(handle.tab),
        Some(AdmissionPhase::Live)
    );
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert_eq!(owned_launches(&temporary)[0].launch_nonce, original);
    assert_eq!(
        db.receiver_job(accepted.job_id()).unwrap().unwrap().state(),
        ReceiverJobState::Launched
    );
    app.shutdown_receiver_runtime();
    assert!(mine.leave().unwrap().is_empty());
    assert!(owned_launches(&temporary).is_empty());
    assert_eq!(transport.shutdowns(), 1);
    responsive
}

fn seed_history(
    app: &App,
    db: &Db,
    accepted: &ReceiverAcceptance,
    kind: AgentKind,
    native: &AgentSession,
) {
    let actor = db
        .receiver_job(accepted.job_id())
        .unwrap()
        .unwrap()
        .inbound()
        .actor
        .clone();
    let scope = SessionScope::new(kind, app.context.workspace().id(), actor);
    SessionStore::register(db, native, "prior-ordinary-owner", 41, &scope).unwrap();
    SessionStore::release(db, "prior-ordinary-owner").unwrap();
    let binding = ReceiverSessionBinding::new(kind, native.as_str()).unwrap();
    assert!(
        db.update_receiver_conversation(
            accepted.conversation_id(),
            "portable transcript",
            Some(&binding),
            101
        )
        .unwrap()
    );
}

mod custody;
