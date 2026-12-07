//! `brain stats` through the compiled binary, over a workspace built only
//! with `brain` commands plus a few invented notes.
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

#[cfg(unix)]
#[test]
fn stats_reports_tasks_habits_projects_notes_and_the_in_basket() {
    let fixture = Fixture::new();
    let root = task_ready_workspace(&fixture);
    let start = chrono::Local::now().date_naive();
    let yesterday = (start - chrono::Days::new(1)).to_string();
    let brain = |args: &[&str]| {
        let mut all = args.to_vec();
        all.extend(["-w", "scratch"]);
        let output = fixture.run(&all);
        assert_success(&output);
        output
    };

    brain(&[
        "tasks",
        "add",
        "--name",
        "Renew the car insurance",
        "--type",
        "finance",
        "--priority",
        "p1",
        "--due",
        "today",
    ]);
    brain(&[
        "tasks",
        "add",
        "--name",
        "Plan the garden",
        "--type",
        "personal|mit",
        "--priority",
        "p2",
        "--due",
        &yesterday,
    ]);
    brain(&[
        "tasks",
        "add",
        "--name",
        "Call the plumber",
        "--type",
        "chores",
        "--priority",
        "p3",
    ]);
    brain(&[
        "tasks",
        "add",
        "--name",
        "Water the plants",
        "--priority",
        "p2",
        "--habit",
        "--interval",
        "1",
        "--unit",
        "days",
        "--due",
        "today",
    ]);
    brain(&[
        "project",
        "new",
        "home__launch-newsletter",
        "--title",
        "Launch the newsletter",
        "--priority",
        "p1",
        "--status",
        "in-progress",
    ]);
    brain(&[
        "project",
        "new",
        "home__fix-the-gate",
        "--title",
        "Fix the garden gate",
        "--priority",
        "p3",
    ]);
    std::fs::write(root.join("scratch.md"), "# Scratch\n\nCall the garage\n").expect("scratch.md");
    std::fs::create_dir_all(root.join("capture")).expect("capture/");
    std::fs::write(root.join("capture/receipt.txt"), "Garage receipt\n").expect("capture note");

    let json = brain(&["stats", "--json"]);
    let human = brain(&["stats"]);

    if chrono::Local::now().date_naive() != start {
        // Midnight passed mid-test: every count below is relative to one day.
        return;
    }
    let stats: serde_json::Value =
        serde_json::from_slice(&json.stdout).expect("one JSON object on stdout");
    assert_eq!(
        stats,
        serde_json::json!({
            "workspace": "scratch",
            "date": start.to_string(),
            "tasks": {
                "open": 3, "due_today": 1, "overdue": 1, "mit": 1, "waiting": 0, "backlog": 0,
                "types": ["chores", "finance", "personal"],
            },
            // Plant watering plus the two managed triage habits a new workspace seeds.
            "habits": {"due_today": 3, "done_today": 0},
            "projects": {"open": 2, "by_status": {"in-progress": 1, "not-started": 1}},
            "notes": {"projects": 2, "areas": 0, "resources": 0, "archive": 0, "capture": 1},
            "inbox": {"capture_items": 1, "scratch_lines": 2},
        })
    );
    assert!(human.stdout.is_empty(), "the summary is not machine output");
    let summary = String::from_utf8_lossy(&human.stderr);
    assert!(
        summary.contains("scratch on ") && summary.contains("3 open"),
        "{summary}"
    );
}
