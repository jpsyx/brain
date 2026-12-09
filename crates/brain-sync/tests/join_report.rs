//! What a join records (plan unit M6.3, design 5): the first contact of a
//! ledger with a store that holds revisions notes, for each path it sees
//! first, whether it adopted the local file, installed the remote one,
//! published the local one as new, or found the two differing, and which
//! side was newer; and the table rows only the joining replica held. The
//! join ends once its first full pass settles; later work is not counted.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use brain_sync::join::{JoinProgress, JoinState, Newer, progress};
use brain_sync::testing::MemoryRemote;
use support::replica::{Replica, T0};
use support::tables::{TABLE, plain, table};

const NOTES: usize = 5;

fn state(replica: &Replica) -> PathBuf {
    replica.dir.path().join("state")
}

fn joined(replica: &Replica) -> JoinProgress {
    progress(&state(replica))
        .expect("the ledger reads")
        .expect("a join ran")
}

fn notes(replica: &Replica, mtime_ms: i64) {
    for k in 0..NOTES {
        replica.write(&format!("notes/{k}.md"), &format!("note {k}\n"), mtime_ms);
    }
}

fn shared_table() -> String {
    table(&[("r1", "", ""), ("r1", "name", "alpha")])
}

#[test]
fn an_identical_tree_is_adopted_and_an_empty_one_installed() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    notes(&a, T0);
    a.write(TABLE, &shared_table(), T0);
    a.sync();
    assert_eq!(
        progress(&state(&a)).expect("a's ledger"),
        None,
        "a first contact with an empty store is no join"
    );

    let mut b = plain(&remote, "hw-b");
    notes(&b, T0 + 60_000);
    b.write(TABLE, &shared_table(), T0 + 60_000);
    b.sync();
    let mut c = plain(&remote, "hw-c");
    c.sync();

    let found = joined(&b);
    assert_eq!(found.state, JoinState::Done);
    assert!(found.started_ms.is_some() && found.finished_ms.is_some());
    assert_eq!(
        (
            found.adopted,
            found.installed,
            found.published,
            found.local_rows
        ),
        (NOTES as u64 + 1, 0, 0, 0)
    );
    assert!(found.differing.is_empty(), "{found:?}");
    let found = joined(&c);
    assert_eq!((found.adopted, found.installed), (0, NOTES as u64 + 1));
    assert_eq!(c.tree(), a.tree());
}

#[test]
fn a_join_tells_each_kind_of_path_apart() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    a.write("same.md", "same\n", T0);
    a.write("x.md", "x from a\n", T0 + 10_000);
    a.write("y.md", "y from a\n", T0);
    a.write("only-a.md", "a alone\n", T0);
    a.sync();

    let mut b = plain(&remote, "hw-b");
    b.write("same.md", "same\n", T0 + 60_000);
    b.write("x.md", "x from b\n", T0);
    b.write("y.md", "y from b\n", T0 + 10_000);
    b.write("only-b.md", "b alone\n", T0);
    b.sync();

    let found = joined(&b);
    assert_eq!(
        (found.adopted, found.installed, found.published),
        (1, 1, 1),
        "{found:?}"
    );
    assert_eq!(
        found.differing,
        BTreeMap::from([
            ("x.md".to_owned(), Newer::Remote),
            ("y.md".to_owned(), Newer::Local)
        ])
    );
    assert_eq!(b.read("only-a.md").as_deref(), Some("a alone\n"));
    assert_eq!(b.read("x.md").as_deref(), Some("x from a\n"));
    assert_eq!(b.read("y.md").as_deref(), Some("y from b\n"));
}

#[test]
fn rows_only_here_and_differing_cells_are_counted() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    a.write(TABLE, &shared_table(), T0);
    a.sync();

    let mut b = plain(&remote, "hw-b");
    let mine = table(&[
        ("r1", "", ""),
        ("r1", "name", "beta"),
        ("r2", "", ""),
        ("r2", "name", "gamma"),
    ]);
    b.write(TABLE, &mine, T0 + 10_000);
    b.sync();

    let found = joined(&b);
    assert_eq!(
        found.differing,
        BTreeMap::from([(TABLE.to_owned(), Newer::Local)])
    );
    assert_eq!(found.local_rows, 1, "{found:?}");
    assert_eq!((found.adopted, found.published), (0, 0), "{found:?}");
}

#[test]
fn work_after_the_join_is_not_counted() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    notes(&a, T0);
    a.sync();
    let mut b = plain(&remote, "hw-b");
    notes(&b, T0);
    b.sync();
    let before = joined(&b);
    assert_eq!(before.state, JoinState::Done);

    a.write("later-a.md", "from a\n", T0);
    a.sync();
    b.write("later-b.md", "from b\n", T0);
    b.sync();

    assert_eq!(b.read("later-a.md").as_deref(), Some("from a\n"));
    assert_eq!(joined(&b), before);
}

#[test]
fn a_genesis_is_never_a_join() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    notes(&a, T0);
    a.sync();

    let mut b = support::replica::Replica::with_config(
        Box::new(remote),
        support::replica::workspace(1),
        "hw-b",
        |config| config.legacy_reuse = true,
    );
    notes(&b, T0);
    b.sync();

    assert_eq!(progress(&state(&b)).expect("b's ledger"), None);
}
