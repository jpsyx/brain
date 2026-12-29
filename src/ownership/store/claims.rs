//! The `claims` table: one conversation, one launch.

use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};

use super::now;
use crate::ownership::model::{LaunchRow, NativeConversation, Owner};
use crate::ownership::schema::{Record, RecordError};

/// What the decision was based on.
#[derive(Debug, Clone, Copy)]
pub enum Expected<'a> {
    /// Nobody holds the conversation.
    Free,
    /// Exactly this launch, at this revision, holds it and may be replaced.
    Replace(&'a Owner),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimOutcome {
    Granted,
    /// The record moved on since the decision. Decide again.
    Changed,
}

impl Record {
    /// Add `launch` and its claim in one transaction, or change nothing.
    pub fn claim(
        &mut self,
        launch: &LaunchRow,
        conversation: Option<&NativeConversation>,
        expected: Expected<'_>,
    ) -> Result<ClaimOutcome, RecordError> {
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            require_storage(&transaction)?;
            if let Expected::Replace(owner) = expected
                && !delete_launch(
                    &transaction,
                    &owner.launch.launch_nonce,
                    owner.launch.revision,
                )?
            {
                return Ok(ClaimOutcome::Changed);
            }
            transaction.execute(
                "INSERT INTO launches (launch_nonce, tui_id, workspace_id, instance_id, tab_title,
                                       role, frontend, native_id, state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'claimed', ?9, ?9)",
                params![
                    launch.launch_nonce,
                    launch.tui_id.to_string(),
                    launch.workspace_id,
                    launch.instance_id,
                    launch.tab_title,
                    launch.role.as_str(),
                    launch.frontend.as_str(),
                    conversation.map(|found| found.native_id.as_str()),
                    now(),
                ],
            )?;
            if let Some(conversation) = conversation
                && !insert_claim(&transaction, conversation, &launch.launch_nonce)?
            {
                return Ok(ClaimOutcome::Changed);
            }
            transaction.commit()?;
            Ok(ClaimOutcome::Granted)
        })
    }

    /// Claim one more conversation for a running launch of ours.
    pub fn add_claim(
        &mut self,
        conversation: &NativeConversation,
        nonce: &str,
    ) -> Result<ClaimOutcome, RecordError> {
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let launch_exists: bool = transaction.query_row(
                "SELECT EXISTS (SELECT 1 FROM launches WHERE launch_nonce = ?1)",
                [nonce],
                |row| row.get(0),
            )?;
            if !launch_exists {
                return Ok(ClaimOutcome::Changed);
            }
            let granted = insert_claim(&transaction, conversation, nonce)?;
            if granted {
                // Even an already-held ID can begin a new binding attempt.
                // Invalidate receipts from every earlier attempt before I/O.
                transaction.execute(
                    "UPDATE launches SET revision = revision + 1, updated_at = ?2
                     WHERE launch_nonce = ?1",
                    params![nonce, now()],
                )?;
            }
            transaction.commit()?;
            Ok(if granted {
                ClaimOutcome::Granted
            } else {
                ClaimOutcome::Changed
            })
        })
    }

    /// Delete a launch and its claims, if it is still at `revision`.
    pub fn clear(&mut self, nonce: &str, revision: i64) -> Result<bool, RecordError> {
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let cleared = delete_launch(&transaction, nonce, revision)?;
            transaction.commit()?;
            Ok(cleared)
        })
    }
}

/// Whether `nonce` holds `conversation` afterwards.
pub(super) fn insert_claim(
    transaction: &Transaction<'_>,
    conversation: &NativeConversation,
    nonce: &str,
) -> rusqlite::Result<bool> {
    let key = (conversation.frontend.as_str(), &conversation.native_id);
    transaction.execute(
        "INSERT INTO claims (frontend, native_id, launch_nonce, claimed_at)
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
        params![key.0, key.1, nonce, now()],
    )?;
    let holder: Option<String> = transaction
        .query_row(
            "SELECT launch_nonce FROM claims WHERE frontend = ?1 AND native_id = ?2",
            params![key.0, key.1],
            |row| row.get(0),
        )
        .optional()?;
    Ok(holder.as_deref() == Some(nonce))
}

pub(super) fn validate_contents(conn: &Connection) -> Result<(), RecordError> {
    require_storage(conn)?;
    let mut statement =
        conn.prepare("SELECT frontend, native_id, launch_nonce, claimed_at FROM claims")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (frontend, _, _, _): (String, String, String, i64) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        if crate::agent::AgentKind::parse_exact(&frontend).is_none() {
            return Err(RecordError::Damaged("unknown claim frontend".to_owned()));
        }
    }
    Ok(())
}

/// Check every required column and the lookup index, including before an
/// unknown-ID launch that will not insert a claim yet.
fn require_storage(conn: &Connection) -> Result<(), RecordError> {
    let mut statement = conn.prepare(
        "SELECT frontend, native_id, launch_nonce, claimed_at
         FROM claims INDEXED BY claims_by_launch LIMIT 0",
    )?;
    statement.query([])?.next()?;
    for (query, expected) in [
        (
            "SELECT name FROM pragma_table_info('claims') WHERE pk > 0 ORDER BY pk",
            &["frontend", "native_id"][..],
        ),
        (
            "SELECT name FROM pragma_index_info('claims_by_launch') ORDER BY seqno",
            &["launch_nonce"][..],
        ),
    ] {
        let mut statement = conn.prepare(query)?;
        let found = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if found != expected {
            return Err(RecordError::Damaged(
                "ownership claim keys changed".to_owned(),
            ));
        }
    }
    Ok(())
}

pub(super) fn matches_launch(conn: &Connection, launch: &LaunchRow) -> Result<bool, RecordError> {
    require_storage(conn)?;
    let mut statement = conn.prepare(
        "SELECT frontend, native_id, launch_nonce, claimed_at
         FROM claims INDEXED BY claims_by_launch WHERE launch_nonce = ?1 LIMIT 2",
    )?;
    let mut rows = statement.query([&launch.launch_nonce])?;
    let Some(row) = rows.next()? else {
        return Ok(launch.native_id.is_none());
    };
    let frontend: String = row.get(0)?;
    let native_id: String = row.get(1)?;
    let nonce: String = row.get(2)?;
    let _: i64 = row.get(3)?;
    if frontend != launch.frontend.as_str()
        || launch.native_id.as_deref() != Some(native_id.as_str())
        || nonce != launch.launch_nonce
        || rows.next()?.is_some()
    {
        return Ok(false);
    }
    let holder: Option<String> = conn
        .query_row(
            "SELECT launch_nonce FROM claims WHERE frontend = ?1 AND native_id = ?2",
            (frontend, native_id),
            |row| row.get(0),
        )
        .optional()?;
    Ok(holder.as_deref() == Some(launch.launch_nonce.as_str()))
}

/// The revision guards both tables: claims are deleted only with their launch.
pub(super) fn delete_launch(
    transaction: &Transaction<'_>,
    nonce: &str,
    revision: i64,
) -> rusqlite::Result<bool> {
    let current: Option<i64> = transaction
        .query_row(
            "SELECT revision FROM launches WHERE launch_nonce = ?1",
            [nonce],
            |row| row.get(0),
        )
        .optional()?;
    if current != Some(revision) {
        return Ok(false);
    }
    transaction.execute("DELETE FROM claims WHERE launch_nonce = ?1", [nonce])?;
    transaction.execute("DELETE FROM launches WHERE launch_nonce = ?1", [nonce])?;
    Ok(true)
}
