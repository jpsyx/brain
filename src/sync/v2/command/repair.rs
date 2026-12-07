//! `brain sync repair` under protocol 2 (plan unit M5.2, design 4.10): a
//! full reconcile, then the runner's remote consistency check. The report
//! says what was put back and what no Mac here can put back.

use anyhow::Result;
use brain_sync::RepairReport;
use brain_sync::client::{RequestArgs, RequestKind};

use super::narrate::Narrator;
use super::sync::finish;
use crate::cli::SyncArgs;
use crate::sync::v2::client;
use crate::theme::Theme;
use crate::workspace::WorkspaceContext;

/// Submits a `Repair` and follows it.
///
/// # Errors
///
/// When the request cannot be recorded or fails.
pub fn run(workspace: &WorkspaceContext, args: &SyncArgs) -> Result<()> {
    let theme = Theme::active();
    let name = workspace.name().as_str();
    crate::logging::log("sync v2 repair");
    let request = RequestArgs {
        confirm_deletes: args.confirm_deletes,
        ..RequestArgs::default()
    };
    let mut narrator = Narrator::new(RequestKind::Repair);
    eprintln!("{}", theme.info(&narrator.start(name)));
    let id = client::submit(workspace, RequestKind::Repair, &request)?;
    finish(workspace, id, RequestKind::Repair, &mut narrator)?;
    let report = client::status(workspace)?.last_repair.unwrap_or_default();
    crate::logging::log(format!(
        "sync v2 repair of {name}: streams={} objects={} head_rewritten={} reuploaded={} gaps={} missing={}",
        report.streams,
        report.objects,
        report.head_rewritten,
        report.reuploaded.len(),
        report.gaps.len(),
        report.missing.len()
    ));
    for (warning, line) in lines(&report, name) {
        let line = if warning {
            theme.warning(&line)
        } else {
            theme.success(&line)
        };
        eprintln!("{line}");
    }
    crate::command::sync::reconcile_after_successful_repair(workspace, true)
}

/// The report as lines, each marked as a warning or not.
#[must_use]
pub fn lines(report: &RepairReport, workspace: &str) -> Vec<(bool, String)> {
    let mut out = vec![(
        false,
        format!(
            "Repair complete: checked {} and {}.",
            plural(report.streams, "stream"),
            plural(report.objects, "file object")
        ),
    )];
    if report.head_rewritten {
        out.push((false, "Wrote this Mac's head again.".to_owned()));
    }
    out.extend(
        report
            .reuploaded
            .iter()
            .map(|path| (false, format!("Uploaded again: {path}"))),
    );
    out.extend(
        report
            .gaps
            .iter()
            .map(|gap| (true, format!("Missing from the remote: {gap}"))),
    );
    out.extend(report.missing.iter().map(|path| {
        (
            true,
            format!("Missing from the remote and not on this Mac: {path}"),
        )
    }));
    if !report.missing.is_empty() {
        out.push((
            true,
            format!(
                "A Mac that still has these files puts them back with `brain sync repair -w {workspace}`."
            ),
        ));
    }
    out
}

fn plural(n: usize, noun: &str) -> String {
    crate::sync::v2::status::count(n as u64, noun)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_what_was_put_back_and_what_was_not() {
        let report = RepairReport {
            streams: 2,
            gaps: vec!["stream s: sequences 3 to 4".to_owned()],
            head_rewritten: true,
            objects: 3,
            reuploaded: vec!["notes/a.md".to_owned()],
            missing: vec!["notes/b.md".to_owned()],
        };
        let lines = lines(&report, "family");
        let text: Vec<&str> = lines.iter().map(|(_, line)| line.as_str()).collect();
        assert_eq!(
            text,
            [
                "Repair complete: checked 2 streams and 3 file objects.",
                "Wrote this Mac's head again.",
                "Uploaded again: notes/a.md",
                "Missing from the remote: stream s: sequences 3 to 4",
                "Missing from the remote and not on this Mac: notes/b.md",
                "A Mac that still has these files puts them back with `brain sync repair -w family`.",
            ]
        );
        assert_eq!(
            lines.iter().filter(|(warning, _)| *warning).count(),
            3,
            "gaps and missing objects are warnings"
        );
    }
}
