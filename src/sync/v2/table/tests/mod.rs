//! Tests of the task and habit table adapter (plan unit M3.3). The fixtures
//! under `tests/fixtures/sync_engine/` hold invented content.

mod brought_together;
mod engine;
mod golden;
mod mac;
mod metadata;
mod metadata_engine;
mod metadata_numbers;
mod metadata_write;
mod order;
mod projects;
mod projects_edit_time;
mod projects_start;
mod read;
mod rules;
mod write;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use brain_sync::table::{Cells, TableAdapter, TableError, TableHistory};
use brain_sync::{RelPath, Target, Value};

use super::CsvTable;
use crate::workspace::{WorkspaceContext, WorkspaceId, WorkspaceName};

pub(super) const TASKS_PLAIN: &str =
    include_str!("../../../../../tests/fixtures/sync_engine/tasks_plain.csv");
pub(super) const TASKS_QUOTED: &str =
    include_str!("../../../../../tests/fixtures/sync_engine/tasks_quoted.csv");
pub(super) const HABITS: &str =
    include_str!("../../../../../tests/fixtures/sync_engine/habits.csv");

pub(super) const TASKS: &str = "tasks/tasks.csv";
pub(super) const HABITS_CSV: &str = "tasks/habits.csv";

/// The UUID the fixtures give row `n`.
pub(super) fn uuid(n: u32) -> String {
    format!("0b8c3f1e-5d2a-4c6e-9a41-{n:012}")
}

pub(super) fn rel(path: &str) -> RelPath {
    RelPath::new(path).expect("a valid test path")
}

pub(super) fn row(table: &str, n: u32) -> Target {
    Target::Row {
        table: rel(table),
        row: uuid(n),
    }
}

pub(super) fn field(table: &str, n: u32, name: &str) -> Target {
    Target::Field {
        table: rel(table),
        row: uuid(n),
        field: name.to_owned(),
    }
}

pub(super) fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

/// The cell value of `target`, as text.
pub(super) fn cell(cells: &Cells, target: &Target) -> String {
    match cells.get(target) {
        Some(Value::Text(value)) => value.clone(),
        other => panic!("{target:?} holds {other:?}"),
    }
}

/// One workspace on one machine: a home directory for the task-store lock and
/// a root with the canonical task schema.
pub(super) struct Workspace {
    dir: tempfile::TempDir,
    pub(super) context: WorkspaceContext,
}

impl Workspace {
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("tasks")).expect("create the task directory");
        let context = WorkspaceContext::new(
            &dir.path().join("home"),
            WorkspaceId::parse("5a0f3c2e-7b1d-4e8a-9c6f-2d4b8e1a7c30").expect("a workspace id"),
            WorkspaceName::parse("garden").expect("a workspace name"),
            &root,
            "member",
            &root,
        )
        .expect("a workspace context");
        let workspace = Self { dir, context };
        workspace.write(
            "tasks/SCHEMA.json",
            crate::tasks::schema::CANONICAL_DOCUMENT,
        );
        workspace
    }

    pub(super) fn root(&self) -> PathBuf {
        self.context.root().to_path_buf()
    }

    pub(super) fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub(super) fn write(&self, path: &str, content: &str) {
        let full = self.root().join(path);
        fs::create_dir_all(full.parent().expect("a parent")).expect("create parents");
        fs::write(full, content).expect("write a workspace file");
    }

    pub(super) fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root().join(path)).ok()
    }

    pub(super) fn inode(&self, path: &str) -> u64 {
        fs::metadata(self.root().join(path)).expect("stat").ino()
    }

    pub(super) fn modified(&self, path: &str) -> SystemTime {
        fs::metadata(self.root().join(path))
            .and_then(|metadata| metadata.modified())
            .expect("a modification time")
    }

    pub(super) fn set_modified(&self, path: &str, at: SystemTime) {
        fs::File::options()
            .write(true)
            .open(self.root().join(path))
            .and_then(|file| file.set_modified(at))
            .expect("set the modification time");
    }

    pub(super) fn tasks(&self) -> CsvTable {
        CsvTable::tasks(&self.context)
    }

    pub(super) fn habits(&self) -> CsvTable {
        CsvTable::habits(&self.context)
    }
}

/// A history that knows the given task IDs.
pub(super) struct Ids(pub(super) Vec<&'static str>);

impl TableHistory for Ids {
    fn texts(&self, field: &str) -> Vec<String> {
        if field == "task_id" {
            self.0.iter().map(|id| (*id).to_owned()).collect()
        } else {
            Vec::new()
        }
    }
}

/// Reads the table's cells. Panics when it is absent or invalid.
pub(super) fn read(adapter: &CsvTable, root: &Path, path: &str) -> Cells {
    adapter
        .read(root, &rel(path))
        .expect("a valid table")
        .expect("a table file")
}

/// Writes through `adapter`, with `decide` given the current cells and
/// returning the desired ones.
pub(super) fn write(
    adapter: &CsvTable,
    root: &Path,
    path: &str,
    history: &dyn TableHistory,
    mut decide: impl FnMut(&Cells) -> Cells,
) -> Result<Cells, TableError> {
    adapter.write(root, &rel(path), history, &mut |current| {
        Ok(decide(current))
    })
}

/// The current cells with `target` set to `value`.
pub(super) fn with(current: &Cells, edits: &[(Target, Value)]) -> Cells {
    let mut out = current.clone();
    for (target, value) in edits {
        out.insert(target.clone(), value.clone());
    }
    out
}
