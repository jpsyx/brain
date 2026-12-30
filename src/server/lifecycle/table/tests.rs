use super::LeaseTable;
use crate::server::lifecycle::decision::AuthorityRevision;
use crate::workspace::WorkspaceId;

#[path = "tests/expiry.rs"]
mod expiry;
#[path = "tests/registration.rs"]
mod registration;

impl LeaseTable {
    /// The next change of this workspace's authority is refused.
    pub(crate) fn exhaust_authority_for_test(&mut self, workspace_id: WorkspaceId) {
        self.authority_revisions
            .insert(workspace_id, AuthorityRevision::from_raw(u64::MAX));
    }
}
