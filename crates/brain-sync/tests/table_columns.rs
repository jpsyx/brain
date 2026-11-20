//! An adapter whose rows all carry the same columns (plan unit M3.3 review,
//! contract 5.9): a field `decide` left out that the adapter writes as empty
//! text is no edit, so it never overrides a value the replica has not seen.
//! Replica A has a plain `LineTable` and B one that fills `note`, on the
//! in-memory remote.

mod support;

use brain_sync::testing::{LineTable, MemoryRemote};
use support::replica::{Replica, T0};
use support::tables::{TABLE, base, fields, line, new_revisions, plain, replica, revisions, table};

fn filled(remote: &MemoryRemote, hardware: &str) -> Replica {
    replica(
        remote,
        hardware,
        line(|path| LineTable::new(path).fill("note")),
    )
}

fn note(replica: &Replica, row: &str) -> Option<String> {
    fields(replica)
        .get(&(row.to_owned(), "note".to_owned()))
        .cloned()
}

#[test]
fn an_empty_cell_the_adapter_adds_is_not_published() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    a.write(TABLE, &base(), T0);
    a.sync();
    let before = revisions(&remote);
    let mut b = filled(&remote, "hw-b");
    b.sync();
    assert_eq!(note(&b, "r1").as_deref(), Some(""), "the adapter filled it");
    assert!(new_revisions(&remote, &before).is_empty());
    a.sync();
    assert_eq!(note(&a, "r1"), None, "nothing told a about the column");
}

#[test]
fn an_older_edit_to_a_filled_column_is_not_overridden() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = filled(&remote, "hw-b");
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    // A adds a row without the column and publishes it.
    let mut lines = vec![
        ("r1", "", ""),
        ("r1", "code", "x"),
        ("r1", "name", "alpha"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
        ("r3", "", ""),
        ("r3", "name", "gamma"),
    ];
    a.write(TABLE, &table(&lines), T0 + 1_000);
    a.sync();
    // A then gives it a note, unpublished, while B writes the row with the
    // column filled.
    lines.push(("r3", "note", "from a"));
    a.write(TABLE, &table(&lines), T0 + 2_000);
    b.sync();
    assert_eq!(note(&b, "r3").as_deref(), Some(""));
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
    assert_eq!(note(&a, "r3").as_deref(), Some("from a"));
    assert_eq!(note(&b, "r3").as_deref(), Some("from a"));
}
