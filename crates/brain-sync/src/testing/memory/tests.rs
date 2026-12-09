//! Tests of the in-memory remote.

use std::fs;

use super::*;

fn staged(dir: &Path, content: &str) -> std::path::PathBuf {
    let path = dir.join("src.txt");
    fs::write(&path, content).expect("write a source file");
    path
}

#[test]
fn a_held_job_stays_running_until_released() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.hold("objects/");
    let src = staged(scratch.path(), "held");
    let id = remote
        .start_put(&src, "objects/aa/held", PutMode::Immutable)
        .expect("start");
    for _ in 0..3 {
        assert!(matches!(remote.job(id), Ok(JobState::Running { .. })));
    }
    assert!(remote.stat("objects/aa/held").expect("stat").is_none());
    remote.release("objects/");
    assert_eq!(remote.job(id), Ok(JobState::Done));
    assert_eq!(remote.keys(), vec!["objects/aa/held".to_owned()]);
}

#[test]
fn an_unheld_job_finishes_on_the_first_poll() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.hold("objects/");
    let src = staged(scratch.path(), "free");
    let id = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("start");
    assert_eq!(remote.job(id), Ok(JobState::Done));
}

#[test]
fn fail_next_makes_calls_unavailable_then_recovers() {
    let remote = MemoryRemote::new();
    remote.fail_next(2);
    assert!(matches!(
        remote.list("heads"),
        Err(RemoteError::Unavailable(_))
    ));
    assert!(matches!(
        remote.stat("format.json"),
        Err(RemoteError::Unavailable(_))
    ));
    assert_eq!(remote.list("heads"), Ok(Vec::new()));
}

#[test]
fn clones_share_one_store_and_count_operations() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    let other = remote.clone();
    let src = staged(scratch.path(), "shared");
    let id = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("put");
    assert_eq!(remote.job(id), Ok(JobState::Done));
    let id = other
        .start_get("heads/h.json", &scratch.path().join("out"))
        .expect("get");
    assert_eq!(other.job(id), Ok(JobState::Done));
    other.list("heads").expect("list");
    assert_eq!(
        fs::read_to_string(scratch.path().join("out")).expect("read"),
        "shared"
    );
    assert_eq!(
        remote.counts(),
        Counts {
            puts: 1,
            gets: 1,
            lists: 1,
            ..Counts::default()
        }
    );
}

#[test]
fn set_mod_time_reaches_stat_and_downloads() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    let src = staged(scratch.path(), "timed");
    let id = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("put");
    assert_eq!(remote.job(id), Ok(JobState::Done));
    remote.set_mod_time("heads/h.json", 1_763_500_000_123);
    let entry = remote.stat("heads/h.json").expect("stat").expect("present");
    assert_eq!(entry.mod_time_ms, 1_763_500_000_123);
    let dest = scratch.path().join("out");
    let id = remote.start_get("heads/h.json", &dest).expect("get");
    assert_eq!(remote.job(id), Ok(JobState::Done));
    let modified = fs::metadata(&dest)
        .and_then(|m| m.modified())
        .expect("mtime");
    assert_eq!(super::store::mtime_ms(modified), 1_763_500_000_123);
}

#[test]
fn a_cancelled_job_fails_and_writes_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.hold("heads/");
    let src = staged(scratch.path(), "never");
    let id = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("put");
    remote.cancel(id).expect("cancel");
    remote.release("heads/");
    assert!(matches!(remote.job(id), Ok(JobState::Failed(_))));
    assert_eq!(remote.keys().len(), 0);
}

#[test]
fn a_bumped_generation_loses_every_job() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.hold("heads/");
    let before = remote.generation().expect("generation");
    let src = staged(scratch.path(), "lost");
    let id = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("put");
    remote.bump_generation();
    remote.release("heads/");
    assert_ne!(remote.generation().expect("generation"), before);
    assert_eq!(
        remote.job(id),
        Ok(JobState::Failed("unknown job".to_owned()))
    );
    assert_eq!(remote.keys().len(), 0);
}

#[test]
fn fail_jobs_fails_the_next_matching_jobs_only() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.fail_jobs("objects/aa/", 1);
    let src = staged(scratch.path(), "bytes");
    let other = remote
        .start_put(&src, "objects/bb/x", PutMode::Immutable)
        .expect("put");
    assert_eq!(remote.job(other), Ok(JobState::Done));
    let failing = remote
        .start_put(&src, "objects/aa/x", PutMode::Immutable)
        .expect("put");
    assert!(matches!(remote.job(failing), Ok(JobState::Failed(_))));
    let again = remote
        .start_put(&src, "objects/aa/x", PutMode::Immutable)
        .expect("put");
    assert_eq!(remote.job(again), Ok(JobState::Done));
    assert_eq!(
        remote.keys(),
        vec!["objects/aa/x".to_owned(), "objects/bb/x".to_owned()]
    );
}

#[test]
fn fail_jobs_with_zero_ends_an_earlier_injection() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.fail_jobs("objects/", u32::MAX);
    remote.fail_jobs("objects/", 0);
    let src = staged(scratch.path(), "bytes");
    let id = remote
        .start_put(&src, "objects/aa/x", PutMode::Immutable)
        .expect("put");
    assert_eq!(remote.job(id), Ok(JobState::Done));
}

#[test]
fn corrupt_next_get_spoils_one_matching_download_per_call() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    let src = staged(scratch.path(), "intact");
    for key in ["objects/aa/x", "heads/h.json"] {
        let id = remote
            .start_put(&src, key, PutMode::Overwrite)
            .expect("put");
        assert_eq!(remote.job(id), Ok(JobState::Done));
    }
    remote.corrupt_next_get("objects/");
    let get = |key: &str| {
        let dest = scratch.path().join("out");
        let id = remote.start_get(key, &dest).expect("get");
        assert_eq!(remote.job(id), Ok(JobState::Done));
        fs::read(&dest).expect("read")
    };
    assert_eq!(get("heads/h.json"), b"intact");
    let spoiled = get("objects/aa/x");
    assert_ne!(spoiled, b"intact");
    assert_eq!(spoiled.len(), b"intact".len());
    assert_eq!(get("objects/aa/x"), b"intact");
}

#[test]
fn remove_drops_an_object_without_counting_a_call() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    let src = staged(scratch.path(), "gone");
    let id = remote
        .start_put(&src, "objects/aa/x", PutMode::Immutable)
        .expect("put");
    assert_eq!(remote.job(id), Ok(JobState::Done));
    remote.fail_next(1);
    remote.remove("objects/aa/x");
    assert_eq!(remote.keys().len(), 0);
    assert!(remote.list("objects/aa").is_err(), "the failure is kept");
}

#[test]
fn an_unknown_job_has_failed() {
    let remote = MemoryRemote::new();
    assert_eq!(
        remote.job(JobId(99)),
        Ok(JobState::Failed("unknown job".to_owned()))
    );
}

#[test]
fn fail_polls_fails_the_polls_of_matching_jobs_while_they_go_on() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    let src = staged(scratch.path(), "polled");
    let head = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("put");
    let object = remote
        .start_put(&src, "objects/aa/x", PutMode::Immutable)
        .expect("put");
    remote.fail_polls("heads/", 1, RemoteError::Other("boom".to_owned()));
    assert_eq!(remote.job(object), Ok(JobState::Done), "another prefix");
    assert_eq!(remote.job(head), Err(RemoteError::Other("boom".to_owned())));
    assert!(remote.keys().iter().all(|key| key != "heads/h.json"));
    assert_eq!(remote.job(head), Ok(JobState::Done));
}

#[test]
fn fail_cancels_leaves_the_job_running_then_recovers() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.hold("heads/");
    let src = staged(scratch.path(), "held");
    let id = remote
        .start_put(&src, "heads/h.json", PutMode::Overwrite)
        .expect("put");
    remote.fail_cancels(1);
    assert!(matches!(
        remote.cancel(id),
        Err(RemoteError::Unavailable(_))
    ));
    assert!(matches!(remote.job(id), Ok(JobState::Running { .. })));
    assert_eq!(remote.cancel(id), Ok(()));
    remote.release("heads/");
    assert_eq!(remote.job(id), Ok(JobState::Failed("cancelled".to_owned())));
    assert_eq!(remote.keys().len(), 0);
}

#[test]
fn run_jobs_finishes_unpolled_jobs_but_not_held_or_cancelled_ones() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    let src = staged(scratch.path(), "ran");
    let start = |key: &str| {
        remote
            .start_put(&src, key, PutMode::Overwrite)
            .expect("put")
    };
    start("heads/a.json");
    let cancelled = start("heads/b.json");
    remote.hold("objects/");
    let held = start("objects/aa/x");
    remote.cancel(cancelled).expect("cancel");
    remote.run_jobs();
    assert_eq!(remote.keys(), vec!["heads/a.json".to_owned()]);
    assert!(matches!(remote.job(held), Ok(JobState::Running { .. })));
}

#[test]
fn a_delayed_stop_lets_the_job_go_on_until_end_stops() {
    let scratch = tempfile::tempdir().expect("scratch");
    let remote = MemoryRemote::new();
    remote.delay_stops(true);
    remote.hold("heads/");
    let src = staged(scratch.path(), "late");
    let start = |key: &str| {
        remote
            .start_put(&src, key, PutMode::Overwrite)
            .expect("put")
    };
    let ended = start("heads/a.json");
    let landed = start("heads/b.json");
    assert_eq!(remote.cancel(ended), Ok(()));
    assert_eq!(remote.cancel(landed), Ok(()));
    assert!(matches!(remote.job(ended), Ok(JobState::Running { .. })));
    remote.release("heads/");
    assert_eq!(remote.job(landed), Ok(JobState::Done), "it may still land");
    remote.end_stops();
    assert_eq!(
        remote.job(ended),
        Ok(JobState::Failed("cancelled".to_owned()))
    );
    assert_eq!(remote.keys(), vec!["heads/b.json".to_owned()]);
}
