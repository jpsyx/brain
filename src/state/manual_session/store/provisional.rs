//! Generation-local provisional replacement staging and conditional rollback
//! so a failed replacement never exposes a free old Main reservation.
// Wired into Task 9/12 binding commit/rollback.
#![allow(dead_code)]

use anyhow::Result;

use crate::agent::{AgentSession, SessionScope};
use crate::manual_session::ManualSessionId;
use crate::state::Db;

use super::ownership::{MainReservation, verify_reserved_main_in_tx};
use super::sql::{immediate_transaction, load_mapping, release_native_session};

/// Generation-local undo receipt recording the exact provisional replacement
/// staged for a reserved Main session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManualUndoReceipt {
    pub(crate) scope: SessionScope,
    pub(crate) manual_id: ManualSessionId,
    pub(crate) prior_native: AgentSession,
    pub(crate) provisional_native: AgentSession,
    pub(crate) pid: i32,
    pub(crate) generation: u64,
}

impl Db {
    /// Stage a fresh provisional `brain_sessions` row (`source = 'provisional'`)
    /// for a reserved Main replacement while keeping the prior reserved
    /// `manual_sessions` row and its `brain_sessions` lock intact until
    /// authoritative binding succeeds.
    pub(crate) fn stage_provisional_replacement(
        &self,
        reservation: &MainReservation,
        replacement_session: &AgentSession,
        generation: u64,
    ) -> Result<Option<ManualUndoReceipt>> {
        let transaction = immediate_transaction(&self.conn)?;
        if !verify_reserved_main_in_tx(&transaction, &self.workspace_id, reservation)? {
            return Ok(None);
        }
        transaction.execute(
            "INSERT INTO brain_sessions
               (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
                workspace_id, actor_id, channel, created_at, last_active_at)
             VALUES (?1, ?2, ?3, ?4, 'provisional', ?5, ?6, 'interactive', ?7, ?7)",
            rusqlite::params![
                reservation.scope.agent_kind().as_str(),
                replacement_session.as_str(),
                reservation.record.id.as_str(),
                reservation.pid,
                self.workspace_id.as_str(),
                reservation.scope.actor().user_id().as_str(),
                self.now(),
            ],
        )?;
        transaction.commit()?;
        Ok(Some(ManualUndoReceipt {
            scope: reservation.scope.clone(),
            manual_id: reservation.record.id.clone(),
            prior_native: reservation.record.agent_session.clone(),
            provisional_native: replacement_session.clone(),
            pid: reservation.pid,
            generation,
        }))
    }

    /// Atomically swap `manual_sessions.agent_session_id` to the staged
    /// provisional native session and release the superseded prior native lock.
    pub(crate) fn commit_provisional_replacement(&self, receipt: &ManualUndoReceipt) -> Result<bool> {
        self.validate_manual_session_scope(&receipt.scope)?;
        let transaction = immediate_transaction(&self.conn)?;
        let Some(current) = load_mapping(
            &transaction,
            &receipt.manual_id,
            &receipt.scope,
            &self.workspace_id,
        )?
        else {
            return Ok(false);
        };
        if current.agent_session != receipt.prior_native {
            return Ok(false);
        }
        let promoted = transaction.execute(
            "UPDATE brain_sessions SET source = 'fresh', last_active_at = ?7
             WHERE workspace_id = ?1 AND actor_id = ?2 AND channel = 'interactive'
               AND agent_kind = ?3 AND brain_instance_id = ?4
               AND agent_session_id = ?5 AND locked_pid = ?6 AND source = 'provisional'",
            rusqlite::params![
                self.workspace_id.as_str(),
                receipt.scope.actor().user_id().as_str(),
                receipt.scope.agent_kind().as_str(),
                receipt.manual_id.as_str(),
                receipt.provisional_native.as_str(),
                receipt.pid,
                self.now(),
            ],
        )?;
        if promoted != 1 {
            return Ok(false);
        }
        let swapped = transaction.execute(
            "UPDATE manual_sessions SET agent_session_id = ?1
             WHERE manual_session_id = ?2 AND agent_kind = ?3
               AND agent_session_id = ?4 AND workspace_id = ?5
               AND actor_id = ?6 AND channel = 'interactive'",
            rusqlite::params![
                receipt.provisional_native.as_str(),
                receipt.manual_id.as_str(),
                receipt.scope.agent_kind().as_str(),
                receipt.prior_native.as_str(),
                self.workspace_id.as_str(),
                receipt.scope.actor().user_id().as_str(),
            ],
        )?;
        if swapped != 1 {
            return Ok(false);
        }
        let released = release_native_session(
            &transaction,
            &receipt.manual_id,
            &receipt.prior_native,
            &receipt.scope,
            &self.workspace_id,
            Some(receipt.pid),
            self.now(),
        )?;
        if released != 1 {
            return Ok(false);
        }
        transaction.commit()?;
        Ok(true)
    }

    /// Roll back ONLY an owned still-provisional row while leaving the prior
    /// reserved mapping/lock untouched (and preserving any later accepted
    /// rotation where `source` is no longer `'provisional'`).
    pub(crate) fn rollback_provisional_receipt(&self, receipt: &ManualUndoReceipt) -> Result<bool> {
        self.validate_manual_session_scope(&receipt.scope)?;
        let transaction = immediate_transaction(&self.conn)?;
        let deleted = transaction.execute(
            "DELETE FROM brain_sessions
             WHERE workspace_id = ?1 AND actor_id = ?2 AND channel = 'interactive'
               AND agent_kind = ?3 AND brain_instance_id = ?4
               AND agent_session_id = ?5 AND locked_pid = ?6 AND source = 'provisional'",
            rusqlite::params![
                self.workspace_id.as_str(),
                receipt.scope.actor().user_id().as_str(),
                receipt.scope.agent_kind().as_str(),
                receipt.manual_id.as_str(),
                receipt.provisional_native.as_str(),
                receipt.pid,
            ],
        )?;
        transaction.commit()?;
        Ok(deleted == 1)
    }
}
