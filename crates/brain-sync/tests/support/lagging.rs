//! A reader that lags further behind a writer than the writer's head lists,
//! for the catch-up tests (M7.5, M7.6).

use brain_sync::testing::MemoryRemote;
use brain_sync::{StreamId, Work};

use super::replica::{Replica, T0, workspace};

pub fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

/// A writer with 70 segments, whose head lists the newest 64 only.
pub fn far_ahead(remote: &MemoryRemote, hardware: &str) -> Replica {
    let mut writer = replica(remote, hardware);
    for n in 0..70 {
        writer.write(&format!("n{n:02}.md"), &format!("{n}\n"), T0);
        writer.sync();
    }
    writer
}

/// A replica on `remote` that has published `path`.
pub fn published(remote: &MemoryRemote, hardware: &str, path: &str) -> Replica {
    let mut writer = replica(remote, hardware);
    writer.write(path, &format!("{path}\n"), T0);
    writer.sync();
    writer
}

pub fn cursor(reader: &Replica, stream: StreamId) -> u64 {
    reader
        .engine
        .ledger()
        .cursor(stream)
        .expect("read a cursor")
        .map_or(0, |cursor| cursor.seq)
}

/// The label of the listing of `stream`'s log in progress reports.
pub fn listing_label(stream: StreamId) -> String {
    format!("the listing of logs/{stream}/")
}

/// The work of a step that asks for no discover cycle.
pub fn quiet() -> Work {
    Work {
        discover: false,
        ..Work::all()
    }
}
