use super::*;
use crate::ownership::model::SessionRole;
use crate::ownership::test_support as owned;

fn finish(work: &mut OwnershipWork, workspace: &Arc<WorkspaceContext>, now: Instant) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while work.maintenance.is_some() {
        work.poll_maintenance(workspace, now, Vec::new);
        assert!(Instant::now() < deadline, "maintenance timed out");
        std::thread::yield_now();
    }
}

fn ready() -> (
    tempfile::TempDir,
    Arc<WorkspaceContext>,
    Ownership,
    OwnershipWork,
    Instant,
) {
    let home = tempfile::tempdir().unwrap();
    let workspace = super::super::test_support::workspace(home.path());
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let mut work = OwnershipWork::recovered_for_test(Some(mine.clone()));
    let now = Instant::now();
    work.poll_maintenance(&workspace, now, Vec::new);
    finish(&mut work, &workspace, now);
    (home, workspace, mine, work, now)
}

#[test]
fn abandonment_wakes_maintenance_and_allows_reuse_before_the_periodic_check() {
    let (home, workspace, mine, mut work, now) = ready();
    let lease = mine
        .claim(owned::identity("canceled", "one", SessionRole::Additional))
        .unwrap();
    drop(lease);
    let next_tick = now + Duration::from_millis(10);

    work.poll_maintenance(&workspace, next_tick, Vec::new);

    assert!(
        work.maintenance.is_some(),
        "cancellation waited for the 30-second check"
    );
    finish(&mut work, &workspace, next_tick);
    let other = owned::ownership(home.path(), "family", true, std::process::id());
    let _reused = other
        .claim(owned::identity("reused", "one", SessionRole::Additional))
        .unwrap();
}

#[test]
fn an_unavailable_abandonment_drain_backs_off_before_retrying() {
    let (home, workspace, mine, mut work, now) = ready();
    let lease = mine
        .claim(owned::identity("canceled", "one", SessionRole::Additional))
        .unwrap();
    drop(lease);
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let next_tick = now + Duration::from_millis(10);
    work.poll_maintenance(&workspace, next_tick, Vec::new);
    assert!(
        work.maintenance.is_some(),
        "cancellation did not wake cleanup"
    );
    finish(&mut work, &workspace, next_tick);
    writer.execute_batch("ROLLBACK").unwrap();

    work.poll_maintenance(&workspace, next_tick + Duration::from_millis(999), || {
        panic!("retry spun")
    });
    assert!(work.maintenance.is_none());
    assert_eq!(
        crate::ownership::schema::Record::open(home.path(), owned::BOOT)
            .unwrap()
            .contents()
            .unwrap()
            .owners
            .len(),
        1,
    );

    let retry = next_tick + Duration::from_secs(1);
    work.poll_maintenance(&workspace, retry, Vec::new);
    assert!(
        work.maintenance.is_some(),
        "cleanup did not retry after backoff"
    );
    finish(&mut work, &workspace, retry);
    assert!(mine.leave().unwrap().is_empty());
}
