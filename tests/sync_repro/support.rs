use std::collections::BTreeMap;
use std::path::Path;

use brain::sync::args::Direction;
use brain::sync::csv_merge::{SchemaStatus, parse};
use brain::sync::csv_sync::{CsvSyncResult, sync_csvs_with_transport};
use brain::workspace::{WorkspaceContext, WorkspaceId, WorkspaceName};

pub const TASK: &str = "10000000-0000-4000-8000-000000000001";
pub const HABIT: &str = "20000000-0000-4000-8000-000000000002";
pub const SCHEMA: &str = r#"{"task_schema_version":2,"merge_key":"task_uuid","display_identity":{"field":"task_id","mutable":true}}"#;
pub const HEADER: &str =
    "task_uuid,task_id,task_name,status,assigned_to,notes,last_touched,system_key\n";
pub type Remote = BTreeMap<String, String>;

pub fn row(uuid: &str, id: &str, name: &str, notes: &str) -> String {
    format!("{HEADER}{uuid},{id},{name},not_started,member,{notes},2026-11-04,\n")
}

pub fn remote() -> Remote {
    BTreeMap::from([
        ("tasks/SCHEMA.json".into(), SCHEMA.into()),
        (
            "tasks/tasks.csv".into(),
            row(TASK, "T1", "Initial", "initial"),
        ),
        (
            "tasks/habits.csv".into(),
            row(HABIT, "H1", "Habit", "initial"),
        ),
    ])
}

pub fn workspace(base: &Path, machine: &str, contents: &Remote) -> WorkspaceContext {
    let home = base.join(machine);
    let root = home.join("workspace");
    std::fs::create_dir_all(root.join("tasks")).unwrap();
    for (relative, text) in contents {
        std::fs::write(root.join(relative), text).unwrap();
    }
    WorkspaceContext::new(
        &home,
        WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap(),
        WorkspaceName::parse("sample").unwrap(),
        &root,
        "member",
        &home,
    )
    .unwrap()
}

pub fn sync(
    workspace: &WorkspaceContext,
    direction: Direction,
    downloaded: &Remote,
    remote: &mut Remote,
) -> CsvSyncResult {
    sync_csvs_with_transport(
        workspace,
        direction,
        |relative| downloaded.get(relative).cloned(),
        |relative, text| {
            remote.insert(relative.into(), text.into());
            true
        },
    )
    .expect("the real CSV reconciliation must succeed before checking for lost edits")
}

pub fn field(text: &str, uuid: &str, column: &str) -> String {
    let table = parse(text, SchemaStatus::Current).unwrap();
    let index = table.header.iter().position(|name| name == column).unwrap();
    table.rows[uuid][index].clone()
}

pub fn local_field(workspace: &WorkspaceContext, file: &str, uuid: &str, column: &str) -> String {
    field(
        &std::fs::read_to_string(workspace.root().join(file)).unwrap(),
        uuid,
        column,
    )
}
