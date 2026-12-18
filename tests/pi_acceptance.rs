//! The facade driving a real fake `pi` process: the argv pi actually receives,
//! the bytes its terminal actually gets, and the environment it runs in.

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
}

impl ProcessTransport {
    const fn new() -> Self {
        Self { child: None }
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
            .ok_or_else(|| AgentError::Transport("pi stdin is unavailable".to_owned()))?;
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
            child.wait().expect("fake pi exits after stdin closes");
        }
        Ok(())
    }
}

#[test]
fn facade_drives_a_real_fake_pi_process_with_semantic_input() {
    let fixture = Fixture::new();
    let mut controller = AgentController::configured(
        &fixture.command,
        AgentKind::Pi,
        fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    let request = fixture.request(
        SessionPlan::fresh(AgentSession::new("fresh-pi-session").unwrap()),
        Some("initial text stays one argument"),
    );

    controller.launch(&request).expect("fresh pi launch");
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
    // Project-local trust is declined, Brain's own extension is loaded by path,
    // and Brain's chosen session id identifies the conversation.
    assert!(log.contains("arg|0|--no-approve"), "{log}");
    assert!(log.contains("arg|1|--skill"), "{log}");
    assert!(
        log.contains(&format!(
            "arg|2|{}",
            fixture
                .command
                .workspace
                .root()
                .join(".agents/skills")
                .display()
        )),
        "{log}"
    );
    assert!(log.contains("arg|3|--append-system-prompt"), "{log}");
    assert!(log.contains("Acceptance workspace guidance."), "{log}");
    assert!(log.contains("arg|5|--extension"), "{log}");
    assert!(log.contains(".brain/hooks/pi_brain_extension.ts"), "{log}");
    assert!(log.contains("arg|7|--session-id"), "{log}");
    assert!(log.contains("arg|8|fresh-pi-session"), "{log}");
    // `--` keeps an option-looking prompt one argument.
    assert!(log.contains("arg|9|--"), "{log}");
    assert!(
        log.contains("arg|10|initial text stays one argument"),
        "{log}"
    );
    // ESC[200~literal input ESC[201~ CR
    //   ESC[200~busy follow-up ESC[201~ ESC[13;3u
    //   /new CR
    // The submit key is Enter; the busy-turn follow-up is pi's Alt+Enter queue
    // in its CSI u form, which is why those two differ.
    assert!(
        log.contains(
            "input|1b5b3230307e6c69746572616c20696e7075741b5b3230317e0d\
             1b5b3230307e6275737920666f6c6c6f772d75701b5b3230317e1b5b31333b3375\
             2f6e65770d"
        ),
        "{log}"
    );
    assert!(log.contains("env|BRAIN_ACTOR_ID"), "{log}");
    assert!(log.contains("env|BRAIN_AGENT_KIND"), "{log}");
    assert!(log.contains("env|BRAIN_ROOT"), "{log}");
    assert!(!log.contains("initial-provider-secret"), "{log}");
}

/// pi's `--session-id` opens an existing session and creates a missing one, so
/// a resumed launch names the same flag with the id Brain validated.
#[test]
fn facade_resumes_a_recorded_session_through_the_same_session_flag() {
    let fixture = Fixture::new();
    let mut controller = AgentController::configured(
        &fixture.command,
        AgentKind::Pi,
        fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    // Resume *evidence* is the session file pi writes, unit-tested in
    // `agent::pi::sessions`; this is about the command a validated plan builds.
    let session = AgentSession::new("recorded-pi-session").unwrap();
    let request = fixture.request(SessionPlan::resume(session), Some("resume safely"));

    controller.launch(&request).expect("resumed pi launch");
    controller.shutdown().expect("shutdown");

    let log = fixture.log();
    assert!(log.contains("arg|7|--session-id"), "{log}");
    assert!(log.contains("arg|8|recorded-pi-session"), "{log}");
    assert!(log.contains("arg|9|--"), "{log}");
    assert!(log.contains("arg|10|resume safely"), "{log}");
}

#[test]
fn facade_deduplicates_no_approve_and_managed_extension_and_rejects_approve() {
    let fixture = Fixture::new_with_extra_args(
        "-na --no-approve -e .brain/hooks/pi_brain_extension.ts",
    );
    let mut controller = AgentController::configured(
        &fixture.command,
        AgentKind::Pi,
        fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    let session = AgentSession::new("dedupe-pi-session").unwrap();
    let request = fixture.request(SessionPlan::fresh(session), None);
    controller.launch(&request).expect("deduped pi launch");
    controller.shutdown().expect("shutdown");

    let log = fixture.log();
    let no_approve_count = log
        .lines()
        .filter(|line| {
            line.starts_with("arg|")
                && (line.ends_with("|--no-approve") || line.ends_with("|-na"))
        })
        .count();
    assert_eq!(
        no_approve_count, 1,
        "expected exactly one --no-approve / -na flag, got {no_approve_count} in:\n{log}"
    );
    let ext_count = log
        .lines()
        .filter(|line| line.starts_with("arg|") && line.contains("pi_brain_extension.ts"))
        .count();
    assert_eq!(
        ext_count, 1,
        "expected managed pi_brain_extension.ts exactly once, got {ext_count} in:\n{log}"
    );

    // Forbidden -a / --approve must fail closed.
    let approve_fixture = Fixture::new_with_extra_args("--approve");
    let mut approve_controller = AgentController::configured(
        &approve_fixture.command,
        AgentKind::Pi,
        approve_fixture.command.actor.clone(),
        Box::new(ProcessTransport::new()),
    );
    let req = approve_fixture.request(
        SessionPlan::fresh(AgentSession::new("approve-pi-session").unwrap()),
        None,
    );
    assert!(
        approve_controller.launch(&req).is_err(),
        "--approve must be rejected"
    );
}

struct Fixture {
    _temporary: tempfile::TempDir,
    command: CommandContext,
    log_path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::new_with_extra_args("")
    }

    fn new_with_extra_args(extra_args: &str) -> Self {
        let temporary = tempfile::tempdir().expect("temporary acceptance root");
        let home = temporary.path().join("home");
        let root = temporary.path().join("family");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(root.join(".config/extensions")).unwrap();
        std::fs::create_dir_all(root.join(".brain/hooks")).unwrap();
        std::fs::write(
            root.join(".brain/hooks/pi_brain_extension.ts"),
            include_str!("../scripts/pi_brain_extension.ts"),
        )
        .unwrap();
        std::fs::write(
            root.join(".config/extensions/workspace.md"),
            "[workspace:context]\nAcceptance workspace guidance.",
        )
        .unwrap();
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
        let log_path = temporary.path().join("pi.log");
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pi/fake_pi.sh");
        let log_str = log_path.display().to_string();
        let launcher = compiled_fixture::wrap_script(
            temporary.path(),
            "pi-launcher",
            &fake,
            &[
                ("PI_TEST_LOG", &log_str),
                ("INITIAL_PROVIDER_TOKEN", "initial-provider-secret"),
            ],
        );
        let configured = if extra_args.is_empty() {
            shell_word(&launcher)
        } else {
            format!("{} {extra_args}", shell_word(&launcher))
        };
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
                            "pi_cmd".to_owned(),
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
        std::fs::read_to_string(&self.log_path).expect("fake pi log")
    }
}

fn shell_word(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}
