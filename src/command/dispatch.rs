//! Top-level command routing glue.

use anyhow::Result;
use clap::Parser;

use crate::cli::{Cli, Cmd};
use crate::tasks::cli::Cli as TasksCli;
use crate::workspace::{
    BootstrapContext, BootstrapPolicy, CommandContext, Invocation, RegistryStore, bootstrap_policy,
    invocation_for,
};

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
    mut cli: Cli,
    agent_kind: crate::session::AgentKind,
    bootstrap: &BootstrapContext,
) -> Result<()> {
    anyhow::ensure!(
        !crate::skills::repair::is_requested(&cli),
        "all-workspace skills repair must use its invocation entry point"
    );
    validate_agent_kind(agent_kind)?;
    let capability = capability_for(invocation_for(&cli), bootstrap)?;
    if let Some(Cmd::Workspace(args)) = &cli.command {
        crate::logging::log("dispatch workspace");
        return match capability {
            DispatchCapability::Registry(store) => {
                super::workspace::run_registry_only(args, cli.workspace_selector.as_deref(), store)
            }
            DispatchCapability::Ready(context) => {
                super::workspace::run_ready(args, context, cli.workspace_selector.is_some())
            }
            DispatchCapability::None => {
                anyhow::bail!("internal workspace command dispatch expected a workspace capability")
            }
        };
    }
    if let Some(Cmd::User(args)) = &cli.command {
        crate::logging::log("dispatch user");
        return match capability {
            DispatchCapability::Registry(store) => {
                super::users::run(args, cli.workspace_selector.as_deref(), store)
            }
            DispatchCapability::None | DispatchCapability::Ready(_) => {
                anyhow::bail!("internal user command dispatch expected a workspace registry")
            }
        };
    }
    if let Some(Cmd::Server(args)) = &cli.command {
        crate::logging::log("dispatch server");
        return super::server::run_server(args);
    }
    if matches!(&cli.command, Some(Cmd::Killall)) {
        crate::logging::log("dispatch killall");
        return super::server::killall();
    }
    if let Some(Cmd::Logs(args)) = &cli.command {
        if args.is_data_stdout_action() {
            crate::logging::set_stdout_enabled(false);
        }
        crate::logging::log("dispatch logs");
        return super::logs::run(args, cli.workspace_selector.as_deref());
    }
    let context = ready_context(capability)?;
    if let Some(Cmd::Config(args)) = &cli.command {
        crate::logging::log("dispatch config");
        return super::configuration::run_config(args, context);
    }
    if let Some(Cmd::Env(args)) = &cli.command {
        crate::logging::log("dispatch env");
        return super::configuration::run_env(args, context);
    }
    if let Some(Cmd::Share(args)) = &cli.command {
        return super::share::run(args, context);
    }
    if let Some(Cmd::Sync(args)) = &cli.command {
        crate::logging::log("dispatch sync");
        return super::sync::run(args, context);
    }
    if let Some(Cmd::Persona(args)) = &cli.command {
        crate::logging::log("dispatch persona");
        return super::configuration::run_persona(args, context);
    }
    if let Some(Cmd::Skills(args)) = &cli.command {
        crate::logging::log("dispatch skills");
        return super::configuration::run_skills(args, context);
    }
    if let Some(Cmd::Receiver(args)) = &cli.command {
        crate::logging::log("dispatch receiver");
        return super::server::run_receiver(args, context, cli.workspace_selector.is_some());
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
        return super::server::run_habits(args, context);
    }
    if let Some(Cmd::Backlog(args)) = &cli.command {
        crate::logging::log("dispatch backlog");
        return super::backlog::run(args, context);
    }
    if let Some(Cmd::Clean(args)) = &cli.command {
        crate::logging::log("dispatch clean");
        let removals = crate::clean::run(context.workspace.root(), args.dry_run)?;
        eprint!(
            "{}",
            crate::clean::render(&removals, args.dry_run, crate::theme::Theme::active())
        );
        return Ok(());
    }
    if let Some(Cmd::Project(args)) = &cli.command {
        crate::logging::log("dispatch project");
        return super::project::run(args, context);
    }
    if let Some(Cmd::Search(args)) = &cli.command {
        crate::logging::log("dispatch search");
        return super::search::run(args, context);
    }
    if let Some(Cmd::Stats(args)) = &cli.command {
        crate::logging::log("dispatch stats");
        return super::stats::run(args, context);
    }
    if let Some(Cmd::Contacts(args)) = &cli.command {
        crate::logging::log("dispatch contacts");
        return super::contacts::run(args, context);
    }
    if let Some(Cmd::Triage(args)) = &cli.command {
        crate::logging::log("dispatch triage");
        return super::triage::run(args, context);
    }
    if matches!(&cli.command, Some(Cmd::Check)) {
        crate::logging::log("dispatch check");
        let config = crate::sync::config::SyncConfig::load(context);
        if crate::sync::v2::engine_active(&config) {
            return crate::sync::v2::command::check(&context.workspace, &config);
        }
        return crate::sync::check::run(
            context.workspace.paths(),
            context.workspace.id(),
            &config,
            context.workspace.root(),
        );
    }
    if let Some(Cmd::Reindex(args)) = &cli.command {
        crate::logging::log("dispatch reindex");
        return super::reindex::run(args, context);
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
            | Cmd::Search(_)
            | Cmd::Stats(_)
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
}
