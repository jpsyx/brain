use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use fs2::FileExt as _;

use super::{AgentGuard, COMMAND, Guards, run_if_asked};
use crate::ownership::schema::ownership_dir;

fn guards(home: &tempfile::TempDir) -> Guards {
    std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
    Guards::new(home.path(), "boot")
}

#[test]
fn a_guard_is_known_by_its_lock_alone() {
    let home = tempfile::tempdir().unwrap();
    let guards = guards(&home);
    assert_eq!(guards.is_held("one"), None, "nothing was started");
    guards.create("one").unwrap();
    assert_eq!(guards.is_held("one"), Some(false));
    let held = std::fs::File::open(guards.lock("one")).unwrap();
    held.lock_exclusive().unwrap();
    assert_eq!(guards.is_held("one"), Some(true));
    drop(held);
    // A process that another test starts at this moment has the file open too,
    // until it runs its own program.
    let deadline = Instant::now() + Duration::from_secs(5);
    while guards.is_held("one") == Some(true) && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert_eq!(guards.is_held("one"), Some(false));
    // A link could point at a lock that somebody else holds.
    std::os::unix::fs::symlink(guards.lock("one"), guards.lock("two")).unwrap();
    assert_eq!(guards.is_held("two"), None);
}

#[test]
fn a_stop_request_can_be_repeated_and_leaves_with_the_launch() {
    let home = tempfile::tempdir().unwrap();
    let guards = guards(&home);
    guards.create("one").unwrap();
    assert!(guards.create("one").is_err(), "a launch has one guard");
    guards.request_stop("one").unwrap();
    guards.request_stop("one").unwrap();
    assert!(guards.stop("one").exists());
    guards.remove("one");
    assert!(!guards.stop("one").exists() && !guards.lock("one").exists());
}

#[test]
fn a_lost_directory_does_not_come_back_for_a_guard() {
    let home = tempfile::tempdir().unwrap();
    assert!(Guards::new(home.path(), "boot").create("one").is_err());
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn only_the_guard_command_runs_a_guard() {
    let guard = AgentGuard {
        program: "/bin/brain".into(),
        lock: "/lock".into(),
        live: "/live".into(),
    };
    let arguments = guard.arguments("exec claude 'a b'");
    let expected = [
        COMMAND,
        "/lock",
        "/live",
        "/bin/sh",
        "-c",
        "exec claude 'a b'",
    ];
    assert_eq!(arguments, expected);
    let run = |words: &[&str]| run_if_asked(words.iter().map(Into::into));
    assert_eq!(run(&["brain"]), None);
    assert_eq!(run(&["brain", "tasks", COMMAND]), None);
    assert_eq!(run(&["brain", COMMAND]), Some(125));
}

#[test]
fn guard_directory_and_files_are_owner_only_and_refuse_links_or_bad_nonces() {
    let home = tempfile::tempdir().unwrap();
    let guards = guards(&home);
    guards.create("one").unwrap();
    guards.request_stop("one").unwrap();

    let dir_mode = std::fs::symlink_metadata(guards.lock("one").parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    for path in [guards.lock("one"), guards.stop("one")] {
        let mode = std::fs::symlink_metadata(&path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    for invalid in ["", ".", "..", "a/b"] {
        assert!(guards.create(invalid).is_err(), "{invalid:?}");
        assert!(guards.request_stop(invalid).is_err(), "{invalid:?}");
        assert_eq!(guards.is_held(invalid), None, "{invalid:?}");
    }

    // A directory at a lock path is not a guard lock.
    std::fs::create_dir(guards.lock("dir")).unwrap();
    assert_eq!(guards.is_held("dir"), None);

    // A symlink at a stop path must not count as a valid stop file.
    std::os::unix::fs::symlink(guards.lock("one"), guards.stop("two")).unwrap();
    assert!(guards.request_stop("two").is_err());

    // A symlinked guards directory is refused.
    let other_home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ownership_dir(other_home.path())).unwrap();
    let decoy = other_home.path().join("decoy");
    std::fs::create_dir(&decoy).unwrap();
    let linked_guards = Guards::new(other_home.path(), "boot");
    std::os::unix::fs::symlink(&decoy, linked_guards.lock("one").parent().unwrap()).unwrap();
    assert!(linked_guards.create("one").is_err());
    assert!(linked_guards.request_stop("one").is_err());
    assert_eq!(linked_guards.is_held("one"), None);

    // A symlinked ownership directory is refused too.
    let link_parent_home = tempfile::tempdir().unwrap();
    let parent_decoy = link_parent_home.path().join("decoy-ownership");
    std::fs::create_dir(&parent_decoy).unwrap();
    let parent_dir = ownership_dir(link_parent_home.path());
    std::fs::create_dir_all(parent_dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&parent_decoy, &parent_dir).unwrap();
    let parent_linked = Guards::new(link_parent_home.path(), "boot");
    assert!(parent_linked.create("one").is_err());
    assert_eq!(parent_linked.is_held("one"), None);

    // A hardlinked lock file is refused.
    std::fs::hard_link(guards.lock("one"), guards.lock("hard")).unwrap();
    assert_eq!(guards.is_held("hard"), None);
}
