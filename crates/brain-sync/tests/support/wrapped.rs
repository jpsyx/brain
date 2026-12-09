//! A `LineTable` with switches a test flips (plan unit M3.2 review, M3
//! milestone review): busy reads and writes, failed writes, a death before
//! or after the rename, a save between `decide` and the rename, and a count
//! of write calls.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brain_sync::RelPath;
use brain_sync::table::{Cells, TableAdapter, TableError, TableHistory};
use brain_sync::testing::LineTable;

use super::replica::Tables;
use super::tables::{TABLE, rel};

/// Switches for a [`Wrapped`] adapter, shared with the test.
#[derive(Default)]
pub struct Switches {
    /// Reads answer `Busy` this many more times.
    pub read_busy: AtomicUsize,
    /// Writes answer `Busy`, without calling `decide`, this many more times.
    pub write_busy: AtomicUsize,
    /// Writes fail with an I/O error, without calling `decide`, this many
    /// more times.
    pub write_fail: AtomicUsize,
    /// Every call to `write`.
    pub writes: AtomicUsize,
    /// The next write panics after `decide` returns, before the file is
    /// written, as a process that dies there would stop.
    pub die_after_decide: AtomicBool,
    /// The next write panics right after the adapter renamed, before the
    /// engine hears of it.
    pub die_after_write: AtomicBool,
    /// What every `decide` call returned that was an error.
    pub decide_errors: Mutex<Vec<String>>,
    /// The next write saves this text to the file after `decide` returns
    /// and before the adapter renames, as an editor saving then would.
    pub save_after_decide: Mutex<Option<String>>,
}

/// A `LineTable` with [`Switches`].
pub struct Wrapped {
    inner: LineTable,
    switches: Arc<Switches>,
}

/// Adapters made of one [`Wrapped`] plain table on [`TABLE`] sharing
/// `switches`.
pub fn wrapped(switches: &Arc<Switches>) -> Tables {
    wrapped_tables(switches, LineTable::new, &[TABLE])
}

/// Adapters made of one [`Wrapped`] table on each of `paths`, built by
/// `make`, all sharing `switches`.
pub fn wrapped_tables(
    switches: &Arc<Switches>,
    make: fn(RelPath) -> LineTable,
    paths: &'static [&'static str],
) -> Tables {
    let switches = Arc::clone(switches);
    Arc::new(move || {
        paths
            .iter()
            .map(|path| {
                Box::new(Wrapped {
                    inner: make(rel(path)),
                    switches: Arc::clone(&switches),
                }) as Box<dyn TableAdapter>
            })
            .collect()
    })
}

/// Takes one from `counter` when it is above zero.
// TODO(BR-38): `try_update` is the non-deprecated name, but its PR diff is gated behind the
// nightly `atomic_try_update` feature (tracking issue 135894), so it may need a Rust newer than
// the declared `rust-version` 1.85. Decide on the MSRV before switching.
#[allow(deprecated)]
fn take(counter: &AtomicUsize) -> bool {
    counter
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

impl TableAdapter for Wrapped {
    fn claims(&self, path: &RelPath) -> bool {
        self.inner.claims(path)
    }

    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError> {
        if take(&self.switches.read_busy) {
            return Err(TableError::Busy);
        }
        self.inner.read(root, path)
    }

    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError> {
        let switches = &self.switches;
        switches.writes.fetch_add(1, Ordering::SeqCst);
        if take(&switches.write_busy) {
            return Err(TableError::Busy);
        }
        if take(&switches.write_fail) {
            return Err(TableError::Io(std::io::Error::other("the disk is full")));
        }
        let written = self.inner.write(root, path, history, &mut |current| {
            let decided = decide(current);
            if let Err(error) = &decided {
                switches
                    .decide_errors
                    .lock()
                    .expect("the switch lock")
                    .push(format!("{error:?}"));
            }
            let decided = decided?;
            assert!(
                !switches.die_after_decide.swap(false, Ordering::SeqCst),
                "the process dies before the adapter renames"
            );
            let save = switches
                .save_after_decide
                .lock()
                .expect("the switch lock")
                .take();
            if let Some(text) = save {
                fs::write(path.under(root), text).expect("save during the write");
            }
            Ok(decided)
        })?;
        assert!(
            !switches.die_after_write.swap(false, Ordering::SeqCst),
            "the process dies after the adapter renamed"
        );
        Ok(written)
    }
}
