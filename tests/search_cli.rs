//! `brain search` through the compiled binary, over invented notes.
#![allow(dead_code, unused_imports)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` holding a few invented notes.
fn notes_workspace(fixture: &Fixture) {
    let root = fixture.home.path().join("scratch");
    assert_success(&fixture.run(&[
        "workspace",
        "create",
        "--name",
        "scratch",
        "--root",
        path_arg(&root),
    ]));
    fixture.make_ready("scratch");
    for (relative, body) in [
        (
            "areas/home/car-maintenance.md",
            "# Car maintenance\n\n| Date | Work |\n| 2026-09-14 | Oil change |\n",
        ),
        (
            "resources/cars/oil-change-intervals/notes.md",
            "Every 10,000 km.\n",
        ),
        ("archive/2025/old-car.md", "Oil change at the old garage\n"),
        ("areas/.drafts/oil-change.md", "oil change\n"),
    ] {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("note directory");
        std::fs::write(path, body).expect("note");
    }
}

fn search_json(fixture: &Fixture, args: &[&str]) -> serde_json::Value {
    let mut all = vec!["search"];
    all.extend_from_slice(args);
    all.extend(["--json", "-w", "scratch"]);
    let output = fixture.run(&all);
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("one JSON object on stdout")
}

#[test]
fn lines_and_paths_are_found_with_archive_last() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    assert_eq!(
        search_json(&fixture, &["oil", "change"]),
        serde_json::json!({
            "query": "oil change",
            "total": 3,
            "truncated": false,
            "hits": [
                {"path": "areas/home/car-maintenance.md", "line": 4,
                 "text": "| 2026-09-14 | Oil change |", "bucket": "areas"},
                {"path": "resources/cars/oil-change-intervals/notes.md", "line": null,
                 "text": null, "bucket": "resources"},
                {"path": "archive/2025/old-car.md", "line": 1,
                 "text": "Oil change at the old garage", "bucket": "archive"},
            ],
        })
    );
}

#[test]
fn the_limit_truncates_and_in_narrows() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    let limited = search_json(&fixture, &["oil", "change", "--limit", "1"]);
    assert_eq!(limited["total"], 3);
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["hits"].as_array().map(Vec::len), Some(1));

    let archived = search_json(&fixture, &["oil", "change", "--in", "archive"]);
    assert_eq!(archived["total"], 1);
    assert_eq!(archived["hits"][0]["bucket"], "archive");
}

#[test]
fn no_terms_off_a_terminal_is_the_usage_error() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    let output = fixture.run(&["search", "-w", "scratch"]);

    assert_failure_contains(&output, &["brain search <terms...>"]);
    assert_eq!(output.stdout.len(), 0);
}

#[test]
fn people_get_grouped_rows_and_a_count_on_stderr() {
    let fixture = Fixture::new();
    notes_workspace(&fixture);

    let output = fixture.run(&["search", "oil", "change", "-w", "scratch"]);

    assert_success(&output);
    assert!(output.stdout.is_empty(), "the rows are not machine output");
    let rows = String::from_utf8_lossy(&output.stderr);
    assert!(rows.contains("Searching "), "{rows}");
    assert!(rows.contains("3 hits for \"oil change\""), "{rows}");
    assert!(rows.contains("areas/home/car-maintenance.md:4"), "{rows}");
}
