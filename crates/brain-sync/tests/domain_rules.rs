//! When a table adapter's domain rule edits a cell it was asked to write
//! (final branch review, I5). Brain's renumbering of a display ID is one: a
//! replica that receives a row and rewrites a cell of it must not make that
//! row newer than a deletion it has not seen. Two replicas with manual
//! clocks, on the in-memory remote. Tests wait for conditions, never for
//! time.

mod support;

use brain_sync::testing::{LineTable, MemoryRemote};
use support::replica::{Replica, T0};
use support::tables::{TABLE, field, fields, line, plain, replica, rows, table};

fn sync_both(a: &mut Replica, b: &mut Replica) {
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
}

fn with_q() -> String {
    table(&[
        ("q", "", ""),
        ("q", "code", "t5"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ])
}

fn without_q() -> String {
    table(&[("r2", "", ""), ("r2", "name", "beta")])
}

/// B creates Q at 100 and deletes it at 150. A receives the creation first
/// and its domain rule rewrites Q's code at 151 (the uppercase rule stands
/// in for Brain's renumbering). The rewrite never saw the deletion, so it
/// is dated just after what it observed, and Q stays deleted everywhere.
#[test]
fn a_domain_rule_edit_does_not_bring_back_a_row_deleted_elsewhere() {
    let remote = MemoryRemote::new();
    let mut a = replica(
        &remote,
        "hw-a",
        line(|path| LineTable::new(path).uppercase("code")),
    );
    let mut b = plain(&remote, "hw-b");
    b.clock.set(T0 + 100);
    b.write(TABLE, &with_q(), T0 + 100);
    b.sync();

    a.clock.set(T0 + 151);
    a.sync();
    let code = fields(&a)
        .get(&("q".to_owned(), "code".to_owned()))
        .cloned();
    assert_eq!(code.as_deref(), Some("T5"), "the domain rule ran");
    let edit = support::tables::candidates(&a, &field("q", "code"))
        .into_iter()
        .map(|candidate| candidate.at)
        .max();
    assert_eq!(
        edit,
        Some(T0 + 101),
        "dated after what it observed, not now"
    );

    b.clock.set(T0 + 150);
    b.write(TABLE, &without_q(), T0 + 150);
    sync_both(&mut a, &mut b);

    for replica in [&a, &b] {
        assert!(!rows(replica).contains("q"), "{:?}", replica.read(TABLE));
    }
    assert_eq!(a.read(TABLE), b.read(TABLE));
}
