//! Top-level command routing glue.

use anyhow::Result;
use clap::Parser;

use crate::cli::{Cli, Cmd};
use crate::tasks::cli::Cli as TasksCli;
use crate::workspace::{
    BootstrapContext, BootstrapPolicy, CommandContext, Invocation, RegistryStore, bootstrap_policy,
    invocation_for,
};

/// What the top-level binary should do after command dispatch returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchOutcome {
    Completed,
    RestartTui,
}

/// Commands that remain available even while breaking migrations are pending on
/// older running Brain TUIs (decision D1).
#[must_use]
pub fn is_pre_guard_escape_hatch(cli: &Cli) -> bool {
    matches!(
        &cli.command,
        Some(
            Cmd::Killall
                | Cmd::Server(crate::cli::ServerArgs {
                    action: crate::cli::ServerAction::Status,
                })
        )
    )
}

/// Whether `brain server status` should bypass startup migrations and run
/// read-only directly.
///
/// Bypasses when breaking migrations are pending or an active installer holds
/// `startup.lock`. When neither condition holds, `server status` runs ordinary
/// startup reconciliation so healthy machines stay self-healing.
#[must_use]
pub const fn should_bypass_startup_for_status(
    has_pending_migration: bool,
    guard_acquired: bool,
) -> bool {
    has_pending_migration || !guard_acquired
}

#[derive(Debug, Clone, Copy)]
enum DispatchCapability<'a> {
    None,
    Registry(&'a RegistryStore),
    Ready(&'a CommandContext),
}

fn capability_for(
    invocation: Invocation,
    bootstrap: &BootstrapContext,
) -> Result<DispatchCapability<'_>> {
    match (bootstrap_policy(invocation), bootstrap) {
        (BootstrapPolicy::None | BootstrapPolicy::InternalNoPrompt, BootstrapContext::None) => {
            Ok(DispatchCapability::None)
        }
        (BootstrapPolicy::RegistryOnly, BootstrapContext::RegistryOnly(store)) => {
            Ok(DispatchCapability::Registry(store))
        }
        (
            BootstrapPolicy::ReadOnlyWorkspace | BootstrapPolicy::ReadyWorkspace,
            BootstrapContext::Ready(context),
        ) => Ok(DispatchCapability::Ready(context)),
        (BootstrapPolicy::RegistryOnly, _) => {
            anyhow::bail!("internal command dispatch expected a workspace registry")
        }
        (BootstrapPolicy::ReadOnlyWorkspace | BootstrapPolicy::ReadyWorkspace, _) => {
            anyhow::bail!("internal command dispatch expected a ready workspace")
        }
        (BootstrapPolicy::None | BootstrapPolicy::InternalNoPrompt, _) => {
            anyhow::bail!("internal command dispatch expected no workspace capability")
        }
    }
}

pub fn run(
    cli: Cli,
    agent_kind: crate::session::AgentKind,
    bootstrap: &BootstrapContext,
) -> Result<()> {
    run_with_guard(cli, agent_kind, bootstrap, None).map(|_| ())
}

pub fn run_with_guard(
    mut cli: Cli,
    agent_kind: crate::session::AgentKind,
    bootstrap: &BootstrapContext,
    startup_guard: Option<crate::startup_migration::invocation::Guard>,
) -> Result<DispatchOutcome> {
    anyhow::ensure!(
        !crate::skills::repair::is_requested(&cli),
        "all-workspace skills repair must use its invocation entry point"
    );
    validate_agent_kind(agent_kind)?;
    let capability = capability_for(invocation_for(&cli), bootstrap)?;
    if let Some(Cmd::Workspace(args)) = &cli.command {
        crate::logging::log("dispatch workspace");
        match capability {
            DispatchCapability::Registry(store) => {
                super::workspace::run_registry_only(args, cli.workspace_selector.as_deref(), store)?;
            }
            DispatchCapability::Ready(context) => {
                super::workspace::run_ready(args, context, cli.workspace_selector.is_some())?;
            }
            DispatchCapability::None => {
                anyhow::bail!("internal workspace command dispatch expected a workspace capability")
            }
        }
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::User(args)) = &cli.command {
        crate::logging::log("dispatch user");
        match capability {
            DispatchCapability::Registry(store) => {
                super::users::run(args, cli.workspace_selector.as_deref(), store)?;
            }
            DispatchCapability::None | DispatchCapability::Ready(_) => {
                anyhow::bail!("internal user command dispatch expected a workspace registry")
            }
        }
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Server(args)) = &cli.command {
        crate::logging::log("dispatch server");
        super::server::run_server_with_guard(args, startup_guard)?;
        return Ok(DispatchOutcome::Completed);
    }
    if matches!(&cli.command, Some(Cmd::Killall)) {
        crate::logging::log("dispatch killall");
        super::server::killall()?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Logs(args)) = &cli.command {
        if args.is_data_stdout_action() {
            crate::logging::set_stdout_enabled(false);
        }
        crate::logging::log("dispatch logs");
        super::logs::run(args, cli.workspace_selector.as_deref())?;
        return Ok(DispatchOutcome::Completed);
    }
    let context = ready_context(capability)?;
    if let Some(Cmd::Config(args)) = &cli.command {
        crate::logging::log("dispatch config");
        super::configuration::run_config(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Env(args)) = &cli.command {
        crate::logging::log("dispatch env");
        super::configuration::run_env(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Share(args)) = &cli.command {
        super::share::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Sync(args)) = &cli.command {
        crate::logging::log("dispatch sync");
        super::sync::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Persona(args)) = &cli.command {
        crate::logging::log("dispatch persona");
        super::configuration::run_persona(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Skills(args)) = &cli.command {
        crate::logging::log("dispatch skills");
        super::configuration::run_skills(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Receiver(args)) = &cli.command {
        crate::logging::log("dispatch receiver");
        super::server::run_receiver(args, context, cli.workspace_selector.is_some())?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Habits(args)) = &cli.command {
        match &args.action {
            None => crate::logging::log("dispatch habits"),
            Some(crate::cli::HabitsAction::Kill) => {
                crate::logging::log("dispatch habits kill");
            }
            Some(crate::cli::HabitsAction::Revive(_)) => {
                crate::logging::log("dispatch habits revive");
            }
            Some(crate::cli::HabitsAction::Skip(_)) => {
                crate::logging::log("dispatch habits skip");
            }
            Some(crate::cli::HabitsAction::Defer(_)) => {
                crate::logging::log("dispatch habits defer");
            }
            Some(crate::cli::HabitsAction::Cleanup) => {
                crate::logging::log("dispatch habits cleanup");
            }
            Some(crate::cli::HabitsAction::CompleteManagedTriage(_)) => {
                crate::logging::log("dispatch habits complete-managed-triage");
            }
        }
        super::server::run_habits(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Backlog(args)) = &cli.command {
        crate::logging::log("dispatch backlog");
        super::backlog::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Clean(args)) = &cli.command {
        crate::logging::log("dispatch clean");
        let removals = crate::clean::run(context.workspace.root(), args.dry_run)?;
        eprint!(
            "{}",
            crate::clean::render(&removals, args.dry_run, crate::theme::Theme::active())
        );
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Project(args)) = &cli.command {
        crate::logging::log("dispatch project");
        super::project::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Contacts(args)) = &cli.command {
        crate::logging::log("dispatch contacts");
        super::contacts::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Triage(args)) = &cli.command {
        crate::logging::log("dispatch triage");
        super::triage::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if matches!(&cli.command, Some(Cmd::Check)) {
        crate::logging::log("dispatch check");
        let config = crate::sync::config::SyncConfig::load(context);
        if crate::sync::v2::engine_active(&config) {
            crate::sync::v2::command::check(&context.workspace, &config)?;
        } else {
            crate::sync::check::run(
                context.workspace.paths(),
                context.workspace.id(),
                &config,
                context.workspace.root(),
            )?;
        }
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Reindex(args)) = &cli.command {
        crate::logging::log("dispatch reindex");
        super::reindex::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }

    if cli.with_receiver
        && !crate::workspace::is_read_only_status(&cli)
        && matches!(cli.command, None | Some(Cmd::Tasks(_)))
    {
        super::server::apply_startup_receiver_flag(cli.with_receiver, context)?;
    }
    if invocation_for(&cli) != Invocation::TasksDoctor && super::tasks::removal_mode(&cli).is_none()
    {
        crate::settings::ensure_markdown_to_pdf(context);
    }
    // Portable config, not a flag: every machine on the workspace starts the
    // shell with the same answer, and the palette still flips it per session.
    let skip_daily_triage_check =
        crate::config::Config::load(&context.workspace).skip_daily_triage_check();
    match cli.command {
        None => super::tasks::launch(
            TasksCli::parse_from(["brain"]),
            context,
            agent_kind,
            skip_daily_triage_check,
            startup_guard,
        ),
        Some(Cmd::Tasks(ref mut args)) => {
            crate::logging::log("dispatch tasks");
            let rewritten = super::tasks::rewrite_mark_grammar(
                std::iter::once("brain tasks".to_owned())
                    .chain(std::mem::take(&mut args.rest))
                    .collect(),
            );
            super::tasks::launch(
                TasksCli::parse_from(rewritten),
                context,
                agent_kind,
                skip_daily_triage_check,
                startup_guard,
            )
        }
        Some(Cmd::Version) => unreachable!("version exits before bootstrap"),
        Some(Cmd::InternalMigration(_) | Cmd::RefreshWorkspaceSkills(_)) => {
            unreachable!("internal migration exits before bootstrap")
        }
        Some(
            Cmd::Logs(_)
            | Cmd::Config(_)
            | Cmd::Env(_)
            | Cmd::Sync(_)
            | Cmd::Persona(_)
            | Cmd::Skills(_)
            | Cmd::Server(_)
            | Cmd::Receiver(_)
            | Cmd::Habits(_)
            | Cmd::Backlog(_)
            | Cmd::Triage(_)
            | Cmd::Contacts(_)
            | Cmd::Share(_)
            | Cmd::Clean(_)
            | Cmd::Project(_)
            | Cmd::Check
            | Cmd::Killall
            | Cmd::Reindex(_)
            | Cmd::Workspace(_)
            | Cmd::User(_),
        ) => unreachable!("short-lived command dispatched above"),
    }
}

/// Validate the selected agent frontend before workspace, TUI, hook, server,
/// or PTY setup.
///
/// # Errors
///
pub fn validate_agent_kind(
    _agent_kind: crate::session::AgentKind,
) -> Result<(), crate::agent::AgentError> {
    Ok(())
}

fn ready_context(capability: DispatchCapability<'_>) -> Result<&CommandContext> {
    let DispatchCapability::Ready(context) = capability else {
        anyhow::bail!("internal command dispatch expected a ready workspace");
    };
    Ok(context)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::capability_for;
    use crate::workspace::{
        BootstrapContext, CommandContext, Invocation, RegistryStore, WorkspaceContext, WorkspaceId,
        WorkspaceName,
    };

    #[test]
    fn dispatch_rejects_bootstrap_capabilities_for_the_wrong_policy() {
        let store = RegistryStore::from_path(std::path::PathBuf::from("/tmp/registry.json"));
        let ready = BootstrapContext::Ready(CommandContext::for_test(
            Arc::new(
                WorkspaceContext::new(
                    Path::new("/home/tester"),
                    WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap(),
                    WorkspaceName::parse("brain").unwrap(),
                    Path::new("/brains/brain"),
                    "tester",
                    Path::new("/"),
                )
                .unwrap(),
            ),
            RegistryStore::from_path(PathBuf::from("/tmp/ready.json")),
            "tester",
        ));

        let ordinary_error =
            capability_for(Invocation::Config, &BootstrapContext::RegistryOnly(store)).unwrap_err();
        let registry_error =
            capability_for(Invocation::WorkspaceCreate, &BootstrapContext::None).unwrap_err();
        let ready_for_registry_error =
            capability_for(Invocation::WorkspaceCreate, &ready).unwrap_err();
        let none_error = capability_for(
            Invocation::Help,
            &BootstrapContext::RegistryOnly(RegistryStore::from_path(PathBuf::from(
                "/tmp/help.json",
            ))),
        )
        .unwrap_err();

        assert!(ordinary_error.to_string().contains("ready workspace"));
        assert!(registry_error.to_string().contains("workspace registry"));
        assert!(
            ready_for_registry_error
                .to_string()
                .contains("workspace registry")
        );
        assert!(none_error.to_string().contains("no workspace capability"));
    }

    #[test]
    fn killall_and_server_status_bypass_pending_migration_gate() {
        use clap::Parser as _;
        let killall = crate::cli::Cli::try_parse_from(["brain", "killall"]).unwrap();
        let status = crate::cli::Cli::try_parse_from(["brain", "server", "status"]).unwrap();
        assert!(super::is_pre_guard_escape_hatch(&killall));
        assert!(super::is_pre_guard_escape_hatch(&status));
    }

    #[test]
    fn server_run_and_ordinary_commands_do_not_bypass_gate() {
        use clap::Parser as _;
        let server_run = crate::cli::Cli::try_parse_from([
            "brain",
            "server",
            "run",
            "--generation",
            "57b162df-983a-45c3-ac7e-bad94eb27a99",
            "--port",
            "8787",
        ])
        .unwrap();
        let ws_list = crate::cli::Cli::try_parse_from(["brain", "workspace", "list"]).unwrap();
        let bare = crate::cli::Cli::try_parse_from(["brain"]).unwrap();
        assert!(!super::is_pre_guard_escape_hatch(&server_run));
        assert!(!super::is_pre_guard_escape_hatch(&ws_list));
        assert!(!super::is_pre_guard_escape_hatch(&bare));
    }

    #[test]
    fn status_bypasses_startup_only_when_pending_or_install_locked() {
        assert!(!super::should_bypass_startup_for_status(false, true));
        assert!(super::should_bypass_startup_for_status(true, true));
        assert!(super::should_bypass_startup_for_status(false, false));
        assert!(super::should_bypass_startup_for_status(true, false));
    }
}
