//! Top-level command routing glue.

mod escape_hatch;
#[cfg(test)]
mod tests;

use anyhow::Result;
use clap::Parser;

use crate::cli::{Cli, Cmd};
use crate::tasks::cli::Cli as TasksCli;
use crate::workspace::{
    BootstrapContext, BootstrapPolicy, CommandContext, Invocation, RegistryStore, bootstrap_policy,
    invocation_for,
};

pub use escape_hatch::{
    DispatchOutcome, is_pre_guard_escape_hatch, should_bypass_startup_for_status,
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

/// Dispatches a parsed CLI invocation without handing off a startup lock guard.
pub fn run(
    cli: Cli,
    agent_kind: crate::session::AgentKind,
    bootstrap: &BootstrapContext,
) -> Result<()> {
    run_with_guard(cli, agent_kind, bootstrap, None).map(|_| ())
}

/// Dispatches a parsed CLI invocation, threading `startup_guard` to long-lived
/// TUI and shared-server entry points so they release `startup.lock` only after
/// publishing their kernel-flocked live record.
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
                super::workspace::run_registry_only(
                    args,
                    cli.workspace_selector.as_deref(),
                    store,
                )?;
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
    if let Some(Cmd::Search(args)) = &cli.command {
        crate::logging::log("dispatch search");
        super::search::run(args, context)?;
        return Ok(DispatchOutcome::Completed);
    }
    if let Some(Cmd::Stats(args)) = &cli.command {
        crate::logging::log("dispatch stats");
        super::stats::run(args, context)?;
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
    let startup_options = super::tasks::TuiStartupOptions {
        skip_daily_triage_check: crate::config::Config::load(&context.workspace)
            .skip_daily_triage_check(),
        no_manual_sessions: cli.no_manual_sessions,
    };
    match cli.command {
        None => super::tasks::launch(
            TasksCli::parse_from(["brain"]),
            context,
            agent_kind,
            startup_options,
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
                startup_options,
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
