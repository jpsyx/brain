//! The v2 sync status as text, for `brain sync status` and the phase lines
//! of `brain sync` (plan unit M5.2, design 4.10). Pure: every function takes
//! the status, the time and a theme.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use brain_sync::client::{Phase, Status};
use brain_sync::lease::LeaseOwner;
use brain_sync::ledger::{PendingKind, PendingRow};
use brain_sync::{RelPath, TransferProgress};

use crate::sync::v2::lease::describe;
use crate::sync::v2::migrate::report::{self, Report};
use crate::theme::Theme;

/// How many pending rows the status lists before it counts the rest.
pub const PENDING_SHOWN: usize = 10;

/// What a phase is doing, in words: `uploading 2 files (1.5 KB)`.
#[must_use]
pub fn phase_text(phase: &Phase, transfers: &[TransferProgress], now_ms: i64) -> String {
    match phase {
        Phase::Idle => "idle".to_owned(),
        Phase::Capturing => "checking local changes".to_owned(),
        Phase::Publishing => with_moving("uploading", transfers, true),
        Phase::Discovering => "checking the remote".to_owned(),
        Phase::Applying => with_moving("applying", transfers, false),
        Phase::Backoff { until_ms, error } => {
            let wait = until_ms.saturating_sub(now_ms).max(0) / 1_000;
            format!("retrying in {wait} s after: {error}")
        }
        Phase::Stopped => "not running".to_owned(),
    }
}

/// `verb N files (size)` for the file transfers moving one way, or `verb`.
/// The store's own documents (heads, segments, `format.json`) are not files
/// the user knows.
fn with_moving(verb: &str, transfers: &[TransferProgress], upload: bool) -> String {
    let moving: Vec<&TransferProgress> = transfers
        .iter()
        .filter(|t| t.upload == upload && !store_document(&t.label))
        .collect();
    if moving.is_empty() {
        return verb.to_owned();
    }
    let files: u64 = moving
        .iter()
        .map(|transfer| files_in(&transfer.label))
        .sum();
    let bytes: u64 = moving
        .iter()
        .map(|transfer| transfer.total.unwrap_or(transfer.bytes))
        .sum();
    format!("{verb} {} ({})", count(files, "file"), size(bytes))
}

/// True for a transfer of the store's own bookkeeping.
fn store_document(label: &str) -> bool {
    label.starts_with("heads/") || label.starts_with("logs/") || label == brain_sync::layout::FORMAT
}

/// A batch's label is `<n> files`; any other label is one file.
fn files_in(label: &str) -> u64 {
    label
        .strip_suffix(" files")
        .and_then(|number| number.parse().ok())
        .unwrap_or(1)
}

/// `1 file`, `3 files`.
#[must_use]
pub fn count(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Bytes in binary multiples: `512 B`, `1.5 KB`, `4.0 MB`.
#[must_use]
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1_024 {
        return format!("{bytes} B");
    }
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64 / 1_024.0;
    let mut unit = 0;
    while value >= 1_024.0 && unit < UNITS.len() - 1 {
        value /= 1_024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// `just now`, `42 s ago`, `5 min ago`, `3 h ago`, `2 days ago`, `never`.
#[must_use]
pub fn ago(then_ms: Option<i64>, now_ms: i64) -> String {
    let Some(then_ms) = then_ms else {
        return "never".to_owned();
    };
    let seconds = now_ms.saturating_sub(then_ms).max(0) / 1_000;
    match seconds {
        0..=4 => "just now".to_owned(),
        5..=119 => format!("{seconds} s ago"),
        120..=7_199 => format!("{} min ago", seconds / 60),
        7_200..=172_799 => format!("{} h ago", seconds / 3_600),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

/// Why a path is not syncing, in words.
#[must_use]
pub fn reason(row: &PendingRow) -> String {
    let what = match row.kind {
        PendingKind::Unreadable => "cannot be read",
        PendingKind::Changing => "still changing",
        PendingKind::Unsupported => "not a regular file",
        PendingKind::InvalidTable => "not a valid table",
        PendingKind::MissingObject => "its content is missing from the remote",
        PendingKind::NoExchange => "cannot be replaced safely here",
        PendingKind::Protected => "protected while open in an editor",
        PendingKind::UnreadableRevision => "a remote change cannot be read",
        PendingKind::DeleteGuard => "deletions held back by the delete guard",
    };
    if row.detail.is_empty() {
        what.to_owned()
    } else {
        format!("{what}: {}", row.detail)
    }
}

/// The whole `brain sync status` report for `workspace`.
#[must_use]
pub fn render(workspace: &str, status: &Status, now_ms: i64, theme: Theme) -> String {
    render_with(workspace, status, None, now_ms, theme)
}

/// [`render`] with a `Migration` row after the phase when a migration
/// report exists (M6.2), and under it, after a join that found paths
/// differing, where to review them (M6.3).
#[must_use]
pub fn render_with(
    workspace: &str,
    status: &Status,
    migration: Option<&Report>,
    now_ms: i64,
    theme: Theme,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} {}",
        theme.heading(&format!("Sync status of {workspace}")),
        theme.muted(&format!("(protocol {})", status.protocol))
    );
    let row = |out: &mut String, label: &str, value: String| {
        let _ = writeln!(out, "  {} {value}", theme.muted(&format!("{label:<13}")));
    };
    let runner = status.runner.as_ref().map_or_else(
        || theme.muted("not running"),
        |runner| theme.success(&format!("running (pid {})", runner.pid)),
    );
    row(&mut out, "Runner", runner);
    let phase = phase_text(&status.phase, &status.transfers, now_ms);
    let phase = match status.phase {
        Phase::Backoff { .. } => theme.warning(&phase),
        _ => theme.value(&phase),
    };
    row(&mut out, "Phase", phase);
    if let Some(migration) = migration {
        row(
            &mut out,
            "Migration",
            report::line(migration, now_ms, theme),
        );
        if let Some(hint) = report::hint(migration, workspace, theme) {
            let _ = writeln!(out, "    {hint}");
        }
        if let Some(copies) = report::copies(migration, theme) {
            let _ = writeln!(out, "    {copies}");
        }
    }
    for (label, at) in [
        ("Last check", status.last_check_ms),
        ("Last publish", status.last_publish_ms),
        ("Last apply", status.last_apply_ms),
    ] {
        row(&mut out, label, theme.value(&ago(at, now_ms)));
    }
    row(
        &mut out,
        "Waiting",
        theme.value(&format!("{} to publish", count(status.outbox, "revision"))),
    );
    let (protected, pending): (Vec<&PendingRow>, Vec<&PendingRow>) = status
        .pending
        .iter()
        .partition(|row| row.kind == PendingKind::Protected);
    write_pending(&mut out, &pending, theme);
    let protected = protections(&status.leases, &protected);
    if !protected.is_empty() {
        row(
            &mut out,
            "Protected",
            theme.value(&count(protected.len() as u64, "path")),
        );
        for (path, why) in protected {
            let _ = writeln!(out, "    {}  {}", theme.accent(&path), theme.muted(&why));
        }
    }
    if status.conflicts > 0 {
        let hint = format!("`brain sync conflicts -w {workspace}`");
        row(
            &mut out,
            "Conflicts",
            format!(
                "{} {}",
                theme.warning(&count(status.conflicts, "conflict")),
                theme.muted(&format!("review them with {hint}"))
            ),
        );
    } else {
        row(&mut out, "Conflicts", theme.value("none"));
    }
    for transfer in &status.transfers {
        let arrow = if transfer.upload { "up" } else { "down" };
        let total = transfer
            .total
            .map_or_else(String::new, |total| format!(" of {}", size(total)));
        let _ = writeln!(
            out,
            "  {} {} {}",
            theme.muted(&format!("{:<13}", format!("Transfer {arrow}"))),
            theme.accent(&transfer.label),
            theme.value(&format!("{}{total}", size(transfer.bytes)))
        );
    }
    out
}

/// Each protected path with its owners in words, by path: every leased
/// path, and every path whose `protected` row outlived its lease (the
/// runner clears it at its next lease check).
fn protections(leases: &[(RelPath, LeaseOwner)], waiting: &[&PendingRow]) -> Vec<(String, String)> {
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (path, owner) in leases {
        owners
            .entry(path.to_string())
            .or_default()
            .push(describe(owner));
    }
    for row in waiting {
        owners.entry(row.path.clone()).or_default();
    }
    owners
        .into_iter()
        .map(|(path, owners)| {
            let held = waiting.iter().any(|row| row.path == path);
            let why = match (owners.is_empty(), held) {
                (true, _) => "protection ended; its change applies on the next pass".to_owned(),
                (false, true) => format!("{} · a change waits", owners.join(", ")),
                (false, false) => owners.join(", "),
            };
            (path, why)
        })
        .collect()
}

fn write_pending(out: &mut String, pending: &[&PendingRow], theme: Theme) {
    if pending.is_empty() {
        let _ = writeln!(
            out,
            "  {} {}",
            theme.muted(&format!("{:<13}", "Not syncing")),
            theme.value("nothing")
        );
        return;
    }
    let _ = writeln!(
        out,
        "  {} {}",
        theme.muted(&format!("{:<13}", "Not syncing")),
        theme.warning(&count(pending.len() as u64, "path"))
    );
    for row in pending.iter().take(PENDING_SHOWN) {
        let _ = writeln!(
            out,
            "    {}  {}",
            theme.accent(&row.path),
            theme.muted(&reason(row))
        );
    }
    if pending.len() > PENDING_SHOWN {
        let _ = writeln!(
            out,
            "    {}",
            theme.muted(&format!("and {} more", pending.len() - PENDING_SHOWN))
        );
    }
}

#[cfg(test)]
mod tests;
