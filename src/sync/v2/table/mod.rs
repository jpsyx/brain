//! The table adapters Brain gives the sync engine.
//!
//! Design 4.6, plan unit M3.3: the task store's `tasks/tasks.csv` and
//! `tasks/habits.csv`, read as cells and written back under the task-store
//! lock with the store's domain rules.

mod atomic;
mod csv;
mod layout;
mod ordered_json;
mod projects;
mod rules;

pub use csv::{CsvTable, TableKind};

#[cfg(test)]
mod tests;
