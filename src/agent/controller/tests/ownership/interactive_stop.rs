use super::*;

struct WriterAfterStop {
    path: Option<std::path::PathBuf>,
    writer: Arc<Mutex<Option<rusqlite::Connection>>>,
}

impl AgentTransport for WriterAfterStop {
    fn spawn(&mut self, _: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }
    fn send(&mut self, _: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }
    fn snapshot(&self) -> String {
        String::new()
    }
    fn is_alive(&self) -> bool {
        self.path.is_some()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        if let Some(path) = self.path.take() {
            let writer = rusqlite::Connection::open(path).unwrap();
            writer.execute_batch("BEGIN IMMEDIATE").unwrap();
            *self.writer.lock().unwrap() = Some(writer);
        }
        Ok(())
    }
}

#[test]
fn contention_after_confirmed_transport_exit_retains_the_exact_lease_for_retry() {
    for role in [
        SessionRole::Main,
        SessionRole::Additional,
        SessionRole::Skill,
        SessionRole::Email,
        SessionRole::Sms,
    ] {
        let home = tempfile::tempdir().unwrap();
        let mine = owner(&home, "brain");
        let writer = Arc::new(Mutex::new(None));
        let (mut controller, result) = start(
            &mine,
            Box::new(WriterAfterStop {
                path: Some(mine.record_file().path.clone()),
                writer: Arc::clone(&writer),
            }),
            role,
            resume("conversation"),
        );
        result.unwrap();
        let original = controller.watched_launch().unwrap().nonce;

        assert!(!controller.shutdown_interactive().unwrap(), "{role:?}");

        assert!(!controller.transport.is_alive());
        assert!(controller.active_bundle.is_none());
        assert!(controller.has_pending_cleanup());
        let record = Record::open(home.path(), owned::BOOT).unwrap();
        assert_eq!(
            record.contents().unwrap().owners[0].launch.launch_nonce,
            original
        );
        assert!(!controller.shutdown_interactive().unwrap());
        drop(writer.lock().unwrap().take());
        assert!(controller.shutdown_interactive().unwrap());
        assert!(!controller.has_pending_cleanup());
        assert_eq!(states(&home).len(), usize::from(role == SessionRole::Main));
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn a_lost_or_damaged_record_still_stops_the_transport_without_becoming_contention() {
    for missing in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let mine = owner(&home, "brain");
        let (controller, recording, workspace, actor) = controller();
        let mut controller = controller.with_ownership(Some(mine.clone()));
        controller
            .launch(
                &request(workspace, actor, resume("conversation"))
                    .with_session_role(SessionRole::Additional, "Taxes"),
            )
            .unwrap();
        let path = &mine.record_file().path;
        let saved = home.path().join("original-record");
        let kept = if missing {
            std::fs::rename(path, &saved).unwrap();
            &saved
        } else {
            rusqlite::Connection::open(path)
                .unwrap()
                .execute_batch("ALTER TABLE claims RENAME TO saved_claims")
                .unwrap();
            path
        };
        let before = std::fs::read(kept).unwrap();

        assert!(controller.shutdown_interactive().unwrap());

        assert!(recording.events().contains(&Event::Shutdown));
        assert!(!controller.has_pending_cleanup());
        assert_eq!(std::fs::read(kept).unwrap(), before);
    }
}

#[test]
fn a_record_that_lost_its_identity_still_lets_an_owned_agent_stop() {
    for loss in owned::IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = owner(&home, "brain");
        let (controller, recording, workspace, actor) = controller();
        let mut controller = controller.with_ownership(Some(mine.clone()));
        controller
            .launch(
                &request(workspace, actor, resume("conversation"))
                    .with_session_role(SessionRole::Additional, "Taxes"),
            )
            .unwrap();
        loss.apply(home.path());
        let before = std::fs::read(&mine.record_file().path).unwrap();

        assert!(controller.shutdown_interactive().unwrap(), "{loss:?}");

        assert!(recording.events().contains(&Event::Shutdown));
        assert!(!controller.has_pending_cleanup());
        assert_eq!(
            std::fs::read(&mine.record_file().path).unwrap(),
            before,
            "{loss:?}"
        );
    }
}
