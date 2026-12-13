//! Terminal setup (`run_tui`), the event loop, and modal key routing:
//!   - `setup`       — `run_tui` terminal enter/teardown + `App` construction
//!   - `run`         — the polling event loop and keystroke dispatch
//!   - `modal_route`: routing from the shell's single overlay enum

mod modal_route;
mod run;
mod setup;

/// Whether the TUI session ended normally or asked the binary to re-exec in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TuiExit {
    Quit,
    Restart,
}

pub(super) use run::event_loop;
pub(crate) use setup::run_tui;

#[cfg(test)]
pub(crate) use run::{update_application, update_application_exit};
