//! `brain check`'s preview (plan unit M5.2): a stat-only walk against the
//! read-only ledger names what would publish and what would apply, and
//! changes nothing.

mod support;

use std::fs;

use brain_sync::preview::preview;
use brain_sync::testing::MemoryRemote;
use brain_sync::{Capture, Work};
use support::replica::LIVENESS;
use support::runner::Space;

#[test]
fn the_preview_names_edits_new_and_gone_files_and_incoming_changes() {
    let remote = MemoryRemote::new();
    let mine = Space::new();
    let mut engine = mine.engine(&remote);
    mine.write("kept.md", "kept\n");
    mine.write("edited.md", "before\n");
    mine.write("removed.md", "removed\n");
    engine.run_until_settled(&Work::all(), LIVENESS).unwrap();

    let theirs = Space::new();
    let mut other = theirs.engine(&remote);
    theirs.write("incoming.md", "from the other Mac\n");
    other.run_until_settled(&Work::all(), LIVENESS).unwrap();
    let discover_only = Work {
        capture: Capture::None,
        publish: false,
        discover: true,
        materialize: false,
        confirm_deletes: false,
    };
    engine.run_until_settled(&discover_only, LIVENESS).unwrap();
    drop(engine);

    mine.write("edited.md", "after, longer\n");
    mine.write("new.md", "new\n");
    fs::remove_file(mine.path("removed.md")).unwrap();
    let ledger = mine.state().join("ledger.db");
    let before = fs::read(&ledger).unwrap();

    let found = preview(&mine.config, &[]).unwrap();

    assert!(found.prepared);
    assert_eq!(found.publish, ["edited.md", "new.md"]);
    assert_eq!(found.gone, ["removed.md"]);
    assert_eq!(found.apply, ["incoming.md"]);
    assert_eq!(
        fs::read(&ledger).unwrap(),
        before,
        "the ledger is unchanged"
    );
}
