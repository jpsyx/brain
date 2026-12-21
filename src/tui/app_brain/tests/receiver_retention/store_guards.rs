use super::super::receiver_durable_support::{ReceiverClock, accept_email_job};
use super::super::*;

use crate::server::receiver::Channel;
use crate::state::{ReceiverConversationIdentity, ReceiverJobState};

#[test]
fn d71_b4_store_guards_reject_existing_final_answer_intent() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let app = test_app(&temporary, &cli, AgentKind::Claude);
    let clock = ReceiverClock::new();
    let db = Db::open(app.context.workspace()).expect("state DB");
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        email_actor(),
    );

    let accepted = accept_email_job(&app, &db, "final answer guard", 100);
    let claim = db
        .claim_next_receiver_run("fa-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
        .expect("claim")
        .expect("claimed");
    let session = AgentSession::new("fa-sess").expect("sess");
    let reg = db
        .register_receiver_session(
            accepted.conversation_id(),
            &session,
            "fa-inst",
            42,
            &scope,
        )
        .expect("register");
    rusqlite::Connection::open(app.context.state_db_path())
        .expect("db")
        .execute(
            "INSERT INTO receiver_deliveries
               (delivery_id, job_id, job_token, response_kind, envelope_json,
                state, attempt_count, created_at_unix_ms, updated_at_unix_ms)
             VALUES (?1, ?2, ?3, 'final-answer', '{}', 'ready', 0, ?4, ?4)",
            rusqlite::params![
                uuid::Uuid::new_v4().to_string(),
                claim.job().id().to_string(),
                claim.job().token().to_string(),
                clock.unix_ms(),
            ],
        )
        .expect("insert final-answer delivery");

    assert_eq!(
        db.fence_uncertain_ordinary_launch(
            claim.job().id(),
            claim.job().token(),
            "fa-inst",
            &reg,
            clock.unix_ms(),
        )
        .expect("fence guard"),
        None,
        "fence_uncertain_ordinary_launch must reject ExistingTerminalIntent::FinalAnswer"
    );
    assert!(
        !db.terminalize_uncertain_receiver_launch(
            claim.job().id(),
            claim.job().token(),
            "fa-inst",
            Some(&reg),
            clock.unix_ms(),
        )
        .expect("terminalize guard"),
        "terminalize_uncertain_receiver_launch must reject ExistingTerminalIntent::FinalAnswer"
    );
}

#[test]
fn d71_b4_store_guards_record_no_authorized_destination_without_deliveries() {
    let cli = Cli::parse_from(["tasks"]);
    let clock = ReceiverClock::new();

    for use_fence in [true, false] {
        let temporary_un = tempfile::tempdir().expect("tempdir");
        let app_un = test_app(&temporary_un, &cli, AgentKind::Claude);
        let db_un = Db::open(app_un.context.workspace()).expect("state DB");
        let scope_un = SessionScope::new(
            AgentKind::Claude,
            app_un.context.workspace().id(),
            sms_actor(),
        );
        let mut inbound = receiver_job(&app_un, sms_actor(), Channel::Sms, "unreplyable sms");
        inbound.job_id = uuid::Uuid::new_v4();
        inbound.received_at_unix_ms = 100;
        inbound.provider_id = Some(format!("provider-{}", inbound.job_id));
        inbound.response_sender = String::new(); // triggers ReceiverDeliveryRenderError
        let identity = ReceiverConversationIdentity::sms(
            app_un.context.workspace().id(),
            sms_actor().user_id().clone(),
        );
        let accepted = db_un
            .accept_receiver_job(&inbound, &identity)
            .expect("accept unreplyable");
        let claim = db_un
            .claim_next_receiver_run("un-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
            .expect("claim")
            .expect("claimed");
        let session = AgentSession::new("un-sess").expect("sess");
        let reg = db_un
            .register_receiver_session(
                accepted.conversation_id(),
                &session,
                "un-inst",
                42,
                &scope_un,
            )
            .expect("register");

        if use_fence {
            let fenced = db_un
                .fence_uncertain_ordinary_launch(
                    claim.job().id(),
                    claim.job().token(),
                    "un-inst",
                    &reg,
                    clock.unix_ms(),
                )
                .expect("fence unreplyable");
            assert!(
                fenced.as_deref() == Some("un-sess"),
                "use_fence={use_fence}: expected fenced session id"
            );
        } else {
            assert!(
                db_un
                    .terminalize_uncertain_receiver_launch(
                        claim.job().id(),
                        claim.job().token(),
                        "un-inst",
                        Some(&reg),
                        clock.unix_ms(),
                    )
                    .expect("terminalize unreplyable")
            );
        }

        let loaded = db_un
            .receiver_job(accepted.job_id())
            .expect("load")
            .expect("job");
        assert!(
            loaded.state() == ReceiverJobState::Failed,
            "use_fence={use_fence}: unreplyable destination must set state Failed"
        );
        assert!(
            loaded.last_error() == Some("notice-no-authorized-destination"),
            "use_fence={use_fence}: unreplyable destination must set notice-no-authorized-destination"
        );
        let deliveries: i64 = rusqlite::Connection::open(app_un.context.state_db_path())
            .expect("db")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries WHERE job_id = ?1",
                [accepted.job_id().to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            deliveries == 0,
            "use_fence={use_fence}: unreplyable destination must insert 0 deliveries"
        );
    }
}
