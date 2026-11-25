//! Ledger identity, schema, registers and stores (plan contracts 5.3, 5.4).

mod documents;
mod genesis;
mod identity;
mod placement;
mod registers;
mod stores;

use std::collections::BTreeMap;

use tempfile::TempDir;

use super::Ledger;
use rusqlite::OptionalExtension;

use crate::model::{Revision, RevisionId, Target, Value, WorkspaceId, seal};
use crate::testing::edit;

const HARDWARE: &str = "hardware-a";

fn workspace() -> WorkspaceId {
    WorkspaceId(uuid::Uuid::from_u128(
        0x3333_3333_3333_4333_8333_3333_3333_3333,
    ))
}

fn open(dir: &TempDir) -> Ledger {
    Ledger::open(&dir.path().join("state"), workspace(), HARDWARE).unwrap()
}

fn fresh() -> (TempDir, Ledger) {
    let dir = TempDir::new().unwrap();
    let ledger = open(&dir);
    (dir, ledger)
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn meta(ledger: &Ledger, key: &str) -> Option<String> {
    ledger
        .conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .unwrap()
}

/// Every row of every table, as debug text, sorted.
fn snapshot(ledger: &Ledger) -> BTreeMap<String, Vec<String>> {
    let conn = &ledger.conn;
    let mut names = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = names
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut out = BTreeMap::new();
    for table in tables {
        let mut statement = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = statement.column_count();
        let mut rows: Vec<String> = statement
            .query_map([], |row| {
                let cells = (0..columns)
                    .map(|index| row.get::<_, rusqlite::types::Value>(index))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{cells:?}"))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort();
        out.insert(table, rows);
    }
    out
}

fn without(
    mut snapshot: BTreeMap<String, Vec<String>>,
    tables: &[&str],
) -> BTreeMap<String, Vec<String>> {
    for table in tables {
        snapshot.remove(*table);
    }
    snapshot
}

/// A local revision on `target` that observes what the ledger shows for it.
fn local(ledger: &Ledger, target: &Target, value: Value, at: i64) -> Revision {
    let shown: Vec<RevisionId> = ledger.shown(target).unwrap().into_iter().collect();
    seal(
        ledger.replica(),
        "member",
        at,
        vec![edit(target.clone(), value, &shown, at)],
    )
    .unwrap()
}
