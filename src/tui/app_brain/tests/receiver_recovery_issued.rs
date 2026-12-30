//! Recovery uses its persisted frontend and exact initial admission through final spawn.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::ownership_gates::join_preparation;
use super::receiver_durable_support::{ReceiverClock, accept_email_job, accept_sms_job};
use super::*;
use crate::state::{ReceiverAcceptance, ReceiverJobState, ReceiverSessionBinding};
use crate::tui::state::AdmissionPhase;

#[test]
fn recovery_final_spawn_keeps_the_next_key_responsive_with_a_writer() {
    final_spawn_matrix(Some(false));
}

#[test]
fn recovery_final_spawn_keeps_the_next_key_responsive_with_the_record_mutex() {
    final_spawn_matrix(Some(true));
}

#[test]
fn recovery_final_spawn_without_contention_preserves_saved_frontend_and_payload() {
    final_spawn_matrix(None);
}

fn final_spawn_matrix(contention: Option<bool>) {
    let mut blocked = Vec::new();
    let mut lost_starting = Vec::new();
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            let (responsive, retained_starting) = final_spawn(kind, channel, contention);
            if !responsive {
                blocked.push(format!("{kind:?}/{channel:?}"));
            }
            if !retained_starting {
                lost_starting.push(format!("{kind:?}/{channel:?}"));
            }
        }
    }
    assert!(
        blocked.is_empty(),
        "recovery final spawn blocked the next key: {blocked:?}; contention={contention:?}"
    );
    assert!(
        lost_starting.is_empty(),
        "recovery final spawn lost the pending Starting admission: {lost_starting:?}"
    );
}

const fn different_default(kind: AgentKind) -> AgentKind {
    match kind {
        AgentKind::Claude => AgentKind::Codex,
        AgentKind::Codex | AgentKind::Pi => AgentKind::Claude,
    }
}

fn final_spawn(kind: AgentKind, channel: Channel, contention: Option<bool>) -> (bool, bool) {
    with_prepared(kind, channel, TransportRecording::transport, |fixture| {
        let Fixture {
            temporary,
            mut app,
            mine,
            db,
            accepted,
            native,
            handle,
            transport,
            ..
        } = fixture;
        let original = owned_launches(temporary).remove(0).launch_nonce;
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
        let retained_starting = contention.is_none()
            || (app.brain.projected_handles() == [handle]
                && app.brain.active_phase(handle.tab) == Some(AdmissionPhase::Starting));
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
            assert!(Instant::now() < deadline, "recovery spawn did not attach");
            std::thread::yield_now();
        }
        let active = app.receiver.active_durable_run().unwrap();
        assert_eq!(active.claim.job().id(), accepted.job_id());
        assert_eq!(active.attribution.registered_session(), &native);
        assert_eq!(active.attribution.scope().agent_kind(), kind);
        assert_ne!(kind, app.context.agent_kind());
        assert_eq!(transport.launch_specs().len(), 1);
        let specs = transport.launch_specs();
        assert_shared_launch_instructions(
            &specs[0],
            kind,
            match channel {
                Channel::Email => "email",
                Channel::Sms => "sms",
            },
        );
        assert!(specs[0].command.contains(native.as_str()));
        assert!(
            specs[0]
                .command
                .contains(&active.claim.job().token().to_string())
        );
        assert!(
            !specs[0]
                .command
                .contains("private recovery inbound must not replay")
        );
        assert!(transport.inputs().is_empty());
        assert_eq!(app.brain.projected_handles().len(), 1);
        assert_eq!(
            app.brain.active_phase(app.brain.projected_handles()[0].tab),
            Some(AdmissionPhase::Live)
        );
        assert_eq!(app.shell.focus(), Panel::Tasks);
        assert_eq!(owned_launches(temporary)[0].launch_nonce, original);
        assert_eq!(
            db.receiver_job(accepted.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::Launched
        );
        app.shutdown_receiver_runtime();
        assert!(mine.leave().unwrap().is_empty());
        assert!(owned_launches(temporary).is_empty());
        assert_eq!(transport.shutdowns(), 1);
        (responsive, retained_starting)
    })
}

struct Fixture<'a> {
    temporary: &'a tempfile::TempDir,
    app: App,
    mine: crate::ownership::handle::Ownership,
    db: Db,
    clock: ReceiverClock,
    accepted: ReceiverAcceptance,
    native: AgentSession,
    handle: crate::tui::model::SessionHandle,
    transport: TransportRecording,
}

fn with_prepared<T>(
    kind: AgentKind,
    channel: Channel,
    make_transport: impl FnOnce(&TransportRecording) -> Box<dyn AgentTransport>,
    check: impl FnOnce(Fixture<'_>) -> T,
) -> T {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, different_default(kind));
    app.brain.use_real_async_workers_for_test();
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).unwrap();
    let accepted = match channel {
        Channel::Email => {
            accept_email_job(&app, &db, "private recovery inbound must not replay", 100)
        }
        Channel::Sms => accept_sms_job(&app, &db, "private recovery inbound must not replay", 100),
    };
    let native = AgentSession::new(uuid::Uuid::new_v4().to_string()).unwrap();
    seed_due_recovery(&app, &db, &accepted, kind, &native, clock.unix_ms());
    let _claude = (kind == AgentKind::Claude)
        .then(|| ClaudeTranscript::create(app.context.workspace().root(), native.as_str()));
    let _pi = (kind == AgentKind::Pi).then(|| PiSession::create(&temporary, native.as_str()));
    let codex_sessions = temporary.path().join("codex-sessions");
    if kind == AgentKind::Codex {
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
    let _codex = (kind == AgentKind::Codex)
        .then(|| crate::agent::override_codex_sessions_dir_for_test(&codex_sessions));
    let transport = TransportRecording::default();
    app.brain
        .replace_receiver_transport(make_transport(&transport));
    app.tick_receiver();
    join_preparation(&mut app, false, true);
    app.tick_receiver();
    join_preparation(&mut app, true, true);
    let handle = app.brain.projected_handles()[0];
    check(Fixture {
        temporary: &temporary,
        app,
        mine,
        db,
        clock,
        accepted,
        native,
        handle,
        transport,
    })
}

fn seed_due_recovery(
    app: &App,
    db: &Db,
    accepted: &ReceiverAcceptance,
    kind: AgentKind,
    native: &AgentSession,
    now: u64,
) {
    let actor = db
        .receiver_job(accepted.job_id())
        .unwrap()
        .unwrap()
        .inbound()
        .actor
        .clone();
    let scope = SessionScope::new(kind, app.context.workspace().id(), actor);
    SessionStore::register(db, native, "prior-recovery-owner", 41, &scope).unwrap();
    rusqlite::Connection::open(app.context.state_db_path())
        .unwrap()
        .execute(
            "UPDATE brain_sessions SET source = 'startup' WHERE agent_session_id = ?1",
            [native.as_str()],
        )
        .unwrap();
    SessionStore::release(db, "prior-recovery-owner").unwrap();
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
    rusqlite::Connection::open(app.context.state_db_path()).unwrap().execute(
        "UPDATE receiver_jobs SET state = 'retrying', attempt_kind = 'recovery', recovery_count = 1,
             retry_at_unix_ms = ?1, retry_from_state = 'processing', recovery_expires_at_unix_ms = ?2,
             absolute_work_expires_at_unix_ms = ?3 WHERE job_id = ?4",
        rusqlite::params![now, now + 300_000, now + 1_800_000, accepted.job_id().to_string()],
    ).unwrap();
}

mod custody;
