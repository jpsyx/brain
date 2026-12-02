//! The hint a task, backlog or habit command leaves for the v2 runner.
//!
//! Plan unit M5.5, clarification C6: once the command has written, it
//! records one durable `Publish` request naming the two task tables, so the
//! runner captures them even with the watcher off. The command never waits
//! for the runner or its daemon, and a failure to record the hint is logged
//! and never changes the command's result. Legacy workspaces rely on the
//! legacy watcher and get no hint, and a switched-off workspace gets none.

use anyhow::Result;
use brain_sync::RelPath;
use brain_sync::client::{RequestArgs, RequestId, RequestKind};

use crate::sync::config::SyncConfig;
use crate::workspace::CommandContext;

/// The task tables every hint names, workspace-relative.
pub const TABLES: [&str; 2] = ["tasks/tasks.csv", "tasks/habits.csv"];

/// Hints the task tables to `context`'s runner when the workspace syncs
/// through the v2 engine (protocol 2, switched on), then returns the
/// command's `result` unchanged.
///
/// # Errors
///
/// Exactly the command's own error, if it had one.
pub fn after_command<T>(context: &CommandContext, result: Result<T>) -> Result<T> {
    after_command_with(&SyncConfig::load(context), result, |kind, args| {
        crate::sync::v2::client::submit(&context.workspace, kind, args)
    })
}

fn after_command_with<T>(
    sync: &SyncConfig,
    result: Result<T>,
    submit: impl FnOnce(RequestKind, &RequestArgs) -> Result<RequestId>,
) -> Result<T> {
    if !crate::sync::v2::engine_active(sync) {
        return result;
    }
    match submit(RequestKind::Publish, &request_args()) {
        Ok(id) => crate::logging::log(format!(
            "sync v2: hinted the task tables (request {})",
            id.0
        )),
        Err(error) => {
            crate::logging::log(format!(
                "sync v2: hinting the task tables failed: {error:#}"
            ));
        }
    }
    result
}

/// The request arguments naming both task tables.
pub(crate) fn request_args() -> RequestArgs {
    RequestArgs {
        paths: TABLES
            .iter()
            .map(|path| RelPath::new(path).expect("a task table is a relative path"))
            .collect(),
        ..RequestArgs::default()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn v2() -> SyncConfig {
        SyncConfig {
            enabled: true,
            b2_bucket: "fixture".to_owned(),
            protocol: Some(2),
            ..SyncConfig::default()
        }
    }

    #[test]
    fn the_hint_names_both_tables() {
        let seen = RefCell::new(Vec::new());

        let result = after_command_with(&v2(), Ok(()), |kind, args| {
            seen.borrow_mut().push((kind, args.paths.clone()));
            Ok(RequestId(1))
        });

        assert!(result.is_ok());
        let seen = seen.into_inner();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, RequestKind::Publish);
        let paths: Vec<&str> = seen[0].1.iter().map(RelPath::as_str).collect();
        assert_eq!(paths, ["tasks/tasks.csv", "tasks/habits.csv"]);
    }

    #[test]
    fn a_submit_failure_does_not_fail_the_command() {
        let failing = |_: RequestKind, _: &RequestArgs| -> Result<RequestId> {
            anyhow::bail!("the ledger is locked")
        };

        let succeeded = after_command_with(&v2(), Ok(7), failing);
        let failed: Result<u8> =
            after_command_with(&v2(), Err(anyhow::anyhow!("no such task")), failing);

        assert_eq!(succeeded.expect("the command's success"), 7);
        assert_eq!(
            failed.expect_err("the command's own error").to_string(),
            "no such task"
        );
    }

    #[test]
    fn a_failed_command_still_hints() {
        let hinted = RefCell::new(0);

        let result: Result<()> = after_command_with(
            &v2(),
            Err(anyhow::anyhow!("partly removed")),
            |_, _| {
                *hinted.borrow_mut() += 1;
                Ok(RequestId(1))
            },
        );

        assert!(result.is_err());
        assert_eq!(hinted.into_inner(), 1, "a failing command may have written");
    }

    #[test]
    fn a_legacy_workspace_is_not_hinted() {
        let legacy = SyncConfig {
            protocol: None,
            ..v2()
        };
        let result = after_command_with(&legacy, Ok(()), |_, _| -> Result<RequestId> {
            panic!("a legacy workspace relies on its watcher")
        });

        assert!(result.is_ok());
    }

    #[test]
    fn a_switched_off_protocol_2_workspace_is_not_hinted() {
        let off = SyncConfig {
            enabled: false,
            ..v2()
        };
        let result = after_command_with(&off, Ok(()), |_, _| -> Result<RequestId> {
            panic!("no runner serves a workspace whose sync is off")
        });

        assert!(result.is_ok());
    }
}
