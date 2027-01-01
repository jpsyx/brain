//! A hook can hold the workspace writer when a receiver tick revokes its grant.

use super::*;

#[test]
fn a_tick_keeps_custody_while_the_workspace_writer_is_held_at_the_first_revocation() {
    tick_under_contention(false);
}

#[test]
fn a_tick_keeps_custody_while_the_workspace_writer_is_held_at_the_second_revocation() {
    tick_under_contention(true);
}

/// Switching the receiver off revokes a finished launch that no tick has read.
fn tick_under_contention(second_revocation: bool) {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let first_stop = FirstStop::default();
        let transport = first_stop.transport(recording.transport());
        let mut f = Fixture::prepare(temporary, kind, channel, transport);
        f.issue();
        f.unread();
        let held = HeldLock::default();
        let path = f.app.context.state_db_path().to_path_buf();
        if second_revocation {
            let held = held.clone();
            first_stop.run(move || held.hold(workspace_writer(&path)));
        } else {
            held.hold(workspace_writer(&path));
        }

        held.while_held(&mut f.app, |app| {
            app.receiver.record_intent(false);
            for _ in 0..4 {
                app.tick_receiver();
            }
        });

        assert!(f.app.receiver.is_cleanup_pending(), "{kind:?} {channel:?}");
        assert_eq!(recording.shutdowns(), usize::from(second_revocation));
        assert_eq!(registrations(&f.app).len(), 1);
        assert_eq!(owned_launches(temporary).len(), 1);
        assert!(delivery_rows(&f.app, f.job.job_id()).is_empty());
        f.drain();
        let rows = delivery_rows(&f.app, f.job.job_id());
        assert_eq!(rows.len(), 1, "{kind:?} {channel:?}");
        assert_eq!(rows[0].1, "ready");
        assert_eq!(recording.shutdowns(), 1, "{kind:?} {channel:?}");
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

#[test]
fn a_job_is_not_queued_again_before_a_contended_revocation_is_retried() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let writer = workspace_writer(f.app.context.state_db_path());
        f.app.receiver.record_intent(false);
        f.app.tick_receiver();
        assert!(f.app.receiver.is_cleanup_pending(), "{kind:?} {channel:?}");
        drop(writer);

        // An unfenced launch this old is queued again when jobs are reconciled.
        f.clock.advance(Duration::from_secs(125));
        f.app.receiver.record_intent(true);
        f.app.tick_receiver();

        assert_eq!(recording.shutdowns(), 0, "the agent already stopped");
        let job = f.db.receiver_job(f.job.job_id()).unwrap().unwrap();
        assert_eq!(job.retry_count(), 0, "{kind:?} {channel:?}");
        f.drain();
        assert_eq!(recording.shutdowns(), 1, "{kind:?} {channel:?}");
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

#[test]
fn ticks_revoke_between_the_tries_of_a_waiting_start_hook() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let spec = recording.launch_specs().remove(0);
        let grant = Path::new(environment_value(&spec, "BRAIN_LIFECYCLE_DIR")).join("grant.json");
        let record = record_writer(&f.mine);
        let session = f.hook_session(kind);
        let mut hook = LaunchHook::start(&spec, kind, &session);
        hook.wait_for_a_try(f.app.context.state_db_path());

        f.app.receiver.record_intent(false);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut slowest = Duration::ZERO;
        while grant.exists() {
            assert!(Instant::now() < deadline, "{kind:?} {channel:?}");
            let started = Instant::now();
            f.app.tick_receiver();
            next_search_key(&mut f.app);
            slowest = slowest.max(started.elapsed());
        }
        assert!(slowest < Duration::from_secs(1), "{kind:?}: {slowest:?}");
        assert_eq!(recording.shutdowns(), 0, "{kind:?}: stopped unrecorded");

        drop(record);
        hook.finish();
        let bound: u32 = rusqlite::Connection::open(f.app.context.state_db_path())
            .unwrap()
            .query_row(
                "SELECT count(*) FROM brain_sessions WHERE agent_session_id = ?1",
                [&session],
                |row| row.get(0),
            )
            .unwrap();
        // Claude's session is the one this launch already saved.
        if kind != AgentKind::Claude {
            assert_eq!(bound, 0, "{kind:?}: a revoked hook bound its session");
        }
        f.drain();
        assert_eq!(recording.shutdowns(), 1, "{kind:?} {channel:?}");
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

impl Fixture {
    /// The conversation the agent of this launch would report at its start.
    fn hook_session(&self, kind: AgentKind) -> String {
        if kind != AgentKind::Claude {
            return uuid::Uuid::new_v4().to_string();
        }
        rusqlite::Connection::open(self.app.context.state_db_path())
            .unwrap()
            .query_row(
                "SELECT agent_session_id FROM brain_sessions WHERE locked_pid IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }
}
