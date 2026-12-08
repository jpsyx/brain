//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do and assembles
//! the answer, `files` holds the bounded walks, and [`collect`] is the thin
//! loader between them. Nothing here takes a lock or contacts a remote.

mod files;
mod snapshot;

pub use files::{
    InboxCounts, NoteCounts, WALK_LIMIT, inbox_counts, is_note_file, note_counts, scratch_lines,
};
pub use snapshot::{
    HabitCounts, Snapshot, Sources, TaskCounts, assemble, habit_counts, task_counts,
};

use std::path::Path;

use anyhow::Result;
use chrono::NaiveDate;

/// Load what the snapshot needs from `root` and assemble it. Reads only.
pub fn collect(root: &Path, workspace: &str, today: NaiveDate) -> Result<Snapshot> {
    let tasks_path = root.join("tasks/tasks.csv");
    let tasks = if tasks_path.exists() {
        crate::tasks::task::load_tasks(&tasks_path)?
    } else {
        Vec::new()
    };
    let habits = crate::tasks::task::load_habits(&root.join("tasks/habits.csv"))?;
    let projects = crate::project::scan::scan(root, false)?;
    Ok(assemble(&Sources {
        workspace,
        today,
        tasks: &tasks,
        habits: &habits,
        projects: &projects.records,
        notes: note_counts(root),
        inbox: inbox_counts(root),
    }))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{TaskCounts, collect};

    const TASKS: &str = "task_id,task_name,task_type,status,priority,due_date,hard_deadline,\
                         start_date,assigned_to,see_also,notes,project,energy_level,context,\
                         estimated_duration,blocked_by,defer_count,created_date,completed_date,\
                         last_touched,linear_issue\n\
                         T1,Renew the car insurance,finance,not_started,p1,2026-12-06,false,,\
                         test-user,,,,,,,,0,2026-12-01,,2026-12-01,\n";

    fn sunday() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 6).expect("valid date")
    }

    #[test]
    fn collect_reads_a_workspace_and_writes_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        std::fs::create_dir_all(root.join("tasks")).expect("tasks directory");
        std::fs::write(root.join("tasks/tasks.csv"), TASKS).expect("tasks.csv");
        std::fs::create_dir_all(root.join("projects/home__fix-the-gate")).expect("project");
        std::fs::write(
            root.join("projects/home__fix-the-gate/.METADATA.json"),
            r#"{"title":"Fix the garden gate","status":"not-started","priority":"p3","due":"none"}"#,
        )
        .expect("metadata");
        std::fs::write(
            root.join("projects/home__fix-the-gate/README.md"),
            "# Fix the garden gate\n",
        )
        .expect("readme");
        std::fs::write(root.join("scratch.md"), "Call the garage\n").expect("scratch");

        let snapshot = collect(root, "scratch", sunday()).expect("collect");

        assert_eq!((snapshot.tasks.open, snapshot.tasks.due_today), (1, 1));
        assert_eq!(snapshot.tasks.types, ["finance"]);
        assert_eq!(snapshot.projects.open, 1);
        assert_eq!(snapshot.notes.projects, 1);
        assert_eq!(snapshot.inbox.scratch_lines, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("tasks/tasks.csv")).expect("tasks.csv"),
            TASKS
        );
        assert!(
            !root.join("tasks/habits.csv").exists() && !root.join("capture").exists(),
            "stats writes nothing"
        );
    }

    #[test]
    fn an_empty_root_is_all_zeros() {
        let temp = tempfile::tempdir().expect("tempdir");
        let snapshot = collect(temp.path(), "scratch", sunday()).expect("collect");
        assert_eq!(snapshot.tasks, TaskCounts::default());
        assert_eq!(snapshot.projects.open, 0);
        assert_eq!(snapshot.date, "2026-12-06");
    }
}
