use chrono::Utc;
use serde_json::json;

use super::super::fixture::{OTHER, OWN, field, file, meta, row};
use super::*;

fn list(conflicts: Vec<Conflict>) -> ConflictList {
    ConflictList {
        replica: Some(OWN),
        conflicts,
    }
}

#[test]
fn json_has_version_2_and_text_for_cells_only() {
    let document = json(&list(vec![file("notes/a.md", 1), field()]));

    assert_eq!(document["version"], 2);
    let file_conflict = &document["conflicts"][0];
    assert_eq!(file_conflict["path"], "notes/a.md");
    assert_eq!(file_conflict["target"], json!({ "file": "notes/a.md" }));
    assert_eq!(
        file_conflict["winner"],
        json!({
            "revision": "aa".repeat(32),
            "replica": OTHER.to_string(),
            "at": 2_000,
            "deleted": false,
        })
    );
    assert_eq!(file_conflict["losers"][0]["revision"], "11".repeat(32));
    let cell = &document["conflicts"][1];
    assert_eq!(cell["path"], "tasks/tasks.csv");
    assert_eq!(
        cell["target"],
        json!({ "field": { "table": "tasks/tasks.csv", "row": "r1", "field": "priority" } })
    );
    assert_eq!(cell["winner"]["text"], "p3");
    assert_eq!(cell["losers"][0]["text"], "p1");
    assert_eq!(
        json(&ConflictList::default()),
        json!({ "version": 2, "conflicts": [] })
    );
}

#[test]
fn the_listing_names_each_version_with_its_time_and_mac() {
    let text = render(
        "family",
        &list(vec![file("notes/a.md", 1), row(), field(), meta()]),
        &Utc,
        Theme::dark(false),
    );

    for expected in [
        "4 sync conflicts in family",
        "  notes/a.md\n",
        "    current       1970-01-01 00:00:02 on another Mac (22222222)  2.0 KB",
        "    111111111111  1970-01-01 00:00:01 on this Mac  10 B",
        "  tasks/tasks.csv  row r1\n",
        "row kept",
        "row deleted",
        "  tasks/tasks.csv  row r1  field priority\n",
        "\"p3\"",
        "  projects/a/.METADATA.json  key title\n",
        "cleared",
        "`brain sync restore -w family <PATH> --revision <ID>`",
        "`brain sync conflicts -w family --dismiss <PATH>`",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in\n{text}");
    }
}

#[test]
fn no_conflicts_is_one_line() {
    let text = render("family", &list(Vec::new()), &Utc, Theme::dark(false));
    assert_eq!(text, "No sync conflicts in family.\n");
}

#[test]
fn long_text_is_cut() {
    let long = "x".repeat(80);
    let shown = holds(&field().target, &Value::Text(long));
    assert_eq!(shown, format!("{:?}…", "x".repeat(60)));
}
