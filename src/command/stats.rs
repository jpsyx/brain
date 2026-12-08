//! `brain stats`: one read-only snapshot of the selected workspace.
//!
//! It reads the task and habit CSVs, the project records, and bounded file
//! counts through `crate::stats`. It takes no lock (neither the sync lock nor
//! the task-store lock) and contacts no remote, so it is cheap enough to run
//! before every agent turn.

use anyhow::Result;
use chrono::Local;

use crate::cli::StatsArgs;
use crate::stats::Snapshot;
use crate::theme::Theme;
use crate::workspace::CommandContext;

pub fn run(args: &StatsArgs, context: &CommandContext) -> Result<()> {
    let snapshot = crate::stats::collect(
        context.workspace.root(),
        context.workspace.name().as_str(),
        Local::now().date_naive(),
    )?;
    if args.json {
        println!("{}", serde_json::to_string(&snapshot)?);
    } else {
        eprint!("{}", render(&snapshot, Theme::active()));
    }
    Ok(())
}

fn render(snapshot: &Snapshot, theme: Theme) -> String {
    use std::fmt::Write as _;

    let mut out = format!(
        "{}\n",
        theme.heading(&format!("{} on {}", snapshot.workspace, snapshot.date))
    );
    for (label, body) in summary_rows(snapshot) {
        let _ = writeln!(
            out,
            "  {}  {}",
            theme.muted(&format!("{label:<8}")),
            theme.value(&body)
        );
    }
    out
}

fn summary_rows(snapshot: &Snapshot) -> [(&'static str, String); 6] {
    let tasks = &snapshot.tasks;
    let notes = &snapshot.notes;
    let types = if tasks.types.is_empty() {
        "(none yet)".to_owned()
    } else {
        tasks.types.join(", ")
    };
    [
        (
            "tasks",
            format!(
                "{} open, {} due today, {} overdue, {} mit, {} waiting, {} backlog",
                tasks.open, tasks.due_today, tasks.overdue, tasks.mit, tasks.waiting, tasks.backlog
            ),
        ),
        ("types", types),
        (
            "habits",
            format!(
                "{} due today, {} done today",
                snapshot.habits.due_today, snapshot.habits.done_today
            ),
        ),
        ("projects", projects_line(snapshot)),
        (
            "notes",
            format!(
                "projects {}, areas {}, resources {}, archive {}, capture {}",
                notes.projects, notes.areas, notes.resources, notes.archive, notes.capture
            ),
        ),
        (
            "inbox",
            format!(
                "{} capture item(s), {} scratch line(s)",
                snapshot.inbox.capture_items, snapshot.inbox.scratch_lines
            ),
        ),
    ]
}

fn projects_line(snapshot: &Snapshot) -> String {
    let tally = snapshot
        .projects
        .by_status
        .iter()
        .map(|(status, count)| format!("{status} {count}"))
        .collect::<Vec<_>>();
    if tally.is_empty() {
        format!("{} open", snapshot.projects.open)
    } else {
        format!("{} open ({})", snapshot.projects.open, tally.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::render;
    use crate::project::scan::StatusCounts;
    use crate::stats::{HabitCounts, InboxCounts, NoteCounts, Snapshot, TaskCounts};
    use crate::theme::Theme;
    use crate::workspace::{BootstrapPolicy, Invocation, bootstrap_policy, invocation_for};

    fn snapshot() -> Snapshot {
        Snapshot {
            workspace: "scratch".to_owned(),
            date: "2026-12-06".to_owned(),
            tasks: TaskCounts {
                open: 3,
                due_today: 1,
                overdue: 1,
                mit: 1,
                waiting: 0,
                backlog: 0,
                types: vec![
                    "chores".to_owned(),
                    "finance".to_owned(),
                    "personal".to_owned(),
                ],
            },
            habits: HabitCounts {
                due_today: 1,
                done_today: 0,
            },
            projects: StatusCounts {
                open: 2,
                by_status: [("in-progress".to_owned(), 1), ("not-started".to_owned(), 1)]
                    .into_iter()
                    .collect(),
            },
            notes: NoteCounts {
                projects: 2,
                areas: 0,
                resources: 0,
                archive: 0,
                capture: 1,
            },
            inbox: InboxCounts {
                capture_items: 1,
                scratch_lines: 2,
            },
        }
    }

    #[test]
    fn the_summary_is_one_heading_and_six_rows() {
        assert_eq!(
            render(&snapshot(), Theme::dark(false)),
            concat!(
                "scratch on 2026-12-06\n",
                "  tasks     3 open, 1 due today, 1 overdue, 1 mit, 0 waiting, 0 backlog\n",
                "  types     chores, finance, personal\n",
                "  habits    1 due today, 0 done today\n",
                "  projects  2 open (in-progress 1, not-started 1)\n",
                "  notes     projects 2, areas 0, resources 0, archive 0, capture 1\n",
                "  inbox     1 capture item(s), 2 scratch line(s)\n",
            )
        );
    }

    #[test]
    fn an_empty_workspace_reads_none_yet_and_zero_open() {
        let mut empty = snapshot();
        empty.tasks = TaskCounts::default();
        empty.projects = StatusCounts::default();
        let out = render(&empty, Theme::dark(false));
        assert!(out.contains("  types     (none yet)\n"), "{out}");
        assert!(out.contains("  projects  0 open\n"), "{out}");
    }

    #[test]
    fn stats_is_a_top_level_command_on_a_ready_workspace() {
        let cli = crate::cli::try_parse_from(["brain", "stats", "--json"]).expect("parse");
        let Some(crate::cli::Cmd::Stats(args)) = &cli.command else {
            panic!("expected brain stats");
        };
        assert!(args.json);
        assert_eq!(invocation_for(&cli), Invocation::Stats);
        assert_eq!(
            bootstrap_policy(Invocation::Stats),
            BootstrapPolicy::ReadyWorkspace
        );
    }
}
