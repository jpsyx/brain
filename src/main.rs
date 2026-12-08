//! `brain` binary entry point.

use anyhow::Result;

fn main() -> Result<()> {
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

    if let Some(brain::cli::Cmd::InternalMigration(args)) = &cli.command {
        brain::startup_migration::run_installer(args)?;
        return Ok(());
    }

    if let Some(brain::cli::Cmd::RefreshWorkspaceSkills(args)) = &cli.command {
        brain::startup_migration::refresh_workspace_skills(args)?;
        return Ok(());
    }

    let _invocation = brain::startup_migration::invocation::Guard::ordinary()?;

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

    // The hidden `server run` child is spawned only by an already-migrated
    // Brain process that is waiting on its startup deadline; re-running every
    // machine migration there adds seconds of SQLite contention under load and
    // risks exceeding the election startup timeout.
    if !is_internal_server_run(&cli) {
        match brain::startup_migration::recover_interrupted_pull(&mut cli) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => exit_with_error(&error, None, removal_json),
        }

        if let Err(error) = brain::startup_migration::run_current() {
            exit_with_error(&error, None, removal_json);
        }
    }

    // An explicitly selected frontend is validated before any workspace, TUI,
    // hook, server, or PTY setup. A frontend that comes from workspace env can
    // only be known after bootstrap, so it is validated inside dispatch.
    validate_selected_agent(selected_agent);

    let read_only_status = brain::workspace::is_read_only_status(&cli);
    let log_guard = match (!read_only_status)
        .then(|| brain::logging::init(cli.verbose, !removal_json))
        .transpose()
    {
        Ok(guard) => guard,
        Err(error) => exit_with_error(&error.into(), None, removal_json),
    };
    if !read_only_status {
        let argv = std::env::args().collect::<Vec<String>>();
        brain::logging::log(format!("argv {:?}", brain::logging::redact_argv(&argv)));
    }

    let bootstrap = match brain::workspace::bootstrap(&mut cli) {
        Ok(context) => context,
        Err(error) => exit_with_error(
            &brain::workspace::command::render_error(error),
            log_guard,
            removal_json,
        ),
    };

    let agent_kind = brain::agent::resolved_frontend(selected_agent, &bootstrap);
    if let Err(error) = brain::command::dispatch::run(cli, agent_kind, &bootstrap) {
        exit_with_error(&error, log_guard, removal_json);
    }
    Ok(())
}

const fn is_internal_server_run(cli: &brain::cli::Cli) -> bool {
    matches!(
        &cli.command,
        Some(brain::cli::Cmd::Server(args))
            if matches!(args.action, brain::cli::ServerAction::Run { .. })
    )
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

fn exit_with_error(
    error: &anyhow::Error,
    log_guard: Option<brain::logging::Guard>,
    removal_json: bool,
) -> ! {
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
