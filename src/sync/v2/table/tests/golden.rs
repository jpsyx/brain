//! Golden-file tests (design Appendix C): a write keeps the file's bytes
//! except where a cell changed.

use super::{
    HABITS, HABITS_CSV, Ids, TASKS, TASKS_PLAIN, TASKS_QUOTED, Workspace, field, read, text, with,
    write,
};
use crate::sync::v2::table::CsvTable;

/// Each fixture, the table it is, and its adapter.
fn fixtures(workspace: &Workspace) -> [(&'static str, &'static str, CsvTable); 3] {
    [
        (TASKS_PLAIN, TASKS, workspace.tasks()),
        (TASKS_QUOTED, TASKS, workspace.tasks()),
        (HABITS, HABITS_CSV, workspace.habits()),
    ]
}

#[test]
fn an_identity_write_never_touches_the_file() {
    let probe = Workspace::new();
    for (index, (content, path, _)) in fixtures(&probe).into_iter().enumerate() {
        let workspace = Workspace::new();
        let adapter = &fixtures(&workspace)[index].2;
        workspace.write(path, content);
        let inode = workspace.inode(path);
        let current = read(adapter, &workspace.root(), path);
        let written = write(adapter, &workspace.root(), path, &Ids(vec![]), Clone::clone)
            .expect("the write succeeds");
        assert_eq!(written, current, "{path}");
        assert_eq!(workspace.read(path).as_deref(), Some(content), "{path}");
        assert_eq!(workspace.inode(path), inode, "{path}");
    }
}

#[test]
fn a_one_cell_change_rewrites_only_that_cell() {
    let cases = [
        // A plain cell.
        (
            TASKS_PLAIN,
            TASKS,
            2,
            "status",
            "done",
            ",in_progress,",
            ",done,",
        ),
        // A quoted cell with commas and embedded newlines, and a value that
        // now needs no quotes.
        (
            TASKS_QUOTED,
            TASKS,
            12,
            "notes",
            "Line one only",
            "\"Line one\nLine two, with a comma\nLine three\"",
            "Line one only",
        ),
        // A plain cell that now needs quotes, beside non-ASCII text.
        (
            TASKS_QUOTED,
            TASKS,
            13,
            "context",
            "café, terrasse",
            "fraîche,,,,,T11|T12",
            "fraîche,,,\"café, terrasse\",,T11|T12",
        ),
        // A habit's quoted note.
        (
            HABITS,
            HABITS_CSV,
            22,
            "notes",
            "Wear the \"new\" gloves",
            "\"Wear gloves, the old pair\"",
            "\"Wear the \"\"new\"\" gloves\"",
        ),
    ];
    for (content, path, n, name, value, before, after) in cases {
        let workspace = Workspace::new();
        workspace.write(path, content);
        let adapter = if path == TASKS {
            workspace.tasks()
        } else {
            workspace.habits()
        };
        let written = write(&adapter, &workspace.root(), path, &Ids(vec![]), |current| {
            with(current, &[(field(path, n, name), text(value))])
        })
        .expect("the write succeeds");
        assert_eq!(written.get(&field(path, n, name)), Some(&text(value)));
        assert_eq!(content.matches(before).count(), 1, "{before:?}");
        let expected = content.replacen(before, after, 1);
        assert_eq!(workspace.read(path), Some(expected), "{path} {name}");
        assert_eq!(read(&adapter, &workspace.root(), path), written);
    }
}
