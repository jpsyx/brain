//! `brain sync conflicts`, `restore`, `conflicts --dismiss` and `resolve`
//! under protocol 2 (plan unit M5.3, design 4.10).
//!
//! The newest version of a conflicted file or cell is current on every Mac;
//! the others stay restorable and no conflict files are written. Listing
//! reads the ledger read-only. Restoring and dismissing are requests the
//! runner serves, so only one process writes revisions; the command then
//! follows a sync, so the chosen version is on disk here and published when
//! it returns. Every value has a flag; a missing one is asked for on a
//! terminal and named in the error without one.

mod guide;
pub mod select;
pub mod view;

#[cfg(test)]
pub(crate) mod fixture;

use anyhow::{Result, bail};
use brain_sync::Conflict;
use brain_sync::client::{ConflictList, RequestArgs, RequestKind, RequestOutcome};

use self::guide::{Guide, interactive};
use self::select::Choice;
use self::view::{label, path_of, short};
use super::narrate::Narrator;
use super::sync::{FOLLOW_LIMIT, finish};
use crate::cli::ConflictCell;
use crate::sync::v2::client;
use crate::sync::v2::status::count;
use crate::theme::Theme;
use crate::workspace::WorkspaceContext;

/// Prints the open conflicts, all of them or those of `path`.
///
/// # Errors
///
/// When the ledger cannot be read, or `path` names no open conflict.
pub fn list(
    workspace: &WorkspaceContext,
    json: bool,
    path: Option<&str>,
    cell: &ConflictCell,
) -> Result<()> {
    crate::logging::log(format!("sync v2 conflicts json={json} path={path:?}"));
    let mut found = client::conflicts(workspace)?;
    if path.is_some() || !cell.is_empty() {
        let named: Vec<Conflict> = select::named(&found.conflicts, path, cell)?
            .into_iter()
            .cloned()
            .collect();
        found.conflicts = named;
    }
    if json {
        println!("{}", view::json(&found));
    } else {
        print!(
            "{}",
            view::render(
                workspace.name().as_str(),
                &found,
                &chrono::Local,
                Theme::active()
            )
        );
    }
    Ok(())
}

/// `brain sync restore`: makes a losing version current again.
///
/// # Errors
///
/// When a value is missing without a terminal, names nothing open, or the
/// runner refuses the request.
pub fn restore(
    workspace: &WorkspaceContext,
    path: Option<&str>,
    revision: Option<&str>,
    cell: &ConflictCell,
    winner: Option<&str>,
    losers: &[String],
) -> Result<()> {
    crate::logging::log(format!("sync v2 restore path={path:?}"));
    let name = workspace.name().as_str();
    let theme = Theme::active();
    let found = client::conflicts(workspace)?;
    if path.is_none() && cell.is_empty() && found.conflicts.is_empty() {
        eprintln!(
            "{}",
            theme.success(&format!("No sync conflicts in {name}; nothing to restore."))
        );
        return Ok(());
    }
    let guide = Guide {
        theme,
        own: found.replica,
    };
    let named = select::named(&found.conflicts, path, cell)?;
    let mut guided = false;
    let conflict = match (named.as_slice(), path) {
        (_, None) if !interactive() => return Err(select::need_path(name)),
        ([one], Some(_)) => *one,
        (many, Some(path)) if !interactive() => {
            return Err(select::need_cell(name, path, many.len()));
        }
        (many, _) => {
            guided = true;
            let Some(picked) = guide.conflict(many)? else {
                cancelled(theme);
                return Ok(());
            };
            picked
        }
    };
    select::reviewed(conflict, winner, losers)?;
    let chosen = match select::version(conflict, revision)? {
        Some(chosen) => chosen,
        None if !interactive() => return Err(select::need_revision(conflict)),
        None => {
            guided = true;
            let Some(picked) = guide.version(conflict)? else {
                cancelled(theme);
                return Ok(());
            };
            picked
        }
    };
    if guided
        && !guide.confirm(&format!(
            "Restore {} to version {}?",
            label(&conflict.target),
            short(chosen)
        ))?
    {
        cancelled(theme);
        return Ok(());
    }
    apply(workspace, &[Choice::restore(conflict, chosen)])
}

/// `brain sync conflicts --dismiss`: keeps the current versions.
///
/// # Errors
///
/// When nothing is named without a terminal, the path names nothing open,
/// or the runner refuses a request.
pub fn dismiss(
    workspace: &WorkspaceContext,
    path: Option<&str>,
    all: bool,
    cell: &ConflictCell,
    winner: Option<&str>,
    losers: &[String],
) -> Result<()> {
    crate::logging::log(format!("sync v2 dismiss path={path:?} all={all}"));
    let name = workspace.name().as_str();
    let theme = Theme::active();
    let found = client::conflicts(workspace)?;
    let chosen: Vec<&Conflict> = if all || path.is_some() || !cell.is_empty() {
        select::named(&found.conflicts, path, cell)?
    } else if found.conflicts.is_empty() {
        Vec::new()
    } else if !interactive() {
        return Err(select::need_dismissed(name));
    } else {
        let guide = Guide {
            theme,
            own: found.replica,
        };
        let all: Vec<&Conflict> = found.conflicts.iter().collect();
        let Some(picked) = guide.conflict(&all)? else {
            cancelled(theme);
            return Ok(());
        };
        vec![picked]
    };
    if chosen.is_empty() {
        eprintln!(
            "{}",
            theme.success(&format!("No sync conflicts in {name}; nothing to dismiss."))
        );
        return Ok(());
    }
    if winner.is_some() || !losers.is_empty() {
        let [one] = chosen.as_slice() else {
            bail!(
                "--winner and --loser name the versions of one conflict, and {} are named; name one with <PATH> (and --row/--field or --key for a cell)",
                chosen.len()
            );
        };
        select::reviewed(one, winner, losers)?;
    }
    let choices: Vec<Choice> = chosen
        .iter()
        .map(|conflict| Choice::dismiss(conflict))
        .collect();
    apply(workspace, &choices)
}

/// `brain sync resolve`: with paths, keeps their current versions; with
/// none, walks each conflict on the terminal.
///
/// # Errors
///
/// When a path names nothing open, there is no terminal to walk on, or the
/// runner refuses a request.
pub fn resolve(workspace: &WorkspaceContext, paths: &[String]) -> Result<()> {
    crate::logging::log(format!("sync v2 resolve paths={paths:?}"));
    let name = workspace.name().as_str();
    let theme = Theme::active();
    let found = client::conflicts(workspace)?;
    let choices = if paths.is_empty() {
        walk(name, &found, theme)?
    } else {
        dismissals(&found, paths)?
    };
    if choices.is_empty() {
        return Ok(());
    }
    apply(workspace, &choices)
}

/// The walk of every conflict, confirmed; empty when there is nothing to do.
fn walk(name: &str, found: &ConflictList, theme: Theme) -> Result<Vec<Choice>> {
    if found.conflicts.is_empty() {
        eprintln!(
            "{}",
            theme.success(&format!("No sync conflicts in {name}."))
        );
        return Ok(Vec::new());
    }
    if !interactive() {
        return Err(select::need_resolved(name));
    }
    let guide = Guide {
        theme,
        own: found.replica,
    };
    let choices = guide.walk(&found.conflicts)?;
    let question = format!("Apply {}?", count(choices.len() as u64, "choice"));
    if choices.is_empty() || !guide.confirm(&question)? {
        cancelled(theme);
        return Ok(Vec::new());
    }
    Ok(choices)
}

/// A dismissal of every conflict of each path, once each.
fn dismissals(found: &ConflictList, paths: &[String]) -> Result<Vec<Choice>> {
    let mut choices: Vec<Choice> = Vec::new();
    for path in paths {
        for conflict in select::named(&found.conflicts, Some(path), &ConflictCell::default())? {
            if !choices
                .iter()
                .any(|choice| choice.target() == &conflict.target)
            {
                choices.push(Choice::dismiss(conflict));
            }
        }
    }
    Ok(choices)
}

fn cancelled(theme: Theme) {
    crate::logging::log("sync v2 conflicts: cancelled by the user; nothing changed");
    eprintln!("{}", theme.muted("Cancelled; nothing changed."));
}

/// Asks the runner for each choice, then follows a sync that writes the
/// chosen versions here and publishes them.
fn apply(workspace: &WorkspaceContext, choices: &[Choice]) -> Result<()> {
    let theme = Theme::active();
    let name = workspace.name().as_str();
    for choice in choices {
        let what = label(choice.target());
        let line = match choice {
            Choice::Restore { revision, .. } => {
                format!("Restoring {what} to version {}…", short(*revision))
            }
            Choice::Dismiss { .. } => format!("Keeping the current version of {what}…"),
        };
        eprintln!("{}", theme.info(&line));
        let (kind, args) = choice.request();
        let id = client::submit(workspace, kind, &args)?;
        match client::follow(workspace, id, FOLLOW_LIMIT, &mut |_| {})? {
            RequestOutcome::Done => {
                crate::logging::log(format!(
                    "sync v2 conflicts: {} of {what} done (request {})",
                    kind.as_str(),
                    id.0
                ));
            }
            RequestOutcome::Failed(error) => {
                crate::logging::log(format!(
                    "sync v2 conflicts: {} of {what} failed (request {}): {error}",
                    kind.as_str(),
                    id.0
                ));
                bail!("could not {} {what}: {error}", kind.as_str());
            }
            RequestOutcome::TimedOut => {
                crate::logging::log(format!(
                    "sync v2 conflicts: {} of {what} timed out (request {})",
                    kind.as_str(),
                    id.0
                ));
                bail!("the runner did not {} {what}", kind.as_str());
            }
        }
    }
    let mut narrator = Narrator::new(RequestKind::Sync);
    eprintln!("{}", theme.info(&narrator.start(name)));
    let id = client::submit(workspace, RequestKind::Sync, &RequestArgs::default())?;
    finish(workspace, id, RequestKind::Sync, &mut narrator)?;
    let mut paths: Vec<&str> = choices
        .iter()
        .map(|choice| path_of(choice.target()))
        .collect();
    paths.dedup();
    let left = client::conflicts(workspace)?.conflicts.len();
    eprintln!(
        "{}",
        theme.success(&format!(
            "Done: {} published; {} left.",
            paths.join(", "),
            count(left as u64, "conflict")
        ))
    );
    eprintln!(
        "{}",
        theme.muted("Your other Macs take the chosen versions when they next sync.")
    );
    Ok(())
}
