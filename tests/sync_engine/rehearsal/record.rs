//! What the rehearsal prints (plan unit M6.6): counts and durations only.
//! Pending paths, the one exception, go to the terminal, clearly marked.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use brain::sync::v2::migrate::report::{Count, Report};
use brain_sync::client::Phase;

use super::categorize::Tally;
use super::macs::SHOW_PATHS;
use crate::support::{Mac, status};

/// How long one phase may take, in minutes, unless
/// `BRAIN_REHEARSAL_LIMIT_MINUTES` says otherwise.
const DEFAULT_LIMIT_MINUTES: u64 = 240;
const POLL: Duration = Duration::from_secs(1);
const EVERY: Duration = Duration::from_secs(30);

/// Prints one line of the record.
pub fn line(text: &str) {
    println!("REHEARSAL {text}");
}

/// `duration` in seconds with one decimal.
pub fn secs(duration: Duration) -> String {
    format!("{:.1} s", duration.as_secs_f64())
}

fn count(count: Count) -> String {
    format!("{} files, {} MiB", count.files, count.bytes / (1024 * 1024))
}

/// Waits until `done`, printing `mac`'s progress as counts every 30 s, and
/// returns how long it waited. Panics past the limit with counts only.
pub fn await_done(what: &str, mac: &Mac, mut done: impl FnMut() -> bool) -> Duration {
    let limit = std::env::var("BRAIN_REHEARSAL_LIMIT_MINUTES")
        .ok()
        .and_then(|minutes| minutes.parse().ok())
        .unwrap_or(DEFAULT_LIMIT_MINUTES);
    let started = Instant::now();
    let mut shown = started;
    while !done() {
        let due = shown.elapsed() >= EVERY;
        let progress = progress(mac, due);
        assert!(
            started.elapsed() < Duration::from_secs(limit * 60),
            "{what}: not done after {limit} minutes; {progress}"
        );
        if due {
            line(&format!(
                "waiting until {what}, {}: {progress}",
                secs(started.elapsed())
            ));
            shown = Instant::now();
        }
        std::thread::sleep(POLL);
    }
    started.elapsed()
}

/// `mac`'s sync as counts. With `show`, a backoff's error goes to the
/// terminal when [`SHOW_PATHS`] is set, since it may name a file.
fn progress(mac: &Mac, show: bool) -> String {
    let now = status(mac);
    let mut text = format!(
        "phase {}, outbox {}, {} transfers, {} pending",
        now.phase.name(),
        now.outbox,
        now.transfers.len(),
        now.pending.len()
    );
    if let Some(report) = brain::sync::v2::migrate::report::read(&mac.state)
        .ok()
        .flatten()
    {
        let _ = write!(
            text,
            ", {} of {} in the store",
            report.in_store.files, report.files
        );
    }
    if let Phase::Backoff { error, .. } = &now.phase {
        if show && std::env::var_os(SHOW_PATHS).is_some() {
            eprintln!("TERMINAL ONLY, may name workspace files: backoff: {error}");
        }
    }
    text
}

/// Prints `mac`'s pending rows as counts by kind, and their paths, if
/// any, to the terminal only. Returns the counts.
pub fn pending(who: &str, mac: &Mac) -> BTreeMap<&'static str, u64> {
    let rows = status(mac).pending;
    let mut by_kind = BTreeMap::new();
    for row in &rows {
        *by_kind.entry(row.kind.as_str()).or_insert(0) += 1;
    }
    line(&format!("{who} pending by kind: {by_kind:?}"));
    if !rows.is_empty() {
        eprintln!("---- TERMINAL ONLY: {who}'s pending paths; do not copy them into files ----");
        for row in &rows {
            eprintln!("  {} {}", row.kind.as_str(), row.path);
        }
        eprintln!("---- end of {who}'s pending paths ----");
    }
    by_kind
}

/// Prints what kinds of file `paths` are and what differs in them, as A's
/// root (`left`) and C's (`right`) hold them: categories and counts only
/// (`categorize`), never a path, a name, a key outside Brain's schemas, or
/// content.
pub fn categories(group: &str, paths: &[String], left: &Path, right: &Path) {
    let mut tally = Tally::default();
    for path in paths {
        let read = |root: &Path| std::fs::read(root.join(path)).ok();
        tally.add(path, read(left).as_deref(), read(right).as_deref());
    }
    for text in tally.lines(group) {
        line(&format!("  {text}"));
    }
}

/// Prints the paths `who`'s join noted as differing (path to the newer
/// side, `local` or `remote`) as categories, as A's root (`left`) and the
/// joined Mac's (`right`) hold them now, with how many were newer on each
/// side (plan unit M6.7d). Counts and fixed labels only.
pub fn join_differing(who: &str, differing: &BTreeMap<String, String>, left: &Path, right: &Path) {
    if differing.is_empty() {
        return;
    }
    let group = format!("{who}'s join, differing");
    let mut newer = Tally::default();
    for side in differing.values() {
        let label = match side.as_str() {
            "local" => "here",
            "remote" => "in the store",
            _ => "unknown",
        };
        newer.count("newer", label);
    }
    for text in newer.lines(&group) {
        line(&format!("  {text}"));
    }
    let paths: Vec<String> = differing.keys().cloned().collect();
    categories(&group, &paths, left, right);
}

/// Prints a genesis report's counts.
pub fn genesis(report: &Report) {
    line(&format!(
        "genesis: {} distinct contents, {} MiB; in the store {}",
        report.files,
        report.bytes / (1024 * 1024),
        count(report.in_store)
    ));
    line(&format!(
        "genesis: copied server-side by hash {}, by time {}, uploaded {}",
        count(report.copied_by_hash),
        count(report.copied_by_time),
        count(report.uploaded)
    ));
    line(&format!(
        "genesis: legacy tree listed {} files; report pending by kind {:?}",
        report.legacy_listed.unwrap_or_default(),
        report.pending
    ));
    if let Some(copies) = &report.legacy_copies {
        line(&format!(
            "genesis: legacy conflict copies {} removed, {} kept",
            copies.removed,
            copies.kept.len()
        ));
    }
    if let (Some(started), Some(finished)) = (report.started_ms, report.finished_ms) {
        line(&format!(
            "genesis: the report's start to finish {}",
            secs(Duration::from_millis(
                u64::try_from(finished - started).unwrap_or(0)
            ))
        ));
    }
}
