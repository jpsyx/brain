#[path = "support/compiled_fixture_wrap.rs"]
mod compiled_fixture;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
};

use brain::{
    access::AccessMode,
    agent::{
        AgentController, AgentError, AgentKind, AgentSession, AgentTransport, InputSequence,
        LaunchRequest, LaunchSpec, SessionPlan,
    },
    users::{USERS_SCHEMA_VERSION, User, UserId, Users, UsersStore},
    workspace::{
        CommandContext, MachineRegistry, REGISTRY_SCHEMA_VERSION, RegistryStore, WorkspaceContext,
        WorkspaceId, WorkspaceName, WorkspaceRecord,
    },
};

struct ProcessTransport {
    child: Option<Child>,
    shutdowns: usize,
}

impl ProcessTransport {
    const fn new() -> Self {
        Self {
            child: None,
            shutdowns: 0,
        }
    }
}

impl AgentTransport for ProcessTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &spec.command])
            .current_dir(&spec.cwd)
            .envs(spec.environment.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        self.child = Some(
            command
                .spawn()
                .map_err(|error| AgentError::Transport(error.to_string()))?,
        );
        Ok(())
    }

    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        let stdin = self
            .child
            .as_mut()
            .and_then(|child| child.stdin.as_mut())
            .ok_or_else(|| AgentError::Transport("OpenCode stdin is unavailable".to_owned()))?;
        stdin
            .write_all(&input.flattened())
            .and_then(|()| stdin.flush())
            .map_err(|error| AgentError::Transport(error.to_string()))
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.child.is_some()
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            child
                .wait()
                .expect("fake OpenCode exits after stdin closes");
            self.shutdowns += 1;
        }
        Ok(())
    }
}

#[test]
fn facade_drives_a_real_fake_opencode_process_with_semantic_input() {
    let fixture = Fixture::new();
    let mut controller = AgentController::configured(
        &fixture.command,
        AgentKind::OpenCode,
        fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    let request = fixture.request(
        SessionPlan::fresh(AgentSession::new("pending-opencode").unwrap()),
        Some("initial text stays one argument"),
    );

    controller.launch(&request).expect("fresh OpenCode launch");
    controller
        .type_text("literal input")
        .expect("literal typing");
    controller.submit_now().expect("immediate submit");
    controller
        .queue_after_active_turn("busy follow-up")
        .expect("native busy-turn follow-up");
    controller.start_new_session().expect("new session command");
    controller.shutdown().expect("first shutdown");
    controller.shutdown().expect("idempotent shutdown");

    let log = fixture.log();
    assert!(log.contains("launch|"), "{log}");
    assert!(log.contains("arg|0|--agent"), "{log}");
    assert!(log.contains("arg|1|brain"), "{log}");
    assert!(log.contains("arg|2|--prompt"), "{log}");
    assert!(
        log.contains("arg|3|initial text stays one argument"),
        "{log}"
    );
    // ESC[200~literal input ESC[201~ CR ESC[200~busy follow-up ESC[201~ CR /new CR
    // Text arrives as a bracketed paste so no ESC can be read as a mode change;
    // only the semantic submit and new-session keys land as real keystrokes.
    assert!(
        log.contains(
            "input|1b5b3230307e6c69746572616c20696e7075741b5b3230317e0d\
             1b5b3230307e6275737920666f6c6c6f772d75701b5b3230317e0d2f6e65770d"
        ),
        "{log}"
    );
    assert!(log.contains("env|BRAIN_ACTOR_ID"), "{log}");
    assert!(log.contains("env|BRAIN_AGENT_KIND"), "{log}");
    assert!(log.contains("env|OPENCODE_CONFIG_CONTENT"), "{log}");
    assert!(!log.contains("env|BRAIN_OPENCODE_RESUME_ID"), "{log}");
    assert!(!log.contains("|--mini"), "{log}");
    assert!(!log.contains("initial-provider-secret"), "{log}");
}

#[test]
fn facade_passes_a_validated_resume_session_as_one_argument() {
    let fixture = Fixture::new_with_version("1.19.5");
    let mut controller = AgentController::configured(
        &fixture.command,
        AgentKind::OpenCode,
        fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    let session = AgentSession::new("session-1").unwrap();
    assert!(
        controller
            .resume_candidate_exists(&session)
            .expect("workspace-scoped session discovery")
    );
    let request = fixture.request(SessionPlan::resume(session), Some("resume safely"));

    controller
        .launch(&request)
        .expect("resumed OpenCode launch");
    controller.shutdown().expect("shutdown");

    let log = fixture.log();
    assert!(log.contains("|--mini"), "{log}");
    assert!(log.contains("|--session"), "{log}");
    assert!(log.contains("|session-1"), "{log}");
    assert!(log.contains("|--prompt"), "{log}");
    assert!(log.contains("|resume safely"), "{log}");
    assert!(log.contains("env|BRAIN_OPENCODE_RESUME_ID"), "{log}");
}

#[test]
fn facade_rejects_prompted_resume_on_uncharacterized_version_and_omits_mini_on_idle_resume() {
    let fixture = Fixture::new_with_version("1.18.14");
    let mut controller = AgentController::configured(
        &fixture.command,
        AgentKind::OpenCode,
        fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    let session = AgentSession::new("session-1").unwrap();
    assert!(
        controller
            .resume_candidate_exists(&session)
            .expect("workspace-scoped session discovery")
    );

    // Idle resume on uncharacterized version succeeds WITHOUT --mini.
    let idle_request = fixture.request(SessionPlan::resume(session.clone()), None);
    controller
        .launch(&idle_request)
        .expect("idle resumed OpenCode launch");
    controller.shutdown().expect("shutdown");
    let log = fixture.log();
    assert!(!log.contains("|--mini"), "{log}");
    assert!(log.contains("env|BRAIN_OPENCODE_RESUME_ID"), "{log}");

    // Prompted resume on uncharacterized 1.18.14 fails closed even when --help lists --mini.
    let prompted_request = fixture.request(SessionPlan::resume(session), Some("resume turn"));
    assert!(
        controller.launch(&prompted_request).is_err(),
        "prompted resume must fail on uncharacterized version"
    );
}

struct Fixture {
    _temporary: tempfile::TempDir,
    command: CommandContext,
    log_path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::new_with_version("1.18.14")
    }

    fn new_with_version(version: &str) -> Self {
        let temporary = tempfile::tempdir().expect("temporary acceptance root");
        let home = temporary.path().join("home");
        let root = temporary.path().join("family");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("AGENTS.md"), "Acceptance workspace guidance.").unwrap();
        let id = WorkspaceId::parse("11111111-1111-4111-8111-111111111111").unwrap();
        brain::workspace::WorkspaceManifest::new(id)
            .write_new(&root)
            .unwrap();
        let name = WorkspaceName::parse("family").unwrap();
        let workspace = Arc::new(
            WorkspaceContext::new(&home, id, name.clone(), &root, "pablo", &root).unwrap(),
        );
        UsersStore::save(
            &workspace,
            &Users {
                schema_version: USERS_SCHEMA_VERSION,
                users: vec![User {
                    id: UserId::parse("pablo").unwrap(),
                    name: "Pablo".to_owned(),
                    phones: Vec::new(),
                    emails: Vec::new(),
                    response_email: None,
                }],
            },
        )
        .unwrap();
        let log_path = temporary.path().join("opencode.log");
        let fake =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode/fake_opencode.sh");
        let log_str = log_path.display().to_string();
        let launcher = compiled_fixture::wrap_script(
            temporary.path(),
            "opencode-launcher",
            &fake,
            &[
                ("OPENCODE_TEST_LOG", &log_str),
                ("FAKE_OPENCODE_VERSION", version),
                ("INITIAL_PROVIDER_TOKEN", "initial-provider-secret"),
            ],
        );
        let configured = shell_word(&launcher);
        let store = RegistryStore::from_path(home.join(".config/brain/env.json"));
        store
            .replace(&MachineRegistry {
                schema_version: REGISTRY_SCHEMA_VERSION,
                default_workspace: name.clone(),
                workspaces: BTreeMap::from([(
                    name,
                    WorkspaceRecord {
                        workspace_id: id,
                        root,
                        aliases: BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env: serde_json::Map::from_iter([(
                            "opencode_cmd".to_owned(),
                            serde_json::Value::String(configured),
                        )]),
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .unwrap();
        let command = CommandContext::new(workspace, store).unwrap();
        Self {
            _temporary: temporary,
            command,
            log_path,
        }
    }

    fn request(&self, plan: SessionPlan, prompt: Option<&str>) -> LaunchRequest {
        LaunchRequest::from_trusted_context(
            Arc::clone(&self.command.workspace),
            self.command.actor.clone(),
            plan,
            prompt.map(str::to_owned),
            AccessMode::Unrestricted,
        )
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log_path).expect("fake OpenCode log")
    }
}

fn shell_word(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}
