//! `brain project list` through the compiled binary, over projects made with
//! `brain project`.
#![allow(dead_code, unused_imports)]

include!("support/workspace_cli_support.rs");

/// A ready workspace named `scratch` with three active projects and one
/// archived one.
fn projects_workspace(fixture: &Fixture) {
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
    for mut args in [
        vec![
            "project",
            "new",
            "home__launch-newsletter",
            "--title",
            "Launch the newsletter",
            "--priority",
            "p1",
            "--status",
            "in-progress",
            "--due",
            "2026-12-20",
        ],
        vec![
            "project",
            "new",
            "home__fix-the-gate",
            "--title",
            "Fix the garden gate",
            "--priority",
            "p3",
        ],
        vec![
            "project",
            "new",
            "home__paint-the-shed",
            "--title",
            "Paint the shed",
            "--priority",
            "p2",
            "--status",
            "done",
        ],
        vec![
            "project",
            "new",
            "home__old-blog",
            "--title",
            "Retire the old blog",
            "--priority",
            "p4",
            "--status",
            "done",
        ],
        vec!["project", "archive", "home__old-blog"],
    ] {
        args.extend(["-w", "scratch"]);
        assert_success(&fixture.run(&args));
    }
}

fn list_json(fixture: &Fixture, extra: &[&str]) -> serde_json::Value {
    let mut args = vec!["project", "list", "--json", "-w", "scratch"];
    args.extend_from_slice(extra);
    let output = fixture.run(&args);
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("one JSON object on stdout")
}

fn listed(
    slug: &str,
    title: &str,
    status: &str,
    priority: &str,
    due: &str,
    archived: bool,
) -> serde_json::Value {
    serde_json::json!({
        "slug": slug, "title": title, "status": status,
        "priority": priority, "due": due, "archived": archived,
    })
}

#[test]
fn active_projects_list_by_slug_with_their_counts() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    assert_eq!(
        list_json(&fixture, &[]),
        serde_json::json!({
            "total": 3,
            "open": 2,
            "by_status": {"done": 1, "in-progress": 1, "not-started": 1},
            "projects": [
                listed("home__fix-the-gate", "Fix the garden gate", "not-started", "p3", "none", false),
                listed("home__launch-newsletter", "Launch the newsletter", "in-progress", "p1", "2026-12-20", false),
                listed("home__paint-the-shed", "Paint the shed", "done", "p2", "none", false),
            ],
        })
    );
}

#[test]
fn archived_projects_join_only_when_asked_and_status_narrows() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    let all = list_json(&fixture, &["--archived"]);
    assert_eq!(all["total"], 4);
    assert_eq!(
        all["projects"][3],
        listed(
            "home__old-blog",
            "Retire the old blog",
            "done",
            "p4",
            "none",
            true
        )
    );

    let done = list_json(&fixture, &["--archived", "--status", "done"]);
    assert_eq!(
        (done["total"].as_u64(), done["open"].as_u64()),
        (Some(2), Some(0))
    );
}

#[test]
fn an_unknown_status_is_refused_with_the_valid_ones() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    let refused = fixture.run(&["project", "list", "--status", "paused", "-w", "scratch"]);

    assert_failure_contains(&refused, &["status must be one of", "extracting-ips"]);
}

#[test]
fn people_get_a_table_headed_by_the_counts_on_stderr() {
    let fixture = Fixture::new();
    projects_workspace(&fixture);

    let output = fixture.run(&["project", "list", "-w", "scratch"]);

    assert_success(&output);
    assert!(output.stdout.is_empty(), "the table is not machine output");
    let table = String::from_utf8_lossy(&output.stderr);
    assert!(table.contains("Projects: 3 total, 2 open"), "{table}");
    assert!(
        table.contains("home__launch-newsletter") && table.contains("due 2026-12-20"),
        "{table}"
    );
}
