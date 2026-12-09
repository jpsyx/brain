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
use crate::sync::v2::remote::DEFAULT_V2_PATH;
use crate::theme::Theme;
use crate::workspace::{CommandContext, WorkspaceContext};

/// How long setup gives a live runner to stop before it signals it.
const STOP_LIMIT: Duration = Duration::from_secs(30);

/// Stops the live runner, writes `block`, then runs `sync`.
///
/// When `sync` fails, the block [`rollback_block`] makes from `previous` is
/// written back (`None` removes the block) and the runner started for
/// `block` is stopped, so a failed setup leaves the workspace's settings as
/// it found them, except that a legacy sync keeps ignoring the store.
///
/// # Errors
///
/// When a step fails; `sync`'s error is returned after the undo.
pub fn establish(
    mut stop: impl FnMut() -> Result<()>,
    mut write_block: impl FnMut(Option<Value>) -> Result<()>,
    sync: impl FnOnce() -> Result<()>,
    previous: Option<&Value>,
    block: Value,
) -> Result<()> {
    crate::logging::log("sync setup: stopping the live runner before writing the new block");
    stop().inspect_err(|error| {
        crate::logging::log(format!("sync setup: stopping the runner failed: {error:#}"));
    })?;
    let rollback = rollback_block(previous, &block);
    write_block(Some(block)).inspect_err(|error| {
        crate::logging::log(format!(
            "sync setup: writing the sync block failed: {error:#}"
        ));
    })?;
    let Err(error) = sync() else {
        crate::logging::log("sync setup: the first sync under the new block completed");
        return Ok(());
    };
    crate::logging::log(format!(
        "sync setup: the first sync under the new block failed: {error:#}; restoring the previous block"
    ));
    if let Err(undo) = write_block(rollback) {
        crate::logging::log(format!(
            "sync setup: restoring the sync block failed: {undo:#}"
        ));
    }
    if let Err(undo) = stop() {
        crate::logging::log(format!("sync setup: stopping the runner failed: {undo:#}"));
    }
    Err(error)
}

/// The block a failed setup puts back. Pure.
///
/// That is `previous` with the store's `/<v2_path>/**` in `exclude` once
/// (C21), or `None` when there was no block. The runner may have written
/// store objects under the legacy root before the sync failed, and a legacy
/// sync must never download them as workspace files.
#[must_use]
pub fn rollback_block(previous: Option<&Value>, block: &Value) -> Option<Value> {
    let mut previous = previous?.clone();
    let Some(map) = previous.as_object_mut() else {
        return Some(previous);
    };
    let path = block
        .get("v2_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .unwrap_or(DEFAULT_V2_PATH);
    let pattern = format!("/{path}/**");
    if let Some(exclude) = map
        .entry("exclude")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        && !exclude.iter().any(|item| item.as_str() == Some(&pattern))
    {
        exclude.push(Value::String(pattern));
    }
    Some(previous)
}

/// [`establish`] for `command`'s workspace, narrated on stderr.
///
/// # Errors
///
/// As [`establish`].
pub fn establish_for(
    command: &CommandContext,
    previous: Option<&Value>,
    block: Value,
) -> Result<()> {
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
        |block| {
            block.map_or_else(
                || crate::env::remove_raw(command, "sync"),
                |block| crate::env::set_raw(command, "sync", block),
            )
        },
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
        RequestOutcome::Done => {
            crate::logging::log(format!(
                "sync setup: the establishing sync of {name} is done"
            ));
        }
        RequestOutcome::Failed(error) => {
            crate::logging::log(format!(
                "sync setup: the establishing sync of {name} failed: {error}"
            ));
            return Err(anyhow!("the sync of {name} did not complete: {error}"));
        }
        RequestOutcome::TimedOut => {
            crate::logging::log(format!(
                "sync setup: the establishing sync of {name} is still running at the follow limit"
            ));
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
        run_from(
            steps,
            sync,
            Some(&serde_json::json!("previous")),
            serde_json::json!("new"),
        )
    }

    fn run_from(
        steps: &RefCell<Vec<String>>,
        sync: Result<()>,
        previous: Option<&Value>,
        block: Value,
    ) -> Result<()> {
        establish(
            || {
                steps.borrow_mut().push("stop".to_owned());
                Ok(())
            },
            |block: Option<Value>| {
                steps.borrow_mut().push(
                    block.map_or_else(|| "remove".to_owned(), |block| format!("write {block}")),
                );
                Ok(())
            },
            || {
                steps.borrow_mut().push("sync".to_owned());
                sync
            },
            previous,
            block,
        )
    }

    fn bound() -> Value {
        serde_json::json!({
            "enabled": true,
            "b2_bucket": "fixture",
            "protocol": 2,
            "v2_path": "brain-sync-v2",
            "exclude": ["drafts/**", "/brain-sync-v2/**"],
        })
    }

    #[test]
    fn a_failed_setup_keeps_the_store_exclude_in_the_block_it_puts_back() {
        let steps = RefCell::new(Vec::new());
        let previous = serde_json::json!({
            "enabled": true,
            "b2_bucket": "fixture",
            "exclude": ["drafts/**"],
        });

        run_from(&steps, Err(anyhow!("failed")), Some(&previous), bound())
            .expect_err("the sync failed");

        let restored = serde_json::json!({
            "enabled": true,
            "b2_bucket": "fixture",
            "exclude": ["drafts/**", "/brain-sync-v2/**"],
        });
        assert_eq!(steps.borrow()[3], format!("write {restored}"));
    }

    #[test]
    fn a_failed_first_setup_removes_the_block_instead_of_writing_an_empty_one() {
        let steps = RefCell::new(Vec::new());

        run_from(&steps, Err(anyhow!("failed")), None, bound()).expect_err("the sync failed");

        assert_eq!(steps.borrow()[3], "remove");
    }

    #[test]
    fn the_store_exclude_is_added_once_and_follows_a_chosen_store_path() {
        let previous = serde_json::json!({"exclude": ["/mine/**"]});
        let block = serde_json::json!({"v2_path": "mine"});

        assert_eq!(
            rollback_block(Some(&previous), &block),
            Some(serde_json::json!({"exclude": ["/mine/**"]}))
        );
        assert_eq!(
            rollback_block(Some(&serde_json::json!({})), &serde_json::json!({})),
            Some(serde_json::json!({"exclude": ["/brain-sync-v2/**"]}))
        );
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
