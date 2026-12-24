use super::*;
use crate::tui::app_state::AppInit;

mod session_support;
pub(crate) use session_support::*;

mod recording;
pub(super) use recording::*;

const WORKSPACE_ID: &str = "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b";
pub(super) const ACCEPTED_INGRESS: &str = "57b162df-983a-45c3-ac7e-bad94eb27a99";
pub(super) const ACCEPTED_LOCAL_CAPABILITY: &str = "57b162df-983a-45c3-ac7e-bad94eb27a99";

struct TestWorkspaceFixture {
    root: PathBuf,
    context: CommandContext,
}

impl TestWorkspaceFixture {
    fn build(temporary: &tempfile::TempDir) -> Self {
        let root = temporary.path().join("family");
        let canonical_home =
            std::fs::canonicalize(temporary.path()).expect("canonical test home directory");
        std::fs::create_dir_all(root.join("tasks")).expect("create task directory");
        std::fs::create_dir_all(root.join(".config")).expect("create config directory");
        if !crate::workspace::WorkspaceManifest::path(&root).exists() {
            crate::workspace::WorkspaceManifest::new(WorkspaceId::parse(WORKSPACE_ID).unwrap())
                .write_new(&root)
                .unwrap();
            std::fs::create_dir_all(root.join(".config/extensions")).unwrap();
            std::fs::write(
                root.join(".config/extensions/workspace.md"),
                "[workspace:context]\nShared fixture instructions.\nChannel: email",
            )
            .unwrap();
        }
        std::fs::write(
            root.join("tasks/tasks.csv"),
            "task_uuid,task_id,task_name,status,assigned_to,system_key\n",
        )
        .expect("write tasks");
        std::fs::write(
            root.join("tasks/habits.csv"),
            "task_uuid,task_id,task_name,status,assigned_to,system_key\n",
        )
        .expect("write habits");
        let fake_claude = crate::agent::compiled_fixture::fake_claude_bin();
        let fake_codex = crate::agent::compiled_fixture::fake_codex_bin();
        let fake_opencode = crate::agent::compiled_fixture::fake_opencode_bin();
        let fake_pi = crate::agent::compiled_fixture::fake_pi_bin();
        std::fs::write(
            root.join(".config/config.json"),
            serde_json::json!({
                "claude_cmd": fake_claude.display().to_string(),
            })
            .to_string(),
        )
        .expect("write test agent command");
        std::fs::write(
            canonical_home.join(".claude.json"),
            serde_json::json!({
                "hasCompletedOnboarding": true,
                "projects": {},
            })
            .to_string(),
        )
        .expect("write test claude native profile");
        let workspace = WorkspaceContext::new(
            &canonical_home,
            WorkspaceId::parse(WORKSPACE_ID).expect("valid workspace id"),
            WorkspaceName::parse("family").expect("valid workspace name"),
            &root,
            "pablo",
            &canonical_home,
        )
        .expect("workspace context");
        let registry_store = RegistryStore::from_path(temporary.path().join("env.json"));
        registry_store
            .replace(&crate::workspace::MachineRegistry {
                schema_version: crate::workspace::REGISTRY_SCHEMA_VERSION,
                default_workspace: workspace.name().clone(),
                workspaces: std::collections::BTreeMap::from([(
                    workspace.name().clone(),
                    crate::workspace::WorkspaceRecord {
                        workspace_id: workspace.id(),
                        root: workspace.root().to_path_buf(),
                        aliases: std::collections::BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env: serde_json::Map::from_iter([
                            (
                                "codex_cmd".to_owned(),
                                serde_json::Value::String(fake_codex.display().to_string()),
                            ),
                            (
                                "opencode_cmd".to_owned(),
                                serde_json::Value::String(fake_opencode.display().to_string()),
                            ),
                            (
                                "pi_cmd".to_owned(),
                                serde_json::Value::String(fake_pi.display().to_string()),
                            ),
                            (
                                "twilio_from_number".to_owned(),
                                serde_json::Value::String("+12125550100".to_owned()),
                            ),
                            (
                                "resend_from_email".to_owned(),
                                serde_json::Value::String("Brain <brain@example.test>".to_owned()),
                            ),
                        ]),
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("write test registry");
        let context = CommandContext::for_test(Arc::new(workspace), registry_store, "pablo");
        Self { root, context }
    }
}

pub(super) fn test_app(
    temporary: &tempfile::TempDir,
    task_options: impl Into<crate::tasks::view::TaskViewOptions>,
    agent_kind: AgentKind,
) -> App {
    test_app_with_instance(temporary, task_options, agent_kind, "shell-under-test")
}

pub(super) fn test_app_with_instance(
    temporary: &tempfile::TempDir,
    task_options: impl Into<crate::tasks::view::TaskViewOptions>,
    agent_kind: AgentKind,
    instance: &str,
) -> App {
    let task_options = task_options.into();
    let TestWorkspaceFixture { root, context } = TestWorkspaceFixture::build(temporary);
    let today = NaiveDate::from_ymd_opt(2026, 8, 4).expect("valid date");
    let view = build_view(
        &task_options,
        &Selector::All,
        Some(View::All),
        Vec::new(),
        today,
    );
    let assignment = AssignmentContext::legacy(&context.actor);
    let db = Db::open(&context.workspace).expect("state db");
    let scope = SessionScope::new(agent_kind, context.workspace.id(), context.actor.clone());
    let manual_sessions = db.manual_sessions(&scope).expect("manual sessions");
    App::new(AppInit {
        command_context: context,
        view,
        task_options,
        today,
        csv_path: root.join("tasks/tasks.csv"),
        all_tasks: Vec::new(),
        all_habits: Vec::new(),
        assignment,
        assignment_filter: None,
        active_view: Some(View::All),
        initial_search: None,
        agenda_runner: Box::new(ZshFunctionRunner::new("")),
        open_runner: Box::new(ZshFunctionRunner::new("")),
        config: Config {
            enable_triage_habits: false,
            ..Config::default()
        },
        agent_kind,
        instance: instance.to_owned(),
        manual_sessions,
        db,
        search: crate::picker::App::new(&[], ""),
        panel_side: PanelSide::Right,
        skip_daily_triage_check: true,
        no_manual_sessions: false,
        server_ingress: crate::server::IngressId::parse(ACCEPTED_INGRESS)
            .expect("valid accepted ingress"),
        server_local_capability: crate::server::lifecycle::LeaseId::parse(
            ACCEPTED_LOCAL_CAPABILITY,
        )
        .expect("valid local capability"),
        receiver: crate::tui::receiver::ReceiverRuntime::new(false),
    })
}

pub(super) fn test_app_with_agent_command(
    temporary: &tempfile::TempDir,
    task_options: impl Into<crate::tasks::view::TaskViewOptions>,
    agent_kind: AgentKind,
    agent_command: &str,
) -> App {
    let mut app = test_app(temporary, task_options, agent_kind);
    app.context = app.context.replacing_agent_command_for_test(agent_command);
    app
}

pub(super) fn sms_actor() -> crate::actor::ActorContext {
    let users = crate::users::Users {
        schema_version: crate::users::USERS_SCHEMA_VERSION,
        users: vec![crate::users::User {
            id: crate::users::UserId::parse("remote-member").unwrap(),
            name: "Remote member".to_owned(),
            phones: vec![crate::users::PhoneIdentity {
                value: "+15551234567".to_owned(),
                inbound_allowed: true,
            }],
            emails: Vec::new(),
            response_email: None,
        }],
    };
    crate::actor::resolve_actor(
        &crate::users::UserId::parse("remote-member").unwrap(),
        crate::actor::RequestIdentity::Sms {
            from: "+15551234567",
        },
        &users,
    )
    .unwrap()
}

pub(super) fn email_actor() -> crate::actor::ActorContext {
    let users = crate::users::Users {
        schema_version: crate::users::USERS_SCHEMA_VERSION,
        users: vec![crate::users::User {
            id: crate::users::UserId::parse("remote-member").unwrap(),
            name: "Remote member".to_owned(),
            phones: Vec::new(),
            emails: vec![crate::users::EmailIdentity {
                value: "member@example.test".to_owned(),
                inbound_allowed: true,
            }],
            response_email: Some("member@example.test".to_owned()),
        }],
    };
    crate::actor::resolve_actor(
        &crate::users::UserId::parse("remote-member").unwrap(),
        crate::actor::RequestIdentity::Email {
            from: "member@example.test",
        },
        &users,
    )
    .unwrap()
}

pub(super) fn assert_workspace_only_launch_spec(
    app: &App,
    spec: &LaunchSpec,
    kind: AgentKind,
    actor: &crate::actor::ActorContext,
    prompt: &str,
) {
    let root = app.context.workspace().root();
    let surface = std::iter::once(spec.command.as_str())
        .chain(spec.environment.iter().map(|(_, value)| value.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(surface.contains("Do not read, inspect, modify"));
    assert!(surface.contains("Use only these requested MCP capabilities: none"));
    assert!(surface.contains("Use only these requested skills:"));
    let trusted_argument = match kind {
        AgentKind::Claude | AgentKind::Pi => "--append-system-prompt ",
        AgentKind::Codex => "developer_instructions=",
        AgentKind::OpenCode => "--agent brain",
    };
    let prompt_argument = match kind {
        AgentKind::OpenCode => format!("--prompt {}", crate::session::shell_quote(prompt)),
        AgentKind::Claude | AgentKind::Codex | AgentKind::Pi => {
            format!("-- {}", crate::session::shell_quote(prompt))
        }
    };

    assert_eq!(spec.cwd, root);
    if kind == AgentKind::OpenCode {
        let config = spec
            .environment
            .iter()
            .find(|(name, _)| name == "OPENCODE_CONFIG_CONTENT")
            .and_then(|(_, value)| serde_json::from_str::<serde_json::Value>(value).ok())
            .expect("OpenCode inline configuration");
        assert!(
            config["agent"]["brain"]["prompt"]
                .as_str()
                .is_some_and(|value| value.contains("advisory prompt enforcement"))
        );
    }
    let policy_offset = spec
        .command
        .find(trusted_argument)
        .expect("trusted instructions before prompt");
    let prompt_offset = spec
        .command
        .find(&prompt_argument)
        .expect("separate user prompt after the option terminator");
    assert!(kind == AgentKind::OpenCode || policy_offset < prompt_offset);
    assert!(spec.command.ends_with(&prompt_argument));
    assert_eq!(
        environment_value(spec, "BRAIN_ACTOR_ID"),
        actor.user_id().as_str()
    );
    assert_eq!(
        environment_value(spec, "BRAIN_CHANNEL"),
        actor.channel().as_str()
    );
    assert_eq!(
        spec.capabilities.skills.enforcement("todo"),
        Some(crate::access::CapabilityEnforcement::AdvisoryOnly)
    );
}

pub(super) fn environment_value<'a>(spec: &'a LaunchSpec, name: &str) -> &'a str {
    spec.environment
        .iter()
        .find(|(candidate, _)| candidate == name)
        .map_or_else(
            || panic!("missing {name} launch environment"),
            |(_, value)| value.as_str(),
        )
}

pub(super) fn assert_shared_launch_instructions(spec: &LaunchSpec, kind: AgentKind, channel: &str) {
    let payload = if kind == AgentKind::OpenCode {
        let (_, config) = spec
            .environment
            .iter()
            .find(|(name, _)| name == "OPENCODE_CONFIG_CONTENT")
            .unwrap();
        let config: serde_json::Value = serde_json::from_str(config).unwrap();
        config["agent"]["brain"]["prompt"]
            .as_str()
            .unwrap()
            .to_owned()
    } else {
        spec.command.clone()
    };
    assert!(
        payload.contains("Shared fixture instructions."),
        "missing workspace guidance for {kind:?}"
    );
    assert!(
        payload.contains(&format!("Channel: {channel}")),
        "missing trusted channel for {kind:?}"
    );
    assert!(payload.contains("authorized delivery recipients"));
    if channel == "sms" {
        assert!(payload.contains("480 Unicode characters"));
    }
}
