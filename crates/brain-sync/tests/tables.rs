//! Documents in the engine (plan unit M3.2, contracts 5.3 and 5.9, design
//! 4.2 and 4.6): tables claimed by an adapter merge cell by cell. Two
//! replicas with a `LineTable` on `data/table.txt`, on the in-memory remote.
//! Rows, the delete guard and conflicts on cells are in `table_rows.rs`.
//! Tests wait for conditions, never for time.

mod support;

use std::sync::Arc;

use brain_sync::ledger::PendingKind;
use brain_sync::table::TableAdapter;
use brain_sync::testing::{CrashPoint, Crashed, Hooks, LineTable, MemoryRemote};
use brain_sync::{Capture, Target, Value, Work};
use support::replica::{LIVENESS, Replica, T0};
use support::tables::{
    KEYS, KeyTable, Probe, TABLE, base, candidates, field, fields, line, new_revisions, plain, rel,
    replica, revisions, table, text,
};

fn sync_both(a: &mut Replica, b: &mut Replica) {
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
}

/// A and B share [`base`].
fn shared(remote: &MemoryRemote) -> (Replica, Replica) {
    let mut a = plain(remote, "hw-a");
    let mut b = plain(remote, "hw-b");
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    assert_eq!(b.read(TABLE).as_deref(), Some(base().as_str()));
    (a, b)
}

/// [`base`] with `r1`'s name and code replaced.
fn with_r1(name: &str, code: &str) -> String {
    table(&[
        ("r1", "", ""),
        ("r1", "code", code),
        ("r1", "name", name),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ])
}

fn value(replica: &Replica, row: &str, name: &str) -> Option<String> {
    fields(replica)
        .get(&(row.to_owned(), name.to_owned()))
        .cloned()
}

fn only(work: Work) -> Work {
    Work {
        capture: Capture::None,
        publish: false,
        discover: false,
        materialize: false,
        ..work
    }
}

#[test]
fn a_cell_edit_becomes_one_field_mutation() {
    let remote = MemoryRemote::new();
    let (mut a, _b) = shared(&remote);
    let before = revisions(&remote);
    a.write(TABLE, &with_r1("gamma", "x"), T0 + 1_000);
    a.sync();
    let new = new_revisions(&remote, &before);
    assert_eq!(new.len(), 1, "{new:?}");
    let mutations = &new[0].mutations;
    assert_eq!(mutations.len(), 1, "{mutations:?}");
    assert_eq!(mutations[0].target, field("r1", "name"));
    assert_eq!(mutations[0].value, text("gamma"));
    assert_eq!(mutations[0].at, T0 + 1_000);
}

#[test]
fn a_claimed_path_is_never_captured_as_a_file() {
    let remote = MemoryRemote::new();
    let (a, _b) = shared(&remote);
    let objects: Vec<String> = remote
        .keys()
        .into_iter()
        .filter(|key| key.starts_with("objects/"))
        .collect();
    assert!(objects.is_empty(), "{objects:?}");
    assert_eq!(candidates(&a, &Target::File(rel(TABLE))).len(), 0);
}

#[test]
fn r2_a_second_edit_survives_its_own_earlier_upload() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    a.write(TABLE, &with_r1("first", "x"), T0 + 1_000);
    a.sync();
    a.write(TABLE, &with_r1("second", "x"), T0 + 2_000);
    a.engine
        .run_until_settled(
            &Work {
                discover: true,
                materialize: true,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("discover and materialize settle");
    assert_eq!(value(&a, "r1", "name").as_deref(), Some("second"));
    sync_both(&mut a, &mut b);
    for replica in [&a, &b] {
        assert_eq!(value(replica, "r1", "name").as_deref(), Some("second"));
        let held = candidates(replica, &field("r1", "name"));
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].value, text("second"));
    }
}

#[test]
fn r3_two_replicas_editing_different_fields_keep_both() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    a.write(TABLE, &with_r1("from a", "x"), T0 + 1_000);
    b.write(TABLE, &with_r1("alpha", "from b"), T0 + 2_000);
    sync_both(&mut a, &mut b);
    assert_eq!(a.read(TABLE), Some(with_r1("from a", "from b")));
    assert_eq!(a.tree(), b.tree());
    assert_eq!(a.engine.conflicts().expect("conflicts").len(), 0);
}

#[test]
fn two_replicas_editing_one_field_converge_to_the_newer() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    a.write(TABLE, &with_r1("older", "x"), T0 + 1_000);
    b.write(TABLE, &with_r1("newer", "x"), T0 + 2_000);
    sync_both(&mut a, &mut b);
    assert_eq!(a.read(TABLE), Some(with_r1("newer", "x")));
    assert_eq!(a.tree(), b.tree());
    for replica in [&a, &b] {
        let conflicts = replica.engine.conflicts().expect("conflicts");
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(conflicts[0].target, field("r1", "name"));
        assert_eq!(conflicts[0].winner.value, text("newer"));
        assert_eq!(conflicts[0].losers[0].value, text("older"));
    }
}

/// B discovers A's edit of `r1.name`, then B's file is edited directly
/// with `b_file`, then B materializes.
fn save_between_discover_and_write(b_file: &str) -> (Replica, Replica) {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    a.write(TABLE, &with_r1("from a", "x"), T0 + 1_000);
    a.sync();
    b.engine
        .run_until_settled(
            &Work {
                discover: true,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("discover settles");
    assert_eq!(value(&b, "r1", "name").as_deref(), Some("alpha"));
    b.write(TABLE, b_file, T0 + 2_000);
    b.engine
        .run_until_settled(
            &Work {
                materialize: true,
                ..only(Work::all())
            },
            LIVENESS,
        )
        .expect("materialize settles");
    (a, b)
}

#[test]
fn r4_a_save_between_discover_and_write_is_captured_first() {
    let (mut a, mut b) = save_between_discover_and_write(&with_r1("alpha", "from b"));
    assert_eq!(b.read(TABLE), Some(with_r1("from a", "from b")));
    sync_both(&mut a, &mut b);
    assert_eq!(a.read(TABLE), Some(with_r1("from a", "from b")));

    let (mut a, mut b) = save_between_discover_and_write(&with_r1("from b", "x"));
    assert_eq!(b.read(TABLE), Some(with_r1("from b", "x")));
    let held = candidates(&b, &field("r1", "name"));
    assert_eq!(held.len(), 2, "both edits are candidates: {held:?}");
    sync_both(&mut a, &mut b);
    assert_eq!(a.read(TABLE), Some(with_r1("from b", "x")));
    let conflicts = a.engine.conflicts().expect("conflicts");
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].losers[0].value, text("from a"));
}

#[test]
fn an_invalid_table_is_pending_untouched_and_not_overwritten() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    let broken = format!("{}broken line\n", base());
    b.write(TABLE, &broken, T0 + 1_000);
    b.sync();
    let pending: Vec<(String, PendingKind)> = b
        .engine
        .pending()
        .expect("pending")
        .into_iter()
        .map(|row| (row.path, row.kind))
        .collect();
    assert_eq!(pending, [(TABLE.to_owned(), PendingKind::InvalidTable)]);

    a.write(TABLE, &with_r1("from a", "x"), T0 + 2_000);
    a.sync();
    b.sync();
    assert_eq!(
        b.read(TABLE),
        Some(broken),
        "an invalid table is never written"
    );

    b.write(TABLE, &base(), T0 + 3_000);
    b.sync();
    assert_eq!(b.read(TABLE), Some(with_r1("from a", "x")));
    assert_eq!(b.engine.pending().expect("pending").len(), 0);
}

#[test]
fn a_required_table_that_is_missing_is_never_a_mass_delete() {
    let remote = MemoryRemote::new();
    let required = || line(|path| LineTable::new(path).required());
    let mut a = replica(&remote, "hw-a", required());
    let mut b = replica(&remote, "hw-b", required());
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    let before = revisions(&remote);
    a.delete(TABLE);
    a.sync();
    b.sync();
    assert!(new_revisions(&remote, &before).is_empty(), "no tombstones");
    let pending: Vec<(String, PendingKind)> = a
        .engine
        .pending()
        .expect("pending")
        .into_iter()
        .map(|row| (row.path, row.kind))
        .collect();
    assert_eq!(pending, [(TABLE.to_owned(), PendingKind::InvalidTable)]);
    assert_eq!(b.read(TABLE), Some(base()));
}

#[test]
fn domain_rule_edits_are_recorded_as_local_mutations() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = replica(
        &remote,
        "hw-b",
        line(|path| LineTable::new(path).uppercase("code")),
    );
    a.write(TABLE, &table(&[("r1", "", ""), ("r1", "code", "abc")]), T0);
    sync_both(&mut a, &mut b);
    assert_eq!(value(&b, "r1", "code").as_deref(), Some("ABC"));
    assert_eq!(a.tree(), b.tree());
    for replica in [&a, &b] {
        let held = candidates(replica, &field("r1", "code"));
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].value, text("ABC"));
    }
    let published = revisions(&remote)
        .into_values()
        .flat_map(|revision| revision.mutations)
        .any(|mutation| mutation.value == text("ABC"));
    assert!(published, "the domain rule's edit is published");
}

#[test]
fn table_history_returns_every_value_ever_seen() {
    let remote = MemoryRemote::new();
    let probe = Probe::new("name");
    let seen = Arc::clone(&probe.seen);
    let tables: support::replica::Tables = {
        let seen = Arc::clone(&seen);
        Arc::new(move || {
            let mut probe = Probe::new("name");
            probe.seen = Arc::clone(&seen);
            vec![Box::new(probe) as Box<dyn TableAdapter>]
        })
    };
    let mut a = plain(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b", tables);
    a.write(TABLE, &base(), T0);
    a.sync();
    a.write(
        TABLE,
        &table(&[
            ("r1", "", ""),
            ("r1", "code", "x"),
            ("r1", "name", "renamed"),
        ]),
        T0 + 1_000,
    );
    a.sync();
    b.sync();
    b.write(
        TABLE,
        &table(&[("r1", "", ""), ("r1", "code", "x"), ("r1", "name", "mine")]),
        T0 + 2_000,
    );
    b.sync();
    a.write(
        TABLE,
        &table(&[
            ("r1", "", ""),
            ("r1", "code", "y"),
            ("r1", "name", "renamed"),
        ]),
        T0 + 3_000,
    );
    a.sync();
    b.sync();
    assert_eq!(value(&b, "r1", "code").as_deref(), Some("y"));
    let mut texts = seen.lock().expect("the probe lock").clone();
    texts.sort();
    assert_eq!(texts, ["alpha", "beta", "mine", "renamed"]);
}

#[test]
fn meta_keys_merge_independently() {
    let remote = MemoryRemote::new();
    let keys = || -> support::replica::Tables {
        Arc::new(|| vec![Box::new(KeyTable) as Box<dyn TableAdapter>])
    };
    let mut a = replica(&remote, "hw-a", keys());
    let mut b = replica(&remote, "hw-b", keys());
    a.write(KEYS, "title=t0\nowner=o0\n", T0);
    a.sync();
    b.sync();
    a.write(KEYS, "title=t1\nowner=o0\n", T0 + 1_000);
    b.write(KEYS, "title=t0\nowner=o1\n", T0 + 2_000);
    sync_both(&mut a, &mut b);
    assert_eq!(a.read(KEYS).as_deref(), Some("title=t1\nowner=o1\n"));
    assert_eq!(b.read(KEYS).as_deref(), Some("title=t1\nowner=o1\n"));
    let meta = Target::Meta {
        path: rel(KEYS),
        key: "title".to_owned(),
    };
    assert_eq!(candidates(&b, &meta)[0].value, Value::Text("t1".to_owned()));
}

#[test]
fn a_document_with_no_desired_cells_is_removed() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote);
    a.delete(TABLE);
    sync_both(&mut a, &mut b);
    assert_eq!(b.read(TABLE), None);
    assert!(b.tree().is_empty(), "{:?}", b.tree().keys());
}

#[test]
fn a_crash_after_a_table_write_is_finished_from_its_journal() {
    let remote = MemoryRemote::new();
    let upper = || line(|path| LineTable::new(path).uppercase("code"));
    let mut a = plain(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b", upper());
    a.write(TABLE, &table(&[("r1", "", ""), ("r1", "code", "abc")]), T0);
    a.sync();
    b.engine.set_test_hooks(Hooks {
        crash_at: Some(CrashPoint::AfterTableWrite),
        ..Hooks::default()
    });
    let crashed = b.try_sync().expect_err("the step crashes");
    assert_eq!(
        crashed.downcast_ref::<Crashed>(),
        Some(&Crashed(CrashPoint::AfterTableWrite))
    );
    assert_eq!(value(&b, "r1", "code").as_deref(), Some("ABC"));
    b.reopen(Box::new(remote));
    sync_both(&mut a, &mut b);
    assert_eq!(value(&a, "r1", "code").as_deref(), Some("ABC"));
    assert_eq!(a.tree(), b.tree());
    let held = candidates(&a, &field("r1", "code"));
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].value, text("ABC"));
}
