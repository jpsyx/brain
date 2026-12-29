use super::*;
use crate::{agent::compiled_fixture, pty_pane::PtyPane};

#[derive(Default)]
struct Attempts {
    spawns: usize,
    shutdowns: usize,
    refuse_preparation: bool,
    fail_next_shutdown: bool,
}

struct PartialSecondSpawn {
    pane: PtyPane,
    attempts: Arc<Mutex<Attempts>>,
}

impl AgentTransport for PartialSecondSpawn {
    fn prepare_spawn(&mut self) -> Result<(), AgentError> {
        if self.attempts.lock().unwrap().refuse_preparation {
            return Err(AgentError::Transport("reuse refused".to_owned()));
        }
        AgentTransport::prepare_spawn(&mut self.pane)
    }

    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        let mut fixture_spec = spec.clone();
        fixture_spec.command = "exec /bin/sleep 60".to_owned();
        AgentTransport::spawn(&mut self.pane, &fixture_spec)?;
        let mut attempts = self.attempts.lock().unwrap();
        attempts.spawns += 1;
        let second_spawn = attempts.spawns == 2;
        drop(attempts);
        if second_spawn {
            return Err(AgentError::Transport(
                "failed after starting child".to_owned(),
            ));
        }
        Ok(())
    }

    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        AgentTransport::send(&mut self.pane, input)
    }

    fn snapshot(&self) -> String {
        self.pane.contents()
    }

    fn is_alive(&self) -> bool {
        self.pane.is_alive()
    }

    fn child_pid(&self) -> Option<u32> {
        AgentTransport::child_pid(&self.pane)
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        let mut attempts = self.attempts.lock().unwrap();
        attempts.shutdowns += 1;
        if std::mem::take(&mut attempts.fail_next_shutdown) {
            return Err(AgentError::Transport(
                "group exit is unconfirmed".to_owned(),
            ));
        }
        drop(attempts);
        AgentTransport::shutdown(&mut self.pane)
    }
}

impl Drop for PartialSecondSpawn {
    fn drop(&mut self) {
        // A regression panic must still end this fixture's actual PTY group.
        let _ = AgentTransport::shutdown(&mut self.pane);
    }
}

fn configured_pty(
    kind: AgentKind,
    temporary: &Path,
) -> (AgentController, LaunchRequest, Arc<Mutex<Attempts>>) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{0}/fake_{0}.sh", kind.as_str()));
    let binary = compiled_fixture::wrap_script(temporary, kind.as_str(), &script, &[]);
    let home = temporary.join("home");
    let root = temporary.join("workspace");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        home.join(".claude.json"),
        r#"{"hasCompletedOnboarding":true}"#,
    )
    .unwrap();
    let id = WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap();
    crate::workspace::WorkspaceManifest::new(id)
        .write_new(&root)
        .unwrap();
    let workspace = Arc::new(
        WorkspaceContext::new(
            &home,
            id,
            WorkspaceName::parse("reuse").unwrap(),
            &root,
            "pablo",
            &home,
        )
        .unwrap(),
    );
    let actor = crate::actor::test_actor("pablo");
    let attempts = Arc::new(Mutex::new(Attempts::default()));
    let controller = AgentController::for_workspace_with_command(
        Arc::clone(&workspace),
        kind,
        crate::agent::frontend::shell_quote(&binary.display().to_string()),
        actor.clone(),
        Box::new(PartialSecondSpawn {
            pane: PtyPane::new(24, 80),
            attempts: Arc::clone(&attempts),
        }),
    );
    let request = LaunchRequest::from_trusted_context(
        workspace,
        actor,
        SessionPlan::fresh(AgentSession::new("22222222-3333-4444-5555-666666666666").unwrap()),
        None,
        AccessMode::Unrestricted,
    )
    .with_hook_metadata(HookMetadata::new(vec![
        ("CLAUDE_CONFIG_DIR".to_owned(), String::new()),
        (
            "CLAUDE_SECURESTORAGE_CONFIG_DIR".to_owned(),
            "fixture".to_owned(),
        ),
        (
            "CODEX_HOME".to_owned(),
            home.join(".codex").display().to_string(),
        ),
    ]));
    (controller, request, attempts)
}

#[test]
fn an_unowned_partial_spawn_after_shutdown_keeps_the_callers_first_cleanup_attempt() {
    for kind in [AgentKind::Claude, AgentKind::Codex, AgentKind::Pi] {
        for fail_first_cleanup in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut controller, request, attempts) = configured_pty(kind, temporary.path());
            controller.launch(&request).unwrap();
            controller.shutdown().unwrap();
            assert!(!controller.is_alive().unwrap());
            assert_eq!(attempts.lock().unwrap().shutdowns, 1);
            attempts.lock().unwrap().fail_next_shutdown = fail_first_cleanup;

            let error = controller.launch(&request).unwrap_err();
            assert!(
                error.to_string().contains("failed after starting child"),
                "{error}"
            );
            assert!(controller.active_lifecycle_dir().is_none());
            assert!(!controller.has_pending_cleanup());
            assert_eq!(attempts.lock().unwrap().spawns, 2);
            assert_eq!(
                attempts.lock().unwrap().shutdowns,
                1,
                "spawn must leave cleanup to its caller"
            );
            assert!(
                controller.is_alive().unwrap(),
                "partial child must still be live"
            );

            let first_cleanup = controller.shutdown();
            assert_eq!(
                first_cleanup.is_err(),
                fail_first_cleanup,
                "{kind:?}: {first_cleanup:?}"
            );
            assert_eq!(
                controller.is_alive().unwrap(),
                fail_first_cleanup,
                "{kind:?}: successful cleanup must stop the partial child"
            );
            assert_eq!(
                attempts.lock().unwrap().shutdowns,
                2,
                "{kind:?}: caller cleanup must reach the transport"
            );
            if fail_first_cleanup {
                controller.shutdown().unwrap();
                assert!(!controller.is_alive().unwrap());
            }
            let expected_shutdowns = if fail_first_cleanup { 3 } else { 2 };
            controller.shutdown().unwrap();
            assert_eq!(attempts.lock().unwrap().shutdowns, expected_shutdowns);
            assert_eq!(controller.transport.child_pid(), None);
        }
    }
}

#[test]
fn a_readiness_refusal_after_shutdown_does_not_reopen_cleanup() {
    for kind in [AgentKind::Claude, AgentKind::Codex, AgentKind::Pi] {
        let temporary = tempfile::tempdir().unwrap();
        let (mut controller, request, attempts) = configured_pty(kind, temporary.path());
        controller.launch(&request).unwrap();
        controller.shutdown().unwrap();
        attempts.lock().unwrap().refuse_preparation = true;

        let error = controller.launch(&request).unwrap_err();
        assert!(error.to_string().contains("reuse refused"), "{error}");
        controller.shutdown().unwrap();
        assert_eq!(attempts.lock().unwrap().spawns, 1);
        assert_eq!(attempts.lock().unwrap().shutdowns, 1);
        assert!(!controller.is_alive().unwrap());
    }
}
