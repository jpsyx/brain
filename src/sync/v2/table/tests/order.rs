//! Row and column order (design Appendix C): a write keeps the file's order
//! and appends what is new.

use brain_sync::Value;
use brain_sync::table::Cells;

use super::{Ids, TASKS, TASKS_PLAIN, Workspace, field, read, row, text, uuid, with, write};

/// The row keys of a task CSV in file order.
fn uuids(content: &str) -> Vec<String> {
    let mut reader = csv::Reader::from_reader(content.as_bytes());
    let key = reader
        .headers()
        .expect("a header")
        .iter()
        .position(|column| column == "task_uuid")
        .expect("a task_uuid column");
    reader
        .records()
        .map(|record| record.expect("a record")[key].to_owned())
        .collect()
}

fn header(content: &str) -> String {
    content.lines().next().expect("a header").to_owned()
}

/// The cells of a new task row `n` with display ID `id`, from row 1's.
fn new_row(current: &Cells, n: u32, id: &str) -> Vec<(brain_sync::Target, Value)> {
    let mut out = vec![(row(TASKS, n), Value::Present)];
    for (target, value) in current {
        if let brain_sync::Target::Field {
            row, field: name, ..
        } = target
            && *row == uuid(1)
        {
            let value = if name == "task_id" {
                text(id)
            } else {
                value.clone()
            };
            out.push((field(TASKS, n, name), value));
        }
    }
    out
}

#[test]
fn columns_and_rows_keep_their_order() {
    // A header out of the canonical order and rows out of UUID order.
    let reordered = "notes,task_id,task_uuid,status,assigned_to,system_key,task_name\n\
        ,T3,0b8c3f1e-5d2a-4c6e-9a41-000000000003,not_started,member,,Repot the basil\n\
        ,T1,0b8c3f1e-5d2a-4c6e-9a41-000000000001,done,member,,Order seed catalogue\n\
        ,T2,0b8c3f1e-5d2a-4c6e-9a41-000000000002,in_progress,member,,Sketch the trellis\n";
    let workspace = Workspace::new();
    workspace.write(TASKS, reordered);
    let adapter = workspace.tasks();
    write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| with(current, &[(field(TASKS, 1, "notes"), text("reordered"))]),
    )
    .expect("the write succeeds");
    let after = workspace.read(TASKS).expect("the table");
    assert_eq!(header(&after), header(reordered));
    assert_eq!(uuids(&after), uuids(reordered));
    assert_eq!(
        after,
        reordered.replacen(",T1,", "reordered,T1,", 1),
        "only the edited cell changed"
    );
}

#[test]
fn a_new_row_is_appended_and_a_removed_row_disappears() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let adapter = workspace.tasks();
    write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            let mut wanted: Cells = current
                .iter()
                .filter(|(target, _)| match target {
                    brain_sync::Target::Row { row, .. } | brain_sync::Target::Field { row, .. } => {
                        *row != uuid(1)
                    }
                    _ => true,
                })
                .map(|(target, value)| (target.clone(), value.clone()))
                .collect();
            // Two new rows, added out of UUID order.
            wanted.extend(new_row(current, 9, "T9"));
            wanted.extend(new_row(current, 0, "T8"));
            wanted
        },
    )
    .expect("the write succeeds");
    let after = workspace.read(TASKS).expect("the table");
    assert_eq!(header(&after), header(TASKS_PLAIN));
    assert_eq!(uuids(&after), [uuid(3), uuid(2), uuid(0), uuid(9)]);
    let kept: Vec<&str> = TASKS_PLAIN
        .lines()
        .filter(|line| !line.starts_with(&uuid(1)))
        .collect();
    assert!(after.starts_with(&(kept.join("\n") + "\n")));
}

#[test]
fn a_new_column_is_appended() {
    let workspace = Workspace::new();
    workspace.write(TASKS, TASKS_PLAIN);
    let adapter = workspace.tasks();
    let written = write(
        &adapter,
        &workspace.root(),
        TASKS,
        &Ids(vec![]),
        |current| {
            with(
                current,
                &[
                    (field(TASKS, 2, "mood"), text("sunny")),
                    (field(TASKS, 2, "aardvark"), text("a")),
                ],
            )
        },
    )
    .expect("the write succeeds");
    let after = workspace.read(TASKS).expect("the table");
    assert_eq!(header(&after), header(TASKS_PLAIN) + ",aardvark,mood");
    let expected: Vec<String> = TASKS_PLAIN
        .lines()
        .skip(1)
        .map(|line| {
            if line.starts_with(&uuid(2)) {
                format!("{line},a,sunny")
            } else {
                format!("{line},,")
            }
        })
        .collect();
    assert_eq!(after.lines().skip(1).collect::<Vec<_>>(), expected);
    // A row the new column is missing from holds an empty cell.
    assert_eq!(written.get(&field(TASKS, 1, "mood")), Some(&text("")));
    assert_eq!(read(&adapter, &workspace.root(), TASKS), written);
}
