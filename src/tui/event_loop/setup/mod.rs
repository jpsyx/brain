//! Thin facade from the TUI launch request to its process-lifetime runtime.

use anyhow::Result;

use crate::tui::{TuiExit, TuiLaunch};

/// Starts the TUI runtime, drives its event loop, and restores the terminal before returning.
pub(crate) fn run_tui(launch: TuiLaunch) -> Result<TuiExit> {
    let mut runtime = crate::tui::runtime::TuiRuntime::start(launch)?;
    let run_result = runtime.run();
    let shutdown_result = runtime.shutdown();
    // Explicitly drop the runtime before returning so `LiveGuard` and
    // `singleton` are released before any `RestartTui` exec handoff.
    drop(runtime);
    // Neither failure may swallow the other: both chains land in the log,
    // and the shutdown error keeps precedence for the caller (a terminal
    // left unrestored is the more urgent problem).
    if let Err(error) = &run_result {
        crate::logging::log(format!(
            "tui event loop failed error={}",
            crate::logging::format_error_chain(error.as_ref())
        ));
    }
    if let Err(error) = &shutdown_result {
        crate::logging::log(format!(
            "tui shutdown failed error={}",
            crate::logging::format_error_chain(error.as_ref())
        ));
    }
    shutdown_result?;
    run_result
}

#[cfg(test)]
mod tests;
