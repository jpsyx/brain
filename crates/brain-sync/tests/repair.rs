//! The remote consistency check of `brain sync repair` (plan unit M5.2):
//! a missing object this Mac holds is uploaded again, one nobody here holds
//! is reported, and a missing own head is written again.

mod support;

use brain_sync::testing::MemoryRemote;
use brain_sync::{Engine, Work};
use support::replica::LIVENESS;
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
    assert!(report.missing.is_empty());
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
    assert!(report.reuploaded.is_empty());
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
