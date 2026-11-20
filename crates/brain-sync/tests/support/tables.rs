//! Table fixtures (plan unit M3.2): replicas with a `LineTable` on
//! `data/table.txt`, readers for its cells, the revisions in the remote, and
//! two small adapters: one that records what `TableHistory` returns, and one
//! whose cells are `Meta` keys.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brain_sync::model::decode_line;
use brain_sync::table::{Cells, TableAdapter, TableError, TableHistory};
use brain_sync::testing::{LineTable, MemoryRemote};
use brain_sync::{Candidate, RelPath, Revision, RevisionId, Target, Value};

use super::replica::{Replica, Tables, workspace};
use super::streams::memory_segments;

/// The table every test replica claims.
pub const TABLE: &str = "data/table.txt";

#[must_use]
pub fn rel(path: &str) -> RelPath {
    RelPath::new(path).expect("a valid test path")
}

/// A replica on `remote` whose adapters `tables` makes.
pub fn replica(remote: &MemoryRemote, hardware: &str, tables: Tables) -> Replica {
    Replica::with_tables(Box::new(remote.clone()), workspace(1), hardware, tables)
}

/// A replica with a plain `LineTable` on [`TABLE`].
pub fn plain(remote: &MemoryRemote, hardware: &str) -> Replica {
    replica(remote, hardware, line(LineTable::new))
}

/// Adapters made of one `LineTable` on [`TABLE`], built by `make`.
pub fn line(make: fn(RelPath) -> LineTable) -> Tables {
    Arc::new(move || vec![Box::new(make(rel(TABLE))) as Box<dyn TableAdapter>])
}

/// A table file from `(row, field, value)` lines; an empty field is the
/// row's own line.
#[must_use]
pub fn table(lines: &[(&str, &str, &str)]) -> String {
    lines
        .iter()
        .flat_map(|(row, field, value)| [*row, "\t", field, "\t", value, "\n"])
        .collect()
}

/// The two-row table most tests start from, its lines in the order a
/// replica writes a new table in.
#[must_use]
pub fn base() -> String {
    table(&[
        ("r1", "", ""),
        ("r1", "code", "x"),
        ("r1", "name", "alpha"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ])
}

/// The table's field values by `(row, field)`, ignoring line order. Empty
/// when the file is absent.
#[must_use]
pub fn fields(replica: &Replica) -> BTreeMap<(String, String), String> {
    let text = replica.read(TABLE).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (row, field, value) = (parts.next()?, parts.next()?, parts.next()?);
            (!field.is_empty()).then(|| ((row.to_owned(), field.to_owned()), value.to_owned()))
        })
        .collect()
}

/// The row names the table holds.
#[must_use]
pub fn rows(replica: &Replica) -> BTreeSet<String> {
    let text = replica.read(TABLE).unwrap_or_default();
    text.lines()
        .filter(|line| line.ends_with("\t\t"))
        .map(|line| line.trim_end_matches('\t').to_owned())
        .collect()
}

#[must_use]
pub fn field(row: &str, name: &str) -> Target {
    Target::Field {
        table: rel(TABLE),
        row: row.to_owned(),
        field: name.to_owned(),
    }
}

#[must_use]
pub fn row(name: &str) -> Target {
    Target::Row {
        table: rel(TABLE),
        row: name.to_owned(),
    }
}

#[must_use]
pub fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

pub fn candidates(replica: &Replica, target: &Target) -> Vec<Candidate> {
    replica
        .engine
        .ledger()
        .candidates(target)
        .expect("read the candidates")
}

/// Every revision in the remote's logs, by id.
#[must_use]
pub fn revisions(remote: &MemoryRemote) -> BTreeMap<RevisionId, Revision> {
    let mut out = BTreeMap::new();
    for bytes in memory_segments(remote).values() {
        let text = std::str::from_utf8(bytes).expect("a UTF-8 segment");
        for line in text.lines() {
            let (revision, _) = decode_line(line).expect("a readable line");
            out.insert(revision.id, revision);
        }
    }
    out
}

/// The revisions in the remote that `before` lacks.
#[must_use]
pub fn new_revisions(
    remote: &MemoryRemote,
    before: &BTreeMap<RevisionId, Revision>,
) -> Vec<Revision> {
    revisions(remote)
        .into_iter()
        .filter(|(id, _)| !before.contains_key(id))
        .map(|(_, revision)| revision)
        .collect()
}

/// A `LineTable` that records what `history.texts(field)` returned on its
/// last write.
pub struct Probe {
    inner: LineTable,
    field: String,
    pub seen: Arc<Mutex<Vec<String>>>,
}

impl Probe {
    pub fn new(field: &str) -> Self {
        Self {
            inner: LineTable::new(rel(TABLE)),
            field: field.to_owned(),
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl TableAdapter for Probe {
    fn claims(&self, path: &RelPath) -> bool {
        self.inner.claims(path)
    }

    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError> {
        self.inner.read(root, path)
    }

    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError> {
        let written = self.inner.write(root, path, history, decide)?;
        *self.seen.lock().expect("the probe lock") = history.texts(&self.field);
        Ok(written)
    }
}

/// The key file every `KeyTable` claims.
pub const KEYS: &str = "meta/doc.kv";

/// A document of `key=value` lines whose cells are `Meta` keys. Writing
/// keeps the order of existing lines and appends new keys.
pub struct KeyTable;

impl KeyTable {
    fn parse(text: &str) -> Result<Vec<(String, String)>, TableError> {
        text.lines()
            .map(|line| {
                line.split_once('=')
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .ok_or_else(|| TableError::Invalid(format!("not key=value: {line:?}")))
            })
            .collect()
    }

    fn cells(lines: &[(String, String)]) -> Cells {
        lines
            .iter()
            .map(|(key, value)| {
                (
                    Target::Meta {
                        path: rel(KEYS),
                        key: key.clone(),
                    },
                    Value::Text(value.clone()),
                )
            })
            .collect()
    }
}

impl TableAdapter for KeyTable {
    fn claims(&self, path: &RelPath) -> bool {
        path.as_str() == KEYS
    }

    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError> {
        match fs::read_to_string(path.under(root)) {
            Ok(text) => Ok(Some(Self::cells(&Self::parse(&text)?))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(TableError::Io(error)),
        }
    }

    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        _history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError> {
        let full = path.under(root);
        let lines = match fs::read_to_string(&full) {
            Ok(text) => Self::parse(&text)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(TableError::Io(error)),
        };
        let current = Self::cells(&lines);
        let wanted = decide(&current)?;
        if wanted == current {
            return Ok(current);
        }
        let value = |key: &str| {
            wanted.get(&Target::Meta {
                path: rel(KEYS),
                key: key.to_owned(),
            })
        };
        let mut out: Vec<(String, String)> = Vec::new();
        for (key, _) in &lines {
            if let Some(Value::Text(text)) = value(key) {
                out.push((key.clone(), text.clone()));
            }
        }
        for (target, cell) in &wanted {
            if let (Target::Meta { key, .. }, Value::Text(text)) = (target, cell) {
                if !out.iter().any(|(known, _)| known == key) {
                    out.push((key.clone(), text.clone()));
                }
            }
        }
        if out.is_empty() {
            fs::remove_file(&full).map_err(TableError::Io)?;
        } else {
            fs::create_dir_all(full.parent().expect("a parent")).map_err(TableError::Io)?;
            let body: String = out
                .iter()
                .flat_map(|(key, text)| [key.as_str(), "=", text, "\n"])
                .collect();
            fs::write(&full, body).map_err(TableError::Io)?;
        }
        Ok(Self::cells(&out))
    }
}

/// Switches for a [`Wrapped`] adapter, shared with the test.
#[derive(Default)]
pub struct Switches {
    /// Reads answer `Busy` this many more times.
    pub read_busy: AtomicUsize,
    /// Writes answer `Busy`, without calling `decide`, this many more times.
    pub write_busy: AtomicUsize,
    /// The next write panics after `decide` returns, before the file is
    /// written, as a process that dies there would stop.
    pub die_after_decide: AtomicBool,
    /// What every `decide` call returned that was an error.
    pub decide_errors: Mutex<Vec<String>>,
    /// The next write saves this text to the file after `decide` returns
    /// and before the adapter renames, as an editor saving then would.
    pub save_after_decide: Mutex<Option<String>>,
}

/// A `LineTable` on [`TABLE`] with [`Switches`].
pub struct Wrapped {
    inner: LineTable,
    switches: Arc<Switches>,
}

/// Adapters made of one [`Wrapped`] table sharing `switches`.
pub fn wrapped(switches: &Arc<Switches>) -> Tables {
    let switches = Arc::clone(switches);
    Arc::new(move || {
        vec![Box::new(Wrapped {
            inner: LineTable::new(rel(TABLE)),
            switches: Arc::clone(&switches),
        }) as Box<dyn TableAdapter>]
    })
}

/// Takes one from `counter` when it is above zero.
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
        if take(&self.switches.write_busy) {
            return Err(TableError::Busy);
        }
        let switches = &self.switches;
        self.inner.write(root, path, history, &mut |current| {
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
        })
    }
}
