//! The content compare: what it lets through as layout only, what it still
//! catches, and that its record names nothing in the workspace.

use std::collections::BTreeMap;

use super::{Comparison, Differences, compare_file, compare_trees};

/// Every string a test feeds in carries this marker, so a leak is found by
/// one search of the output.
const MARK: &str = "zqxmark";

const DOCUMENT: &str = "projects/p/.METADATA.json";
const TASKS: &str = "tasks/tasks.csv";
const TABLE: &str = "task_uuid,task_id,task_name\nb,T1,Sort\na,T2,Mend\n";

fn compare(path: &str, left: &str, right: &str) -> Comparison {
    compare_file(path, left.as_bytes(), right.as_bytes())
}

#[test]
fn the_same_bytes_are_identical() {
    assert_eq!(compare(TASKS, TABLE, TABLE), Comparison::Identical);
    assert_eq!(compare("notes/n.md", "a", "a"), Comparison::Identical);
}

#[test]
fn a_metadata_document_laid_out_otherwise_is_layout_only() {
    let left =
        "{\n    \"title\": \"Caf\\u00e9\",\n    \"links\": {\"z\": 1, \"a\": [true, null]}\n}";
    let right = "{\n  \"links\": {\n    \"a\": [\n      true,\n      null\n    ],\n    \"z\": 1\n  },\n  \"title\": \"Café\"\n}\n";
    assert_eq!(compare(DOCUMENT, left, right), Comparison::LayoutOnly);
    assert_eq!(
        compare("resources/r/deeper/.METADATA.json", left, right),
        Comparison::LayoutOnly
    );
}

#[test]
fn a_metadata_document_with_another_value_differs() {
    let base = "{\"title\": \"Shed\", \"tags\": {\"a\": [1, 2]}}";
    for other in [
        "{\"title\": \"Barn\", \"tags\": {\"a\": [1, 2]}}",
        "{\"title\": \"Shed\", \"tags\": {\"a\": [2, 1]}}",
        "{\"title\": \"Shed\", \"tags\": {\"a\": [1.0, 2]}}",
        "{\"title\": \"Shed\"}",
        "{\"title\": \"Shed\", \"tags\": {\"a\": [1, 2]}, \"due\": null}",
    ] {
        assert_eq!(
            compare(DOCUMENT, base, other),
            Comparison::Differing,
            "{other}"
        );
    }
}

#[test]
fn a_metadata_document_that_does_not_parse_differs() {
    for (left, right) in [
        ("{\"title\": \"Shed\",}", "{\"title\": \"Shed\"}"),
        ("{", "{ "),
        ("{\"a\": 1, \"a\": 2}", "{\"a\": 2}"),
        ("{\"a\": {\"b\": 1, \"b\": 1}}", "{\"a\": {\"b\": 1}}"),
    ] {
        assert_eq!(
            compare(DOCUMENT, left, right),
            Comparison::Differing,
            "{left} against {right}"
        );
    }
}

#[test]
fn a_table_in_another_row_or_column_order_is_layout_only() {
    for (other, what) in [
        (
            "task_uuid,task_id,task_name\na,T2,Mend\nb,T1,Sort\n",
            "rows",
        ),
        (
            "task_name,task_uuid,task_id\nMend,a,T2\nSort,b,T1\n",
            "columns",
        ),
        (
            "task_uuid,task_id,task_name\r\n\"b\",T1,Sort\r\na,T2,\"Mend\"",
            "quoting and line endings",
        ),
    ] {
        assert_eq!(
            compare(TASKS, TABLE, other),
            Comparison::LayoutOnly,
            "{what}"
        );
    }
    let habits = "task_uuid,task_id\n";
    assert_eq!(
        compare("tasks/habits.csv", habits, "task_id,task_uuid\n"),
        Comparison::LayoutOnly
    );
}

#[test]
fn a_table_with_another_cell_row_or_column_differs() {
    for (other, what) in [
        (
            "task_uuid,task_id,task_name\nb,T1,Sort\na,T2,Mended\n",
            "a cell",
        ),
        ("task_uuid,task_id,task_name\nb,T1,Sort\n", "a row less"),
        (
            "task_uuid,task_id,task_name\nb,T1,Sort\na,T2,Mend\na,T2,Mend\n",
            "a duplicated row",
        ),
        (
            "task_uuid,task_id,task_name,notes\nb,T1,Sort,\na,T2,Mend,\n",
            "a column more",
        ),
        (
            "task_uuid,task_id,name\nb,T1,Sort\na,T2,Mend\n",
            "a renamed column",
        ),
    ] {
        assert_eq!(
            compare(TASKS, TABLE, other),
            Comparison::Differing,
            "{what}"
        );
    }
    let twice = "task_uuid,task_id\na,T1\na,T1\nb,T2\n";
    let once_each = "task_uuid,task_id\na,T1\nb,T2\nb,T2\n";
    assert_eq!(
        compare(TASKS, twice, once_each),
        Comparison::Differing,
        "rows count as a multiset"
    );
}

#[test]
fn a_table_that_does_not_parse_differs() {
    for (left, right, what) in [
        (
            "task_uuid,task_id\na,T1,extra\n",
            "task_uuid,task_id\r\na,T1,extra\r\n",
            "a ragged row",
        ),
        (
            "task_uuid,task_id,task_id\na,T1,T2\n",
            "task_uuid,task_id,task_id\r\na,T1,T2\r\n",
            "a repeated column",
        ),
    ] {
        assert_eq!(compare(TASKS, left, right), Comparison::Differing, "{what}");
    }
    assert_eq!(
        compare_file(
            TASKS,
            b"task_uuid,task_id\na,\xff\n",
            b"task_uuid,task_id\r\na,\xff\r\n"
        ),
        Comparison::Differing,
        "a cell that is not UTF-8"
    );
}

#[test]
fn layout_counts_only_for_claimed_paths() {
    let reordered = "task_uuid,task_id,task_name\na,T2,Mend\nb,T1,Sort\n";
    for path in ["notes/tasks.csv", "x/tasks/tasks.csv", "tasks/other.csv"] {
        assert_eq!(
            compare(path, TABLE, reordered),
            Comparison::Differing,
            "{path}"
        );
    }
    let (left, right) = ("{\"a\": 1, \"b\": 2}", "{\"b\": 2, \"a\": 1}");
    for path in [
        ".config/config.json",
        "projects/p/METADATA.json",
        "p/.METADATA.json.bak",
    ] {
        assert_eq!(compare(path, left, right), Comparison::Differing, "{path}");
    }
    assert_eq!(
        compare("notes/n.md", "a b\n", "a  b\n"),
        Comparison::Differing
    );
}

#[test]
fn trees_compare_by_path_then_by_content() {
    let tree = |files: &[(&str, &str)]| -> BTreeMap<String, String> {
        files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect()
    };
    let left = tree(&[
        ("a.md", "same"),
        ("b.md", "left"),
        ("only-left.md", "x"),
        (TASKS, TABLE),
        (DOCUMENT, "{\"a\": 1, \"b\": 2}"),
    ]);
    let right = tree(&[
        ("a.md", "same"),
        ("b.md", "right"),
        ("only-right.md", "x"),
        (TASKS, "task_uuid,task_id,task_name\na,T2,Mend\nb,T1,Sort\n"),
        (DOCUMENT, "{\"b\": 2, \"a\": 1}"),
    ]);
    let found = compare_trees(&left, &right, |path| {
        Some((
            left[path].clone().into_bytes(),
            right[path].clone().into_bytes(),
        ))
    });
    assert_eq!(
        found,
        Differences {
            only_left: vec!["only-left.md".to_owned()],
            only_right: vec!["only-right.md".to_owned()],
            differing: vec!["b.md".to_owned()],
            layout_only: vec![DOCUMENT.to_owned(), TASKS.to_owned()],
        }
    );
    assert!(!found.equal_in_content());

    let unread = compare_trees(&left, &right, |_| None);
    assert!(
        unread.differing.contains(&TASKS.to_owned()) && unread.layout_only.is_empty(),
        "a pair that cannot be read differs: {unread:?}"
    );
}

#[test]
fn layout_only_pairs_keep_trees_equal_in_content() {
    let layout = Differences {
        layout_only: vec![TASKS.to_owned()],
        ..Differences::default()
    };
    assert!(layout.equal_in_content());
    assert!(Differences::default().equal_in_content());
    for differences in [
        Differences {
            only_left: vec![TASKS.to_owned()],
            ..Differences::default()
        },
        Differences {
            only_right: vec![TASKS.to_owned()],
            ..Differences::default()
        },
        Differences {
            differing: vec![TASKS.to_owned()],
            ..Differences::default()
        },
    ] {
        assert!(!differences.equal_in_content(), "{differences:?}");
    }
}

#[test]
fn the_summary_is_counts_only() {
    let paths = |n: usize| -> Vec<String> {
        (0..n)
            .map(|i| format!("{MARK}/{MARK}{i}.METADATA.json"))
            .collect()
    };
    let differences = Differences {
        only_left: paths(1),
        only_right: paths(2),
        differing: paths(3),
        layout_only: paths(4),
    };
    let summary = differences.summary(40);
    assert_eq!(
        summary,
        "40 files compared, 1 only on A, 2 only on C, 3 differing, 4 layout only"
    );
    assert!(!summary.contains(MARK), "{summary}");
}
