use std::sync::mpsc;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyEvent, KeyModifiers};

use super::receiver_durable_cancel::delivery_rows;
use super::receiver_durable_delivery::ScriptedDeliveryExecution;
use super::receiver_durable_support::{
    ReceiverClock, accept_email_job, accept_sms_job, publish_valid_completion,
    publish_valid_rotated_completion,
};
use super::*;
use crate::server::receiver::Channel;
use crate::state::{ReceiverJobId, ReceiverJobState};

#[test]
fn receiver_cancel_keeps_input_responsive_and_retains_exact_cleanup_under_contention() {
    responsive_cleanup(false);
}

#[test]
fn receiver_answer_cleanup_keeps_input_responsive_without_losing_its_reply() {
    responsive_cleanup(true);
}

#[test]
fn final_quit_waits_for_receiver_cancellation_and_answer_cleanup() {
    for kind in AgentKind::ALL {
        for answer in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            app.receiver.record_intent(true);
            let db = Db::open(app.context.workspace()).unwrap();
            accept_email_job(&app, &db, "quit cleanup", 100);
            let transport = TransportRecording::default();
            app.brain.replace_receiver_transport(transport.transport());
            app.tick_receiver();
            transport.fail_next_shutdown("synthetic exit uncertainty");
            if answer {
                if kind == AgentKind::Claude {
                    publish_valid_completion(&app, "preserved answer");
                } else {
                    publish_valid_rotated_completion(
                        &app,
                        &uuid::Uuid::new_v4().to_string(),
                        "preserved answer",
                    );
                }
                app.tick_receiver();
                assert_eq!(app.receiver.pending_answer_controller_cleanups(), 1);
            } else {
                app.close_receiver_tab(app.brain.projected_handles()[0]);
                assert!(app.receiver.is_cleanup_pending());
            }
            let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
            writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
            let (finished, receive) = mpsc::channel();
            let release = std::thread::spawn(move || {
                let waited = receive.recv_timeout(Duration::from_millis(250)).is_err();
                writer.execute_batch("ROLLBACK").unwrap();
                waited
            });
            app.shutdown_receiver_runtime();
            let _ = finished.send(());
            assert!(
                release.join().unwrap(),
                "ordered quit returned while cleanup was blocked"
            );
            assert_eq!(transport.shutdowns(), 2);
            assert_eq!(app.receiver.pending_answer_controller_cleanups(), 0);
            assert!(owned_launches(&temporary).is_empty());
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

fn responsive_cleanup(answer: bool) {
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            for maintenance in [false, true] {
                let temporary = tempfile::tempdir().unwrap();
                let (mut app, mine) = test_app_with_ownership(&temporary, kind);
                app.receiver.record_intent(true);
                app.services.replace_receiver_delivery_execution(Box::new(
                    ScriptedDeliveryExecution::acknowledged(),
                ));
                let clock = ReceiverClock::new();
                app.services
                    .replace_receiver_sync_runtime(Box::new(clock.clone()));
                let db = Db::open(app.context.workspace()).unwrap();
                let accepted = match channel {
                    Channel::Email => accept_email_job(&app, &db, "first request", 100),
                    Channel::Sms => accept_sms_job(&app, &db, "first request", 100),
                };
                let first = TransportRecording::default();
                app.brain.replace_receiver_transport(first.transport());
                app.tick_receiver();
                assert_eq!(first.launch_specs().len(), 1);
                let handle = app.brain.projected_handles()[0];
                let original = owned_launches(&temporary).remove(0).launch_nonce;
                let artifact = answer.then(|| {
                    if kind == AgentKind::Claude {
                        publish_valid_completion(&app, "durable answer")
                    } else {
                        publish_valid_rotated_completion(
                            &app,
                            &uuid::Uuid::new_v4().to_string(),
                            "durable answer",
                        )
                    }
                });
                let (pending, rows) = while_record_busy(&mut app, &mine, maintenance, |app| {
                    if answer {
                        app.tick_receiver();
                    } else {
                        app.close_receiver_tab(handle);
                    }
                    app.tick_receiver();
                    let pending = if answer {
                        app.receiver.pending_answer_controller_cleanups() == 1
                    } else {
                        app.receiver.is_cleanup_pending()
                    };
                    let rows = delivery_rows(app, accepted.job_id());
                    (pending, rows)
                });
                assert!(
                    pending,
                    "{kind:?} {channel:?} maintenance={maintenance}: receiver cleanup lost custody; queue={} active={} shutdowns={} delivery={rows:?}",
                    app.receiver.pending_answer_controller_cleanups(),
                    app.receiver.active_durable_run().is_some(),
                    first.shutdowns()
                );
                assert_eq!(rows.len(), 1);
                if answer {
                    assert!(matches!(rows[0].1.as_str(), "ready" | "delivering"));
                    assert!(rows[0].2.contains("durable answer"));
                } else {
                    assert_eq!(rows[0].1, "cleanup-gated");
                }
                assert_eq!(owned_launches(&temporary)[0].launch_nonce, original);
                if let Some(artifact) = artifact.as_ref() {
                    assert!(artifact.exists());
                }
                settle_cleanup(
                    &mut app,
                    &temporary,
                    &first,
                    accepted.job_id(),
                    artifact,
                    answer,
                );

                accept_email_job(&app, &db, "next request", 200);
                let next = TransportRecording::default();
                app.brain.replace_receiver_transport(next.transport());
                clock.advance(Duration::from_secs(2));
                app.tick_receiver();
                assert_eq!(next.launch_specs().len(), 1);
                app.close_receiver_tab(handle);
                assert_eq!(next.shutdowns(), 0, "stale close stopped a newer receiver");
                assert_eq!(
                    first.launch_specs().len(),
                    1,
                    "canceled or answered work replayed"
                );
                app.shutdown_receiver_runtime();
                assert!(mine.leave().unwrap().is_empty());
            }
        }
    }
}

fn settle_cleanup(
    app: &mut App,
    temporary: &tempfile::TempDir,
    first: &TransportRecording,
    job_id: ReceiverJobId,
    artifact: Option<PathBuf>,
    answer: bool,
) {
    let db = Db::open(app.context.workspace()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !owned_launches(temporary).is_empty() {
        app.tick_receiver();
        assert!(
            Instant::now() < deadline,
            "cleanup did not retry automatically"
        );
        std::thread::yield_now();
    }
    assert_eq!(first.launch_specs().len(), 1);
    assert_eq!(
        db.receiver_job(job_id).unwrap().unwrap().state(),
        if answer {
            ReceiverJobState::Done
        } else {
            ReceiverJobState::AnswerReady
        }
    );
    assert_eq!(delivery_rows(app, job_id).len(), 1);
    if !answer {
        assert_eq!(delivery_rows(app, job_id)[0].1, "ready");
    }
    if let Some(artifact) = artifact {
        assert!(!artifact.exists());
    }
    assert_eq!(app.receiver.pending_answer_controller_cleanups(), 0);
    assert!(!app.receiver.is_cleanup_pending());
}

pub(super) fn while_record_busy<T>(
    app: &mut App,
    mine: &crate::ownership::handle::Ownership,
    maintenance: bool,
    action: impl FnOnce(&mut App) -> T,
) -> T {
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let drain = maintenance.then(|| {
        let mine = mine.clone();
        std::thread::spawn(move || mine.maintain(|_| None))
    });
    if maintenance {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !mine.record_locked_for_test() {
            assert!(
                Instant::now() < deadline,
                "maintenance did not take the record"
            );
            std::thread::yield_now();
        }
    }
    let (input, handled) = mpsc::channel();
    let release = std::thread::spawn(move || {
        let responsive = handled.recv_timeout(Duration::from_secs(1)).is_ok();
        writer.execute_batch("ROLLBACK").unwrap();
        responsive
    });
    let result = action(app);
    app.focus_tasks();
    crate::tui::event_loop::update_application(
        app,
        &Event::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
    );
    assert!(app.tasks.is_searching());
    let _ = input.send(());
    let responsive = release.join().unwrap();
    if let Some(drain) = drain {
        drain.join().unwrap().unwrap();
    }
    assert!(responsive, "receiver cleanup blocked the next key");
    result
}
