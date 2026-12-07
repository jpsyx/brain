use super::fixture::*;
use super::*;

#[test]
fn logs_list_and_search_filter_as_table_and_json() {
    let rig = Rig::new();
    let server = rig.write_log("2026-12-06T18-30-45__server__family__p1234.log", "srv\n");
    let tui = rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "tui\n");
    let cli = rig.write_log("2026-12-05T09-00-00__cli__brain__p222.log", "cli\n");

    let output = rig.run(&["logs", "list", "server"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let table = stdout(&output);
    for heading in ["Date", "Time Range", "Role", "Workspace", "Size", "Path"] {
        assert!(table.contains(heading), "{table}");
    }
    assert!(table.contains(&server.display().to_string()), "{table}");
    assert!(!table.contains(&cli.display().to_string()), "{table}");

    let output = rig.run(&["logs", "list", "--role", "tui"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&tui.display().to_string()));
    assert!(!stdout(&output).contains(&server.display().to_string()));

    let output = rig.run(&["-w", "family", "logs", "list", "2026-12-06"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&server.display().to_string()));
    assert!(!stdout(&output).contains(&tui.display().to_string()));

    let output = rig.run(&["logs", "search", "2026-12-06", "brain"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&tui.display().to_string()));
    assert!(!stdout(&output).contains(&server.display().to_string()));

    let output = rig.run(&["logs", "list", "server", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    let entries = value.as_array().expect("json array");
    assert_eq!(entries.len(), 1, "{value}");
    assert_eq!(entries[0]["workspace"], "family");
    assert_eq!(entries[0]["role"], "server");

    let output = rig.run(&["logs", "list", "nonexistentword"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains('❌') || stderr(&output).contains("No"),
        "{}",
        stderr(&output)
    );

    let output = rig.run(&["logs", "list", "nonexistentword", "--json"]);
    assert!(!output.status.success());
    assert_eq!(stdout(&output).trim(), "[]", "{}", stdout(&output));

    // Unfiltered list and search still print the table when piped: only a
    // human terminal gets the interactive browser.
    for args in [vec!["logs", "list"], vec!["logs", "search"]] {
        let output = rig.run(&args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        assert!(
            stdout(&output).contains(&server.display().to_string()),
            "{args:?}"
        );
        assert!(
            stdout(&output).contains(&tui.display().to_string()),
            "{args:?}"
        );
        assert!(
            stdout(&output).contains(&cli.display().to_string()),
            "{args:?}"
        );
    }
}

#[test]
fn logs_list_days_and_limit() {
    let rig = Rig::new();
    let today = Local::now().date_naive();
    let old_date = today - chrono::TimeDelta::days(30);
    let today_name = format!(
        "{}T09-00-00__tui__brain__p111.log",
        today.format("%Y-%m-%d")
    );
    let old_name = format!(
        "{}T09-00-00__tui__brain__p222.log",
        old_date.format("%Y-%m-%d")
    );
    let fresh = rig.write_log(&today_name, "fresh\n");
    let old = rig.write_log(&old_name, "old\n");

    let output = rig.run(&["logs", "list", "--days", "7"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&fresh.display().to_string()));
    assert!(!stdout(&output).contains(&old.display().to_string()));

    let output = rig.run(&["logs", "list", "--limit", "1"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stdout(&output).matches(".log").count(),
        1,
        "{}",
        stdout(&output)
    );
    assert!(stdout(&output).contains(&fresh.display().to_string()));
}
