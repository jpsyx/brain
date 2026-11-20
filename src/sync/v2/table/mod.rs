//! The table adapters Brain gives the sync engine.
//!
//! Design 4.6, plan units M3.3 and M3.4: the task store's `tasks/tasks.csv`
//! and `tasks/habits.csv`, read as cells and written back under the
//! task-store lock with the store's domain rules, and every `.METADATA.json`,
//! read as one cell per top-level key.

mod atomic;
mod csv;
mod layout;
mod metadata;
mod ordered_json;
mod owner;
mod projects;
mod rules;

use brain_sync::table::TableAdapter;

pub use csv::{CsvTable, TableKind};
pub use metadata::MetadataTable;

use crate::workspace::WorkspaceContext;

/// Every adapter of `workspace`: its task table, its habit table and its
/// metadata documents.
#[must_use]
pub fn adapters(workspace: &WorkspaceContext) -> Vec<Box<dyn TableAdapter>> {
    vec![
        Box::new(CsvTable::tasks(workspace)),
        Box::new(CsvTable::habits(workspace)),
        Box::new(MetadataTable::new(workspace)),
    ]
}

#[cfg(test)]
mod tests;
