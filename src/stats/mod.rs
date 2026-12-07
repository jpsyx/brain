//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do. Nothing here
//! takes a lock or contacts a remote.

mod snapshot;

pub use snapshot::{HabitCounts, TaskCounts, habit_counts, task_counts};
