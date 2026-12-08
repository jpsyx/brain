//! The remote consistency check of `brain sync repair` (plan unit M5.2):
//! a missing object this Mac holds is uploaded again, one nobody here holds
//! is reported, and a missing own head is written again. Each stream's log
//! is listed by a job that never holds a step; a listing that fails to
//! start, to finish or to be read is reported once and tried again.

mod support;

use brain_sync::testing::MemoryRemote;
use brain_sync::{Engine, StreamId, Work};
use support::replica::{LIVENESS, wait_until};
use support::runner::{Space, object_key};

fn settle(engine: &mut Engine) -> brain_sync::StepReport {
    engine
        .run_until_settled(&Work::all(), LIVENESS)
        .expect("the engine settles")
}

fn repair(engine: &mut Engine) -> brain_sync::RepairReport {
    engine.request_repair();
    settle(engine).repaired.expect("a repair report")
}

#[test]
fn a_missing_object_this_mac_holds_is_uploaded_again() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut engine = space.engine(&remote);
    space.write("a.md", "a\n");
    settle(&mut engine);
    let key = object_key("a\n");
    remote.remove(&key);

    let report = repair(&mut engine);

    assert_eq!(report.reuploaded, vec!["a.md".to_owned()]);
    assert_eq!(report.missing.len(), 0);
    assert!(report.gaps.is_empty(), "{:?}", report.gaps);
    assert_eq!(report.objects, 1);
    assert_eq!(remote.object(&key).as_deref(), Some(&b"a\n"[..]));
}

#[test]
fn a_missing_object_nobody_here_holds_is_reported() {
    let remote = MemoryRemote::new();
    let writer = Space::new();
    let mut a = writer.engine(&remote);
    writer.write("a.md", "a\n");
    settle(&mut a);
    remote.remove(&object_key("a\n"));

    let reader = Space::new();
    let mut b = reader.engine(&remote);
    settle(&mut b);
    let report = repair(&mut b);

    assert_eq!(report.missing, vec!["a.md".to_owned()]);
    assert_eq!(report.reuploaded.len(), 0);
    assert!(!reader.path("a.md").exists());
}

#[test]
fn a_missing_own_head_is_written_again() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut engine = space.engine(&remote);
    space.write("a.md", "a\n");
    settle(&mut engine);
    let head = remote
        .keys()
        .into_iter()
        .find(|key| key.starts_with("heads/"))
        .expect("a head");
    remote.remove(&head);

    let report = repair(&mut engine);

    assert!(report.head_rewritten);
    assert!(remote.object(&head).is_some());
}

/// A reader that has read three segments of a writer, then lost the
/// writer's second one from the remote.
fn a_gap(remote: &MemoryRemote) -> (Space, Space, Engine, StreamId) {
    let writer = Space::new();
    let mut a = writer.engine(remote);
    for name in ["a", "b", "c"] {
        writer.write(&format!("{name}.md"), &format!("{name}\n"));
        settle(&mut a);
    }
    let stream = a.ledger().stream();
    let reader = Space::new();
    let mut b = reader.engine(remote);
    settle(&mut b);
    let mut segments: Vec<String> = remote
        .keys()
        .into_iter()
        .filter(|key| key.starts_with(&format!("logs/{stream}/")))
        .collect();
    segments.sort();
    remote.remove(&segments[1]);
    (writer, reader, b, stream)
}

#[test]
fn a_held_repair_listing_never_holds_a_step() {
    let remote = MemoryRemote::new();
    let (_writer, reader, mut b, stream) = a_gap(&remote);
    remote.hold("list:");
    b.request_repair();
    let label = format!("the repair listing of logs/{stream}/");
    wait_until(|| {
        let report = b.step(&Work::all()).expect("a step");
        assert!(
            report.repaired.is_none(),
            "the report waits for the listing"
        );
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label)
    });

    reader.write("x.md", "x\n");
    wait_until(|| {
        let report = b.step(&Work::all()).expect("a step");
        assert!(
            report.repaired.is_none(),
            "the report waits for the listing"
        );
        remote.object(&object_key("x\n")).is_some()
    });

    remote.release("list:");
    let report = settle(&mut b).repaired.expect("a repair report");
    assert_eq!(
        report.gaps,
        vec![format!("stream {stream}: sequences 2 to 2")]
    );
}

/// Repairs `b` after one failure of its listing of `stream`'s log was
/// injected: the failure is the error of one step, naming the log, and the
/// listing runs again and finds the gap.
fn reported_once_then_repaired(b: &mut Engine, stream: StreamId) {
    b.request_repair();
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    let mut errors = Vec::new();
    let mut repaired = None;
    wait_until(|| {
        match b.step(&quiet) {
            Ok(report) => repaired = report.repaired.or_else(|| repaired.take()),
            Err(error) => errors.push(format!("{error:#}")),
        }
        repaired.is_some()
    });
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains(&format!("logs/{stream}/")), "{errors:?}");
    assert_eq!(
        repaired.expect("a report").gaps,
        vec![format!("stream {stream}: sequences 2 to 2")]
    );
}

#[test]
fn a_failed_repair_listing_is_reported_and_tried_again() {
    let remote = MemoryRemote::new();
    let (_writer, _reader, mut b, stream) = a_gap(&remote);
    remote.fail_jobs("list:", 1);
    reported_once_then_repaired(&mut b, stream);
}

#[test]
fn a_repair_listing_that_cannot_start_is_reported_and_tried_again() {
    let remote = MemoryRemote::new();
    let (_writer, _reader, mut b, stream) = a_gap(&remote);
    remote.fail_lists(&format!("logs/{stream}"), 1);
    reported_once_then_repaired(&mut b, stream);
}

#[test]
fn a_repair_listing_whose_names_cannot_be_read_is_reported_and_tried_again() {
    let remote = MemoryRemote::new();
    let (_writer, _reader, mut b, stream) = a_gap(&remote);
    remote.fail_name_reads(1);
    reported_once_then_repaired(&mut b, stream);
}

#[test]
fn a_repair_listing_that_cannot_read_the_generation_starts_on_the_next_step() {
    let remote = MemoryRemote::new();
    let (_writer, _reader, mut b, stream) = a_gap(&remote);
    remote.hold("list:");
    b.request_repair();
    let quiet = Work {
        discover: false,
        ..Work::all()
    };
    b.step(&quiet).expect("the step that lists heads/");
    remote.fail_next(1);
    let error = format!("{:#}", b.step(&quiet).expect_err("no generation"));
    assert!(error.contains(&format!("logs/{stream}/")), "{error}");
    assert!(error.contains("generation"), "{error}");

    let label = format!("the repair listing of logs/{stream}/");
    let report = b.step(&quiet).expect("a step");
    assert!(
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == label),
        "the listing did not fail, so it waits no retry delay"
    );
    remote.release("list:");
    assert_eq!(
        settle(&mut b).repaired.expect("a repair report").gaps,
        vec![format!("stream {stream}: sequences 2 to 2")]
    );
}
