//! A join merges a table it sees for the first time against the version
//! both replicas last agreed on (plan unit M6.3, milestone review): only
//! the cells the joining replica changed since that base are its edits.
//! A cell it left as the base takes the store's value, an edit of a cell
//! the store still holds at the base supersedes it, and rows either side
//! deleted or added since the base stay deleted or added. Without a base
//! the joining table's cells all count as edits, the newer table winning.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brain_sync::join::progress;
use brain_sync::testing::{LineTable, MemoryRemote};
use support::replica::{Replica, T0, workspace};
use support::tables::{TABLE, fields, line, plain, rows, table};

fn base() -> String {
    table(&[
        ("r1", "", ""),
        ("r1", "code", "x"),
        ("r1", "name", "alpha"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
        ("r3", "", ""),
        ("r3", "name", "gamma"),
    ])
}

/// A directory laid out like a workspace root, holding `text` as the table.
fn base_dir(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a base directory");
    let file = dir.path().join(TABLE);
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("the table's directory");
    std::fs::write(file, text).expect("the base table");
    dir
}

fn joiner(remote: &MemoryRemote, base: Option<&Path>) -> Replica {
    let base: Option<PathBuf> = base.map(Path::to_path_buf);
    Replica::build(
        Box::new(remote.clone()),
        workspace(1),
        "hw-b",
        |config| config.join_base = base,
        line(LineTable::new),
    )
}

fn texts(pairs: &[(&str, &str, &str)]) -> BTreeMap<(String, String), String> {
    pairs
        .iter()
        .map(|(row, field, value)| {
            (
                ((*row).to_owned(), (*field).to_owned()),
                (*value).to_owned(),
            )
        })
        .collect()
}

/// A renamed r1 and deleted r3 after the base, in the newer table; B
/// recoded r1, deleted r2 and added r4, in an older one.
fn diverged(base: Option<&Path>) -> (Replica, Replica) {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let theirs = table(&[
        ("r1", "", ""),
        ("r1", "code", "x"),
        ("r1", "name", "alpha from a"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ]);
    a.write(TABLE, &theirs, T0 + 20_000);
    a.sync();

    let mut b = joiner(&remote, base);
    let mine = table(&[
        ("r1", "", ""),
        ("r1", "code", "y"),
        ("r1", "name", "alpha"),
        ("r3", "", ""),
        ("r3", "name", "gamma"),
        ("r4", "", ""),
        ("r4", "name", "delta"),
    ]);
    b.write(TABLE, &mine, T0 + 10_000);
    b.sync();
    a.sync();
    b.sync();
    (a, b)
}

#[test]
fn a_join_with_a_base_keeps_each_sides_edits() {
    let base = base_dir(&base());
    let (a, b) = diverged(Some(base.path()));

    for replica in [&a, &b] {
        assert_eq!(
            fields(replica),
            texts(&[
                ("r1", "code", "y"),
                ("r1", "name", "alpha from a"),
                ("r4", "name", "delta"),
            ])
        );
        assert_eq!(
            rows(replica),
            BTreeSet::from(["r1".to_owned(), "r4".to_owned()])
        );
        assert!(
            replica.engine.conflicts().expect("conflicts").is_empty(),
            "a merge against the base leaves no conflict"
        );
    }
    let joined = progress(&b.dir.path().join("state"))
        .expect("the ledger")
        .expect("a join");
    assert!(joined.differing.is_empty(), "{joined:?}");
    assert_eq!(joined.local_rows, 1, "r4 only: {joined:?}");
}

#[test]
fn a_join_without_a_base_lets_the_newer_table_win() {
    let (a, b) = diverged(None);

    for replica in [&a, &b] {
        let held = fields(replica);
        assert_eq!(held[&("r1".to_owned(), "name".to_owned())], "alpha from a");
        assert_eq!(
            held[&("r1".to_owned(), "code".to_owned())],
            "x",
            "b's older recode loses"
        );
        assert_ne!(replica.engine.conflicts().expect("conflicts").len(), 0);
    }
}

#[test]
fn a_base_the_adapter_cannot_read_counts_as_none() {
    let missing = tempfile::tempdir().expect("an empty base directory");
    let (a, _) = diverged(Some(missing.path()));

    assert_eq!(
        fields(&a)[&("r1".to_owned(), "code".to_owned())],
        "x",
        "no base: every differing cell is an edit, and the newer table wins"
    );
}
