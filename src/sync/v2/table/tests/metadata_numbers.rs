//! Values canonical JSON cannot hold (a fractional number, an integer past 64
//! bits) are carried verbatim: the cell's text is the value's own bytes, and
//! a write puts them back unchanged, so nothing is lost and no write echoes a
//! mutation.

use brain_sync::table::Cells;

use super::metadata::{PAPER, edit, meta, read, write};
use super::{Workspace, text};

/// Python writes `1.0`; the rest is what a reference manager may hold.
pub(super) const NUMBERS: &str = "{\n  \"version\": 1.0,\n  \"ratio\": 4.5,\n  \"id\": 98765432109876543210,\n  \"nested\": {\"scores\": [1.5, 2.25], \"b\": {\"c\": 0.1}},\n  \"count\": 3\n}\n";

pub(super) fn verbatim() -> Cells {
    [
        (meta(PAPER, "version"), text("1.0")),
        (meta(PAPER, "ratio"), text("4.5")),
        (meta(PAPER, "id"), text("98765432109876543210")),
        (
            meta(PAPER, "nested"),
            text("{\"scores\": [1.5, 2.25], \"b\": {\"c\": 0.1}}"),
        ),
        (meta(PAPER, "count"), text("3")),
    ]
    .into_iter()
    .collect()
}

#[test]
fn a_value_canonical_json_refuses_is_read_verbatim() {
    let workspace = Workspace::new();
    workspace.write(PAPER, NUMBERS);
    assert_eq!(read(&workspace, PAPER).expect("valid"), Some(verbatim()));
}

#[test]
fn verbatim_values_round_trip_byte_for_byte() {
    // An edit of another key keeps every verbatim value's bytes.
    let workspace = Workspace::new();
    workspace.write(PAPER, NUMBERS);
    let written = write(&workspace, PAPER, |current| {
        edit(current, PAPER, &[("count", Some("4"))])
    })
    .expect("the write succeeds");
    assert_eq!(
        workspace.read(PAPER).as_deref(),
        Some(NUMBERS.replace("\"count\": 3", "\"count\": 4").as_str())
    );
    assert_eq!(Some(written), read(&workspace, PAPER).expect("valid"));

    // A document created from those cells holds them unchanged, so reading
    // it back finds exactly what was written.
    let fresh = Workspace::new();
    let wanted = verbatim();
    let written = write(&fresh, PAPER, |_| wanted.clone()).expect("the write succeeds");
    assert_eq!(written, wanted);
    assert_eq!(read(&fresh, PAPER).expect("valid"), Some(wanted));
    let file = fresh.read(PAPER).expect("the file");
    assert!(file.contains("\"version\": 1.0\n}"), "{file}");
    assert!(file.contains("\"id\": 98765432109876543210,"), "{file}");
}
