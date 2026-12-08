//! `brain sync conflicts`, `restore` and `--dismiss` under protocol 2,
//! through the binary (plan unit M5.3).

use std::process::Output;

use serde_json::{Value, json};

use super::support::{
    LIVENESS, Mac, TASKS_HEADER, WORKSPACE, World, assert_success, set_sync, stderr, stdout, write,
};

const NOTE: &str = "notes/a.md";
const TASK: &str = "7c1e2a4b-5d6f-4a8b-9c0d-1e2f3a4b5c6d";

fn sync(world: &World, mac: &Mac, args: &[&str]) -> Output {
    let mut all = vec!["-w", WORKSPACE, "sync"];
    all.extend_from_slice(args);
    world.brain(mac, &all)
}

fn stop(mac: &Mac) {
    brain_sync::client::stop_runner(&mac.state, LIVENESS).expect("the runner stops");
}

/// `brain sync conflicts --json` on `mac`, parsed.
fn listed(world: &World, mac: &Mac) -> Value {
    let output = sync(world, mac, &["conflicts", "--json"]);
    assert_success(&output, "brain sync conflicts --json");
    serde_json::from_str(&stdout(&output))
        .unwrap_or_else(|error| panic!("not JSON ({error}):\n{}", streams(&output)))
}

/// Both streams and the exit status, so a failure is never reported empty.
fn streams(output: &Output) -> String {
    format!(
        "{}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout(output),
        stderr(output)
    )
}

fn conflicts(world: &World, mac: &Mac) -> Vec<Value> {
    listed(world, mac)["conflicts"]
        .as_array()
        .expect("a conflict array")
        .clone()
}

fn read(mac: &Mac, path: &str) -> String {
    std::fs::read_to_string(mac.root.join(path)).expect("a workspace file")
}

/// Macs that share `path` holding `first`, then each write `edit(name)` to
/// it in turn and sync, none having seen the edits of the Macs before it.
/// The last Mac has seen every edit; its own is the newest.
fn diverge(
    world: &World,
    names: &[&str],
    path: &str,
    first: &str,
    edit: impl Fn(&str) -> String,
) -> Vec<Mac> {
    let macs: Vec<Mac> = names.iter().map(|name| world.mac(name)).collect();
    for mac in &macs {
        set_sync(mac, "watch", Value::Bool(false));
    }
    write(&macs[0], path, first.as_bytes());
    for mac in &macs {
        assert_success(&sync(world, mac, &[]), "sharing the file");
    }
    for mac in &macs {
        stop(mac);
    }
    for (name, mac) in names.iter().zip(&macs) {
        write(mac, path, edit(name).as_bytes());
        assert_success(&sync(world, mac, &[]), "publishing an edit");
    }
    macs
}

fn note_edit(name: &str) -> String {
    format!("from {name}\n")
}

#[test]
fn conflicts_json_has_version_2_and_both_versions() {
    let Some(world) = World::new() else { return };
    let macs = diverge(&world, &["a", "b"], NOTE, "common\n", note_edit);

    let document = listed(&world, &macs[1]);

    assert_eq!(document["version"], 2, "{document}");
    let all = document["conflicts"].as_array().expect("conflicts");
    assert_eq!(all.len(), 1, "{document}");
    let conflict = &all[0];
    assert_eq!(conflict["path"], NOTE);
    assert_eq!(conflict["target"], json!({ "file": NOTE }));
    let losers = conflict["losers"].as_array().expect("losers");
    assert_eq!(losers.len(), 1, "{document}");
    let (winner, loser) = (&conflict["winner"], &losers[0]);
    for version in [winner, loser] {
        assert_eq!(version["revision"].as_str().map(str::len), Some(64));
        assert_eq!(version["deleted"], false);
        assert!(version["at"].is_i64(), "{version}");
        assert!(version.get("text").is_none(), "a file carries no text");
    }
    assert_ne!(winner["replica"], loser["replica"]);
    assert!(winner["at"].as_i64() > loser["at"].as_i64());
}

#[test]
fn restore_makes_the_loser_current_on_both_macs() {
    let Some(world) = World::new() else { return };
    let macs = diverge(&world, &["a", "b"], NOTE, "common\n", note_edit);
    let (a, b) = (&macs[0], &macs[1]);
    let loser = conflicts(&world, b)[0]["losers"][0]["revision"]
        .as_str()
        .expect("a revision")
        .to_owned();

    let output = sync(&world, b, &["restore", NOTE, "--revision", &loser]);

    assert_success(&output, "brain sync restore");
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert_eq!(read(b, NOTE), "from a\n");
    assert_success(&sync(&world, a, &[]), "a syncs");
    assert_eq!(read(a, NOTE), "from a\n");
    assert_eq!(conflicts(&world, a).len(), 0);
    assert_eq!(conflicts(&world, b).len(), 0);
}

#[test]
fn dismiss_clears_the_conflict_on_both_macs() {
    let Some(world) = World::new() else { return };
    let macs = diverge(&world, &["a", "b"], NOTE, "common\n", note_edit);
    let (a, b) = (&macs[0], &macs[1]);

    let output = sync(&world, b, &["conflicts", "--dismiss", NOTE]);

    assert_success(&output, "brain sync conflicts --dismiss");
    assert_eq!(conflicts(&world, b).len(), 0);
    assert_eq!(read(b, NOTE), "from b\n");
    assert_success(&sync(&world, a, &[]), "a syncs");
    assert_eq!(read(a, NOTE), "from b\n");
    assert_eq!(conflicts(&world, a).len(), 0);
}

#[test]
fn restore_without_a_terminal_and_without_a_revision_names_the_flags() {
    let Some(world) = World::new() else { return };
    let macs = diverge(&world, &["a", "b", "c"], NOTE, "common\n", note_edit);
    let c = &macs[2];
    assert_eq!(
        conflicts(&world, c)[0]["losers"].as_array().map(Vec::len),
        Some(2)
    );

    let output = sync(&world, c, &["restore", NOTE]);

    assert!(!output.status.success(), "{}", streams(&output));
    assert!(
        stderr(&output).contains("--revision"),
        "{}",
        streams(&output)
    );
    assert_eq!(read(c, NOTE), "from c\n");
    assert_eq!(conflicts(&world, c).len(), 1);

    let output = sync(&world, c, &["restore"]);
    assert!(!output.status.success(), "{}", streams(&output));
    assert!(stderr(&output).contains("<PATH>"), "{}", streams(&output));
}

/// A task table holding one task whose priority is `priority`.
fn table(priority: &str) -> String {
    let row: Vec<&str> = TASKS_HEADER
        .trim_end()
        .split(',')
        .map(|column| match column {
            "task_uuid" => TASK,
            "task_id" => "T1",
            "task_name" => "Water the plants",
            "status" => "todo",
            "priority" => priority,
            _ => "",
        })
        .collect();
    format!("{TASKS_HEADER}{}\n", row.join(","))
}

#[test]
fn a_task_field_conflict_is_listed_with_row_and_field() {
    let Some(world) = World::new() else { return };
    let macs = diverge(
        &world,
        &["a", "b"],
        "tasks/tasks.csv",
        &table("p2"),
        |name| table(if name == "a" { "p1" } else { "p3" }),
    );
    let b = &macs[1];

    let all = conflicts(&world, b);
    assert_eq!(all.len(), 1, "{all:?}");
    let conflict = &all[0];
    assert_eq!(conflict["path"], "tasks/tasks.csv");
    assert_eq!(
        conflict["target"],
        json!({ "field": { "table": "tasks/tasks.csv", "row": TASK, "field": "priority" } })
    );
    assert_eq!(conflict["winner"]["text"], "p3");
    assert_eq!(conflict["losers"][0]["text"], "p1");

    let output = sync(&world, b, &["conflicts"]);
    assert_success(&output, "brain sync conflicts");
    let text = stdout(&output);
    for expected in ["tasks/tasks.csv", &format!("row {TASK}"), "field priority"] {
        assert!(text.contains(expected), "missing {expected:?} in\n{text}");
    }
}

/// A choice names the current version its caller reviewed (M5 review). When
/// another version became current since, `--winner` makes the CLI refuse it,
/// a request carrying the stale winner is refused by the runner, and nothing
/// changes.
#[test]
fn a_choice_made_against_a_stale_winner_is_refused() {
    use brain_sync::client::{RequestArgs, RequestKind, RequestOutcome};

    let Some(world) = World::new() else { return };
    let macs = diverge(&world, &["a", "b"], NOTE, "common\n", note_edit);
    let (a, b) = (&macs[0], &macs[1]);
    assert_success(&sync(&world, a, &[]), "a takes b's edit");
    let seen = conflicts(&world, a)[0].clone();
    let winner = seen["winner"]["revision"]
        .as_str()
        .expect("a winner")
        .to_owned();
    let loser = seen["losers"][0]["revision"]
        .as_str()
        .expect("a loser")
        .to_owned();
    let reviewed = brain_sync::client::conflicts(&a.state)
        .expect("the conflicts")
        .conflicts[0]
        .clone();

    write(b, NOTE, b"from b again\n");
    assert_success(&sync(&world, b, &[]), "b edits again");
    assert_success(&sync(&world, a, &[]), "a takes the new edit");
    assert_ne!(
        conflicts(&world, a)[0]["winner"]["revision"],
        winner.as_str()
    );

    for args in [
        vec![
            "restore",
            NOTE,
            "--revision",
            &loser,
            "--winner",
            &winner[..12],
        ],
        vec!["conflicts", "--dismiss", NOTE, "--winner", &winner],
    ] {
        let output = sync(&world, a, &args);
        assert!(!output.status.success(), "{}", streams(&output));
        assert!(
            stderr(&output).contains("changed since it was reviewed"),
            "{}",
            streams(&output)
        );
    }
    let request = RequestArgs {
        target: Some(reviewed.target.clone()),
        revision: Some(reviewed.losers[0].rev),
        winner: Some(reviewed.winner.rev),
        ..RequestArgs::default()
    };
    let id = world_submit(&world, a, RequestKind::Restore, &request);
    let outcome =
        brain_sync::client::wait(&a.state, id, LIVENESS, &mut |_| {}).expect("the outcome");
    assert!(
        matches!(&outcome, RequestOutcome::Failed(reason) if reason.contains("changed since it was reviewed")),
        "{outcome:?}"
    );
    assert_eq!(read(a, NOTE), "from b again\n");
    assert_eq!(conflicts(&world, a).len(), 1);
}

/// A choice names every version its caller reviewed (M7.6). When a version
/// arrived since, even one that lost to the same winner, `--loser` makes the
/// CLI refuse the choice, a request carrying the reviewed losers is refused
/// by the runner, and the late version stays listed instead of dropping out
/// unseen.
#[test]
fn a_choice_made_before_a_late_loser_arrived_is_refused() {
    use brain_sync::client::{RequestArgs, RequestKind, RequestOutcome};

    let Some(world) = World::new() else { return };
    let macs: Vec<Mac> = ["a", "b", "c"].iter().map(|name| world.mac(name)).collect();
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    for mac in &macs {
        set_sync(mac, "watch", Value::Bool(false));
    }
    write(a, NOTE, b"common\n");
    for mac in &macs {
        assert_success(&sync(&world, mac, &[]), "sharing the file");
        stop(mac);
    }
    // c edits first, so its version is the oldest, but publishes last.
    write(c, NOTE, b"from c\n");
    write(a, NOTE, b"from a\n");
    assert_success(&sync(&world, a, &[]), "a publishes");
    write(b, NOTE, b"from b\n");
    assert_success(&sync(&world, b, &[]), "b publishes");
    assert_success(&sync(&world, a, &[]), "a takes b's edit");
    let seen = conflicts(&world, a)[0].clone();
    let winner = seen["winner"]["revision"]
        .as_str()
        .expect("a winner")
        .to_owned();
    let loser = seen["losers"][0]["revision"]
        .as_str()
        .expect("a loser")
        .to_owned();
    assert_eq!(seen["losers"].as_array().map(Vec::len), Some(1), "{seen}");
    let reviewed = brain_sync::client::conflicts(&a.state)
        .expect("the conflicts")
        .conflicts[0]
        .clone();

    assert_success(&sync(&world, c, &[]), "c publishes late");
    assert_success(&sync(&world, a, &[]), "a takes c's edit");
    let current = conflicts(&world, a)[0].clone();
    assert_eq!(current["winner"]["revision"], winner.as_str(), "{current}");
    assert_eq!(
        current["losers"].as_array().map(Vec::len),
        Some(2),
        "{current}"
    );

    for args in [
        vec![
            "restore",
            NOTE,
            "--revision",
            &loser,
            "--winner",
            &winner,
            "--loser",
            &loser[..12],
        ],
        vec![
            "conflicts",
            "--dismiss",
            NOTE,
            "--winner",
            &winner,
            "--loser",
            &loser,
        ],
    ] {
        let output = sync(&world, a, &args);
        assert!(!output.status.success(), "{}", streams(&output));
        assert!(
            stderr(&output).contains("are not the ones given with --loser"),
            "{}",
            streams(&output)
        );
    }
    let request = RequestArgs {
        target: Some(reviewed.target.clone()),
        winner: Some(reviewed.winner.rev),
        losers: Some(reviewed.losers.iter().map(|loser| loser.rev).collect()),
        ..RequestArgs::default()
    };
    let id = world_submit(&world, a, RequestKind::Dismiss, &request);
    let outcome =
        brain_sync::client::wait(&a.state, id, LIVENESS, &mut |_| {}).expect("the outcome");
    assert!(
        matches!(&outcome, RequestOutcome::Failed(reason) if reason.contains("changed since it was reviewed")),
        "{outcome:?}"
    );
    assert_eq!(read(a, NOTE), "from b\n");
    assert_eq!(
        conflicts(&world, a)[0]["losers"],
        current["losers"],
        "the late version is still listed"
    );
}

/// Records a request on `mac` and makes sure a runner serves it.
fn world_submit(
    world: &World,
    mac: &Mac,
    kind: brain_sync::client::RequestKind,
    args: &brain_sync::client::RequestArgs,
) -> brain_sync::client::RequestId {
    let id = brain_sync::client::enqueue(&mac.state, kind, args).expect("the request");
    // A status read starts nothing; a sync starts a runner if none is alive.
    assert_success(&sync(world, mac, &["--if-idle"]), "a runner");
    id
}
