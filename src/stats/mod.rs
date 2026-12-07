//! `brain stats`: one cheap, read-only snapshot of a workspace.
//!
//! `snapshot` counts already-loaded rows the way the views do and `files`
//! holds the bounded walks. Nothing here takes a lock or contacts a remote.

mod files;
mod snapshot;

pub use files::{
    InboxCounts, NoteCounts, WALK_LIMIT, inbox_counts, is_note_file, note_counts, scratch_lines,
};
pub use snapshot::{HabitCounts, TaskCounts, habit_counts, task_counts};
