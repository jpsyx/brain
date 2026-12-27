//! `brain` binary entry point.

use anyhow::Result;

fn main() -> Result<()> {
    // An agent's guard. Before the parser, because the rest of its arguments
    // are the agent's.
    if let Some(code) = brain::ownership::guard::run_if_asked(std::env::args_os()) {
        std::process::exit(code);
    }

    let mut cli = brain::cli::parse();
    let selected_agent = match cli.selected_agent() {
        Ok(selected_agent) => selected_agent,
        Err(error) => {
            eprintln!(
                "{}",
                brain::theme::Theme::active().error_line("🔴", &error.to_string())
            );
            std::process::exit(2);
        }
    };

    if cli.print_version || matches!(&cli.command, Some(brain::cli::Cmd::Version)) {
        print!("{}", brain::cli::version_line());
        return Ok(());
    }

    if let Err(error) = cli.validate_no_manual_sessions() {
        eprintln!("{}", brain::theme::Theme::active().error_line("🔴", &error));
        std::process::exit(2);
    }

    if let Some(brain::cli::Cmd::InternalMigration(args)) = &cli.command {
        let _log_guard = migration_log_guard(&cli);
        brain::startup_migration::run_installer(args)?;
        return Ok(());
    }

    if let Some(brain::cli::Cmd::RefreshWorkspaceSkills(args)) = &cli.command {
        let _log_guard = migration_log_guard(&cli);
        brain::startup_migration::refresh_workspace_skills(args)?;
        return Ok(());
    }

    if matches!(&cli.command, Some(brain::cli::Cmd::Killall)) {
        return brain::command::server::killall();
    }

    let invocation = match acquire_startup_invocation(&cli)? {
        StartupGate::RunStatusEscapeHatch => return run_status_escape_hatch(&cli),
        StartupGate::Proceed(guard) => guard,
    };

    if brain::env::repair::is_requested(&cli) {
        validate_selected_agent(selected_agent);
        if let Err(error) = brain::env::repair::run(&mut cli) {
            exit_with_error(&error, None, false);
        }
        return Ok(());
    }

    if brain::skills::repair::is_requested(&cli) {
        let code = brain::skills::repair::run(&cli)?;
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }

    if brain::workspace::setup::is_requested(&cli) {
        validate_selected_agent(selected_agent);
        if let Err(error) = brain::workspace::setup::run(&mut cli) {
            exit_with_error(&error, None, false);
        }
        return Ok(());
    }

    let removal_json = brain::command::tasks::removal_mode(&cli).unwrap_or(false);

    // Logging starts before recovery and startup migration so neither runs
    // blind. Read-only probes and `brain logs` itself never create a run
    // log file; `--verbose` on `brain logs` still mirrors diagnostics to
    // stdout so export failures stay visible.
    let role = process_role(&cli);
    let read_only_status = brain::workspace::is_read_only_status(&cli);
    let is_logs_command = matches!(&cli.command, Some(brain::cli::Cmd::Logs(_)));
    if let Some(brain::cli::Cmd::Logs(args)) = &cli.command
        && cli.verbose
        && !args.is_data_stdout_action()
    {
        brain::logging::set_stdout_enabled(true);
    }
    let create_run_log = !read_only_status && !is_logs_command;
    let log_guard = match create_run_log
        .then(|| {
            brain::logging::init_with(brain::logging::LogInitConfig {
                role,
                workspace: cli.workspace_selector.clone(),
                verbose: cli.verbose,
                stdout: !removal_json,
                logs_dir: None,
                max_file_bytes: None,
            })
        })
        .transpose()
    {
        Ok(guard) => guard,
        Err(error) => exit_with_error(&error.into(), None, removal_json),
    };
    if create_run_log {
        let argv = std::env::args().collect::<Vec<String>>();
        brain::logging::log(format!("argv {:?}", brain::logging::redact_argv(&argv)));
        brain::test_leases::log_build();
    }

    match brain::startup_migration::recover_interrupted_pull(&mut cli) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(error) => exit_with_error(&error, log_guard, removal_json),
    }

    if let Err(error) = brain::startup_migration::run_current() {
        exit_with_error(&error, log_guard, removal_json);
    }
    let invocation = match invocation.downgrade_to_shared() {
        Ok(guard) => guard,
        Err(error) => exit_with_error(&error, log_guard, removal_json),
    };

    // An explicitly selected frontend is validated before any workspace, TUI,
    // hook, server, or PTY setup. A frontend that comes from workspace env can
    // only be known after bootstrap, so it is validated inside dispatch.
    validate_selected_agent(selected_agent);

    let bootstrap = match brain::workspace::bootstrap(&mut cli) {
        Ok(context) => context,
        Err(error) => exit_with_error(
            &brain::workspace::command::render_error(error),
            log_guard,
            removal_json,
        ),
    };
    if let brain::workspace::BootstrapContext::Ready(context) = &bootstrap {
        brain::logging::bind_workspace(
            context.workspace.name().as_str(),
            Some(&context.workspace.id().to_string()),
        );
    }

    let agent_kind = brain::agent::resolved_frontend(selected_agent, &bootstrap);
    let outcome = match brain::command::dispatch::run_with_guard(
        cli,
        agent_kind,
        &bootstrap,
        Some(invocation),
    ) {
        Ok(outcome) => outcome,
        Err(error) => exit_with_error(&error, log_guard, removal_json),
    };
    if outcome == brain::command::dispatch::DispatchOutcome::RestartTui {
        drop(log_guard);
        return exec_restart();
    }
    if role == brain::logging::ProcessRole::Cli && log_guard.is_some() {
        let protected: std::collections::HashSet<std::path::PathBuf> =
            brain::logging::session_files()
                .into_iter()
                .map(|file| file.path)
                .collect();
        let _ = brain::logging::retention::run_cleanup_if_due(
            &brain::logging::default_logs_dir(),
            brain::logging::retention::CLI_CLEANUP_INTERVAL_SECS,
            Some(50),
            &protected,
        );
    }
    Ok(())
}

enum StartupGate {
    RunStatusEscapeHatch,
    Proceed(brain::startup_migration::invocation::Guard),
}

fn acquire_startup_invocation(cli: &brain::cli::Cli) -> Result<StartupGate> {
    let is_status_escape = brain::command::dispatch::is_pre_guard_escape_hatch(cli);
    if is_status_escape
        && brain::command::dispatch::should_bypass_startup_for_status(
            brain::startup_migration::pending::has_pending_migration(),
            true,
        )
    {
        return Ok(StartupGate::RunStatusEscapeHatch);
    }
    let invocation = match brain::startup_migration::invocation::Guard::ordinary() {
        Ok(guard) => guard,
        Err(_)
            if is_status_escape
                && brain::command::dispatch::should_bypass_startup_for_status(false, false) =>
        {
            return Ok(StartupGate::RunStatusEscapeHatch);
        }
        Err(error) => return Err(error),
    };
    match brain::startup_migration::settle_pending_if_needed(invocation) {
        Ok(guard) => Ok(StartupGate::Proceed(guard)),
        Err(error)
            if is_status_escape
                && brain::startup_migration::pending::is_pending_migration_blocked(&error) =>
        {
            Ok(StartupGate::RunStatusEscapeHatch)
        }
        Err(error) => exit_with_error(&error, None, false),
    }
}

fn run_status_escape_hatch(cli: &brain::cli::Cli) -> Result<()> {
    match &cli.command {
        Some(brain::cli::Cmd::Server(args)) => brain::command::server::run_server(args),
        _ => unreachable!("status escape hatch matched unexpected command"),
    }
}

/// Best-effort migration logging: an unwritable log directory must never
/// fail the migration itself.
fn migration_log_guard(cli: &brain::cli::Cli) -> Option<brain::logging::Guard> {
    brain::logging::init_with(brain::logging::LogInitConfig {
        role: brain::logging::ProcessRole::Migration,
        workspace: cli.workspace_selector.clone(),
        verbose: cli.verbose,
        stdout: false,
        logs_dir: None,
        max_file_bytes: None,
    })
    .ok()
}

fn process_role(cli: &brain::cli::Cli) -> brain::logging::ProcessRole {
    use brain::cli::Cmd;
    use brain::logging::ProcessRole;

    match &cli.command {
        None => ProcessRole::Tui,
        Some(Cmd::Tasks(args)) => tasks_process_role(&args.rest),
        Some(Cmd::Server(args)) => {
            if matches!(args.action, brain::cli::ServerAction::Run { .. }) {
                ProcessRole::Server
            } else {
                ProcessRole::Cli
            }
        }
        Some(Cmd::Sync(args)) => {
            if matches!(args.action, Some(brain::cli::SyncAction::Runner)) {
                ProcessRole::Runner
            } else {
                ProcessRole::Cli
            }
        }
        Some(Cmd::InternalMigration(_) | Cmd::RefreshWorkspaceSkills(_)) => ProcessRole::Migration,
        Some(_) => ProcessRole::Cli,
    }
}

fn tasks_process_role(rest: &[String]) -> brain::logging::ProcessRole {
    use brain::logging::ProcessRole;
    use clap::Parser as _;

    let parsed = brain::tasks::cli::Cli::try_parse_from(
        std::iter::once("tasks").chain(rest.iter().map(String::as_str)),
    );
    match parsed {
        Ok(tasks)
            if !tasks.display.no_tui
                && matches!(
                    tasks.command,
                    None | Some(brain::tasks::cli::Command::Search(_))
                ) =>
        {
            ProcessRole::Tui
        }
        _ => ProcessRole::Cli,
    }
}

fn validate_selected_agent(selected_agent: Option<brain::agent::AgentKind>) {
    if let Some(agent_kind) = selected_agent
        && let Err(error) = brain::command::dispatch::validate_agent_kind(agent_kind)
    {
        eprintln!(
            "{}",
            brain::theme::Theme::active().error_line("🔴", &error.to_string())
        );
        std::process::exit(2);
    }
}

fn exec_restart() -> Result<()> {
    use std::os::unix::process::CommandExt as _;

    let executable = restart_executable_path();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let error = std::process::Command::new(&executable).args(&args).exec();
    Err(anyhow::Error::new(error))
        .map_err(|error| error.context(format!("restarting Brain from {}", executable.display())))
}

fn restart_executable_path() -> std::path::PathBuf {
    if let Ok(current) = std::env::current_exe()
        && current.is_file()
    {
        return current;
    }
    if let Some(home) = std::env::var_os("HOME") {
        let installed = std::path::PathBuf::from(home).join(".local/bin/brain");
        if installed.is_file() {
            return installed;
        }
    }
    std::env::args_os().next().map_or_else(
        || std::path::PathBuf::from("brain"),
        std::path::PathBuf::from,
    )
}

fn exit_with_error(
    error: &anyhow::Error,
    log_guard: Option<brain::logging::Guard>,
    removal_json: bool,
) -> ! {
    brain::logging::log_error("fatal exit", error);
    if brain::startup_migration::pending::is_pending_migration_blocked(error) {
        eprintln!(
            "{}",
            brain::theme::Theme::active().error_line("🔴", &error.to_string())
        );
        drop(log_guard);
        std::process::exit(brain::startup_migration::pending::PENDING_MIGRATION_EXIT_CODE);
    }
    let code = error.downcast_ref::<brain::command::tasks::RenderedExit>().map_or_else(|| {
        if removal_json {
            println!("{}", serde_json::json!({
                "schema_version": 1, "kind": "error", "code": "command_failed",
                "message": "task removal could not complete command setup or dispatch", "details": {}
            }));
        }
        eprintln!("{error}");
        1
    }, |rendered| rendered.0);
    drop(log_guard);
    std::process::exit(code);
}
