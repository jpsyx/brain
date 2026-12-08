//! The pure half of `brain stats`: counts over already-loaded rows, and the
//! snapshot they assemble into.
//!
//! Every task and habit count runs the views' own pieces: the view's
//! selector, `view_filter`, and the default visibility that hides done rows
//! and rows deferred to a later start date. A count therefore equals what
//! `brain tasks <view> --no-tui` lists.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::Serialize;

use super::files::{InboxCounts, NoteCounts};
use crate::project::scan::{ProjectRecord, StatusCounts};
use crate::tasks::selector;
use crate::tasks::task::Task;
use crate::tasks::view::{View, view_filter};

/// Task counts, each what a view lists with no filter flags.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TaskCounts {
    /// What the `all` view shows, minus the backlog.
    pub open: usize,
    /// What the `today` view shows that is due today.
    pub due_today: usize,
    /// What the `past_due` view shows.
    pub overdue: usize,
    /// What the `mit` view shows.
    pub mit: usize,
    /// Open tasks whose status is `waiting`.
    pub waiting: usize,
    /// What the `backlog` view shows.
    pub backlog: usize,
    /// Every category on any row, sorted, without `mit`.
    pub types: Vec<String>,
}

/// Habit counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct HabitCounts {
    /// What the `habits` view shows.
    pub due_today: usize,
    /// Habits completed today.
    pub done_today: usize,
}

/// Whether `view` lists `task` when no filter flag is passed: its selector,
/// its `view_filter`, and the default hide-done, hide-deferred visibility
/// (`src/tasks/view/build.rs`, `keeps_visibility`).
fn shown_in(view: View, task: &Task, today: NaiveDate) -> bool {
    selector::matches(&view.selector(today), task, today)
        && view_filter(view, task, today)
        && !task.is_done()
        && !task.is_deferred(today)
}

fn count(rows: &[Task], keep: impl Fn(&Task) -> bool) -> usize {
    rows.iter().filter(|row| keep(row)).count()
}

#[must_use]
pub fn task_counts(tasks: &[Task], today: NaiveDate) -> TaskCounts {
    let types: BTreeSet<&str> = tasks
        .iter()
        .flat_map(|task| task.types.iter())
        .map(String::as_str)
        .filter(|kind| *kind != "mit")
        .collect();
    TaskCounts {
        open: count(tasks, |task| {
            shown_in(View::All, task, today) && !task.is_backlog()
        }),
        due_today: count(tasks, |task| {
            shown_in(View::Today, task, today) && task.due_date == Some(today)
        }),
        overdue: count(tasks, |task| shown_in(View::PastDue, task, today)),
        mit: count(tasks, |task| shown_in(View::Mit, task, today)),
        waiting: count(tasks, |task| {
            shown_in(View::All, task, today) && task.status.eq_ignore_ascii_case("waiting")
        }),
        backlog: count(tasks, |task| shown_in(View::Backlog, task, today)),
        types: types.into_iter().map(str::to_owned).collect(),
    }
}

#[must_use]
pub fn habit_counts(habits: &[Task], today: NaiveDate) -> HabitCounts {
    HabitCounts {
        due_today: count(habits, |habit| shown_in(View::Habits, habit, today)),
        done_today: count(habits, |habit| habit.is_completed_today(today)),
    }
}

/// The whole `brain stats` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub workspace: String,
    /// Today's local date, `YYYY-MM-DD`.
    pub date: String,
    pub tasks: TaskCounts,
    pub habits: HabitCounts,
    /// Active projects only.
    pub projects: StatusCounts,
    pub notes: NoteCounts,
    pub inbox: InboxCounts,
}

/// Everything the snapshot is assembled from, already loaded.
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    pub workspace: &'a str,
    pub today: NaiveDate,
    pub tasks: &'a [Task],
    pub habits: &'a [Task],
    pub projects: &'a [ProjectRecord],
    pub notes: NoteCounts,
    pub inbox: InboxCounts,
}

#[must_use]
pub fn assemble(sources: &Sources<'_>) -> Snapshot {
    Snapshot {
        workspace: sources.workspace.to_owned(),
        date: sources.today.to_string(),
        tasks: task_counts(sources.tasks, sources.today),
        habits: habit_counts(sources.habits, sources.today),
        projects: StatusCounts::of(sources.projects),
        notes: sources.notes,
        inbox: sources.inbox,
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{HabitCounts, Sources, TaskCounts, assemble, habit_counts, task_counts};
    use crate::project::scan::ProjectRecord;
    use crate::stats::{InboxCounts, NoteCounts};
    use crate::tasks::task::{Task, test_task};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    /// Sunday 2026-12-06.
    fn today() -> NaiveDate {
        d(2026, 12, 6)
    }

    fn task(id: &str, status: &str, types: &[&str], due: Option<NaiveDate>) -> Task {
        let mut task = test_task(id, status);
        task.types = types.iter().map(|kind| (*kind).to_owned()).collect();
        task.due_date = due;
        task
    }

    #[test]
    fn task_counts_follow_the_views() {
        let mut deferred = task("T6", "not_started", &["work"], Some(today()));
        deferred.start_date = Some(d(2026, 12, 10));
        let tasks = [
            task("T1", "not_started", &["finance"], Some(today())),
            task(
                "T2",
                "in_progress",
                &["personal", "mit"],
                Some(d(2026, 12, 5)),
            ),
            task("T3", "waiting", &["work"], None),
            task("T4", "backlog", &["personal"], None),
            task("T5", "done", &["errands"], Some(today())),
            deferred,
        ];

        assert_eq!(
            task_counts(&tasks, today()),
            TaskCounts {
                open: 3,
                due_today: 1,
                overdue: 1,
                mit: 1,
                waiting: 1,
                backlog: 1,
                types: vec![
                    "errands".to_owned(),
                    "finance".to_owned(),
                    "personal".to_owned(),
                    "work".to_owned(),
                ],
            }
        );
    }

    #[test]
    fn habit_counts_follow_the_habits_view_and_todays_completions() {
        let mut due = test_task("H1", "not_started");
        due.due_date = Some(today());
        let mut done = test_task("H2", "done");
        done.due_date = Some(today());
        done.completed_date = Some(today());
        let mut later = test_task("H3", "not_started");
        later.due_date = Some(d(2026, 12, 8));

        assert_eq!(
            habit_counts(&[due, done, later], today()),
            HabitCounts {
                due_today: 1,
                done_today: 1,
            }
        );
    }

    #[test]
    fn an_empty_workspace_counts_zero() {
        assert_eq!(task_counts(&[], today()), TaskCounts::default());
        assert_eq!(habit_counts(&[], today()), HabitCounts::default());
    }

    #[test]
    fn stats_json_has_workspace_tasks_habits_projects_notes_and_inbox_keys() {
        let project = |status: &str| ProjectRecord {
            slug: format!("home__{status}"),
            title: "A project".to_owned(),
            status: status.to_owned(),
            priority: "p2".to_owned(),
            due: "none".to_owned(),
            archived: false,
        };
        let tasks = [task("T1", "not_started", &["finance"], Some(today()))];
        let projects = [
            project("in-progress"),
            project("not-started"),
            project("done"),
        ];

        let snapshot = assemble(&Sources {
            workspace: "scratch",
            today: today(),
            tasks: &tasks,
            habits: &[],
            projects: &projects,
            notes: NoteCounts {
                projects: 3,
                areas: 2,
                resources: 2,
                archive: 0,
                capture: 0,
            },
            inbox: InboxCounts {
                capture_items: 0,
                scratch_lines: 2,
            },
        });

        assert_eq!(
            serde_json::to_string(&snapshot).expect("serialize"),
            concat!(
                r#"{"workspace":"scratch","date":"2026-12-06","#,
                r#""tasks":{"open":1,"due_today":1,"overdue":0,"mit":0,"waiting":0,"backlog":0,"types":["finance"]},"#,
                r#""habits":{"due_today":0,"done_today":0},"#,
                r#""projects":{"open":2,"by_status":{"done":1,"in-progress":1,"not-started":1}},"#,
                r#""notes":{"projects":3,"areas":2,"resources":2,"archive":0,"capture":0},"#,
                r#""inbox":{"capture_items":0,"scratch_lines":2}}"#
            )
        );
    }
}
