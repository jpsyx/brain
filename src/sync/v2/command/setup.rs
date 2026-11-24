//! What `brain sync setup` does in place of the legacy baseline.
//!
//! Plan unit M5.9, design 4.10: stop the workspace's live runner so the next one
//! reads the new block, write the block bound to protocol 2, then ask a
//! fresh runner for one `Sync` and follow it. The engine creates
//! `format.json` in an empty store or joins an existing one, and refuses a
//! store that belongs to another workspace UUID, naming both.
//!
//! The same request-and-follow serves `brain workspace migrate`, where the
//! legacy coordinator ran its final semantic sync.

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use brain_sync::client::{RequestArgs, RequestKind, RequestOutcome};
use serde_json::Value;

use super::narrate::{Narrator, summary};
use super::sync::FOLLOW_LIMIT;
use crate::sync::v2::client;
use crate::theme::Theme;
use crate::workspace::{CommandContext, WorkspaceContext};

/// How long setup gives a live runner to stop before it signals it.
const STOP_LIMIT: Duration = Duration::from_secs(30);

/// Stops the live runner, writes `block`, then runs `sync`.
///
/// When `sync` fails, `previous` is written back and the runner started for `block` is
/// stopped, so a failed setup leaves the workspace as it found it.
///
/// # Errors
///
/// When a step fails; `sync`'s error is returned after the undo.
pub fn establish(
    mut stop: impl FnMut() -> Result<()>,
    mut write_block: impl FnMut(Value) -> Result<()>,
    sync: impl FnOnce() -> Result<()>,
    previous: Value,
    block: Value,
) -> Result<()> {
    stop()?;
    write_block(block)?;
    let Err(error) = sync() else {
        return Ok(());
    };
    if let Err(undo) = write_block(previous) {
        crate::logging::log(format!(
            "sync setup: restoring the sync block failed: {undo:#}"
        ));
    }
    if let Err(undo) = stop() {
        crate::logging::log(format!("sync setup: stopping the runner failed: {undo:#}"));
    }
    Err(error)
}

/// [`establish`] for `command`'s workspace, narrated on stderr.
///
/// # Errors
///
/// As [`establish`].
pub fn establish_for(command: &CommandContext, previous: Value, block: Value) -> Result<()> {
    let workspace = &command.workspace;
    let theme = Theme::active();
    let mut undoing = false;
    establish(
        || {
            if std::mem::replace(&mut undoing, true) {
                client::stop(workspace, STOP_LIMIT)
            } else {
                stop_runner(workspace, theme)
            }
        },
        |block| crate::env::set_raw(command, "sync", block),
        || sync_and_wait(workspace),
        previous,
        block,
    )
    .map_err(|error| anyhow!("{error:#}\nThe workspace keeps its previous sync settings."))
}

/// Stops `workspace`'s runner when one is alive, saying so.
///
/// # Errors
///
/// When it did not stop.
pub fn stop_runner(workspace: &WorkspaceContext, theme: Theme) -> Result<()> {
    if client::status(workspace).is_ok_and(|status| status.runner.is_some()) {
        eprintln!(
            "{}",
            theme.info(&format!(
                "Stopping the sync runner of {} so the new settings take effect…",
                workspace.name().as_str()
            ))
        );
    }
    client::stop(workspace, STOP_LIMIT)
}

/// Submits a `Sync` and follows it with phase lines on stderr until it is
/// done.
///
/// # Errors
///
/// When the request cannot be recorded or read, or the sync failed.
pub fn sync_and_wait(workspace: &WorkspaceContext) -> Result<()> {
    let theme = Theme::active();
    let name = workspace.name().as_str();
    let mut narrator = Narrator::new(RequestKind::Sync);
    eprintln!("{}", theme.info(&narrator.start(name)));
    let id = client::submit(workspace, RequestKind::Sync, &RequestArgs::default())?;
    let outcome = client::follow(workspace, id, FOLLOW_LIMIT, &mut |status| {
        for line in narrator.observe(status, Instant::now()) {
            eprintln!("{}", theme.info(&line));
        }
    })?;
    match outcome {
        RequestOutcome::Done => {}
        RequestOutcome::Failed(error) => {
            return Err(anyhow!("the sync of {name} did not complete: {error}"));
        }
        RequestOutcome::TimedOut => {
            return Err(anyhow!("the sync of {name} is still running"));
        }
    }
    let served = client::served_counts(workspace, id)?;
    let status = client::status(workspace)?;
    eprintln!(
        "{}",
        theme.success(&summary(RequestKind::Sync, served, &status))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn run(steps: &RefCell<Vec<String>>, sync: Result<()>) -> Result<()> {
        establish(
            || {
                steps.borrow_mut().push("stop".to_owned());
                Ok(())
            },
            |block| {
                steps.borrow_mut().push(format!("write {block}"));
                Ok(())
            },
            || {
                steps.borrow_mut().push("sync".to_owned());
                sync
            },
            serde_json::json!("previous"),
            serde_json::json!("new"),
        )
    }

    #[test]
    fn setup_stops_the_runner_before_it_writes_the_block_and_syncs() {
        let steps = RefCell::new(Vec::new());

        run(&steps, Ok(())).expect("set up");

        assert_eq!(*steps.borrow(), ["stop", "write \"new\"", "sync"]);
    }

    #[test]
    fn a_failed_sync_restores_the_previous_block_and_stops_the_new_runner() {
        let steps = RefCell::new(Vec::new());

        let error = run(
            &steps,
            Err(anyhow!("the store belongs to another workspace")),
        )
        .expect_err("the sync failed");

        assert!(error.to_string().contains("another workspace"), "{error:#}");
        assert_eq!(
            *steps.borrow(),
            [
                "stop",
                "write \"new\"",
                "sync",
                "write \"previous\"",
                "stop"
            ]
        );
    }
}
