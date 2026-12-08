//! The `Migration` row of `brain sync status` (plan units M6.2 and M6.3):
//! a genesis's progress or summary, or what a join found, and a pointer at
//! the conflicts a join left.

use std::fmt::Write as _;

use super::{Joined, Report};
use crate::sync::v2::status::{ago, count, size};
use crate::theme::Theme;

/// What the `Migration` row says.
#[must_use]
pub fn line(report: &Report, now_ms: i64, theme: Theme) -> String {
    report.join.as_ref().map_or_else(
        || genesis_line(report, now_ms, theme),
        |joined| join_line(report, joined, now_ms, theme),
    )
}

/// The line under the row when a join found paths that differ: each one
/// is a conflict whose older version can be restored.
#[must_use]
pub fn hint(report: &Report, workspace: &str, theme: Theme) -> Option<String> {
    let joined = report.join.as_ref()?;
    if joined.differing.is_empty() {
        return None;
    }
    Some(theme.muted(&format!(
        "both versions are kept; review them with `brain sync conflicts -w {workspace}`"
    )))
}

/// The line under the row once the legacy conflict-copy cleanup found
/// copies: counts only, the paths are in the report file.
#[must_use]
pub fn copies(report: &Report, theme: Theme) -> Option<String> {
    let tidied = report.legacy_copies.as_ref()?;
    let mut parts = Vec::new();
    if tidied.removed > 0 {
        parts.push(format!("{} removed as identical", tidied.removed));
    }
    if !tidied.kept.is_empty() {
        parts.push(format!(
            "{} kept as files (listed in {})",
            tidied.kept.len(),
            super::FILE
        ));
    }
    if parts.is_empty() {
        return None;
    }
    Some(theme.muted(&format!("legacy conflict copies: {}", parts.join(", "))))
}

fn join_line(report: &Report, joined: &Joined, now_ms: i64, theme: Theme) -> String {
    let mut found = format!(
        "{} adopted, {} installed, {} published as new, {} differing",
        joined.adopted,
        joined.installed,
        joined.published,
        joined.differing.len()
    );
    if !joined.differing.is_empty() {
        let here = joined
            .differing
            .values()
            .filter(|newer| newer.as_str() == "local")
            .count();
        let _ = write!(
            found,
            " ({here} newer here, {} newer in the store)",
            joined.differing.len() - here
        );
    }
    if joined.local_rows > 0 {
        let _ = write!(
            found,
            ", {} only here",
            count(joined.local_rows, "task row")
        );
    }
    let text = report.finished_ms.map_or_else(
        || {
            format!(
                "joining the store: {found}, started {}",
                ago(report.started_ms, now_ms)
            )
        },
        |finished| format!("joined the store {}: {found}", ago(Some(finished), now_ms)),
    );
    if !joined.differing.is_empty() {
        theme.warning(&text)
    } else if report.finished_ms.is_some() {
        theme.success(&text)
    } else {
        theme.value(&text)
    }
}

fn genesis_line(report: &Report, now_ms: i64, theme: Theme) -> String {
    let copied = report.copied_by_hash.files + report.copied_by_time.files;
    let Some(finished) = report.finished_ms else {
        let mut text = format!(
            "building the new store: {} of {} in place ({copied} copied, {} uploaded)",
            report.in_store.files,
            count(report.files, "file"),
            report.uploaded.files,
        );
        let waiting: u64 = report.pending.values().sum();
        if waiting > 0 {
            let _ = write!(text, ", {waiting} not syncing");
        }
        let _ = write!(text, ", started {}", ago(report.started_ms, now_ms));
        return if waiting > 0 {
            theme.warning(&text)
        } else {
            theme.value(&text)
        };
    };
    theme.success(&format!(
        "store built {}: {} copied server-side ({} by hash, {} by time), {} uploaded ({})",
        ago(Some(finished), now_ms),
        count(copied, "file"),
        report.copied_by_hash.files,
        report.copied_by_time.files,
        report.uploaded.files,
        size(report.uploaded.bytes),
    ))
}
