//! `tasks add`, `tasks set`, and `tasks defer` read one due-date grammar
//! through the compiled binary and store the day a phrase names.
#![allow(dead_code, unused_imports)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` whose task commands can run: a stand-in
/// renderer satisfies the `markdown-to-pdf` gate the task routes cross.
#[cfg(unix)]
fn task_ready_workspace(fixture: &Fixture) -> PathBuf {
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
    let renderer = fixture.current_dir.path().join("markdown-to-pdf");
    fake_markdown_to_pdf(&renderer);
    let mut registry = fixture.registry();
    registry
        .workspaces
        .get_mut(&name("scratch"))
        .expect("the scratch record")
        .env
        .insert(
            "markdown_to_pdf_path".to_owned(),
            serde_json::json!(renderer),
        );
    RegistryStore::from_path(fixture.registry_path())
        .replace(&registry)
        .expect("save the renderer path");
    root
}

fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

fn stdout_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).expect("one JSON object on stdout")
}

/// The stored `due_date` of one task row, read the way any CSV reader would.
fn due_of(root: &Path, id: &str) -> String {
    let mut reader = csv::Reader::from_path(root.join("tasks/tasks.csv")).expect("tasks.csv");
    let header = reader.headers().expect("a header").clone();
    let id_at = header.iter().position(|c| c == "task_id").expect("task_id");
    let due_at = header
        .iter()
        .position(|c| c == "due_date")
        .expect("due_date");
    reader
        .records()
        .map(|record| record.expect("a row"))
        .find(|record| &record[id_at] == id)
        .map(|record| record[due_at].to_owned())
        .expect("the row")
}

#[cfg(unix)]
#[test]
fn add_set_and_defer_store_the_day_a_phrase_names() {
    let fixture = Fixture::new();
    let root = task_ready_workspace(&fixture);
    let start = today();

    let added = fixture.run(&[
        "tasks",
        "add",
        "--name",
        "Book the car service",
        "--type",
        "chores",
        "--priority",
        "p2",
        "--due",
        "tomorrow",
        "--json",
        "-w",
        "scratch",
    ]);
    assert_success(&added);
    let added_json = stdout_json(&added);
    let created = &added_json["created"][0];
    let id = created["id"].as_str().expect("an id").to_owned();
    let added_due = created["due"].as_str().expect("a resolved due").to_owned();
    assert_eq!(
        due_of(&root, &id),
        added_due,
        "the CSV holds the date, never the word"
    );

    let set = fixture.run(&[
        "tasks",
        "set",
        &id,
        "--due",
        "in 2 weeks",
        "--json",
        "-w",
        "scratch",
    ]);
    assert_success(&set);
    let set_due = stdout_json(&set)["due"]
        .as_str()
        .expect("a resolved due")
        .to_owned();
    assert_eq!(due_of(&root, &id), set_due);

    assert_success(&fixture.run(&["tasks", "defer", &id, "in 3 days", "-w", "scratch"]));
    let deferred_due = due_of(&root, &id);

    if today() != start {
        // Midnight passed mid-test: each phrase resolved against its own day.
        return;
    }
    assert_eq!(added_due, (start + chrono::Days::new(1)).to_string());
    assert_eq!(set_due, (start + chrono::Days::new(14)).to_string());
    assert_eq!(deferred_due, (start + chrono::Days::new(3)).to_string());
}

#[cfg(unix)]
#[test]
fn an_unreadable_due_date_is_refused_and_nothing_is_added() {
    let fixture = Fixture::new();
    let root = task_ready_workspace(&fixture);

    let refused = fixture.run(&[
        "tasks",
        "add",
        "--name",
        "Renew the passport",
        "--type",
        "chores",
        "--priority",
        "p2",
        "--due",
        "someday",
        "-w",
        "scratch",
    ]);

    assert_failure_contains(&refused, &["'someday'", "YYYY-MM-DD", "next <weekday>"]);
    let tasks = std::fs::read_to_string(root.join("tasks/tasks.csv")).unwrap_or_default();
    assert!(!tasks.contains("Renew the passport"), "{tasks}");
}
