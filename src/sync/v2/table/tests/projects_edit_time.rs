//! A project's regenerated `tasks` list inside two engines: the engine
//! dates a key edit it captures by the document's modification time, so a
//! list regenerated when the runner starts must not make an older key edit
//! look newer than one another Mac made since. The engines' clocks are
//! later than the wall clock; the file times here are on the wall clock.

use std::time::{Duration, SystemTime};

use brain_sync::testing::MemoryRemote;

use super::super::projects::regenerate_from_disk;
use super::mac::{Mac, pair, settle};
use super::{TASKS, TASKS_PLAIN};

const KITCHEN: &str = "projects/kitchen-garden/.METADATA.json";
const WAIT: Duration = Duration::from_secs(5);

/// A project document with `status` and the listed IDs.
fn document(status: &str, tasks: &[&str]) -> String {
    let tasks: Vec<String> = tasks.iter().map(|id| format!("\"{id}\"")).collect();
    format!(
        "{{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"{status}\",\n  \"tasks\": [{}]\n}}\n",
        tasks.join(", ")
    )
}

/// `secs` seconds before now on the wall clock.
fn ago(secs: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(secs)
}

/// The `status` value `mac` holds.
fn status(mac: &Mac) -> String {
    let file = mac.workspace.read(KITCHEN).expect("the document");
    let value: serde_json::Value = serde_json::from_str(&file).expect("JSON");
    value["status"].as_str().expect("a status").to_owned()
}

/// A joining Mac holds an old document with a stale list and an old status;
/// the store holds a newer status. The join has no common base for a
/// metadata document, so the two are told apart by their times alone.
#[test]
fn a_joining_macs_older_status_loses_to_the_newer_remote_one() {
    let remote = MemoryRemote::new();
    let mut a = Mac::new(&remote, "mac-a");
    a.workspace.write(TASKS, TASKS_PLAIN);
    a.workspace
        .write(KITCHEN, &document("done", &["T1", "T2", "T3"]));
    a.workspace.set_modified(KITCHEN, ago(1_800));
    a.sync();
    let mut b = Mac::new(&remote, "mac-b");
    b.workspace.write(TASKS, TASKS_PLAIN);
    b.workspace
        .write(KITCHEN, &document("in-progress", &["T44"]));
    b.workspace.set_modified(KITCHEN, ago(3_600));

    // B's runner regenerates the lists once its engine has opened.
    let written = regenerate_from_disk(&b.workspace.context, WAIT).expect("the store is free");
    assert_eq!(written, 1);
    b.sync();
    settle(&mut a, &mut b);

    assert_eq!(status(&b), "done");
    assert_eq!(status(&a), "done");
}

/// While B's runner is down, its status is edited and its list goes stale;
/// A edits the status later. B's next start must not date its edit then.
#[test]
fn a_status_edited_while_the_runner_was_down_keeps_its_own_time() {
    let (mut a, mut b) = pair();
    a.workspace
        .write(KITCHEN, &document("in-progress", &["T1", "T2", "T3"]));
    a.workspace.set_modified(KITCHEN, ago(7_200));
    settle(&mut a, &mut b);
    assert_eq!(status(&b), "in-progress");
    b.workspace.write(KITCHEN, &document("paused", &["T44"]));
    b.workspace.set_modified(KITCHEN, ago(3_600));
    a.replace(KITCHEN, "\"in-progress\"", "\"done\"");
    a.workspace.set_modified(KITCHEN, ago(1_800));
    a.sync();

    let written = regenerate_from_disk(&b.workspace.context, WAIT).expect("the store is free");
    assert_eq!(written, 1);
    settle(&mut a, &mut b);

    assert_eq!(status(&b), "done");
    assert_eq!(status(&a), "done");
}
