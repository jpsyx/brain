//! What the TUI shows and decides from a v2 sync status (plan unit M5.4,
//! design 4.10 TUI row and Appendix B). Pure: every function takes the
//! status and the times it needs.

use std::time::Duration;

use brain_sync::client::{Phase, Status};
use brain_sync::ledger::PendingKind;

use crate::sync::v2::status::{count, phase_text};
use crate::theme::Theme;

/// How long the daily-triage nudge waits for a fresh remote check.
pub(crate) const TRIAGE_GATE_LIMIT: Duration = Duration::from_secs(5);

/// How often the TUI asks for a runner while none is alive and changes
/// wait.
pub(crate) const RESTART_EVERY: Duration = Duration::from_secs(30);

/// How many characters of a backoff error the footer shows.
const ERROR_SHOWN: usize = 60;

/// The footer's two sync slots: what a running pass is doing, and what
/// needs the user's attention.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SyncFooter {
    /// `↻ syncing: <phase>` while a pass runs.
    pub(crate) activity: Option<String>,
    /// Backoff, conflicts and paths that are not syncing.
    pub(crate) warning: Option<String>,
}

/// The footer for `status` at `now_ms`. Idle with nothing to report shows
/// nothing. `edited` is a task-table edit no runner has seen yet.
#[must_use]
pub(crate) fn footer(status: &Status, now_ms: i64, edited: bool) -> SyncFooter {
    let activity = match status.phase {
        Phase::Capturing | Phase::Publishing | Phase::Discovering | Phase::Applying => {
            Some(format!(
                "↻ syncing: {}",
                phase_text(&status.phase, &status.transfers, now_ms)
            ))
        }
        Phase::Idle | Phase::Backoff { .. } | Phase::Stopped => None,
    };
    let mut parts = Vec::new();
    if status.runner.is_none() && status.outbox > 0 {
        parts.push(format!(
            "sync stopped with {} waiting",
            count(status.outbox, "change")
        ));
    } else if status.runner.is_none() && edited {
        parts.push("sync stopped with changes waiting".to_owned());
    }
    if let Phase::Backoff { error, .. } = &status.phase {
        parts.push(format!("sync retrying: {}", short_error(error)));
    }
    if status.conflicts > 0 {
        parts.push(count(status.conflicts, "sync conflict"));
    }
    let pending = status
        .pending
        .iter()
        .filter(|row| row.kind != PendingKind::Protected)
        .count() as u64;
    if pending > 0 {
        parts.push(format!("{} not syncing", count(pending, "file")));
    }
    let warning = (!parts.is_empty()).then(|| format!("⚠ {}", parts.join(" · ")));
    SyncFooter { activity, warning }
}

/// The first line of `error`, cut to [`ERROR_SHOWN`] characters.
fn short_error(error: &str) -> String {
    let line = error.lines().next().unwrap_or_default().trim();
    if line.chars().count() > ERROR_SHOWN {
        let shown: String = line.chars().take(ERROR_SHOWN).collect();
        format!("{shown}…")
    } else {
        line.to_owned()
    }
}

/// Whether the TUI should submit a request so a runner starts. Pure.
///
/// While the TUI holds its lease a runner should always be alive; one that
/// crashed or failed to start leaves the outbox and the TUI's own edits
/// waiting, since the watcher lives in the runner. So when none is alive
/// and revisions wait to publish or the TUI edited a task table, and the
/// TUI has not asked within [`RESTART_EVERY`] (`since_last`), it asks.
#[must_use]
pub(crate) fn restart_due(status: &Status, edited: bool, since_last: Option<Duration>) -> bool {
    status.runner.is_none()
        && (status.outbox > 0 || edited)
        && since_last.is_none_or(|since| since >= RESTART_EVERY)
}

/// Whether the task tables must be reloaded: the apply generation moved
/// since `seen`. With nothing seen yet, any install at all counts. A fall
/// means a new ledger, which installed files too.
#[must_use]
pub(crate) fn reload_due(seen: Option<u64>, latest: u64) -> bool {
    seen.map_or(latest > 0, |seen| latest != seen)
}

/// Whether the deferred daily-triage nudge may be evaluated: a remote check
/// finished at or after `armed_ms` and nothing is waiting to apply, or
/// [`TRIAGE_GATE_LIMIT`] passed since the gate was armed. An unreadable
/// status waits for the limit.
#[must_use]
pub(crate) fn triage_gate_open(elapsed: Duration, armed_ms: i64, status: Option<&Status>) -> bool {
    if elapsed >= TRIAGE_GATE_LIMIT {
        return true;
    }
    status.is_some_and(|status| {
        let fresh = status.last_check_ms.is_some_and(|check| check >= armed_ms);
        let applying = status.phase == Phase::Applying
            || status.transfers.iter().any(|transfer| !transfer.upload);
        fresh && !applying
    })
}

/// The "Show sync status" modal's lines: the `brain sync status` report as
/// plain text.
#[must_use]
pub(crate) fn status_lines(workspace: &str, status: &Status, now_ms: i64) -> Vec<String> {
    crate::sync::v2::status::render(workspace, status, now_ms, Theme::dark(false))
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests;
