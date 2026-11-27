//! The rehearsal's categorizer: what it tells apart, and that nothing it
//! prints comes from the files it reads.

use super::file::{bytes_bucket, differing_bytes};
use super::table::rows_bucket;
use super::{Tally, classify, size_change};

/// Every string a test feeds in carries this marker, so a leak is found by
/// one search of the output.
const MARK: &str = "zqxmark";

fn labels(path: &str, left: &str, right: &str) -> Vec<String> {
    classify(path, Some(left.as_bytes()), Some(right.as_bytes()))
        .into_iter()
        .map(|(facet, label)| format!("{facet}: {label}"))
        .collect()
}

#[test]
fn a_dropped_empty_task_list_is_a_key_only_on_a() {
    let found = labels(
        "projects/p/.METADATA.json",
        "{\n  \"name\": \"p\",\n  \"tasks\": []\n}\n",
        "{\n  \"name\": \"p\"\n}\n",
    );
    assert!(
        found.contains(&"kind: metadata document".to_owned()),
        "{found:?}"
    );
    assert!(
        found.contains(&"key only on A: tasks".to_owned()),
        "{found:?}"
    );
    assert!(
        found.contains(&"size on C: smaller by under 1 KiB".to_owned()),
        "{found:?}"
    );
}

#[test]
fn a_relaid_document_names_its_layout_change_only() {
    let found = labels(
        "resources/r/.METADATA.json",
        "{\n    \"title\": \"Caf\\u00e9\",\n    \"name\": \"r\"\n}",
        "{\n  \"name\": \"r\",\n  \"title\": \"Café\"\n}\n",
    );
    for expected in [
        "layout: key order differs",
        "layout: indentation differs",
        "layout: trailing newline differs",
    ] {
        assert!(
            found.contains(&expected.to_owned()),
            "{expected}: {found:?}"
        );
    }
    assert!(
        !found.iter().any(|label| label.starts_with("value")),
        "{found:?}"
    );
    let spacing = labels("a/.METADATA.json", "{\"t\": \"\\u00e9\"}", "{\"t\": \"é\"}");
    assert!(
        spacing.contains(&"layout: other spacing or escapes differ".to_owned()),
        "{spacing:?}"
    );
}

#[test]
fn an_unknown_key_is_counted_as_other_key() {
    let found = labels(
        "areas/a/.METADATA.json",
        &format!("{{\"{MARK}\": 1, \"status\": \"a\"}}"),
        &format!("{{\"{MARK}\": 2, \"status\": \"b\"}}"),
    );
    assert!(
        found.contains(&"value differs: other key".to_owned()),
        "{found:?}"
    );
    assert!(
        found.contains(&"value differs: status".to_owned()),
        "{found:?}"
    );
}

#[test]
fn a_table_in_another_row_order_says_so() {
    let left = "task_uuid,task_id\nb,T1\na,T2\n";
    let found = labels("tasks/tasks.csv", left, "task_uuid,task_id\na,T2\nb,T1\n");
    assert_eq!(
        found,
        [
            "extension: csv",
            "kind: claimed table",
            "size on C: equal",
            "table: row order differs",
        ]
    );
    let columns = labels("tasks/habits.csv", left, "task_id,task_uuid\nT1,b\nT2,a\n");
    assert!(
        columns.contains(&"table: same columns in another order".to_owned()),
        "{columns:?}"
    );
    let rows = labels("tasks/tasks.csv", left, "task_uuid,task_id\nb,T9\nc,T3\n");
    for expected in [
        "table: rows only on A",
        "table: rows only on C",
        "table: a row's cells differ",
    ] {
        assert!(rows.contains(&expected.to_owned()), "{expected}: {rows:?}");
    }
    let endings = labels(
        "tasks/tasks.csv",
        left,
        "task_uuid,task_id\r\nb,T1\r\na,T2\r\n",
    );
    assert!(
        endings.contains(&"table: quoting or line endings differ".to_owned()),
        "{endings:?}"
    );
}

#[test]
fn layout_only_pairs_are_split_by_kind_without_naming_them() {
    let mut tally = Tally::default();
    tally.add(
        &format!("projects/{MARK}/.METADATA.json"),
        Some(format!("{{\"title\": \"{MARK}\", \"name\": \"n\"}}").as_bytes()),
        Some(format!("{{\n  \"name\": \"n\",\n  \"title\": \"{MARK}\"\n}}\n").as_bytes()),
    );
    tally.add(
        "tasks/tasks.csv",
        Some(format!("task_uuid,task_id\nb,{MARK}1\na,{MARK}2\n").as_bytes()),
        Some(format!("task_uuid,task_id\na,{MARK}2\nb,{MARK}1\n").as_bytes()),
    );
    let lines = tally.lines("layout only");
    for line in &lines {
        assert!(!line.contains(MARK), "{line}");
    }
    for expected in [
        "layout only by kind: claimed table 1, metadata document 1",
        "layout only by table: row order differs",
    ] {
        assert!(
            lines.iter().any(|line| line.starts_with(expected)),
            "{expected}: {lines:?}"
        );
    }
}

#[test]
fn sizes_fall_into_fixed_buckets() {
    assert_eq!(size_change(10, 10), "equal");
    assert_eq!(size_change(10, 20), "larger by under 1 KiB");
    assert_eq!(size_change(5_000, 10), "smaller by under 64 KiB");
    assert_eq!(size_change(0, 64 * 1024), "larger by 64 KiB or more");
}

#[test]
fn other_files_and_extensions_are_classed_without_naming_them() {
    let found = labels(&format!("notes/{MARK}.{MARK}"), "a b\n", "a  b\n");
    assert!(found.contains(&"extension: other".to_owned()), "{found:?}");
    assert!(
        found.contains(&"content: differs only in whitespace".to_owned()),
        "{found:?}"
    );
    for (name, class) in [
        (".DS_Store", "other"),
        ("n.MD", "md"),
        (".METADATA.json", "json"),
    ] {
        let found = labels(name, "a", "b");
        assert!(
            found.contains(&format!("extension: {class}")),
            "{name}: {found:?}"
        );
    }
}

#[test]
fn no_input_string_reaches_the_output() {
    let mut tally = Tally::default();
    let document =
        |value: &str| format!("{{\"{MARK}key\": \"{MARK}{value}\", \"tasks\": [\"{MARK}T1\"]}}");
    tally.add(
        &format!("projects/{MARK}/.METADATA.json"),
        Some(document("a").as_bytes()),
        Some(document("c").as_bytes()),
    );
    let table = format!("task_uuid,{MARK}col\n{MARK}1,{MARK}x\n");
    tally.add(
        "tasks/tasks.csv",
        Some(table.as_bytes()),
        Some(b"task_uuid\n"),
    );
    tally.add(
        &format!("{MARK}/{MARK}.{MARK}"),
        Some(MARK.as_bytes()),
        None,
    );
    tally.add(&format!("{MARK}.json"), Some(b"[1]"), Some(MARK.as_bytes()));
    tally.add(
        "tasks/habits.csv",
        Some(format!("task_uuid,{MARK}col\n{MARK}1,{MARK}x\n").as_bytes()),
        Some(format!("task_uuid,{MARK}col\n{MARK}1,{MARK}y\n").as_bytes()),
    );
    tally.add(
        &format!("{MARK}/{MARK}.md"),
        Some(format!("{MARK}a\r\n").as_bytes()),
        Some(format!("{MARK}b\n").as_bytes()),
    );
    let lines = tally.lines("differing");
    assert!(!lines.is_empty());
    for line in &lines {
        assert!(!line.contains(MARK), "{line}");
    }
    assert!(
        lines.contains(
            &"differing by kind: claimed table 2, metadata document 1, other file 3".to_owned()
        ),
        "{lines:?}"
    );
}

/// M6.7d: a differing table names the columns that differ, when Brain's
/// task or habit schema defines them, and how many rows differ.
#[test]
fn a_tables_differing_cells_name_schema_columns_and_count_rows() {
    let left = format!("task_uuid,task_id,{MARK}col,notes\na,T1,x,n\nb,T2,y,n\nc,T3,z,n\n");
    let right = format!("task_uuid,task_id,{MARK}col,notes\na,T9,x,n\nb,T2,w,n\nc,T3,z,n\n");
    let found = labels("tasks/tasks.csv", &left, &right);
    for expected in [
        "table: a row's cells differ",
        "column differs: task_id",
        "column differs: other column",
        "rows whose cells differ: 2 to 9",
    ] {
        assert!(
            found.contains(&expected.to_owned()),
            "{expected}: {found:?}"
        );
    }
    assert!(!found.iter().any(|label| label.contains(MARK)), "{found:?}");
    assert!(
        !found.contains(&"column differs: notes".to_owned()),
        "{found:?}"
    );
    let habits = labels(
        "tasks/habits.csv",
        "task_uuid,recur_unit\na,days\n",
        "task_uuid,recur_unit\na,weeks\n",
    );
    for expected in ["column differs: recur_unit", "rows whose cells differ: 1"] {
        assert!(
            habits.contains(&expected.to_owned()),
            "{expected}: {habits:?}"
        );
    }
}

#[test]
fn differing_rows_and_bytes_fall_into_fixed_buckets() {
    assert_eq!(rows_bucket(1), "1");
    assert_eq!(rows_bucket(9), "2 to 9");
    assert_eq!(rows_bucket(10), "10 to 99");
    assert_eq!(rows_bucket(100), "100 or more");
    assert_eq!(differing_bytes(b"abc", b"abd"), 1);
    assert_eq!(differing_bytes(b"abc", b"abcde"), 2);
    assert_eq!(bytes_bucket(1), "1");
    assert_eq!(bytes_bucket(15), "under 16");
    assert_eq!(bytes_bucket(16), "under 1 KiB");
    assert_eq!(bytes_bucket(1024), "1 KiB or more");
}

/// M6.7d: another file is named only when Brain's writers give it a fixed
/// name; a skill source is named by its directory's role; anything else
/// is "other file". Its differing bytes and line endings are counted.
#[test]
fn another_file_is_named_only_when_brain_writes_it() {
    let agents = labels("AGENTS.md", "# One\nrule a\n", "# One\nrule b\n");
    for expected in [
        "Brain-managed name: AGENTS.md",
        "bytes that differ: 1",
        "line endings: same",
        "size on C: equal",
        "content: differs",
    ] {
        assert!(
            agents.contains(&expected.to_owned()),
            "{expected}: {agents:?}"
        );
    }
    let settings = labels(".claude/settings.json", "{\"a\": 1}", "{\"a\": 2}");
    assert!(
        settings.contains(&"Brain-managed name: .claude/settings.json".to_owned()),
        "{settings:?}"
    );
    let source = labels(&format!(".config/extensions/{MARK}.md"), "a\n", "a\r\n");
    for expected in [
        "Brain-managed name: a skill extension source",
        "line endings: differ",
        "content: differs only in whitespace",
    ] {
        assert!(
            source.contains(&expected.to_owned()),
            "{expected}: {source:?}"
        );
    }
    let other = labels(&format!("notes/{MARK}AGENTS.md"), "a", "b");
    assert!(
        other.contains(&"Brain-managed name: other file".to_owned()),
        "{other:?}"
    );
    for found in [&agents, &settings, &source, &other] {
        assert!(!found.iter().any(|label| label.contains(MARK)), "{found:?}");
    }
    let table = labels("tasks/tasks.csv", "task_uuid\na\n", "task_uuid\nb\n");
    assert!(
        !table
            .iter()
            .any(|label| label.starts_with("Brain-managed name")),
        "a claimed table has its own facets: {table:?}"
    );
}
