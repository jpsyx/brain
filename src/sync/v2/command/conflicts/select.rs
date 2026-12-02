//! Which conflict and which version a conflict command means.
//!
//! Plan unit M5.3. Pure: the values come from flags or from the guided
//! picker, and a value that is missing without a terminal becomes an error
//! that names the flag supplying it.

use std::collections::BTreeSet;

use anyhow::{Error, Result, anyhow, bail};
use brain_sync::client::{RequestArgs, RequestKind};
use brain_sync::{Conflict, RevisionId, Target};

use super::view::{label, path_of, short};
use crate::cli::ConflictCell;

/// What the user chose for one conflict, and the versions it was chosen
/// against.
///
/// The runner refuses the choice when the winner is no longer current, or
/// the losers or (for a row) its fields' candidates are not these (M7.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Make the version `revision` current again.
    Restore {
        target: Target,
        revision: RevisionId,
        winner: RevisionId,
        losers: Vec<RevisionId>,
        field_candidates: Vec<RevisionId>,
    },
    /// Keep the current version.
    Dismiss {
        target: Target,
        winner: RevisionId,
        losers: Vec<RevisionId>,
        field_candidates: Vec<RevisionId>,
    },
}

impl Choice {
    /// Restore `revision` of `conflict`, as listed.
    #[must_use]
    pub fn restore(conflict: &Conflict, revision: RevisionId) -> Self {
        Self::Restore {
            target: conflict.target.clone(),
            revision,
            winner: conflict.winner.rev,
            losers: losers_of(conflict),
            field_candidates: conflict.field_candidates.clone(),
        }
    }

    /// Keep the current version of `conflict`, as listed.
    #[must_use]
    pub fn dismiss(conflict: &Conflict) -> Self {
        Self::Dismiss {
            target: conflict.target.clone(),
            winner: conflict.winner.rev,
            losers: losers_of(conflict),
            field_candidates: conflict.field_candidates.clone(),
        }
    }

    /// The request the runner serves for this choice.
    #[must_use]
    pub fn request(&self) -> (RequestKind, RequestArgs) {
        match self {
            Self::Restore {
                target,
                revision,
                winner,
                losers,
                field_candidates,
            } => (
                RequestKind::Restore,
                RequestArgs {
                    target: Some(target.clone()),
                    revision: Some(*revision),
                    winner: Some(*winner),
                    losers: Some(losers.clone()),
                    field_candidates: Some(field_candidates.clone()),
                    ..RequestArgs::default()
                },
            ),
            Self::Dismiss {
                target,
                winner,
                losers,
                field_candidates,
            } => (
                RequestKind::Dismiss,
                RequestArgs {
                    target: Some(target.clone()),
                    winner: Some(*winner),
                    losers: Some(losers.clone()),
                    field_candidates: Some(field_candidates.clone()),
                    ..RequestArgs::default()
                },
            ),
        }
    }

    #[must_use]
    pub const fn target(&self) -> &Target {
        match self {
            Self::Restore { target, .. } | Self::Dismiss { target, .. } => target,
        }
    }
}

fn losers_of(conflict: &Conflict) -> Vec<RevisionId> {
    conflict.losers.iter().map(|loser| loser.rev).collect()
}

/// Checks `--winner` and `--loser`: the versions a caller reviewed, each a
/// full revision id or a unique prefix, must still be `conflict`'s winner
/// and, when any loser is given, exactly its losers (M7.6).
///
/// # Errors
///
/// When an id is empty or names several losers, the winner is another
/// version, or a loser arrived or left since.
pub fn reviewed(conflict: &Conflict, winner: Option<&str>, losers: &[String]) -> Result<()> {
    if let Some(given) = winner {
        let prefix = id_prefix(given, "--winner")?;
        let current = conflict.winner.rev;
        if !current.to_string().starts_with(&prefix) {
            bail!(
                "the current version of {} changed since it was reviewed (it was revision {prefix}, it is now {}); review it again",
                label(&conflict.target),
                short(current)
            );
        }
    }
    if losers.is_empty() {
        return Ok(());
    }
    let what = label(&conflict.target);
    let mut matched = BTreeSet::new();
    let mut unknown = Vec::new();
    for given in losers {
        let prefix = id_prefix(given, "--loser")?;
        let found: Vec<RevisionId> = conflict
            .losers
            .iter()
            .map(|loser| loser.rev)
            .filter(|rev| rev.to_string().starts_with(&prefix))
            .collect();
        match found.as_slice() {
            [one] => {
                matched.insert(*one);
            }
            [] if conflict.winner.rev.to_string().starts_with(&prefix) => bail!(
                "revision {prefix} is the current version of {what}, not a restorable one; give it with --winner"
            ),
            [] => unknown.push(prefix),
            _ => bail!("revision {prefix} matches several versions of {what}; give more of it"),
        }
    }
    let unnamed: Vec<String> = losers_of(conflict)
        .into_iter()
        .filter(|rev| !matched.contains(rev))
        .map(short)
        .collect();
    let mut parts = Vec::new();
    if !unnamed.is_empty() {
        parts.push(format!("not given: {}", unnamed.join(", ")));
    }
    if !unknown.is_empty() {
        parts.push(format!("not restorable now: {}", unknown.join(", ")));
    }
    if parts.is_empty() {
        return Ok(());
    }
    bail!(
        "the restorable versions of {what} are not the ones given with --loser ({}); list the conflicts again and review it again",
        parts.join("; ")
    )
}

/// A revision id or prefix given to `flag`, lowercased.
fn id_prefix(given: &str, flag: &str) -> Result<String> {
    let prefix = given.trim().to_ascii_lowercase();
    if prefix.is_empty() {
        bail!("{flag} needs a revision id");
    }
    Ok(prefix)
}

/// True when `target` is on `path` and is the cell `cell` names; an empty
/// `cell` means every target of the path.
#[must_use]
pub fn matches(target: &Target, path: &str, cell: &ConflictCell) -> bool {
    let path = path.trim_start_matches("./").trim_end_matches('/');
    if path_of(target) != path {
        return false;
    }
    if cell.is_empty() {
        return true;
    }
    match target {
        Target::Row { row, .. } => {
            cell.field.is_none() && cell.meta_key.is_none() && cell.row.as_deref() == Some(row)
        }
        Target::Field { row, field, .. } => {
            cell.row.as_deref() == Some(row) && cell.field.as_deref() == Some(field)
        }
        Target::Meta { key, .. } => cell.row.is_none() && cell.meta_key.as_deref() == Some(key),
        Target::File(_) => false,
    }
}

/// The conflicts `path` and `cell` name. With no path, every conflict,
/// unless a cell was named.
///
/// # Errors
///
/// When a cell is named without a path, or nothing open matches the path.
pub fn named<'a>(
    conflicts: &'a [Conflict],
    path: Option<&str>,
    cell: &ConflictCell,
) -> Result<Vec<&'a Conflict>> {
    let Some(path) = path else {
        if !cell.is_empty() {
            bail!("--row, --field and --key name a cell of a <PATH>; give the path too");
        }
        return Ok(conflicts.iter().collect());
    };
    let found: Vec<&Conflict> = conflicts
        .iter()
        .filter(|conflict| matches(&conflict.target, path, cell))
        .collect();
    if found.is_empty() {
        let what = if cell.is_empty() {
            path.to_owned()
        } else {
            format!("that cell of {path}")
        };
        bail!("there is no open sync conflict on {what}");
    }
    Ok(found)
}

/// The version `given` names among `conflict`'s losers: its full revision
/// id or a unique prefix. With nothing given, the only loser, or `None`
/// when there are several to choose from.
///
/// # Errors
///
/// When `given` matches no loser or more than one.
pub fn version(conflict: &Conflict, given: Option<&str>) -> Result<Option<RevisionId>> {
    let Some(given) = given else {
        return Ok(match conflict.losers.as_slice() {
            [only] => Some(only.rev),
            _ => None,
        });
    };
    let prefix = given.trim().to_ascii_lowercase();
    let what = label(&conflict.target);
    if prefix.is_empty() {
        bail!("--revision needs a revision id");
    }
    let found: Vec<RevisionId> = conflict
        .losers
        .iter()
        .map(|loser| loser.rev)
        .filter(|rev| rev.to_string().starts_with(&prefix))
        .collect();
    match found.as_slice() {
        [one] => Ok(Some(*one)),
        [] if conflict.winner.rev.to_string().starts_with(&prefix) => bail!(
            "revision {prefix} is the current version of {what}; keep it with --dismiss instead"
        ),
        [] => bail!("no restorable version of {what} has revision {prefix}"),
        _ => bail!("revision {prefix} matches several versions of {what}; give more of it"),
    }
}

/// No conflict named and no terminal to pick one on.
#[must_use]
pub fn need_path(workspace: &str) -> Error {
    anyhow!(
        "Name the conflict to restore: `brain sync restore -w {workspace} <PATH> --revision <ID>`, with --row <KEY> and --field <NAME>, or --key <NAME>, for a cell. `brain sync conflicts -w {workspace}` lists them."
    )
}

/// A path with several conflicts and no terminal to pick one on.
#[must_use]
pub fn need_cell(workspace: &str, path: &str, count: usize) -> Error {
    anyhow!(
        "{path} has {count} conflicts; name one with --row <KEY> and --field <NAME>, or --key <NAME>. `brain sync conflicts -w {workspace} {path}` lists them."
    )
}

/// Several versions and no terminal to pick one on.
#[must_use]
pub fn need_revision(conflict: &Conflict) -> Error {
    let ids: Vec<String> = conflict
        .losers
        .iter()
        .map(|loser| short(loser.rev))
        .collect();
    anyhow!(
        "{} has {} restorable versions; choose one with --revision <ID> ({}).",
        label(&conflict.target),
        ids.len(),
        ids.join(", ")
    )
}

/// `--dismiss` with nothing named and no terminal.
#[must_use]
pub fn need_dismissed(workspace: &str) -> Error {
    anyhow!(
        "Name the conflicts to dismiss: `brain sync conflicts -w {workspace} --dismiss <PATH>`, or every one with --all."
    )
}

/// `resolve` with no paths and no terminal.
#[must_use]
pub fn need_resolved(workspace: &str) -> Error {
    anyhow!(
        "Without a terminal, name what to do: `brain sync resolve -w {workspace} <PATH>...` keeps the current versions, and `brain sync restore -w {workspace} <PATH> --revision <ID>` restores another."
    )
}

#[cfg(test)]
mod tests;
