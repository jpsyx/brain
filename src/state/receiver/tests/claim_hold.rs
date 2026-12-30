fn claimed_job(db: &Db) -> ReceiverJobId {
    let identity = ReceiverConversationIdentity::sms(receiver_workspace_id(), receiver_user_id());
    let accepted = db
        .accept_receiver_job(&receiver_job(None, 100), &identity)
        .unwrap();
    db.claim_next_receiver_run("owner", 1_000, 31_000)
        .unwrap()
        .unwrap();
    accepted.job_id()
}

#[test]
fn a_held_launch_gets_a_fresh_claim_and_launch_deadline() {
    let db = Db::open_in_memory().unwrap();
    let job = claimed_job(&db);

    assert!(
        db.hold_receiver_launch(job, "owner", 30_000, 60_000)
            .unwrap()
    );

    let held = db.receiver_job(job).unwrap().unwrap();
    assert_eq!(held.state(), ReceiverJobState::Claimed);
    assert_eq!(held.launch_expires_at_unix_ms(), Some(150_000));
    assert!(
        !db.hold_receiver_launch(job, "other", 40_000, 70_000)
            .unwrap()
    );
    // The claim ended at 60 seconds, so another TUI may have the job.
    assert!(
        !db.hold_receiver_launch(job, "owner", 60_000, 90_000)
            .unwrap()
    );
}

#[test]
fn a_released_launch_is_due_at_once_and_costs_no_attempt() {
    for launching in [false, true] {
        let db = Db::open_in_memory().unwrap();
        let job = claimed_job(&db);
        if launching {
            assert!(db.prepare_receiver_job_launch(job, "owner", 1_500).unwrap());
        }

        assert!(db.release_receiver_launch(job, "owner", 2_000).unwrap());

        let released = db.receiver_job(job).unwrap().unwrap();
        assert_eq!(released.state(), ReceiverJobState::Retrying);
        assert_eq!(released.retry_count(), 0);
        assert_eq!(released.launch_expires_at_unix_ms(), None);
        assert_eq!(released.last_error(), None);
        let next = db
            .claim_next_receiver_run("next", 2_000, 32_000)
            .unwrap()
            .unwrap();
        assert_eq!(next.job().id(), job);
        assert_eq!(next.job().launch_expires_at_unix_ms(), Some(122_000));
        assert!(db.prepare_receiver_job_launch(job, "next", 2_100).unwrap());
    }
}

/// A launch that really took too long must still cost an attempt.
#[test]
fn a_launch_is_not_released_after_its_deadline_or_by_another_owner() {
    let db = Db::open_in_memory().unwrap();
    let job = claimed_job(&db);

    assert!(!db.release_receiver_launch(job, "other", 2_000).unwrap());
    assert!(!db.release_receiver_launch(job, "owner", 121_000).unwrap());

    let kept = db.receiver_job(job).unwrap().unwrap();
    assert_eq!(kept.state(), ReceiverJobState::Claimed);
    // The claim itself may have ended: nobody else has taken it.
    assert!(db.release_receiver_launch(job, "owner", 120_999).unwrap());
}
