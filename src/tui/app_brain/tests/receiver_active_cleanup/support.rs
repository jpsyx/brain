use super::super::receiver_attachment_worker_support::ControlledAttachmentWorker;
use super::*;
use crate::server::receiver::{AttachmentRef, StagedAttachment};
use crate::state::{EmailLineage, ReceiverConversationIdentity};

pub(super) fn each(mut check: impl FnMut(Fixture)) {
    let mut failed = Vec::new();
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                check(Fixture::new(kind, channel));
            }));
            if result.is_err() {
                failed.push(format!("{kind:?}/{channel:?}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "active receiver cleanup failed: {failed:?}"
    );
}

pub(super) struct Fixture {
    pub(super) app: App,
    pub(super) mine: crate::ownership::handle::Ownership,
    pub(super) db: Db,
    pub(super) clock: ReceiverClock,
    pub(super) transport: TransportRecording,
    pub(super) handle: SessionHandle,
    pub(super) claim: ReceiverRunClaim,
    pub(super) attribution: ReceiverSessionAttribution,
    pub(super) lifecycle: PathBuf,
    pub(super) attachment: PathBuf,
    pub(super) artifacts: [PathBuf; 3],
    pub(super) nonce: String,
    temporary: tempfile::TempDir,
}

impl Fixture {
    pub(super) fn new(kind: AgentKind, channel: Channel) -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).unwrap();
        let actor = match channel {
            Channel::Email => email_actor(),
            Channel::Sms => sms_actor(),
        };
        let mut inbound = receiver_job(&app, actor.clone(), channel, "active cleanup request");
        inbound.received_at_unix_ms = 100;
        inbound.authenticated_sender = match channel {
            Channel::Email => "member@example.test",
            Channel::Sms => "+15551234567",
        }
        .to_owned();
        inbound.thread_participants = vec![inbound.authenticated_sender.clone()];
        inbound.response_email =
            (channel == Channel::Email).then(|| inbound.authenticated_sender.clone());
        inbound.attachments.push(AttachmentRef {
            url: "https://media.example.test/active.txt".to_owned(),
            provider_id: Some("active-attachment".to_owned()),
            content_type: Some("text/plain".to_owned()),
            filename: Some("active.txt".to_owned()),
        });
        let identity = match channel {
            Channel::Email => ReceiverConversationIdentity::email(
                app.context.workspace().id(),
                actor.user_id().clone(),
                EmailLineage::verified("active-thread").unwrap(),
            ),
            Channel::Sms => ReceiverConversationIdentity::sms(
                app.context.workspace().id(),
                actor.user_id().clone(),
            ),
        };
        db.accept_receiver_job(&inbound, &identity).unwrap();
        let worker = ControlledAttachmentWorker::default();
        app.services
            .replace_receiver_attachment_runtime(Box::new(worker.clone()));
        let transport = TransportRecording::default();
        app.brain.replace_receiver_transport(transport.transport());
        app.tick_receiver();
        assert_eq!(worker.starts(), 1);
        let directory = app
            .context
            .workspace()
            .paths()
            .inbox_dir()
            .join("active-owned");
        std::fs::create_dir_all(&directory).unwrap();
        let attachment = directory.join("active.txt");
        std::fs::write(&attachment, "staged local attachment").unwrap();
        worker.complete_with_cleanup_clock(
            worker.stage(0),
            directory,
            vec![StagedAttachment {
                source: "active-attachment".to_owned(),
                path: Some(attachment.clone()),
                error: None,
            }],
            clock.clone(),
            Duration::ZERO,
        );
        app.tick_receiver();
        let active = app
            .receiver
            .active_durable_run()
            .expect("ordinary Active run");
        let claim = active.claim.clone();
        let attribution = active.attribution.clone();
        let lifecycle = app
            .brain
            .receiver_run_controller(active.tab_id)
            .unwrap()
            .active_lifecycle_dir()
            .unwrap()
            .to_path_buf();
        let handle = app.brain.projected_handles()[0];
        let response = app
            .context
            .workspace()
            .paths()
            .responses_dir()
            .join(format!("{}.json", attribution.instance()));
        let observation = app
            .context
            .workspace()
            .paths()
            .receiver_observations_dir()
            .join(format!("{}.json", attribution.instance()));
        let artifacts = [
            response,
            observation.clone(),
            observation.with_extension("json.lock"),
        ];
        for path in &artifacts {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "retained artifact").unwrap();
        }
        let nonce = owned_launches(&temporary).remove(0).launch_nonce;
        Self {
            app,
            mine,
            db,
            clock,
            transport,
            handle,
            claim,
            attribution,
            lifecycle,
            attachment,
            artifacts,
            nonce,
            temporary,
        }
    }

    pub(super) fn assert_retained(&mut self) {
        let run = self.app.receiver.take_durable_run();
        let active = match &run {
            DurableReceiverRun::Active(active) => active,
            DurableReceiverRun::CleanupPending(pending) => &pending.active,
            _ => panic!("lost exact active cleanup authority"),
        };
        assert_eq!(active.claim, self.claim);
        assert_eq!(active.attribution, self.attribution);
        assert_eq!(BrainTab::Session(active.tab_id), self.handle.tab);
        let crate::tui::receiver::ActiveReceiverRun {
            _attachments: attachments,
            ..
        } = active;
        assert_eq!(
            attachments.staged()[0].path.as_ref(),
            Some(&self.attachment)
        );
        assert_eq!(self.app.brain.projected_handles(), [self.handle]);
        assert_eq!(
            self.app
                .brain
                .receiver_run_controller(active.tab_id)
                .unwrap()
                .active_lifecycle_dir(),
            Some(self.lifecycle.as_path())
        );
        self.app.receiver.store_durable_run(run);
        assert!(self.lifecycle.exists());
        assert!(self.attachment.exists());
        assert!(self.artifacts.iter().all(|path| path.exists()));
        assert_eq!(owned_launches(&self.temporary)[0].launch_nonce, self.nonce);
        assert_eq!(self.transport.launch_specs().len(), 1);
    }

    pub(super) fn assert_stopped(&self) {
        assert!(self.app.receiver.active_durable_run().is_none());
        assert!(self.app.brain.receiver_run_observations().is_empty());
        assert!(!self.lifecycle.exists());
        assert!(!self.attachment.exists());
        assert!(self.artifacts.iter().all(|path| !path.exists()));
        assert!(owned_launches(&self.temporary).is_empty());
        assert_eq!(self.transport.launch_specs().len(), 1);
        assert!(self.mine.leave().unwrap().is_empty());
    }

    pub(super) fn assert_input_blocked(&mut self) {
        assert_eq!(
            self.app.brain.active_phase(self.handle.tab),
            Some(crate::tui::state::AdmissionPhase::Closing)
        );
        self.app.select_brain_tab(self.handle.tab);
        crate::tui::handlers::handle_session_tab_key(
            &mut self.app,
            &crossterm::event::KeyEvent::new(
                KeyCode::Char('x'),
                crossterm::event::KeyModifiers::NONE,
            ),
            false,
        );
        assert!(self.transport.inputs().is_empty());
    }
}
