//! Known history: every revision and every mutation, indexed by target and by
//! owning document.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, params};

use super::Ledger;
use super::registers::{CANDIDATES, read_candidate};
use super::sql::{parse_target, parse_value, value_text};
use crate::model::{RelPath, Revision, RevisionId, Target, Value, decode_content, encode_content};
use crate::register::Candidate;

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

    /// The id of every known revision, local or discovered, sorted.
    pub fn revision_ids(&self) -> anyhow::Result<Vec<RevisionId>> {
        let mut statement = self.conn.prepare("SELECT id FROM revisions ORDER BY id")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every candidate of every target of the document at `doc`, by target.
    pub fn doc_candidates(
        &self,
        doc: &RelPath,
    ) -> anyhow::Result<BTreeMap<Target, Vec<Candidate>>> {
        let mut statement = self.conn.prepare_cached(&format!(
            "{CANDIDATES} WHERE c.doc = ?1 ORDER BY c.target, m.rev"
        ))?;
        let mut out: BTreeMap<Target, Vec<Candidate>> = BTreeMap::new();
        for row in statement.query_map([doc.as_str()], read_candidate)? {
            let (target, candidate) = row?;
            out.entry(target).or_default().push(candidate);
        }
        Ok(out)
    }

    /// Every text value any known mutation of the document at `doc` holds,
    /// by field name (`TableHistory`).
    pub fn doc_texts(
        &self,
        doc: &RelPath,
    ) -> anyhow::Result<BTreeMap<String, BTreeSet<String>>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT target, value FROM mutations WHERE doc = ?1")?;
        let rows = statement.query_map([doc.as_str()], |row| {
            Ok((
                parse_target(&row.get::<_, String>(0)?)?,
                parse_value(&row.get::<_, String>(1)?)?,
            ))
        })?;
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for row in rows {
            if let (Target::Field { field, .. }, Value::Text(text)) = row? {
                out.entry(field).or_default().insert(text);
            }
        }
        Ok(out)
    }
}
