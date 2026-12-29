use super::*;

type ProbeChange = Box<dyn FnOnce()>;
thread_local! {
    static PROBE_CHANGE: std::cell::RefCell<Option<ProbeChange>> = const { std::cell::RefCell::new(None) };
}

fn dead_pid_with_concurrent_change(_: i32) -> bool {
    PROBE_CHANGE.with_borrow_mut(|change| {
        if let Some(change) = change.take() {
            change();
        }
    });
    false
}

#[test]
fn cleanup_refuses_durable_changes_while_proving_the_dead_owner() {
    for mutation in [
        "UPDATE brain_sessions SET locked_pid = 42 WHERE brain_instance_id = 'ordinary-instance'",
        "UPDATE receiver_jobs SET job_token = '00000000-0000-4000-8000-000000000001'",
        "UPDATE receiver_session_registrations SET actual_session_id = 'rotated-again'",
        "UPDATE brain_sessions SET source = 'fork' WHERE brain_instance_id = 'ordinary-instance'",
        "UPDATE receiver_session_registrations SET actor_id = 'replacement-actor'",
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("state.db");
        let mut fixture = accepted_run_in(
            Db::open_path_with_legacy_identity(
                &path,
                &receiver_workspace_id().to_string(),
                receiver_user_id().as_str(),
            )
            .unwrap(),
            "changed-during-proof",
        );
        let effect = fixture
            .db
            .reconcile_next_receiver_job(301_400)
            .unwrap()
            .unwrap();
        let racing = rusqlite::Connection::open(path).unwrap();
        PROBE_CHANGE.with_borrow_mut(|change| {
            *change = Some(Box::new(move || {
                racing.execute_batch(mutation).unwrap();
            }));
        });
        fixture.db = fixture.db.with_pid_alive(dead_pid_with_concurrent_change);
        let effects = std::cell::Cell::new(0);
        assert!(
            !fixture
                .db
                .cleanup_stale_receiver_registration(&effect, 301_401, || {
                    effects.set(effects.get() + 1);
                    Ok(true)
                })
                .unwrap(),
            "accepted changed proof: {mutation}"
        );
        assert_eq!(
            effects.get(),
            0,
            "file effect after changed proof: {mutation}"
        );
        assert!(
            fixture
                .db
                .receiver_job(fixture.job_id)
                .unwrap()
                .unwrap()
                .recovery_cleanup_instance()
                .is_some()
        );
        let registrations: i64 = fixture
            .db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM receiver_session_registrations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(registrations, 1);
    }
}

#[test]
fn refused_or_failed_file_cleanup_retains_authority_then_retries() {
    let fixture = accepted_run_in(
        Db::open_in_memory().unwrap().with_pid_alive(|_| false),
        "file-cleanup-refusal",
    );
    let effect = fixture
        .db
        .reconcile_next_receiver_job(301_400)
        .unwrap()
        .unwrap();
    assert!(
        !fixture
            .db
            .cleanup_stale_receiver_registration(&effect, 301_401, || Ok(false))
            .unwrap()
    );
    assert!(
        fixture
            .db
            .cleanup_stale_receiver_registration(&effect, 301_401, || anyhow::bail!(
                "file cleanup failed"
            ))
            .is_err()
    );
    assert!(
        fixture
            .db
            .receiver_job(fixture.job_id)
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance()
            .is_some()
    );
    assert!(
        fixture
            .db
            .claim_next_receiver_recovery_run("contender", 301_402, 331_402)
            .unwrap()
            .is_none()
    );
    let effects = std::cell::Cell::new(0);
    assert!(
        fixture
            .db
            .cleanup_stale_receiver_registration(&effect, 301_403, || {
                effects.set(effects.get() + 1);
                Ok(true)
            })
            .unwrap()
    );
    assert_eq!(effects.get(), 1);
    assert!(
        fixture
            .db
            .claim_next_receiver_recovery_run("contender", 301_404, 331_404)
            .unwrap()
            .is_some()
    );
}
