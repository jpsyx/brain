use super::*;
use crate::tui::app_brain::tests::ownership_gates::join_preparation;

#[derive(Clone, Copy)]
enum Rejection {
    ExpiredProbe,
    ExpiredRegistration,
    RegistrationFailed,
    PreparationFailed,
}

#[test]
fn unstarted_ordinary_probe_rejection_keeps_the_next_key_responsive() {
    rejected_without_draining(Rejection::ExpiredProbe);
}

#[test]
fn unstarted_ordinary_registered_owner_loss_keeps_the_next_key_responsive() {
    rejected_without_draining(Rejection::ExpiredRegistration);
}

#[test]
fn unstarted_ordinary_registration_failure_keeps_the_next_key_responsive() {
    rejected_without_draining(Rejection::RegistrationFailed);
}

#[test]
fn unstarted_ordinary_preparation_failure_keeps_the_next_key_responsive() {
    rejected_without_draining(Rejection::PreparationFailed);
}

fn rejected_without_draining(rejection: Rejection) {
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            for maintenance in [false, true] {
                let temporary = tempfile::tempdir().unwrap();
                let (mut app, mine) = test_app_with_ownership(&temporary, kind);
                app.brain.use_real_async_workers_for_test();
                app.receiver.record_intent(true);
                let clock = ReceiverClock::new();
                app.services
                    .replace_receiver_sync_runtime(Box::new(clock.clone()));
                let db = Db::open(app.context.workspace()).unwrap();
                let accepted = match channel {
                    Channel::Email => {
                        accept_email_job(&app, &db, "rejected before preparation", 100)
                    }
                    Channel::Sms => accept_sms_job(&app, &db, "rejected before preparation", 100),
                };
                let transport = TransportRecording::default();
                app.brain.replace_receiver_transport(transport.transport());
                app.tick_receiver();
                join_preparation(&mut app, false, false);
                assert!(owned_launches(&temporary).is_empty());

                let unstarted = mine
                    .claim(crate::ownership::test_support::identity(
                        "unrelated-preparation",
                        "unrelated-native",
                        crate::ownership::model::SessionRole::Additional,
                    ))
                    .unwrap();
                let original = owned_launches(&temporary).remove(0).launch_nonce;
                drop(unstarted);
                install_rejection(&mut app, clock, rejection);
                let abandoned = while_record_busy(&mut app, &mine, maintenance, |app| {
                    app.tick_receiver();
                    assert!(app.brain.projected_handles().is_empty());
                    assert!(!app.receiver.durable_run_kind_is_preparing());
                    mine.has_abandoned()
                });
                assert!(abandoned, "the unrelated claim keeps its cleanup custody");
                assert!(transport.launch_specs().is_empty());
                assert_eq!(transport.shutdowns(), 1);
                let job = db.receiver_job(accepted.job_id()).unwrap().unwrap();
                let registration_failed = matches!(rejection, Rejection::RegistrationFailed);
                assert_eq!(
                    job.state(),
                    if registration_failed {
                        ReceiverJobState::Retrying
                    } else {
                        ReceiverJobState::Claimed
                    }
                );
                assert_eq!(job.retry_count(), u32::from(registration_failed));
                let registrations: i64 = rusqlite::Connection::open(app.context.state_db_path())
                    .unwrap()
                    .query_row(
                        "SELECT COUNT(*) FROM receiver_session_registrations",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(registrations, 0);
                if !maintenance {
                    assert_eq!(owned_launches(&temporary)[0].launch_nonce, original);
                }
                mine.retry_abandoned().unwrap();
                assert!(owned_launches(&temporary).is_empty());
                app.shutdown_receiver_runtime();
                assert!(mine.leave().unwrap().is_empty());
            }
        }
    }
}

fn install_rejection(app: &mut App, clock: ReceiverClock, rejection: Rejection) {
    let sql = match rejection {
        Rejection::ExpiredProbe | Rejection::ExpiredRegistration => {
            let boundary = if matches!(rejection, Rejection::ExpiredProbe) {
                ReceiverLaunchBoundary::AvailabilityProbe
            } else {
                ReceiverLaunchBoundary::Registration
            };
            app.receiver.install_launch_boundary_hook(
                boundary,
                Box::new(move || clock.advance(Duration::from_secs(31))),
            );
            return;
        }
        Rejection::RegistrationFailed => {
            "CREATE TRIGGER reject_registration
             BEFORE INSERT ON receiver_session_registrations
             BEGIN SELECT RAISE(FAIL, 'injected registration failure'); END;"
        }
        Rejection::PreparationFailed => {
            "CREATE TRIGGER reject_preparation
             BEFORE UPDATE OF state ON receiver_jobs WHEN NEW.state = 'launching'
             BEGIN SELECT RAISE(FAIL, 'injected preparation failure'); END;"
        }
    };
    rusqlite::Connection::open(app.context.state_db_path())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}
