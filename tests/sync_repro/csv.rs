use brain::sync::args::Direction;
use brain::sync::csv_sync::{baseline_path, sync_csvs_with_transport};

use super::support::{HABIT, TASK, field, local_field, remote, row, sync, workspace};

#[test]
#[ignore = "known bug: an earlier upload defeats a later same-day local edit"]
fn repeated_same_day_edit_survives_its_own_earlier_upload() {
    let temp = tempfile::tempdir().unwrap();
    let mut remote = remote();
    let machine = workspace(temp.path(), "machine-a", &remote);
    sync(&machine, Direction::Both, &remote.clone(), &mut remote);
    let baseline = baseline_path(machine.paths(), "tasks.csv");
    let before = std::fs::read_to_string(&baseline).unwrap();

    std::fs::write(
        machine.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Zebra draft", "initial"),
    )
    .unwrap();
    sync(&machine, Direction::Push, &remote.clone(), &mut remote);
    assert_eq!(
        field(&remote["tasks/tasks.csv"], TASK, "task_name"),
        "Zebra draft"
    );
    assert_eq!(std::fs::read_to_string(&baseline).unwrap(), before);

    std::fs::write(
        machine.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Apple final", "initial"),
    )
    .unwrap();
    let result = sync(&machine, Direction::Pull, &remote.clone(), &mut remote);
    eprintln!("pull result: {result:?}");
    assert_eq!(
        local_field(&machine, "tasks/tasks.csv", TASK, "task_name"),
        "Apple final",
        "the latest saved edit must survive its own earlier upload"
    );
}

#[test]
fn same_day_edits_survive_when_each_edit_finishes_a_full_reconciliation() {
    let temp = tempfile::tempdir().unwrap();
    let mut remote = remote();
    let machine = workspace(temp.path(), "machine-a", &remote);
    sync(&machine, Direction::Both, &remote.clone(), &mut remote);
    for name in ["Zebra draft", "Apple final"] {
        std::fs::write(
            machine.root().join("tasks/tasks.csv"),
            row(TASK, "T1", name, "initial"),
        )
        .unwrap();
        sync(&machine, Direction::Both, &remote.clone(), &mut remote);
        assert_eq!(
            local_field(&machine, "tasks/tasks.csv", TASK, "task_name"),
            name
        );
        assert_eq!(field(&remote["tasks/tasks.csv"], TASK, "task_name"), name);
    }
}

#[test]
#[ignore = "known bug: overlapping remote snapshots allow a stale publisher to erase a peer edit"]
fn two_machines_publishing_disjoint_fields_preserve_both_edits() {
    let temp = tempfile::tempdir().unwrap();
    let mut remote = remote();
    let a = workspace(temp.path(), "machine-a", &remote);
    let b = workspace(temp.path(), "machine-b", &remote);
    sync(&a, Direction::Both, &remote.clone(), &mut remote);
    sync(&b, Direction::Both, &remote.clone(), &mut remote);

    let _a_lock = brain::sync::lock::try_acquire(&a.paths().sync_lock()).unwrap();
    let _b_lock = brain::sync::lock::try_acquire(&b.paths().sync_lock()).unwrap();
    std::fs::write(
        a.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Changed on A", "initial"),
    )
    .unwrap();
    std::fs::write(
        b.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Initial", "Changed on B"),
    )
    .unwrap();

    // Both downloads finish before either upload. No timing or live remote is needed.
    let downloaded_a = remote.clone();
    let downloaded_b = remote.clone();
    sync(&a, Direction::Both, &downloaded_a, &mut remote);
    assert_eq!(
        field(&remote["tasks/tasks.csv"], TASK, "task_name"),
        "Changed on A"
    );
    sync(&b, Direction::Both, &downloaded_b, &mut remote);

    // A later ordinary pull should repair any temporary difference, never erase A.
    sync(&a, Direction::Pull, &remote.clone(), &mut remote);
    sync(&b, Direction::Pull, &remote.clone(), &mut remote);
    assert_eq!(
        field(&remote["tasks/tasks.csv"], TASK, "notes"),
        "Changed on B"
    );
    assert_eq!(
        local_field(&a, "tasks/tasks.csv", TASK, "task_name"),
        "Changed on A",
        "the stale publication must not erase A even after both machines reconcile again"
    );
}

#[test]
fn sequential_machines_merge_disjoint_fields() {
    let temp = tempfile::tempdir().unwrap();
    let mut remote = remote();
    let a = workspace(temp.path(), "machine-a", &remote);
    let b = workspace(temp.path(), "machine-b", &remote);
    sync(&a, Direction::Both, &remote.clone(), &mut remote);
    sync(&b, Direction::Both, &remote.clone(), &mut remote);
    std::fs::write(
        a.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Changed on A", "initial"),
    )
    .unwrap();
    std::fs::write(
        b.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Initial", "Changed on B"),
    )
    .unwrap();
    sync(&a, Direction::Both, &remote.clone(), &mut remote);
    sync(&b, Direction::Both, &remote.clone(), &mut remote);
    sync(&a, Direction::Pull, &remote.clone(), &mut remote);
    assert_eq!(
        field(&remote["tasks/tasks.csv"], TASK, "task_name"),
        "Changed on A"
    );
    assert_eq!(
        local_field(&a, "tasks/tasks.csv", TASK, "notes"),
        "Changed on B"
    );
}

#[test]
#[ignore = "known bug: a direct editor save after the CSV snapshot is overwritten"]
fn editor_save_between_csv_snapshot_and_install_is_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let mut remote = remote();
    let machine = workspace(temp.path(), "machine-a", &remote);
    sync(&machine, Direction::Both, &remote.clone(), &mut remote);
    std::fs::write(
        machine.root().join("tasks/tasks.csv"),
        row(TASK, "T1", "Local task", "initial"),
    )
    .unwrap();
    remote.insert(
        "tasks/habits.csv".into(),
        row(HABIT, "H1", "Remote habit", "initial"),
    );
    let snapshot = remote.clone();
    let mut editor_saved = false;
    let result = sync_csvs_with_transport(
        &machine,
        Direction::Pull,
        |relative| snapshot.get(relative).cloned(),
        |relative, text| {
            if relative == "tasks/tasks.csv" {
                // Tasks publication follows all input reads and precedes habits installation.
                std::fs::write(
                    machine.root().join("tasks/habits.csv"),
                    row(HABIT, "H1", "Habit", "Editor saved this"),
                )
                .unwrap();
                editor_saved = true;
            }
            remote.insert(relative.into(), text.into());
            true
        },
    )
    .unwrap();
    assert!(
        editor_saved,
        "the save must happen at the intended boundary"
    );
    eprintln!("pull result after external save: {result:?}");
    assert_eq!(
        local_field(&machine, "tasks/habits.csv", HABIT, "notes"),
        "Editor saved this"
    );
}
