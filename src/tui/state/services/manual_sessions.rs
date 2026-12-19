use anyhow::Result;

use crate::agent::{AgentSession, SessionScope};
use crate::manual_session::{ManualSessionId, ManualSessionRecord};

use super::AppServices;

impl AppServices {
    pub(crate) fn manual_sessions(&self, scope: &SessionScope) -> Result<Vec<ManualSessionRecord>> {
        self.db.manual_sessions(scope)
    }

    pub(crate) fn register_fresh_manual_session(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.register_fresh_manual_session(record, pid, scope)
    }

    pub(crate) fn attach_manual_session(
        &self,
        record: &ManualSessionRecord,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.attach_manual_session(record, scope)
    }

    pub(crate) fn replace_manual_session(
        &self,
        id: &ManualSessionId,
        session: &AgentSession,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<ManualSessionRecord> {
        self.db.replace_manual_session(id, session, pid, scope)
    }

    pub(crate) fn close_manual_session(
        &self,
        id: &ManualSessionId,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.close_manual_session(id, scope)
    }

    pub(crate) fn rename_manual_session(
        &self,
        id: &ManualSessionId,
        name: &crate::manual_session::ManualSessionName,
        scope: &SessionScope,
    ) -> Result<ManualSessionRecord> {
        self.db.rename_manual_session(id, name, scope)
    }

    pub(crate) fn release_manual_session(
        &self,
        id: &ManualSessionId,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.release_manual_session(id, scope)
    }

    pub(crate) fn rollback_fresh_manual_session(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.rollback_fresh_manual_session(record, pid, scope)
    }

    pub(crate) fn rollback_fresh_main_session(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.rollback_fresh_main_session(record, pid, scope)
    }

    pub(crate) fn detach_attached_manual_session(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db.detach_attached_manual_session(record, pid, scope)
    }

    #[allow(dead_code)]
    pub(crate) fn reuse_reserved_main(
        &self,
        reservation: &crate::state::MainReservation,
    ) -> Result<bool> {
        self.db.reuse_reserved_main(reservation)
    }

    #[allow(dead_code)]
    pub(crate) fn remove_dormant_additional_mapping(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        scope: &SessionScope,
    ) -> Result<bool> {
        self.db
            .remove_dormant_additional_mapping(id, expected_session, scope)
    }

    #[allow(dead_code)]
    pub(crate) fn claim_saved_manual_session(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<Option<ManualSessionRecord>> {
        self.db
            .claim_saved_manual_session(id, expected_session, pid, scope)
    }

    #[allow(dead_code)]
    pub(crate) fn claim_and_attach_unmapped_recency(
        &self,
        record: &ManualSessionRecord,
        pid: i32,
        scope: &SessionScope,
    ) -> Result<bool> {
        self.db
            .claim_and_attach_unmapped_recency(record, pid, scope)
    }

    #[allow(dead_code)]
    pub(crate) fn stage_provisional_replacement(
        &self,
        reservation: &crate::state::MainReservation,
        replacement_session: &AgentSession,
        generation: u64,
    ) -> Result<Option<crate::state::ManualUndoReceipt>> {
        self.db
            .stage_provisional_replacement(reservation, replacement_session, generation)
    }

    #[allow(dead_code)]
    pub(crate) fn commit_provisional_replacement(
        &self,
        receipt: &crate::state::ManualUndoReceipt,
    ) -> Result<bool> {
        self.db.commit_provisional_replacement(receipt)
    }

    #[allow(dead_code)]
    pub(crate) fn rollback_provisional_receipt(
        &self,
        receipt: &crate::state::ManualUndoReceipt,
    ) -> Result<bool> {
        self.db.rollback_provisional_receipt(receipt)
    }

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
        self.db.replace_manual_session_checked(
            id,
            expected_prior,
            expected_pid,
            replacement_session,
            new_pid,
            scope,
        )
    }

    #[allow(dead_code)]
    pub(crate) fn close_manual_session_checked(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        expected_pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db
            .close_manual_session_checked(id, expected_session, expected_pid, scope)
    }

    #[allow(dead_code)]
    pub(crate) fn release_manual_session_checked(
        &self,
        id: &ManualSessionId,
        expected_session: &AgentSession,
        expected_pid: i32,
        scope: &SessionScope,
    ) -> Result<()> {
        self.db
            .release_manual_session_checked(id, expected_session, expected_pid, scope)
    }
}
