//! Exact-ownership checked mutators and rollback helpers for manual sessions
//! (Task 8 + H2/L3 hardening).

use anyhow::Result;

use crate::agent::{AgentSession, SessionScope};
use crate::manual_session::{ManualSessionId, ManualSessionRecord, ManualSessionRole};
use crate::state::Db;

use super::ManualSessionStoreError;
use super::sql::{
    compact_later_positions, immediate_transaction, insert_brain_session, load_mapping,
    release_native_session,
};

impl Db {
    /// Replace a manual session binding only when the exact prior native
    /// session is currently mapped and locked by `expected_pid`.
    #[allow(dead_code)]
    pub(crate) fn replace_manual_session_checked(
        &self,
        id: &ManualSessionId,
        expected_prior: &AgentSession,
        expected_pid: i32,
        replacement_session: &AgentSession,
        new_pid: i32,
        scope: &SessionScope,
    ) -> Result<ManualSessionRecord> {
        self.validate_manual_session_scope(scope)?;
        anyhow::ensure!(
            expected_pid > 0 && new_pid > 0,
            "manual session replacement requires positive PIDs"
        );
        let transaction = immediate_transaction(&self.conn)?;
        let current = load_mapping(&transaction, id, scope, &self.workspace_id)?
            .ok_or(ManualSessionStoreError::MappingNotFound)?;
        if current.agent_session != *expected_prior {
            return Err(ManualSessionStoreError::MappingNotFound.into());
        }
        let replacement = ManualSessionRecord {
            id: id.clone(),
            agent_session: replacement_session.clone(),
            name: current.name.clone(),
            position: current.position,
            role: current.role,
        };
        insert_brain_session(
            &transaction,
            &replacement,
            new_pid,
            scope,
            &self.workspace_id,
            self.now(),
        )?;
        let updated = transaction.execute(
            "UPDATE manual_sessions SET agent_session_id = ?1
             WHERE manual_session_id = ?2 AND agent_kind = ?3
               AND agent_session_id = ?4 AND workspace_id = ?5
               AND actor_id = ?6 AND channel = ?7",
            rusqlite::params![
                replacement_session.as_str(),
                id.as_str(),
                scope.agent_kind().as_str(),
                expected_prior.as_str(),
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
            ],
        )?;
        if updated != 1 {
            return Err(ManualSessionStoreError::MappingNotFound.into());
        }
        let released = release_native_session(
            &transaction,
            id,
            expected_prior,
            scope,
            &self.workspace_id,
            Some(expected_pid),
            self.now(),
        )?;
        if released != 1 {
            return Err(ManualSessionStoreError::NativeSessionNotClaimed.into());
        }
        transaction.commit()?;
        Ok(replacement)
    }

    /// Close an Additional manual session only when the exact native session
    /// is currently mapped and locked by `expected_pid`.
    #[allow(dead_code)]
    pub(crate) fn close_manual_session_checked(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        expected_pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.validate_manual_session_scope(scope)?;
        let transaction = immediate_transaction(&self.conn)?;
        let current = load_mapping(&transaction, id, scope, &self.workspace_id)?
            .ok_or(ManualSessionStoreError::MappingNotFound)?;
        if current.role == ManualSessionRole::Main {
            return Err(ManualSessionStoreError::MainCannotClose.into());
        }
        if current.agent_session != *expected_session {
            return Err(ManualSessionStoreError::MappingNotFound.into());
        }
        let deleted = transaction.execute(
            "DELETE FROM manual_sessions
             WHERE manual_session_id = ?1 AND agent_kind = ?2
               AND agent_session_id = ?3 AND workspace_id = ?4
               AND actor_id = ?5 AND channel = ?6 AND role = 'additional'",
            rusqlite::params![
                id.as_str(),
                scope.agent_kind().as_str(),
                expected_session.as_str(),
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
            ],
        )?;
        if deleted != 1 {
            return Err(ManualSessionStoreError::MappingNotFound.into());
        }
        let released = release_native_session(
            &transaction,
            id,
            expected_session,
            scope,
            &self.workspace_id,
            Some(expected_pid),
            self.now(),
        )?;
        if released != 1 {
            return Err(ManualSessionStoreError::NativeSessionNotClaimed.into());
        }
        compact_later_positions(&transaction, current.position, scope, &self.workspace_id)?;
        transaction.commit()?;
        Ok(())
    }

    /// Release a manual session lock only when the exact native session is
    /// currently mapped and locked by `expected_pid`.
    #[allow(dead_code)]
    pub(crate) fn release_manual_session_checked(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        expected_pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.validate_manual_session_scope(scope)?;
        let transaction = immediate_transaction(&self.conn)?;
        let current = load_mapping(&transaction, id, scope, &self.workspace_id)?
            .ok_or(ManualSessionStoreError::MappingNotFound)?;
        if current.agent_session != *expected_session {
            return Err(ManualSessionStoreError::MappingNotFound.into());
        }
        let released = release_native_session(
            &transaction,
            id,
            expected_session,
            scope,
            &self.workspace_id,
            Some(expected_pid),
            self.now(),
        )?;
        if released != 1 {
            return Err(ManualSessionStoreError::NativeSessionNotClaimed.into());
        }
        transaction.commit()?;
        Ok(())
    }

    /// Roll back a never-started fresh Main registration (`role = 'main'`,
    /// `source = 'fresh'`, exact `locked_pid > 0`) on synchronous or deferred
    /// post-spawn launch failure.
    pub(crate) fn rollback_fresh_main_session(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.validate_manual_session_scope(scope)?;
        anyhow::ensure!(pid > 0, "fresh main rollback requires a positive PID");
        let transaction = immediate_transaction(&self.conn)?;
        let current = load_mapping(&transaction, record.id(), scope, &self.workspace_id)?
            .ok_or(ManualSessionStoreError::MappingNotFound)?;
        anyhow::ensure!(
            current.role == ManualSessionRole::Main && current == *record,
            "fresh main session mapping changed"
        );
        transaction.execute(
            "DELETE FROM manual_sessions
             WHERE manual_session_id = ?1 AND agent_kind = ?2
               AND agent_session_id = ?3 AND workspace_id = ?4
               AND actor_id = ?5 AND channel = ?6 AND role = 'main'",
            rusqlite::params![
                record.id.as_str(),
                scope.agent_kind().as_str(),
                record.agent_session.as_str(),
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
            ],
        )?;
        let deleted = transaction.execute(
            "DELETE FROM brain_sessions
             WHERE agent_kind = ?1 AND agent_session_id = ?2
               AND brain_instance_id = ?3 AND workspace_id = ?4
               AND actor_id = ?5 AND channel = ?6 AND locked_pid = ?7
               AND source = 'fresh'",
            rusqlite::params![
                scope.agent_kind().as_str(),
                record.agent_session.as_str(),
                record.id.as_str(),
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
                pid,
            ],
        )?;
        anyhow::ensure!(deleted == 1, "fresh main session ownership changed");
        transaction.commit()?;
        Ok(())
    }

    /// Undo a newly attached unmapped-recency manual mapping (`!saved &&
    /// resumed`) on spawn failure: removes ONLY the newly inserted
    /// `manual_sessions` row and releases `locked_pid = NULL` on the
    /// pre-existing `brain_sessions` row without deleting the conversation.
    pub(crate) fn detach_attached_manual_session(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.validate_manual_session_scope(scope)?;
        anyhow::ensure!(pid > 0, "detach requires a positive PID");
        let transaction = immediate_transaction(&self.conn)?;
        let current = load_mapping(&transaction, record.id(), scope, &self.workspace_id)?
            .ok_or(ManualSessionStoreError::MappingNotFound)?;
        anyhow::ensure!(
            current == *record,
            "attached manual session mapping changed"
        );
        let deleted = transaction.execute(
            "DELETE FROM manual_sessions
             WHERE manual_session_id = ?1 AND agent_kind = ?2
               AND agent_session_id = ?3 AND workspace_id = ?4
               AND actor_id = ?5 AND channel = ?6 AND role = ?7",
            rusqlite::params![
                record.id.as_str(),
                scope.agent_kind().as_str(),
                record.agent_session.as_str(),
                self.workspace_id.as_str(),
                scope.actor().user_id().as_str(),
                scope.actor().channel().as_str(),
                record.role.as_str(),
            ],
        )?;
        if deleted != 1 {
            return Err(ManualSessionStoreError::MappingNotFound.into());
        }
        let released = release_native_session(
            &transaction,
            record.id(),
            &record.agent_session,
            scope,
            &self.workspace_id,
            Some(pid),
            self.now(),
        )?;
        if released != 1 {
            return Err(ManualSessionStoreError::NativeSessionNotClaimed.into());
        }
        if current.role == ManualSessionRole::Additional {
            compact_later_positions(&transaction, current.position, scope, &self.workspace_id)?;
        }
        transaction.commit()?;
        Ok(())
    }
}
