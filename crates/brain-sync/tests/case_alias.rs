//! A remote path whose folder differs from a local folder only by case
//! (final branch review, I6). On a case-insensitive volume `Projects/a.md`
//! and `projects/a.md` are one file, so installing one over the other, or
//! recording the local file under the remote's spelling, would mix two
//! paths. Tests wait for conditions, never for time.

mod support;

use std::fs;
use std::path::Path;

use brain_sync::ledger::PendingKind;
use brain_sync::testing::MemoryRemote;
use support::replica::T0;
use support::slots::{self, published, stream};

fn case_insensitive(dir: &Path) -> bool {
    let probe = dir.join("Case-Probe");
    fs::write(&probe, "x").expect("a probe file");
    let insensitive = dir.join("case-probe").exists();
    fs::remove_file(&probe).expect("remove the probe");
    insensitive
}

#[test]
fn a_folder_differing_only_by_case_is_unsupported_and_records_nothing() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    let mut b = slots::replica(&remote, "hw-b");
    if !case_insensitive(&b.root()) {
        eprintln!("skipping: the temporary directory's volume is case-sensitive");
        return;
    }
    a.write("Projects/a.md", "Y\n", T0);
    a.sync();
    b.write("projects/a.md", "X\n", T0 + 5);

    b.sync();

    let rows = b.engine.pending().unwrap();
    let row = rows
        .iter()
        .find(|row| row.path == "Projects/a.md")
        .unwrap_or_else(|| panic!("no row for Projects/a.md: {rows:?}"));
    assert_eq!(row.kind, PendingKind::Unsupported);
    assert!(row.detail.contains("projects"), "{}", row.detail);
    let recorded: Vec<String> = published(&remote, stream(&b))
        .into_iter()
        .flat_map(|(_, paths)| paths)
        .collect();
    assert!(
        !recorded.iter().any(|path| path == "Projects/a.md"),
        "{recorded:?}"
    );
    assert_eq!(
        fs::read_to_string(b.root().join("projects/a.md")).unwrap(),
        "X\n"
    );
}
