//! Known history: every revision and every mutation, indexed by target and by
//! owning document.

use rusqlite::{Connection, OptionalExtension, params};

use super::Ledger;
use super::sql::value_text;
use crate::model::{Revision, RevisionId, decode_content, encode_content};

/// Stores a revision and its mutations. Returns false, writing nothing, when
/// the revision is already known.
pub(super) fn record(conn: &Connection, revision: &Revision) -> anyhow::Result<bool> {
    let body = encode_content(revision)?;
    let inserted = conn.execute(
        "INSERT OR IGNORE INTO revisions (id, replica, at, actor, body) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![revision.id, revision.replica, revision.at, revision.actor, body],
    )?;
    if inserted == 0 {
        return Ok(false);
    }
    let mut insert = conn.prepare_cached(
        "INSERT INTO mutations (target, rev, doc, replica, at, value, mtime_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for mutation in &revision.mutations {
        insert.execute(params![
            mutation.target.key(),
            revision.id,
            mutation.target.doc().map(crate::model::RelPath::as_str),
            revision.replica,
            mutation.at,
            value_text(&mutation.value)?,
            mutation.mtime_ms,
        ])?;
    }
    Ok(true)
}

impl Ledger {
    /// A known revision, read back from its stored content.
    pub fn revision(&self, id: RevisionId) -> anyhow::Result<Option<Revision>> {
        let body: Option<String> = self
            .conn
            .query_row("SELECT body FROM revisions WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(body.map(|body| decode_content(&body, id)).transpose()?)
    }
}
