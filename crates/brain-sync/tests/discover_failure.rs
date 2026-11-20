//! A failed discover does not fail the pass (M4 review backlog, fixed in
//! M5.2): a listing error ends the discover cycle, publishing goes on, the
//! requests that asked for a discover fail and are served once a later check
//! succeeds, and only the poll backs off.

mod support;

use brain_sync::Work;
use brain_sync::client::{self, RequestArgs, RequestKind, RequestOutcome, hold_open, stop_runner};
use brain_sync::runner::ExitReason;
use brain_sync::testing::MemoryRemote;
use support::replica::{LIVENESS, wait_until};
use support::runner::{Space, object_key};

#[test]
fn a_failed_heads_listing_does_not_fail_the_step_or_its_publish() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut engine = space.engine(&remote);
    engine
        .run_until_settled(&Work::all(), LIVENESS)
        .expect("first contact");

    space.write("a.md", "a\n");
    remote.fail_lists("heads", 1);
    let mut errors = Vec::new();
    wait_until(|| {
        let report = engine.step(&Work::all()).expect("the step does not fail");
        errors.extend(report.discover_error);
        report.settled
    });

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("injected"), "{errors:?}");
    assert!(remote.object(&object_key("a\n")).is_some());
}

#[test]
fn a_discover_failure_fails_only_the_requests_that_asked_for_it() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let first = space.start(&remote);
    let contact = space.enqueue(RequestKind::Sync, &RequestArgs::default());
    space.wait_done(contact);
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(first.join().unwrap(), ExitReason::Stopped);

    space.write("a.md", "a\n");
    remote.fail_lists("heads", u32::MAX);
    let sync = space.enqueue(RequestKind::Sync, &RequestArgs::default());
    let publish = space.enqueue(RequestKind::Publish, &RequestArgs::default());
    let _lease = hold_open(space.state()).unwrap();
    let running = space.start(&remote);

    space.wait_done(publish);
    let row = space.board().request(publish.0).unwrap().unwrap();
    assert_eq!(row.outcome.as_deref(), Some("done"));
    assert!(remote.object(&object_key("a\n")).is_some());
    let outcome = client::wait(space.state(), sync, LIVENESS, &mut |_| {}).unwrap();
    let RequestOutcome::Failed(text) = outcome else {
        panic!("expected the sync to fail, got {outcome:?}");
    };
    assert!(text.contains("injected"), "{text}");

    space.write("b.md", "b\n");
    let later = space.enqueue(RequestKind::Publish, &RequestArgs::default());
    space.wait_done(later);
    assert!(
        remote.object(&object_key("b\n")).is_some(),
        "publishing is not throttled by the failing poll"
    );

    remote.fail_lists("heads", 0);
    space.wait_done(sync);
    assert_eq!(
        client::wait(space.state(), sync, LIVENESS, &mut |_| {}).unwrap(),
        RequestOutcome::Done
    );
    stop_runner(space.state(), LIVENESS).unwrap();
    assert_eq!(running.join().unwrap(), ExitReason::Stopped);
}
