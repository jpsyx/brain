#[test]
fn second_tui_cannot_claim_recovery_until_exact_cleanup_is_acknowledged() {
    let temporary = tempfile::tempdir().expect("temporary receiver state");
    let path = temporary.path().join("state.db");
    let fixture = accepted_run_in(
        Db::open_path_with_legacy_identity(
            &path,
            &receiver_workspace_id().to_string(),
            receiver_user_id().as_str(),
        )
        .expect("open first TUI state"),
        "two-tui-cleanup-order",
    );
    let second_tui = Db::open_path_with_legacy_identity(
        &path,
        &receiver_workspace_id().to_string(),
        receiver_user_id().as_str(),
    )
    .expect("open second TUI state");

    let effect = fixture
        .db
        .reconcile_next_receiver_job(301_400)
        .expect("first TUI reconciles stale run")
        .expect("first TUI cleanup effect");
    assert_eq!(effect.cleanup_instance(), Some("ordinary-instance"));
    assert_eq!(effect.cleanup_session_id(), Some("native-session"));
    let pending = second_tui
        .receiver_job(fixture.job_id)
        .expect("load cleanup-pending recovery")
        .expect("cleanup-pending recovery");
    assert_eq!(
        pending.recovery_cleanup_instance(),
        Some("ordinary-instance")
    );
    assert_eq!(
        pending.recovery_cleanup_session_id(),
        Some("native-session")
    );
    assert!(
        second_tui
            .claim_next_receiver_recovery_run("second-tui", 301_400, 331_400)
            .expect("second TUI observes cleanup fence")
            .is_none()
    );
    assert!(
        !fixture
            .db
            .acknowledge_receiver_recovery_cleanup(
                fixture.job_id,
                fixture.ordinary.token(),
                "wrong-instance",
                "native-session",
                301_401,
            )
            .expect("reject wrong cleanup acknowledgement")
    );
    assert!(
        second_tui
            .claim_next_receiver_recovery_run("second-tui", 301_401, 331_401)
            .expect("wrong acknowledgement leaves cleanup fence")
            .is_none()
    );
    assert!(
        fixture
            .db
            .acknowledge_receiver_recovery_cleanup(
                fixture.job_id,
                fixture.ordinary.token(),
                "ordinary-instance",
                "native-session",
                301_402,
            )
            .expect("acknowledge exact cleanup")
    );
    let acknowledged = second_tui
        .receiver_job(fixture.job_id)
        .expect("load acknowledged recovery")
        .expect("acknowledged recovery");
    assert_eq!(acknowledged.recovery_cleanup_instance(), None);
    assert_eq!(acknowledged.recovery_cleanup_session_id(), None);
    let registration_count = second_tui
        .conn
        .query_row(
            "SELECT COUNT(*) FROM receiver_session_registrations
             WHERE workspace_id = ?1 AND conversation_id = ?2",
            rusqlite::params![
                receiver_workspace_id().to_string(),
                fixture.ordinary.conversation_id().to_string(),
            ],
            |row| row.get::<_, i64>(0),
        )
        .expect("count acknowledged registrations");
    assert_eq!(registration_count, 0);
    assert_eq!(
        second_tui
            .claim_next_receiver_recovery_run("second-tui", 301_402, 331_402)
            .expect("claim acknowledged recovery")
            .expect("acknowledged recovery claim")
            .job()
            .id(),
        fixture.job_id
    );
}

#[test]
fn absent_tab_cleanup_requires_the_exact_registration_process_to_be_stale() {
    let live = accepted_run("live-absent-tab-cleanup");
    let live_effect = live
        .db
        .reconcile_next_receiver_job(301_400)
        .expect("persist live cleanup effect")
        .expect("live cleanup effect");
    assert!(!live
        .db
        .receiver_cleanup_registration_is_stale(&live_effect)
        .expect("inspect live cleanup registration"));

    let stale = accepted_run_in(
        Db::open_in_memory()
            .expect("receiver state")
            .with_pid_alive(|_| false),
        "stale-absent-tab-cleanup",
    );
    let stale_effect = stale
        .db
        .reconcile_next_receiver_job(301_400)
        .expect("persist stale cleanup effect")
        .expect("stale cleanup effect");
    assert!(stale
        .db
        .receiver_cleanup_registration_is_stale(&stale_effect)
        .expect("inspect stale cleanup registration"));
}

#[derive(Clone, Copy)]
enum CleanupRegistrationMismatch {
    Frontend,
    Actor,
    Channel,
}

#[test]
fn exact_cleanup_acknowledgement_rejects_registration_outside_conversation_attribution() {
    for mismatch in [
        CleanupRegistrationMismatch::Frontend,
        CleanupRegistrationMismatch::Actor,
        CleanupRegistrationMismatch::Channel,
    ] {
        assert_cleanup_acknowledgement_rejects_mismatch(mismatch);
    }
}

fn assert_cleanup_acknowledgement_rejects_mismatch(mismatch: CleanupRegistrationMismatch) {
    let fixture = accepted_run("cleanup-ack-attribution");
    fixture
        .db
        .reconcile_next_receiver_job(301_400)
        .expect("persist cleanup-pending recovery")
        .expect("cleanup effect");
    let mismatch_sql = match mismatch {
        CleanupRegistrationMismatch::Frontend => {
            "UPDATE receiver_session_registrations SET agent_kind = 'claude'
             WHERE brain_instance_id = 'ordinary-instance';
             UPDATE brain_sessions SET agent_kind = 'claude'
             WHERE brain_instance_id = 'ordinary-instance';"
        }
        CleanupRegistrationMismatch::Actor => {
            "UPDATE receiver_session_registrations SET actor_id = 'mallory'
             WHERE brain_instance_id = 'ordinary-instance';
             UPDATE brain_sessions SET actor_id = 'mallory'
             WHERE brain_instance_id = 'ordinary-instance';"
        }
        CleanupRegistrationMismatch::Channel => {
            "UPDATE receiver_session_registrations SET channel = 'email'
             WHERE brain_instance_id = 'ordinary-instance';
             UPDATE brain_sessions SET channel = 'email'
             WHERE brain_instance_id = 'ordinary-instance';"
        }
    };
    fixture
        .db
        .conn
        .execute_batch(mismatch_sql)
        .expect("misattribute cleanup registration");

    assert!(
        !fixture
            .db
            .acknowledge_receiver_recovery_cleanup(
                fixture.job_id,
                fixture.ordinary.token(),
                "ordinary-instance",
                "native-session",
                301_401,
            )
            .expect("reject misattributed cleanup acknowledgement")
    );
    let pending = fixture
        .db
        .receiver_job(fixture.job_id)
        .expect("load cleanup-pending recovery")
        .expect("cleanup-pending recovery");
    assert_eq!(
        pending.recovery_cleanup_instance(),
        Some("ordinary-instance")
    );
    assert_eq!(
        pending.recovery_cleanup_session_id(),
        Some("native-session")
    );
    let retained: (i64, Option<i64>) = fixture
        .db
        .conn
        .query_row(
            "SELECT
               (SELECT COUNT(*) FROM receiver_session_registrations
                WHERE brain_instance_id = 'ordinary-instance'),
               (SELECT locked_pid FROM brain_sessions
                WHERE brain_instance_id = 'ordinary-instance')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("load retained mismatched cleanup resources");
    assert_eq!(retained, (1, Some(42)));
}

#[test]
fn a_cleanup_waits_while_the_ownership_record_protects_its_instance() {
    use crate::ownership::{model::SessionRole, test_support as owned};

    let home = tempfile::tempdir().unwrap();
    let dead = owned::ended(home.path(), "brain");
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let mut identity = owned::identity("nonce-1", "native-session", SessionRole::Email);
    identity.instance_id = Some("ordinary-instance".to_owned());
    let mut lease = dead.claim(identity).unwrap();
    lease.mark_spawning().unwrap();
    let fixture = accepted_run_in(
        Db::open_in_memory()
            .unwrap()
            .with_pid_alive(|_| false)
            .with_ownership(Some(mine)),
        "protected-cleanup",
    );
    let effect = fixture
        .db
        .reconcile_next_receiver_job(301_400)
        .unwrap()
        .unwrap();
    let stale = || {
        fixture
            .db
            .receiver_cleanup_registration_is_stale(&effect)
            .unwrap()
    };
    assert!(!stale());
    lease.confirm_exit().unwrap();
    assert!(stale());
}
