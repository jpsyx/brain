//! This TUI's entry in the machine's ownership record.

use std::path::Path;

use anyhow::{Context as _, Result};

use crate::ownership::decision::Observed;
use crate::ownership::handle::{Home, Ownership};
use crate::ownership::model::{AgentProcess, TuiId, TuiRow};
use crate::ownership::process::{ProcessProbe as _, SystemProbe};
use crate::startup_migration::live;

pub(super) fn register(
    workspace: &crate::workspace::WorkspaceContext,
    live: &live::LiveGuard,
) -> Result<Ownership> {
    let home = crate::startup_migration::home_dir()?;
    register_at(
        &home,
        &workspace.id().to_string(),
        workspace.name().as_str(),
        live.lock_name(),
    )
}

fn register_at(home: &Path, workspace_id: &str, name: &str, live_lock: &str) -> Result<Ownership> {
    let computer = Home::new(home.to_path_buf(), live::lock_held)
        .context("Brain could not tell when this computer started")?;
    let boot = computer.boot_id.clone();
    let pid = std::process::id();
    let started = match SystemProbe.started(pid) {
        Observed::Started(started) => Some(started),
        Observed::Missing | Observed::Unreadable => None,
    };
    let row = TuiRow {
        tui_id: TuiId::new(),
        workspace_id: workspace_id.to_owned(),
        workspace_name: name.to_owned(),
        brain_version: env!("CARGO_PKG_VERSION").to_owned(),
        process: AgentProcess { pid, started },
        live_lock: live_lock.to_owned(),
        started_at: chrono::Utc::now().timestamp(),
        superseded: false,
    };
    let ownership = Ownership::register(computer, row)?;
    if let Err(error) = crate::ownership::schema::remove_earlier_boots(home, &boot) {
        crate::logging::log(format!("ownership records of earlier boots stay: {error}"));
    }
    crate::logging::log(format!(
        "tui ownership registered tui={}",
        ownership.tui_id().short()
    ));
    Ok(ownership)
}

/// A failed later startup stage must also retire the registration it acquired.
pub(super) fn complete_startup<T>(
    ownership: &Ownership,
    start: impl FnOnce(Ownership) -> Result<T>,
) -> Result<T> {
    match start(ownership.clone()) {
        Ok(runtime) => Ok(runtime),
        Err(error) => {
            if let Some(text) = leave(ownership) {
                crate::logging::log(format!("startup ownership cleanup incomplete: {text}"));
            }
            Err(error)
        }
    }
}

/// Report any launches that have not been proven stopped after shutdown.
pub(super) fn leave(ownership: &Ownership) -> Option<String> {
    match ownership.leave() {
        Ok(left) if left.is_empty() => None,
        Ok(left) => Some(format!(
            "{} agent(s) did not stop. See: brain server status",
            left.len()
        )),
        Err(error) => {
            crate::logging::log(format!("ownership was not released: {error:?}"));
            Some(error.to_string())
        }
    }
}

#[cfg(test)]
mod validation_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tui_is_listed_while_it_runs_and_gone_after_it_leaves() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let live = crate::startup_migration::live::LiveGuard::register_tui(
            home.path(),
            crate::workspace::WorkspaceId::new(),
            "brain",
        )
        .unwrap();
        let mine = register_at(home.path(), "id-1", "brain", live.lock_name()).unwrap();
        let record = crate::ownership::schema::Record::open(
            home.path(),
            &crate::ownership::process::boot_id().unwrap(),
        )
        .unwrap();
        let tui = record.contents().unwrap().tuis.remove(0);
        assert_eq!(
            (tui.workspace_name.as_str(), tui.process.pid),
            ("brain", std::process::id())
        );
        assert!(tui.process.started.is_some());
        assert_eq!(tui.live_lock, live.lock_name());
        assert_eq!(leave(&mine), None);
        assert!(record.contents().unwrap().tuis.is_empty());
    }

    #[test]
    fn missing_or_damaged_original_record_refuses_tui_startup() {
        for damaged in [false, true] {
            let home = tempfile::tempdir_in("/tmp").unwrap();
            let mine = register_at(home.path(), "id-1", "brain", "one.lock").unwrap();
            let path = mine.record_file().path.clone();
            drop(mine);
            if damaged {
                std::fs::write(&path, b"damaged database").unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }
            let error = register_at(home.path(), "id-2", "family", "two.lock")
                .err()
                .unwrap();
            assert!(
                error
                    .to_string()
                    .to_lowercase()
                    .contains("restart this computer"),
                "{error}"
            );
            if damaged {
                assert_eq!(std::fs::read(path).unwrap(), b"damaged database");
            } else {
                assert!(!path.exists());
            }
        }
    }
    #[test]
    fn later_startup_failure_removes_its_registered_tui() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let mine = register_at(home.path(), "id-1", "brain", "one.lock").unwrap();
        let result: anyhow::Result<()> =
            complete_startup(&mine, |_| anyhow::bail!("server lease could not start"));
        assert_eq!(
            result.unwrap_err().to_string(),
            "server lease could not start"
        );
        let record = crate::ownership::schema::Record::open(
            home.path(),
            &crate::ownership::process::boot_id().unwrap(),
        )
        .unwrap();
        assert!(record.contents().unwrap().tuis.is_empty());
    }
}
