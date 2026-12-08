use super::*;
use crate::model::{Digest, RevisionId};
use crate::testing::replica;

fn table() -> RelPath {
    RelPath::new("data/table.txt").unwrap()
}

fn row(name: &str) -> Target {
    Target::Row {
        table: table(),
        row: name.to_owned(),
    }
}

fn field(row: &str, name: &str) -> Target {
    Target::Field {
        table: table(),
        row: row.to_owned(),
        field: name.to_owned(),
    }
}

fn meta(key: &str) -> Target {
    Target::Meta {
        path: RelPath::new("p/.METADATA.json").unwrap(),
        key: key.to_owned(),
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn cells(pairs: &[(Target, Value)]) -> Cells {
    pairs.iter().cloned().collect()
}

fn candidate(rev: u8, at: i64, value: Value) -> Candidate {
    Candidate {
        rev: RevisionId(Digest([rev; 32])),
        replica: replica(1),
        at,
        value,
    }
}

#[test]
fn the_diff_emits_new_changed_and_gone_cells() {
    let disk = cells(&[
        (row("r1"), Value::Present),
        (field("r1", "a"), text("1")),
        (field("r1", "b"), text("2")),
        (field("r1", "gone"), Value::Deleted),
    ]);
    let current = cells(&[
        (row("r1"), Value::Present),
        (field("r1", "a"), text("1")),
        (field("r1", "c"), text("3")),
        (field("r1", "gone"), text("back")),
    ]);
    assert_eq!(
        diff(&disk, &current),
        [
            (field("r1", "b"), Value::Deleted),
            (field("r1", "c"), text("3")),
            (field("r1", "gone"), text("back")),
        ]
    );
}

#[test]
fn a_gone_row_emits_only_its_tombstone() {
    let disk = cells(&[
        (row("r1"), Value::Present),
        (field("r1", "a"), text("1")),
        (row("r2"), Value::Present),
    ]);
    let current = cells(&[(row("r2"), Value::Present)]);
    assert_eq!(diff(&disk, &current), [(row("r1"), Value::Deleted)]);
    // A field left over from a row deleted earlier is not deleted again.
    let earlier = cells(&[(row("r1"), Value::Deleted), (field("r1", "a"), text("1"))]);
    assert_eq!(diff(&earlier, &Cells::new()).len(), 0);
}

#[test]
fn on_disk_drops_deleted_cells_and_fields_of_absent_rows() {
    let disk = cells(&[
        (row("r1"), Value::Deleted),
        (field("r1", "a"), text("1")),
        (row("r2"), Value::Present),
        (field("r2", "a"), text("2")),
        (field("r2", "b"), Value::Deleted),
        (meta("k"), text("v")),
        (meta("gone"), Value::Deleted),
    ]);
    assert_eq!(
        on_disk(&disk),
        cells(&[
            (row("r2"), Value::Present),
            (field("r2", "a"), text("2")),
            (meta("k"), text("v")),
        ])
    );
}

#[test]
fn desired_cells_follow_the_row_rule() {
    let mut all: BTreeMap<Target, Vec<Candidate>> = BTreeMap::new();
    // r1: present, one text field and one deleted field.
    all.insert(row("r1"), vec![candidate(1, 10, Value::Present)]);
    all.insert(field("r1", "a"), vec![candidate(1, 10, text("1"))]);
    all.insert(field("r1", "b"), vec![candidate(2, 20, Value::Deleted)]);
    // r2: deleted at 30, a field edited at 40: visible.
    all.insert(row("r2"), vec![candidate(3, 30, Value::Deleted)]);
    all.insert(field("r2", "a"), vec![candidate(4, 40, text("kept"))]);
    // r3: deleted at 30, its field edited at 30: hidden.
    all.insert(row("r3"), vec![candidate(3, 30, Value::Deleted)]);
    all.insert(field("r3", "a"), vec![candidate(5, 30, text("hidden"))]);
    // r4: no row candidate at all: hidden.
    all.insert(field("r4", "a"), vec![candidate(6, 50, text("orphan"))]);
    all.insert(meta("k"), vec![candidate(7, 1, text("v"))]);
    all.insert(meta("gone"), vec![candidate(8, 1, Value::Deleted)]);
    // The newest candidate wins.
    all.insert(
        meta("both"),
        vec![candidate(9, 1, text("old")), candidate(10, 2, text("new"))],
    );
    assert_eq!(
        visible_rows(&all),
        [row("r1"), row("r2")].into_iter().collect()
    );
    assert_eq!(
        desired(&all),
        cells(&[
            (row("r1"), Value::Present),
            (row("r2"), Value::Present),
            (field("r1", "a"), text("1")),
            (field("r2", "a"), text("kept")),
            (meta("both"), text("new")),
            (meta("k"), text("v")),
        ])
    );
}

#[test]
fn fields_are_grouped_by_row_with_their_newest_winner() {
    let all: BTreeMap<Target, Vec<Candidate>> = [
        (row("r1"), vec![candidate(1, 10, Value::Deleted)]),
        (row("r2"), vec![candidate(2, 10, Value::Present)]),
        (
            field("r1", "a"),
            vec![candidate(3, 5, text("old")), candidate(4, 30, text("new"))],
        ),
        (field("r1", "b"), vec![candidate(5, 20, Value::Deleted)]),
        (field("r2", "a"), vec![candidate(6, 7, text("x"))]),
        (meta("k"), vec![candidate(7, 99, text("m"))]),
    ]
    .into_iter()
    .collect();
    let grouped = fields_by_row(&all);
    let path = table();
    let rows: Vec<&str> = grouped.keys().map(|(_, row)| *row).collect();
    assert_eq!(rows, ["r1", "r2"], "a meta key is no row");
    let r1 = &grouped[&(&path, "r1")];
    assert_eq!(r1.newest, Some(&all[&field("r1", "a")][1]));
    let winners: Vec<(&Target, i64)> = r1.winners.iter().map(|(t, c)| (*t, c.at)).collect();
    assert_eq!(winners, [(&field("r1", "a"), 30), (&field("r1", "b"), 20)]);
    assert_eq!(r1.all.len(), 3);
    assert_eq!(grouped[&(&path, "r2")].all.len(), 1);
    assert!(
        row_visible(&all[&row("r1")], Some(r1)),
        "a newer field edit"
    );
    assert!(!row_visible(&all[&row("r1")], None));
    assert!(row_visible(&all[&row("r2")], None));
}

#[test]
fn a_fill_no_candidate_knows_is_no_reason_to_write() {
    let want = cells(&[(row("r1"), Value::Present), (field("r1", "a"), text("1"))]);
    let mut have = want.clone();
    have.insert(field("r1", "note"), text(""));
    let none = BTreeMap::new();
    assert!(agrees(&want, &have, &none));
    assert_eq!(
        fills(&want, &have),
        cells(&[(field("r1", "note"), text(""))])
    );
    let mut known: BTreeMap<Target, Vec<Candidate>> = BTreeMap::new();
    known.insert(field("r1", "note"), vec![candidate(1, 5, Value::Deleted)]);
    assert!(
        !agrees(&want, &have, &known),
        "a deleted cell is written away"
    );
    have.insert(field("r1", "b"), text("x"));
    assert!(!agrees(&want, &have, &none), "a cell with text is no fill");
    assert!(!agrees(
        &want,
        &cells(&[(row("r1"), Value::Present)]),
        &none
    ));
}
