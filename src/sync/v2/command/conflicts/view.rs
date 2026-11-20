//! The conflict listing as text and as JSON.
//!
//! Plan unit M5.3. Pure: every function takes the list, a time zone and a
//! theme.

use std::fmt::{Display, Write as _};

use brain_sync::client::ConflictList;
use brain_sync::{Candidate, Conflict, ReplicaId, RevisionId, Target, Value};
use chrono::TimeZone;
use serde_json::json;

use crate::sync::v2::status::{count, size};
use crate::theme::Theme;

/// The `version` of `brain sync conflicts --json` under protocol 2. Legacy
/// output is a bare array, so a reader branches on this key.
pub const JSON_VERSION: u32 = 2;

/// How many characters of a cell's text a line shows.
const TEXT_SHOWN: usize = 60;

/// The path a conflict is on: the file, or the document holding the cell.
#[must_use]
pub fn path_of(target: &Target) -> &str {
    match target {
        Target::File(path) | Target::Meta { path, .. } => path.as_str(),
        Target::Row { table, .. } | Target::Field { table, .. } => table.as_str(),
    }
}

/// The path, and for a cell its row and field or its key.
#[must_use]
pub fn label(target: &Target) -> String {
    let path = path_of(target);
    match target {
        Target::File(_) => path.to_owned(),
        Target::Row { row, .. } => format!("{path}  row {row}"),
        Target::Field { row, field, .. } => format!("{path}  row {row}  field {field}"),
        Target::Meta { key, .. } => format!("{path}  key {key}"),
    }
}

/// The first 12 hex digits of a revision id, which the listing shows and
/// `--revision` accepts.
#[must_use]
pub fn short(revision: RevisionId) -> String {
    revision.to_string()[..12].to_owned()
}

/// `brain sync conflicts --json`.
#[must_use]
pub fn json(list: &ConflictList) -> serde_json::Value {
    let conflicts: Vec<serde_json::Value> = list
        .conflicts
        .iter()
        .map(|conflict| {
            json!({
                "path": path_of(&conflict.target),
                "target": conflict.target,
                "winner": version_json(&conflict.winner),
                "losers": conflict.losers.iter().map(version_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "version": JSON_VERSION, "conflicts": conflicts })
}

fn version_json(candidate: &Candidate) -> serde_json::Value {
    let mut out = json!({
        "revision": candidate.rev.to_string(),
        "replica": candidate.replica.to_string(),
        "at": candidate.at,
        "deleted": candidate.value == Value::Deleted,
    });
    if let Value::Text(text) = &candidate.value {
        out["text"] = json!(text);
    }
    out
}

/// Which Mac wrote a version: `this Mac`, or another one by its replica.
#[must_use]
pub fn mac(replica: ReplicaId, own: Option<ReplicaId>) -> String {
    if own == Some(replica) {
        "this Mac".to_owned()
    } else {
        format!("another Mac ({})", &replica.to_string()[..8])
    }
}

/// What a version holds, in words.
#[must_use]
pub fn holds(target: &Target, value: &Value) -> String {
    match (target, value) {
        (Target::Row { .. }, Value::Present) => "row kept".to_owned(),
        (Target::Row { .. }, Value::Deleted) => "row deleted".to_owned(),
        (Target::Field { .. } | Target::Meta { .. }, Value::Deleted) => "cleared".to_owned(),
        (_, Value::Deleted) => "deleted".to_owned(),
        (_, Value::Present) => "present".to_owned(),
        (_, Value::Text(text)) => quoted(text),
        (_, Value::Blob { len, .. }) => size(*len),
    }
}

fn quoted(text: &str) -> String {
    let shown: String = text.chars().take(TEXT_SHOWN).collect();
    let more = if text.chars().count() > TEXT_SHOWN {
        "…"
    } else {
        ""
    };
    format!("{shown:?}{more}")
}

/// `2026-11-20 10:04:11` in `zone`.
#[must_use]
pub fn when<Tz: TimeZone>(at_ms: i64, zone: &Tz) -> String
where
    Tz::Offset: Display,
{
    zone.timestamp_millis_opt(at_ms).single().map_or_else(
        || format!("{at_ms} ms"),
        |at| at.format("%Y-%m-%d %H:%M:%S").to_string(),
    )
}

/// One version: `<id or current>  <time> on <Mac>  <what it holds>`.
#[must_use]
pub fn version_line<Tz: TimeZone>(
    target: &Target,
    candidate: &Candidate,
    current: bool,
    own: Option<ReplicaId>,
    zone: &Tz,
    theme: Theme,
) -> String
where
    Tz::Offset: Display,
{
    let id = if current {
        theme.success(&format!("{:<12}", "current"))
    } else {
        theme.accent(&short(candidate.rev))
    };
    format!(
        "{id}  {}  {}",
        theme.muted(&format!(
            "{} on {}",
            when(candidate.at, zone),
            mac(candidate.replica, own)
        )),
        theme.value(&holds(target, &candidate.value))
    )
}

/// One conflict: its label, then the current version and each restorable
/// one, indented by `indent`.
pub fn write_conflict<Tz: TimeZone>(
    out: &mut String,
    conflict: &Conflict,
    own: Option<ReplicaId>,
    zone: &Tz,
    theme: Theme,
) where
    Tz::Offset: Display,
{
    let _ = writeln!(out, "  {}", theme.heading(&label(&conflict.target)));
    let versions = std::iter::once((&conflict.winner, true))
        .chain(conflict.losers.iter().map(|loser| (loser, false)));
    for (candidate, current) in versions {
        let _ = writeln!(
            out,
            "    {}",
            version_line(&conflict.target, candidate, current, own, zone, theme)
        );
    }
}

/// `brain sync conflicts`.
#[must_use]
pub fn render<Tz: TimeZone>(workspace: &str, list: &ConflictList, zone: &Tz, theme: Theme) -> String
where
    Tz::Offset: Display,
{
    let mut out = String::new();
    if list.conflicts.is_empty() {
        let _ = writeln!(
            out,
            "{}",
            theme.success(&format!("No sync conflicts in {workspace}."))
        );
        return out;
    }
    let _ = writeln!(
        out,
        "{}",
        theme.heading(&format!(
            "{} in {workspace}",
            count(list.conflicts.len() as u64, "sync conflict")
        ))
    );
    let _ = writeln!(
        out,
        "  {}",
        theme.muted("The newest version is current everywhere; the others stay restorable.")
    );
    for conflict in &list.conflicts {
        write_conflict(&mut out, conflict, list.replica, zone, theme);
    }
    for hint in [
        format!(
            "Restore a version with `brain sync restore -w {workspace} <PATH> --revision <ID>`."
        ),
        format!(
            "Keep the current versions with `brain sync conflicts -w {workspace} --dismiss <PATH>`, or walk them with `brain sync resolve -w {workspace}`."
        ),
    ] {
        let _ = writeln!(out, "{}", theme.muted(&hint));
    }
    out
}

#[cfg(test)]
mod tests;
