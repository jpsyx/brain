//! Conditional Main reservation reuse and dormant Additional removal guarded by
//! exact scoped ownership.
// Wired into App Main close/reopen in Task 12.
#![allow(dead_code)]

use anyhow::Result;

use rusqlite::Transaction;

use crate::agent::{AgentSession, SessionScope};
use crate::manual_session::{ManualSessionId, ManualSessionRecord, ManualSessionRole};
use crate::state::Db;

use super::sql::{compact_later_positions, immediate_transaction, insert_mapping, load_mapping};

/// Validate a reserved Main ownership row inside an already-open `IMMEDIATE`
/// transaction so callers (such as `stage_provisional_replacement`) can
/// validate and mutate atomically without TOCTOU gaps.
pub(super) fn verify_reserved_main_in_tx(
    transaction: &Transaction<'_>,
    workspace_id: &str,
    reservation: &MainReservation,
) -> Result<bool> {
    if reservation.scope.workspace_id().to_string() != workspace_id
        || reservation.scope.actor().channel().as_str() != "interactive"
        || reservation.record.role != ManualSessionRole::Main
        || reservation.pid <= 0
    {
        return Ok(false);
    }
    let Some(current) = load_mapping(
        transaction,
        &reservation.record.id,
        &reservation.scope,
        workspace_id,
    )?
    else {
        return Ok(false);
    };
    if current.role != ManualSessionRole::Main
        || current.agent_session != reservation.record.agent_session
    {
        return Ok(false);
    }
    let count: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM manual_sessions m JOIN brain_sessions b
           ON b.workspace_id=m.workspace_id AND b.actor_id=m.actor_id AND b.channel=m.channel
          AND b.agent_kind=m.agent_kind AND b.agent_session_id=m.agent_session_id
          AND b.brain_instance_id=m.manual_session_id
         WHERE m.workspace_id=?1 AND m.actor_id=?2 AND m.channel='interactive'
           AND m.agent_kind=?3 AND m.manual_session_id=?4 AND m.role='main'
           AND m.agent_session_id=?5 AND b.locked_pid=?6 AND ?6>0",
        rusqlite::params![
            workspace_id,
            reservation.scope.actor().user_id().as_str(),
            reservation.scope.agent_kind().as_str(),
            reservation.record.id.as_str(),
            reservation.record.agent_session.as_str(),
            reservation.pid,
        ],
        |row| row.get(0),
    )?;
    Ok(count == 1)
}

/// Transient reservation constructed only from a confirmed stopped and revoked
/// Main session. Holds the exact scoped record, PID, and retired generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MainReservation {
    pub(crate) record: ManualSessionRecord,
    pub(crate) scope: SessionScope,
    pub(crate) pid: i32,
    pub(crate) retired_generation: u64,
    pub(crate) ownership_nonce: Option<String>,
}

impl MainReservation {
    #[must_use]
    pub(crate) const fn new(
        record: ManualSessionRecord,
        scope: SessionScope,
        pid: i32,
        retired_generation: u64,
    ) -> Self {
        Self {
            record,
            scope,
            pid,
            retired_generation,
            ownership_nonce: None,
        }
    }
}

impl Db {
    /// Validate and retain the exact reserved Main lock inside an `IMMEDIATE`
    /// transaction without releasing or restamping it. Returns `Ok(true)` only
    /// when every scoped ownership field and `locked_pid = reservation.pid > 0`
    /// match exactly one row.
    pub(crate) fn reuse_reserved_main(&self, reservation: &MainReservation) -> Result<bool> {
        let transaction = immediate_transaction(&self.conn)?;
        let ok = verify_reserved_main_in_tx(&transaction, &self.workspace_id, reservation)?;
        transaction.commit()?;
        Ok(ok)
    }

    /// Atomically claim a saved manual session's exact native binding in one
    /// `IMMEDIATE` transaction, refusing foreign locks or drifted mappings.
    pub(crate) fn claim_saved_manual_session(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<Option<ManualSessionRecord>> {
        self.validate_manual_session_scope(scope)?;
        if pid <= 0 {
            return Ok(None);
        }
        let transaction = immediate_transaction(&self.conn)?;
        let Some(current) = load_mapping(&transaction, id, scope, &self.workspace_id)? else {
            return Ok(None);
        };
        if current.agent_session != *expected_session {
            return Ok(None);
        }
        let claimed = transaction.execute(
            "UPDATE brain_sessions
             SET locked_pid = ?6, brain_instance_id = ?4, last_active_at = ?7
             WHERE workspace_id = ?1 AND actor_id = ?2 AND channel = ?3
               AND agent_kind = ?5 AND agent_session_id = ?8
               AND locked_pid IS NULL",
            rusqlite::params![
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
                id.as_str(),
                scope.agent_kind().as_str(),
                pid,
                self.now(),
                expected_session.as_str(),
            ],
        )?;
        if claimed != 1 {
            return Ok(None);
        }
        transaction.commit()?;
        Ok(Some(current))
    }

    /// Atomically claim an unmapped recency session and attach its manual
    /// mapping in one `IMMEDIATE` transaction, rechecking that no
    /// `manual_sessions` row references it and no live lock holds it.
    pub(crate) fn claim_and_attach_unmapped_recency(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<bool> {
        self.validate_manual_session_scope(scope)?;
        if pid <= 0 {
            return Ok(false);
        }
        let transaction = immediate_transaction(&self.conn)?;
        let mapped: bool = transaction.query_row(
            "SELECT EXISTS (
               SELECT 1 FROM manual_sessions
               WHERE workspace_id = ?1 AND actor_id = ?2 AND channel = ?3
                 AND agent_kind = ?4
                 AND (agent_session_id = ?5 OR manual_session_id = ?6)
             )",
            rusqlite::params![
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
                scope.agent_kind().as_str(),
                record.agent_session.as_str(),
                record.id.as_str(),
            ],
            |row| row.get(0),
        )?;
        if mapped {
            return Ok(false);
        }
        let claimed = transaction.execute(
            "UPDATE brain_sessions
             SET locked_pid = ?6, brain_instance_id = ?7, last_active_at = ?8
             WHERE workspace_id = ?1 AND actor_id = ?2 AND channel = ?3
               AND agent_kind = ?4 AND agent_session_id = ?5
               AND locked_pid IS NULL AND source != 'provisional'",
            rusqlite::params![
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
                scope.agent_kind().as_str(),
                record.agent_session.as_str(),
                pid,
                record.id.as_str(),
                self.now(),
            ],
        )?;
        if claimed != 1 {
            return Ok(false);
        }
        insert_mapping(&transaction, record, scope, &self.workspace_id)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Remove a dormant pending Additional restore by exact free-row proof
    /// (`locked_pid IS NULL`, `role = 'additional'`, exact `agent_session_id`)
    /// without claiming it, compacting later positions in the same transaction.
    pub(crate) fn remove_dormant_additional_mapping(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        scope: &SessionScope,
    ) -> Result<bool> {
        self.validate_manual_session_scope(scope)?;
        let transaction = immediate_transaction(&self.conn)?;
        let Some(current) = load_mapping(&transaction, id, scope, &self.workspace_id)? else {
            return Ok(false);
        };
        if current.role != ManualSessionRole::Additional
            || current.agent_session != *expected_session
        {
            return Ok(false);
        }
        let is_free: bool = transaction.query_row(
            "SELECT EXISTS (
               SELECT 1 FROM brain_sessions
               WHERE workspace_id = ?1 AND actor_id = ?2 AND channel = 'interactive'
                 AND agent_kind = ?3 AND brain_instance_id = ?4
                 AND agent_session_id = ?5 AND locked_pid IS NULL
             )",
            rusqlite::params![
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.agent_kind().as_str(),
                id.as_str(),
                expected_session.as_str(),
            ],
            |row| row.get(0),
        )?;
        if !is_free {
            return Ok(false);
        }
        let deleted = transaction.execute(
            "DELETE FROM manual_sessions
             WHERE manual_session_id = ?1 AND agent_kind = ?2
               AND agent_session_id = ?3 AND workspace_id = ?4
               AND actor_id = ?5 AND channel = 'interactive' AND role = 'additional'",
            rusqlite::params![
                id.as_str(),
                scope.agent_kind().as_str(),
                expected_session.as_str(),
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
            ],
        )?;
        if deleted != 1 {
            return Ok(false);
        }
        compact_later_positions(&transaction, current.position, scope, &self.workspace_id)?;
        transaction.commit()?;
        Ok(true)
    }
}
