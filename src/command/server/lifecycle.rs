//! HTTP server lifecycle command dispatch.

use anyhow::Result;

pub fn run_server(args: &crate::cli::ServerArgs) -> Result<()> {
    run_server_with_guard(args, None)
}

/// Dispatches `brain server` subcommands, handing off `startup_guard` to long-running server processes.
pub fn run_server_with_guard(
    args: &crate::cli::ServerArgs,
    startup_guard: Option<crate::startup_migration::invocation::Guard>,
) -> Result<()> {
    use crate::cli::ServerAction;
    match &args.action {
        ServerAction::Status { json } => {
            crate::logging::log("server status");
            super::status::run(*json)
        }
        ServerAction::Logs => {
            crate::logging::log("server logs");
            crate::server::lifecycle::logs()
        }
        ServerAction::Release {
            frontend,
            session_id,
            yes,
        } => {
            crate::logging::log("server release");
            match super::release::run(*frontend, session_id.as_deref(), *yes)? {
                0 => Ok(()),
                code => Err(crate::command::tasks::RenderedExit(i32::from(code)).into()),
            }
        }
        ServerAction::Run {
            generation,
            port,
            background,
        } => {
            crate::logging::log(format!("server run generation={generation} port={port}"));
            if *background {
                crate::server::run_background_with_guard(*generation, *port, startup_guard)
            } else {
                crate::server::run_with_guard(*generation, *port, startup_guard)
            }
        }
    }
}
