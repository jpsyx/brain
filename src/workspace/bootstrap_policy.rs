//! Pure command classification for workspace bootstrap.

/// One parsed Brain invocation, classified before any workspace IO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invocation {
    Help,
    Version,
    InternalMigration,
    AgentHook,
    InternalServer,
    WorkspaceCreate,
    WorkspaceAttach,
    WorkspaceRemove,
    WorkspaceRepair,
    WorkspaceMigrate,
    WorkspaceList,
    WorkspaceRename,
    WorkspaceAlias,
    WorkspaceDefault,
    User,
    Config,
    Env,
    Sync,
    SyncStatus,
    Check,
    Persona,
    Skills,
    SkillsAllWorkspaces,
    Server,
    ServerStatus,
    Killall,
    Logs,
    Receiver,
    ReceiverStatus,
    Habits,
    Backlog,
    Triage,
    Contacts,
    Clean,
    Share,
    Project,
    Search,
    Stats,
    Reindex,
    Tasks,
    TasksDoctor,
    TaskRemovalStatus,
    Tui,
}

/// How much workspace bootstrap an invocation permits and requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapPolicy {
    None,
    InternalNoPrompt,
    RegistryOnly,
    ReadOnlyWorkspace,
    ReadyWorkspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RegistryOnlyPromptOrder {
    BeforeMigration,
}

pub(super) const fn registry_only_prompt_order(
    invocation: Invocation,
) -> Option<RegistryOnlyPromptOrder> {
    match invocation {
        Invocation::WorkspaceCreate
        | Invocation::WorkspaceAttach
        | Invocation::WorkspaceRemove
        | Invocation::WorkspaceRepair
        | Invocation::User => Some(RegistryOnlyPromptOrder::BeforeMigration),
        Invocation::Help
        | Invocation::Version
        | Invocation::InternalMigration
        | Invocation::AgentHook
        | Invocation::InternalServer
        | Invocation::WorkspaceList
        | Invocation::WorkspaceRename
        | Invocation::WorkspaceAlias
        | Invocation::WorkspaceDefault
        | Invocation::WorkspaceMigrate
        | Invocation::Config
        | Invocation::Env
        | Invocation::Sync
        | Invocation::SyncStatus
        | Invocation::Check
        | Invocation::Persona
        | Invocation::Skills
        | Invocation::SkillsAllWorkspaces
        | Invocation::Server
        | Invocation::ServerStatus
        | Invocation::Logs
        | Invocation::Killall
        | Invocation::Receiver
        | Invocation::ReceiverStatus
        | Invocation::Habits
        | Invocation::Backlog
        | Invocation::Triage
        | Invocation::Contacts
        | Invocation::Clean
        | Invocation::Share
        | Invocation::Project
        | Invocation::Search
        | Invocation::Stats
        | Invocation::Reindex
        | Invocation::Tasks
        | Invocation::TasksDoctor
        | Invocation::TaskRemovalStatus
        | Invocation::Tui => None,
    }
}

/// Return the explicit bootstrap policy for an invocation.
#[must_use]
pub const fn bootstrap_policy(invocation: Invocation) -> BootstrapPolicy {
    match invocation {
        Invocation::Help
        | Invocation::Version
        | Invocation::InternalMigration
        | Invocation::Server
        | Invocation::ServerStatus
        | Invocation::Logs
        | Invocation::Killall => BootstrapPolicy::None,
        Invocation::AgentHook | Invocation::InternalServer => BootstrapPolicy::InternalNoPrompt,
        Invocation::WorkspaceCreate
        | Invocation::WorkspaceAttach
        | Invocation::WorkspaceRemove
        | Invocation::WorkspaceRepair
        | Invocation::User
        | Invocation::SkillsAllWorkspaces => BootstrapPolicy::RegistryOnly,
        Invocation::WorkspaceList
        | Invocation::ReceiverStatus
        | Invocation::SyncStatus
        | Invocation::TasksDoctor
        | Invocation::TaskRemovalStatus => BootstrapPolicy::ReadOnlyWorkspace,
        Invocation::WorkspaceRename
        | Invocation::WorkspaceAlias
        | Invocation::WorkspaceDefault
        | Invocation::WorkspaceMigrate
        | Invocation::Config
        | Invocation::Env
        | Invocation::Sync
        | Invocation::Check
        | Invocation::Persona
        | Invocation::Skills
        | Invocation::Receiver
        | Invocation::Habits
        | Invocation::Backlog
        | Invocation::Triage
        | Invocation::Contacts
        | Invocation::Clean
        | Invocation::Share
        | Invocation::Project
        | Invocation::Search
        | Invocation::Stats
        | Invocation::Reindex
        | Invocation::Tasks
        | Invocation::Tui => BootstrapPolicy::ReadyWorkspace,
    }
}

/// Classify one already parsed CLI route without consulting workspace state.
#[must_use]
pub fn invocation_for(cli: &crate::cli::Cli) -> Invocation {
    use crate::cli::{Cmd, ServerAction, WorkspaceAction};

    match &cli.command {
        None => Invocation::Tui,
        Some(Cmd::InternalMigration(_) | Cmd::RefreshWorkspaceSkills(_)) => {
            Invocation::InternalMigration
        }
        Some(Cmd::Version) => Invocation::Version,
        Some(Cmd::Workspace(args)) => match &args.action {
            WorkspaceAction::List => Invocation::WorkspaceList,
            WorkspaceAction::Create { .. } => Invocation::WorkspaceCreate,
            WorkspaceAction::Attach { .. } => Invocation::WorkspaceAttach,
            WorkspaceAction::Rename { .. } => Invocation::WorkspaceRename,
            WorkspaceAction::Alias(_) => Invocation::WorkspaceAlias,
            WorkspaceAction::Default { .. } => Invocation::WorkspaceDefault,
            WorkspaceAction::Remove { .. } => Invocation::WorkspaceRemove,
            WorkspaceAction::Repair { .. } => Invocation::WorkspaceRepair,
            WorkspaceAction::Migrate { .. } => Invocation::WorkspaceMigrate,
        },
        Some(Cmd::User(_)) => Invocation::User,
        Some(Cmd::Config(_)) => Invocation::Config,
        Some(Cmd::Env(_)) => Invocation::Env,
        Some(Cmd::Sync(args)) => {
            if matches!(args.action, Some(crate::cli::SyncAction::Status)) {
                Invocation::SyncStatus
            } else {
                Invocation::Sync
            }
        }
        Some(Cmd::Check) => Invocation::Check,
        Some(Cmd::Logs(_)) => Invocation::Logs,
        Some(Cmd::Killall) => Invocation::Killall,
        Some(Cmd::Persona(_)) => Invocation::Persona,
        Some(Cmd::Skills(_)) if crate::skills::repair::is_requested(cli) => {
            Invocation::SkillsAllWorkspaces
        }
        Some(Cmd::Skills(_)) => Invocation::Skills,
        Some(Cmd::Server(args)) => match args.action {
            ServerAction::Run { .. } => Invocation::InternalServer,
            ServerAction::Status { .. } => Invocation::ServerStatus,
            ServerAction::Logs | ServerAction::Release { .. } => Invocation::Server,
        },
        Some(Cmd::Receiver(args)) => match &args.action {
            // These are informational: they read persisted intent, the public
            // base URL, the portable ingress, and the configured addresses and
            // print. They stay on the read-only path so a workspace that still
            // needs setup can answer the very questions that describe it.
            None
            | Some(
                crate::cli::ReceiverServerAction::Status { .. }
                | crate::cli::ReceiverServerAction::Url(_)
                | crate::cli::ReceiverServerAction::Email
                | crate::cli::ReceiverServerAction::Phone,
            ) => Invocation::ReceiverStatus,
            Some(_) => Invocation::Receiver,
        },
        Some(Cmd::Habits(_)) => Invocation::Habits,
        Some(Cmd::Backlog(_)) => Invocation::Backlog,
        Some(Cmd::Triage(_)) => Invocation::Triage,
        Some(Cmd::Contacts(_)) => Invocation::Contacts,
        Some(Cmd::Clean(_)) => Invocation::Clean,
        Some(Cmd::Share(_)) => Invocation::Share,
        Some(Cmd::Project(_)) => Invocation::Project,
        Some(Cmd::Search(_)) => Invocation::Search,
        Some(Cmd::Stats(_)) => Invocation::Stats,
        Some(Cmd::Reindex(_)) => Invocation::Reindex,
        Some(Cmd::Tasks(args)) => {
            if tasks_doctor(&args.rest) {
                Invocation::TasksDoctor
            } else if task_removal_status(&args.rest) {
                Invocation::TaskRemovalStatus
            } else {
                Invocation::Tasks
            }
        }
    }
}

/// Whether a command must avoid every diagnostic and bootstrap write.
#[must_use]
pub fn is_read_only_status(cli: &crate::cli::Cli) -> bool {
    matches!(
        invocation_for(cli),
        Invocation::ServerStatus
            | Invocation::ReceiverStatus
            | Invocation::SyncStatus
            | Invocation::WorkspaceList
            | Invocation::TasksDoctor
            | Invocation::TaskRemovalStatus
    )
}

fn tasks_doctor(arguments: &[String]) -> bool {
    arguments
        .iter()
        .find(|argument| !matches!(argument.as_str(), "--codex" | "-cx"))
        .is_some_and(|argument| argument == "doctor")
}

fn task_removal_status(arguments: &[String]) -> bool {
    use clap::Parser as _;
    let parsed = crate::tasks::cli::Cli::try_parse_from(
        std::iter::once("tasks").chain(arguments.iter().map(String::as_str)),
    );
    matches!(parsed, Ok(crate::tasks::cli::Cli { command: Some(crate::tasks::cli::Command::Remove(args)), .. }) if args.operation_status.is_some())
}
