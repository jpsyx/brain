use super::receiver_durable_answer_cleanup::{
    answer_fixture, completion_evidence_count, delivery_count, job_state,
};
use super::receiver_durable_support::publish_valid_completion;

use crate::state::ReceiverJobState;

#[test]
// Task 3 privacy policy: keep this assertion boolean so failure output never prints private values.
#[allow(clippy::assert_is_empty)]
fn crash_before_answer_commit_retains_agent_work_and_blocks_the_next_job() {
    let (_temporary, mut app, db, first, second, transport) = answer_fixture();
    let artifact = publish_valid_completion(&app, "answer before commit crash");
    app.receiver
        .install_after_completion_validation_hook(Box::new(|| {
            panic!("injected crash before answer commit");
        }));

    let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.tick_receiver()));

    assert!(crash.is_err());
    assert!(
        job_state(&db, first.job_id()) == ReceiverJobState::Launched,
        "pre-commit crash changed the active job state"
    );
    assert!(
        job_state(&db, second.job_id()) == ReceiverJobState::Queued,
        "pre-commit crash changed the queued job state"
    );
    assert!(
        delivery_count(&app, first.job_id()) == 0,
        "pre-commit crash created a delivery"
    );
    assert!(
        db.receiver_conversation(first.conversation_id())
            .expect("load pre-commit conversation")
            .expect("durable conversation")
            .transcript_markdown()
            .is_empty()
    );
    assert!(artifact.exists());
    assert!(
        transport.shutdowns() == 0,
        "controller shut down before commit"
    );
}

#[test]
fn crash_after_answer_commit_preserves_one_answer_and_releases_the_agent_lane() {
    let (_temporary, mut app, db, first, second, transport) = answer_fixture();
    let artifact = publish_valid_completion(&app, "answer survives post-commit crash");
    app.receiver
        .install_after_completion_commit_hook(Box::new(|| {
            panic!("injected crash after answer commit");
        }));

    let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.tick_receiver()));

    assert!(crash.is_err());
    assert!(
        job_state(&db, first.job_id()) == ReceiverJobState::AnswerReady,
        "post-commit crash changed the active job state"
    );
    assert!(
        job_state(&db, second.job_id()) == ReceiverJobState::Queued,
        "post-commit crash changed the queued job state"
    );
    assert!(
        delivery_count(&app, first.job_id()) == 1,
        "post-commit crash changed the delivery count"
    );
    assert!(
        completion_evidence_count(&app, first.job_id()) == 1,
        "post-commit crash changed the evidence count"
    );
    let transcript = db
        .receiver_conversation(first.conversation_id())
        .expect("load post-commit conversation")
        .expect("durable conversation")
        .transcript_markdown()
        .to_owned();
    assert!(
        transcript
            .matches("answer survives post-commit crash")
            .count()
            == 1,
        "post-commit recovery recorded the answer the wrong number of times"
    );
    assert!(artifact.exists(), "post-commit cleanup did not run");
    assert!(
        transport.shutdowns() == 0,
        "controller shut down before post-commit recovery"
    );
    assert!(
        db.claim_next_receiver_run("restart-owner", 2, 30_002)
            .expect("claim after post-commit crash")
            .expect("later agent work is available")
            .job()
            .id()
            == second.job_id(),
        "post-commit crash exposed the wrong later job"
    );
}

#[test]
fn completion_survives_sender_config_deletion_and_uses_the_accepted_identity() {
    let (_temporary, mut app, db, first, _second, _transport) = answer_fixture();
    let registry_store = app.context.command().registry_store.clone();
    let mut registry = crate::workspace::RegistryStore::load_from(registry_store.path())
        .expect("machine registry");
    registry
        .workspaces
        .get_mut(app.context.workspace().name())
        .expect("selected workspace")
        .env
        .remove("resend_from_email");
    registry_store
        .replace(&registry)
        .expect("delete mutable sender configuration");
    publish_valid_completion(&app, "answer after sender config deletion");

    app.tick_receiver();

    assert!(
        job_state(&db, first.job_id()) == ReceiverJobState::AnswerReady,
        "sender config deletion prevented durable answer completion"
    );
    let envelope_json: String = rusqlite::Connection::open(app.context.state_db_path())
        .expect("open receiver state")
        .query_row(
            "SELECT envelope_json FROM receiver_deliveries WHERE job_id = ?1",
            [first.job_id().to_string()],
            |row| row.get(0),
        )
        .expect("load frozen delivery envelope");
    let envelope: crate::state::ReceiverDeliveryEnvelope =
        serde_json::from_str(&envelope_json).expect("decode frozen delivery envelope");
    assert!(
        envelope
            .email()
            .is_some_and(|email| email.sender() == "brain@example.test"),
        "delivery did not retain the sender stored at acceptance"
    );
}
