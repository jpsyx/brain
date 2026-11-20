//! The adapter of one task-store table (plan unit M3.3, contract 5.9).
//!
//! A row is keyed by its `task_uuid` cell and every other column is a field.
//! An absent table is invalid, never empty (clarification C19), so a missing
//! `tasks.csv` never deletes every task everywhere. A write runs under the
//! task-store lock, keeps the file's column and row order, applies the
//! store's domain rules, and replaces the file atomically.

use std::path::Path;
use std::time::Duration;

use brain_sync::RelPath;
use brain_sync::table::{Cells, TableAdapter, TableError, TableHistory};

use super::layout::{self, Layout};
use super::{atomic, projects, rules};
use crate::sync::counters::COUNTERS;
use crate::tasks::store_lock::{BOUNDED_TIMEOUT, TaskStoreOwner, is_contention};
use crate::workspace::WorkspaceContext;

/// Which task-store table an adapter claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    Tasks,
    Habits,
}

impl TableKind {
    /// The table's workspace-relative path.
    pub(super) const fn file(self) -> &'static str {
        match self {
            Self::Tasks => "tasks/tasks.csv",
            Self::Habits => "tasks/habits.csv",
        }
    }

    /// The table's ID counter file, never synced (clarification C4).
    pub(super) const fn counter(self) -> &'static str {
        match self {
            Self::Tasks => COUNTERS[0],
            Self::Habits => COUNTERS[1],
        }
    }

    /// True when the display ID `id` is in this table's namespace (`T…` for
    /// tasks, `H…` for habits).
    pub(super) fn owns(self, id: &str) -> bool {
        let prefix = match self {
            Self::Tasks => 'T',
            Self::Habits => 'H',
        };
        id.chars()
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case(&prefix))
    }

    /// The store's other table.
    pub(super) const fn sibling(self) -> Self {
        match self {
            Self::Tasks => Self::Habits,
            Self::Habits => Self::Tasks,
        }
    }
}

/// The adapter of one task-store table.
#[derive(Debug)]
pub struct CsvTable {
    kind: TableKind,
    path: RelPath,
    workspace: WorkspaceContext,
    lock_timeout: Duration,
}

impl CsvTable {
    /// Claims `tasks/tasks.csv`.
    #[must_use]
    pub fn tasks(workspace: &WorkspaceContext) -> Self {
        Self::new(TableKind::Tasks, workspace)
    }

    /// Claims `tasks/habits.csv`.
    #[must_use]
    pub fn habits(workspace: &WorkspaceContext) -> Self {
        Self::new(TableKind::Habits, workspace)
    }

    fn new(kind: TableKind, workspace: &WorkspaceContext) -> Self {
        Self {
            kind,
            path: RelPath::new(kind.file()).expect("a valid table path"),
            workspace: workspace.clone(),
            lock_timeout: BOUNDED_TIMEOUT,
        }
    }

    /// Waits at most `timeout` for the task-store lock.
    #[cfg(test)]
    pub(super) const fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// Owns the task store. Another owner past the timeout is `Busy`.
    fn own(&self) -> Result<TaskStoreOwner, TableError> {
        TaskStoreOwner::acquire_within(&self.workspace, self.lock_timeout).map_err(|error| {
            if is_contention(&error) {
                TableError::Busy
            } else {
                TableError::Io(std::io::Error::other(format!("{error:#}")))
            }
        })
    }
}

impl TableAdapter for CsvTable {
    fn claims(&self, path: &RelPath) -> bool {
        *path == self.path
    }

    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError> {
        debug_assert!(self.claims(path));
        match layout::load(root, self.kind)? {
            Some(file) => Ok(Some(layout::cells(&self.path, &file.table))),
            None => Err(TableError::Invalid(format!(
                "{} is missing",
                self.kind.file()
            ))),
        }
    }

    /// Steps 1 to 9 of plan unit M3.3. An absent file is passed to `decide`
    /// as an empty table; the engine refuses it when the ledger knows rows of
    /// the table, and creates it otherwise (contract 5.9), with the columns
    /// its cells have. Writing no rows
    /// keeps the header, since an absent table is invalid.
    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError> {
        debug_assert!(self.claims(path));
        let _owner = self.own()?;
        let manifest = layout::schema(root)?;
        let base = layout::load_with(root, self.kind, &manifest)?.unwrap_or_else(Layout::empty);
        let current = layout::cells(&self.path, &base.table);
        let wanted = decide(&current)?;
        if wanted == current {
            return Ok(current);
        }
        let (mut table, order) = layout::render(&base, &wanted);
        let top = rules::apply(
            self.kind,
            &mut table,
            &base.table,
            &history.texts("task_id"),
        );
        let order: Vec<String> = order
            .into_iter()
            .filter(|row| table.rows.contains_key(row))
            .collect();
        // Cells from another Mac can lay out a file `read` would refuse.
        layout::check(&table, &manifest)?;
        let bytes = layout::serialize(&table, &order)?;
        if base.bytes.as_deref() != Some(bytes.as_slice()) {
            atomic::replace(&self.path.under(root), &bytes).map_err(TableError::Io)?;
        }
        // Derived local state. The table is written, so a failure here is
        // logged, never reported as a failed write; the next write retries.
        rules::raise_counter(root, self.kind, top);
        projects::regenerate(root, self.kind, &table);
        Ok(layout::cells(&self.path, &table))
    }
}
