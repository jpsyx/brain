//! When a lock of a dead process is really free.

use super::Db;
use crate::agent::AgentKind;
use crate::ownership::handle::Ownership;
use crate::ownership::model::NativeConversation;
use crate::ownership::service::Held;

impl Db {
    #[cfg(test)]
    pub(crate) fn set_ownership_for_test(&mut self, ownership: Ownership) {
        self.ownership = Some(ownership);
    }

    /// Ask the machine's ownership record before freeing a lock.
    #[must_use]
    pub(crate) fn with_ownership(mut self, ownership: Option<Ownership>) -> Self {
        self.ownership = ownership;
        self
    }

    /// The process that took the lock is gone, and no other TUI's launch still
    /// holds its conversation or its tab. Never call it inside a transaction.
    pub(super) fn lock_is_free(
        &self,
        pid: i32,
        session: Option<(&str, &str)>,
        instance: &str,
    ) -> bool {
        !(self.pid_alive)(pid) && !self.still_protected(session, instance)
    }

    fn still_protected(&self, session: Option<(&str, &str)>, instance: &str) -> bool {
        let Some(ownership) = &self.ownership else {
            return false;
        };
        let conversation = session.and_then(|(kind, id)| {
            Some(NativeConversation {
                frontend: AgentKind::parse_exact(kind)?,
                native_id: id.to_owned(),
            })
        });
        ownership.protects(Held::Instance(instance))
            || conversation.is_some_and(|found| ownership.protects(Held::Session(&found)))
    }
}
