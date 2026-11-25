//! Genesis fixtures (plan unit M6.2): a first Mac that starts a genesis,
//! notes mirrored into the in-memory remote's legacy tree, and readers of
//! the genesis progress.

use std::sync::Arc;

use brain_sync::genesis::{self, Progress, Tally};
use brain_sync::remote::Remote;
use brain_sync::table::TableAdapter;
use brain_sync::testing::{LineTable, MemoryRemote};

use super::replica::{Replica, T0, Tables, workspace};
use super::slots::{THRESHOLD, object_key};
use super::tables::{TABLE, rel};

/// A replica on `remote` that starts a genesis, with a 1 KiB threshold and
/// a `LineTable` on [`TABLE`].
pub fn first_mac(remote: Box<dyn Remote>) -> Replica {
    let edit = |config: &mut brain_sync::EngineConfig| {
        config.legacy_reuse = true;
        config.large_threshold = THRESHOLD;
    };
    Replica::build(remote, workspace(1), "hw-a", edit, table())
}

pub fn table() -> Tables {
    Arc::new(|| vec![Box::new(LineTable::new(rel(TABLE))) as Box<dyn TableAdapter>])
}

/// A note of its own content, distinct per `n`.
pub fn note(n: usize) -> (String, String) {
    (
        format!("notes/{n:02}.md"),
        format!("# Note {n}\n\nbody {n}\n"),
    )
}

/// Writes `n` notes into `mac` and the identical files, with hashes, into
/// the legacy tree.
pub fn mirrored_notes(mac: &Replica, remote: &MemoryRemote, n: usize) {
    for index in 0..n {
        let (path, text) = note(index);
        let at = T0 + i64::try_from(index).expect("a small index");
        mac.write(&path, &text, at);
        remote.seed_legacy(&path, text.as_bytes(), at);
    }
}

pub fn progress(mac: &Replica) -> Progress {
    genesis::progress(&mac.dir.path().join("state"))
        .expect("read the progress")
        .expect("a genesis ran")
}

pub const fn tally(files: u64, bytes: u64) -> Tally {
    Tally { files, bytes }
}

pub fn holds(remote: &MemoryRemote, content: &str) -> bool {
    remote.object(&object_key(content)).as_deref() == Some(content.as_bytes())
}
