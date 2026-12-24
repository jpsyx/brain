fn open_two_dbs(temp: &tempfile::TempDir) -> (Db, Db) {
    let path = temp.path().join("state.db");
    let open = || {
        Db::open_path_with_legacy_identity(&path, &receiver_workspace_id().to_string(), "test-user")
            .unwrap()
    };
    (open(), open())
}

fn conversation_identity_for_channel(
    channel: crate::server::receiver::Channel,
    suffix: &str,
) -> ReceiverConversationIdentity {
    match channel {
        crate::server::receiver::Channel::Sms => {
            ReceiverConversationIdentity::sms(receiver_workspace_id(), receiver_user_id())
        }
        crate::server::receiver::Channel::Email => ReceiverConversationIdentity::email(
            receiver_workspace_id(),
            receiver_user_id(),
            EmailLineage::verified(format!("thread-{suffix}")).unwrap(),
        ),
    }
}

fn delivery_rows_for_job(db: &Db, job_id: ReceiverJobId) -> Vec<(String, String, String)> {
    let mut stmt = db
        .conn
        .prepare(
            "SELECT response_kind, state, envelope_json
             FROM receiver_deliveries WHERE job_id = ?1 ORDER BY created_at_unix_ms",
        )
        .unwrap();
    stmt.query_map([job_id.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn cancel_receiver_run_settles_unanswered_job_and_rejects_late_completion_on_two_connections() {
    let temp = tempfile::tempdir().unwrap();
    let (db_a, db_b) = open_two_dbs(&temp);
    let pid = i32::try_from(std::process::id()).unwrap();

    for (idx, channel) in [
        crate::server::receiver::Channel::Email,
        crate::server::receiver::Channel::Sms,
    ]
    .into_iter()
    .enumerate()
    {
        let mut inbound = receiver_job_for(
            receiver_workspace_id(),
            channel,
            Some(&format!("cancel-prov-{idx}")),
            1_000 + u64::try_from(idx).unwrap() * 10,
        );
        if channel == crate::server::receiver::Channel::Email {
            inbound.response_email = Some("sender@example.test".to_owned());
        }
        let identity = conversation_identity_for_channel(channel, &format!("cancel-{idx}"));
        let accepted = db_a.accept_receiver_job(&inbound, &identity).unwrap();
        let claimed = db_a
            .claim_next_receiver_run("owner-a", 1_100, 31_100)
            .unwrap()
            .expect("claimed job");
        let token = claimed.job().token();
        assert!(
            db_a.prepare_receiver_job_launch(accepted.job_id(), "owner-a", 1_150)
                .unwrap()
        );
        let session_id = format!("native-cancel-{idx}");
        let instance = format!("receiver-inst-{idx}");
        let scope = crate::agent::SessionScope::new(
            crate::agent::AgentKind::Codex,
            receiver_workspace_id(),
            inbound.actor.clone(),
        );
        let registered_session = crate::agent::AgentSession::new(&session_id).unwrap();
        register_observation_session(
            &db_a,
            accepted.conversation_id(),
            &inbound,
            &instance,
            &session_id,
        );
        let attribution = ReceiverSessionAttribution::new(
            accepted.conversation_id(),
            instance.clone(),
            registered_session.clone(),
            scope,
        );
        let launch_obs = launch_observation(token, &instance, &session_id, 1_200);
        assert!(
            db_a.commit_receiver_job_launch(accepted.job_id(), "owner-a", &launch_obs)
                .unwrap()
        );

        let request = CancelRequest {
            workspace_id: receiver_workspace_id(),
            job_id: accepted.job_id(),
            token,
            conversation_id: accepted.conversation_id(),
            actor: inbound.actor.clone(),
            channel,
            agent_kind: crate::agent::AgentKind::Claude,
            attempt_kind: claimed.job().attempt_kind(),
            claim_owner: "owner-a".to_owned(),
            instance: Some(instance.clone()),
            pid,
            handle_generation: 1,
            registered_session_id: Some(session_id.clone()),
            actual_session_id: None,
            observation_revision: Some(0),
            spawned_locally: true,
            now_unix_ms: 1_500,
        };
        assert!(
            !format!("{request:?}").contains(&token.to_string()),
            "CancelRequest Debug must redact raw token"
        );

        let outcome = db_a.cancel_receiver_run(&request).unwrap();
        let CancelOutcome::Canceled { cleanup } = outcome else {
            panic!("expected Canceled outcome, got {outcome:?}");
        };
        let effect = cleanup.expect("spawned receiver cancel must require cleanup and gate notice");
        assert!(effect.cleanup_instance().is_some());

        // Duplicate cancellation is idempotent (AlreadyTerminal).
        assert_eq!(
            db_b.cancel_receiver_run(&request).unwrap(),
            CancelOutcome::AlreadyTerminal
        );

        // Late completion on second connection cannot overwrite the canceled winner.
        let completion = ReceiverCompletionRequest {
            job_id: accepted.job_id(),
            token,
            owner: "owner-a",
            registration: &attribution,
            completed_session: &registered_session,
            answer: "too late answer",
            observed_at_unix_ms: 1_600,
            authorized_at_unix_ms: 1_600,
        };
        assert_eq!(
            db_b.complete_receiver_job_with_observation(&completion, None)
                .unwrap(),
            None
        );

        // Verify exactly one unavailable-notice delivery with exact CANCELED_NOTICE_BODY.
        let deliveries = delivery_rows_for_job(&db_b, accepted.job_id());
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].0, "unavailable-notice");
        assert_eq!(deliveries[0].1, "cleanup-gated");
        assert!(deliveries[0].2.contains(CANCELED_NOTICE_BODY));

        // Acknowledge cleanup so FIFO unblocks for the second channel iteration.
        assert!(
            db_b.acknowledge_receiver_recovery_cleanup(
                effect.job_id(),
                effect.token(),
                effect.cleanup_instance().unwrap(),
                effect.cleanup_session_id().unwrap(),
                1_700,
            )
            .unwrap()
        );
        let after_ack = delivery_rows_for_job(&db_b, accepted.job_id());
        assert_eq!(after_ack[0].1, "ready");
    }
}

#[test]
fn answer_committed_first_outranks_cancellation_and_never_inserts_cancel_notice() {
    let temp = tempfile::tempdir().unwrap();
    let (db_a, db_b) = open_two_dbs(&temp);
    let pid = i32::try_from(std::process::id()).unwrap();

    let fixture = super::binding::completion_fixture_in(db_a, ReceiverJobState::Processing);
    let job_before = fixture
        .db
        .receiver_job(fixture.job_id)
        .unwrap()
        .expect("receiver job");

    // Commit final answer on db_a first.
    assert!(
        fixture
            .db
            .complete_receiver_job_with_observation(&fixture.request(), None)
            .unwrap()
            .is_some()
    );

    // Cancel on db_b loses to the committed answer.
    let request = CancelRequest {
        workspace_id: receiver_workspace_id(),
        job_id: fixture.job_id,
        token: fixture.token,
        conversation_id: fixture.registration.conversation_id(),
        actor: job_before.inbound().actor.clone(),
        channel: job_before.inbound().channel,
        agent_kind: crate::agent::AgentKind::Codex,
        attempt_kind: job_before.attempt_kind(),
        claim_owner: "owner".to_owned(),
        instance: Some(fixture.registration.instance().to_owned()),
        pid,
        handle_generation: 1,
        registered_session_id: Some(fixture.registration.registered_session().as_str().to_owned()),
        actual_session_id: Some(fixture.completed_session.as_str().to_owned()),
        observation_revision: Some(0),
        spawned_locally: true,
        now_unix_ms: 1_500,
    };
    assert_eq!(
        db_b.cancel_receiver_run(&request).unwrap(),
        CancelOutcome::AnswerWon
    );
    let deliveries = delivery_rows_for_job(&db_b, fixture.job_id);
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].0, "final-answer");
}

#[test]
fn pre_spawn_cancellation_releases_registration_and_marks_notice_ready_immediately() {
    let temp = tempfile::tempdir().unwrap();
    let (db_a, db_b) = open_two_dbs(&temp);
    let pid = i32::try_from(std::process::id()).unwrap();

    let inbound = receiver_job_for(
        receiver_workspace_id(),
        crate::server::receiver::Channel::Sms,
        Some("pre-spawn-prov"),
        1_000,
    );
    let identity =
        conversation_identity_for_channel(crate::server::receiver::Channel::Sms, "pre-spawn");
    let accepted = db_a.accept_receiver_job(&inbound, &identity).unwrap();
    let claimed = db_a
        .claim_next_receiver_run("owner-a", 1_100, 31_100)
        .unwrap()
        .expect("claimed");
    let token = claimed.job().token();
    register_observation_session(
        &db_a,
        accepted.conversation_id(),
        &inbound,
        "pre-spawn-inst",
        "pre-spawn-native",
    );

    let request = CancelRequest {
        workspace_id: receiver_workspace_id(),
        job_id: accepted.job_id(),
        token,
        conversation_id: accepted.conversation_id(),
        actor: inbound.actor,
        channel: crate::server::receiver::Channel::Sms,
        agent_kind: crate::agent::AgentKind::Claude,
        attempt_kind: claimed.job().attempt_kind(),
        claim_owner: "owner-a".to_owned(),
        instance: Some("pre-spawn-inst".to_owned()),
        pid,
        handle_generation: 1,
        registered_session_id: Some("pre-spawn-native".to_owned()),
        actual_session_id: None,
        observation_revision: None,
        spawned_locally: false,
        now_unix_ms: 1_200,
    };

    assert_eq!(
        db_a.cancel_receiver_run(&request).unwrap(),
        CancelOutcome::Canceled { cleanup: None }
    );
    let job = db_b.receiver_job(accepted.job_id()).unwrap().unwrap();
    assert_eq!(job.state(), ReceiverJobState::AnswerReady);
    assert!(job.recovery_cleanup_instance().is_none());
    let deliveries = delivery_rows_for_job(&db_b, accepted.job_id());
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].0, "unavailable-notice");
    assert_eq!(deliveries[0].1, "ready");
    assert!(deliveries[0].2.contains(CANCELED_NOTICE_BODY));
}
