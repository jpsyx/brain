//! What `brain sync` prints while it follows a request (plan unit M5.2).
//! Pure: the follower feeds each status it reads, and prints what comes
//! back.
//!
//! One line as each phase begins, in the order a pass runs them, and only
//! the phases the request asked for: a push never narrates the runner's own
//! background check of the remote. During a long transfer a progress line
//! at most every 10 s.

use std::time::{Duration, Instant};

use brain_sync::client::{Phase, RequestKind, Status};
use brain_sync::runner::PassCounts;

use crate::sync::v2::status::{count, phase_text, size};

/// The longest a transfer goes without a progress line.
pub const PROGRESS_EVERY: Duration = Duration::from_secs(10);

/// The order phases begin in within a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Capture,
    Upload,
    Check,
    Apply,
}

/// Turns statuses into phase lines.
#[derive(Debug)]
pub struct Narrator {
    kind: RequestKind,
    shown: Option<Step>,
    progress_at: Option<Instant>,
}

impl Narrator {
    #[must_use]
    pub const fn new(kind: RequestKind) -> Self {
        Self {
            kind,
            shown: None,
            progress_at: None,
        }
    }

    /// The line printed when the request is submitted, which also starts
    /// the narration there.
    pub fn start(&mut self, workspace: &str) -> String {
        if self.kind == RequestKind::Discover {
            self.shown = Some(Step::Check);
            format!("Checking the remote for changes to {workspace}…")
        } else {
            self.shown = Some(Step::Capture);
            format!("Checking local changes in {workspace}…")
        }
    }

    /// The lines `status`, read at `now`, adds.
    pub fn observe(&mut self, status: &Status, now: Instant) -> Vec<String> {
        let Some(step) = step_of(status) else {
            return Vec::new();
        };
        if !self.asks(step) {
            return Vec::new();
        }
        if self.shown.is_none_or(|shown| step > shown) {
            self.shown = Some(step);
            self.progress_at = Some(now);
            return vec![begin(step, status)];
        }
        let due = self
            .progress_at
            .is_none_or(|at| now.duration_since(at) >= PROGRESS_EVERY);
        if Some(step) == self.shown && matches!(step, Step::Upload | Step::Apply) && due {
            self.progress_at = Some(now);
            return progress(status, step == Step::Upload);
        }
        Vec::new()
    }

    /// Whether the request asked for `step`.
    fn asks(&self, step: Step) -> bool {
        match self.kind {
            RequestKind::Publish => matches!(step, Step::Capture | Step::Upload),
            RequestKind::Discover => matches!(step, Step::Check | Step::Apply),
            _ => true,
        }
    }
}

/// The step a status shows. Applying counts only while something
/// downloads: an unsettled step with nothing to fetch is not an apply.
fn step_of(status: &Status) -> Option<Step> {
    match status.phase {
        Phase::Capturing => Some(Step::Capture),
        Phase::Publishing => Some(Step::Upload),
        Phase::Discovering => Some(Step::Check),
        Phase::Applying if status.transfers.iter().any(|t| !t.upload) => Some(Step::Apply),
        _ => None,
    }
}

fn begin(step: Step, status: &Status) -> String {
    match step {
        Step::Capture => "Checking local changes…".to_owned(),
        Step::Check => "Checking the remote…".to_owned(),
        Step::Upload | Step::Apply => {
            let text = phase_text(&status.phase, &status.transfers, 0);
            let mut chars = text.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            format!(
                "{}{}…",
                first.map(String::from).unwrap_or_default(),
                chars.as_str()
            )
        }
    }
}

/// `  <label>: <bytes> of <total>` for each transfer moving that way.
fn progress(status: &Status, upload: bool) -> Vec<String> {
    status
        .transfers
        .iter()
        .filter(|transfer| transfer.upload == upload)
        .map(|transfer| {
            let total = transfer
                .total
                .map_or_else(String::new, |total| format!(" of {}", size(total)));
            format!("  {}: {}{total}", transfer.label, size(transfer.bytes))
        })
        .collect()
}

/// The closing line of a request that is done: what `served`, the pass that
/// served it, did; without those counts, what the last pass did.
#[must_use]
pub fn summary(kind: RequestKind, served: Option<PassCounts>, status: &Status) -> String {
    let counts = served.or(status.last_pass).unwrap_or_default();
    let published = format!("published {}", count(counts.published as u64, "revision"));
    let applied = format!("applied {}", count(counts.applied as u64, "file"));
    let pending = format!("{} not syncing", count(status.pending.len() as u64, "path"));
    let conflicts = count(status.conflicts, "conflict");
    match kind {
        RequestKind::Publish => format!("Push complete: {published}, {pending}, {conflicts}."),
        RequestKind::Discover => format!("Pull complete: {applied}, {pending}, {conflicts}."),
        _ => format!("Sync complete: {published}, {applied}, {pending}, {conflicts}."),
    }
}

#[cfg(test)]
mod tests;
