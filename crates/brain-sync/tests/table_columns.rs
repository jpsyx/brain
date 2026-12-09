//! An adapter whose rows all carry the same columns (plan unit M3.3 review,
//! contract 5.9): a field `decide` left out that the adapter writes as empty
//! text is no edit, so it never overrides a value the replica has not seen.
//! Replica A has a plain `LineTable` and B one that fills `note`, on the
//! in-memory remote.

mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use brain_sync::testing::{LineTable, MemoryRemote};
use brain_sync::{Target, Value};
use support::replica::{Replica, T0};
use support::tables::{TABLE, base, fields, line, new_revisions, plain, replica, revisions, table};
use support::wrapped::{Switches, wrapped_tables};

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
    assert_eq!(new_revisions(&remote, &before).len(), 0);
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

/// True when some revision in the remote gives a `note` the empty text.
fn an_empty_note_was_published(remote: &MemoryRemote) -> bool {
    revisions(remote)
        .values()
        .flat_map(|revision| &revision.mutations)
        .any(|mutation| {
            matches!(&mutation.target, Target::Field { field, .. } if field == "note")
                && mutation.value == Value::Text(String::new())
        })
}

/// B dies right after its adapter renamed a filled table, before the
/// engine heard of the write. Recovery must not publish the filled cells:
/// they would override A's newer note.
#[test]
fn a_crash_after_a_filling_write_publishes_no_filled_cell() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let mut a = plain(&remote, "hw-a");
    let mut b = replica(
        &remote,
        "hw-b",
        wrapped_tables(
            &switches,
            |path| LineTable::new(path).fill("note"),
            &[TABLE],
        ),
    );
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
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
    lines.push(("r3", "note", "from a"));
    a.write(TABLE, &table(&lines), T0 + 2_000);
    switches.die_after_write.store(true, Ordering::SeqCst);
    let died = catch_unwind(AssertUnwindSafe(|| b.try_sync()));
    assert!(died.is_err(), "B dies after the rename");
    assert_eq!(note(&b, "r3").as_deref(), Some(""), "the fill is on disk");
    b.reopen(Box::new(remote.clone()));
    for _ in 0..3 {
        a.sync();
        b.sync();
    }
    assert!(!an_empty_note_was_published(&remote));
    assert_eq!(note(&a, "r3").as_deref(), Some("from a"));
    assert_eq!(note(&b, "r3").as_deref(), Some("from a"));
}

/// B dies right after its filling write, and the user saves the table
/// before B starts again: the journal row is dropped, the save is an edit,
/// and the fills are still never published.
#[test]
fn a_save_after_a_crashed_filling_write_publishes_no_filled_cell() {
    let remote = MemoryRemote::new();
    let switches = Arc::new(Switches::default());
    let mut a = plain(&remote, "hw-a");
    let mut b = replica(
        &remote,
        "hw-b",
        wrapped_tables(
            &switches,
            |path| LineTable::new(path).fill("note"),
            &[TABLE],
        ),
    );
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    let added = format!("{}r3\t\t\nr3\tname\tgamma\n", base());
    a.write(TABLE, &added, T0 + 1_000);
    a.sync();
    switches.die_after_write.store(true, Ordering::SeqCst);
    let died = catch_unwind(AssertUnwindSafe(|| b.try_sync()));
    assert!(died.is_err(), "B dies after the rename");
    let saved = b
        .read(TABLE)
        .expect("the table")
        .replace("alpha", "alpha from b");
    b.write(TABLE, &saved, T0 + 5_000);
    b.reopen(Box::new(remote.clone()));
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
    assert!(!an_empty_note_was_published(&remote));
    for replica in [&a, &b] {
        let cells = fields(replica);
        let name = |row: &str| cells.get(&(row.to_owned(), "name".to_owned())).cloned();
        assert_eq!(name("r1").as_deref(), Some("alpha from b"));
        assert_eq!(name("r3").as_deref(), Some("gamma"));
    }
    assert_eq!(note(&b, "r3").as_deref(), Some(""), "B keeps its fill");
}

/// A filled cell is on disk but no candidate wants it: that alone is no
/// reason to write the table again.
#[test]
fn a_local_edit_after_a_fill_rewrites_nothing() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    a.write(TABLE, &base(), T0);
    a.sync();
    let mut b = filled(&remote, "hw-b");
    b.sync();
    assert_eq!(note(&b, "r1").as_deref(), Some(""));
    let edited = b.read(TABLE).expect("the table").replace("alpha", "alpha2");
    b.write(TABLE, &edited, T0 + 5_000);
    let report = b.sync();
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert_eq!(b.read(TABLE), Some(edited));
    a.sync();
    assert_eq!(
        fields(&a)
            .get(&("r1".to_owned(), "name".to_owned()))
            .map(String::as_str),
        Some("alpha2")
    );
    assert!(!an_empty_note_was_published(&remote));
}
