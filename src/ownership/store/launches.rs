//! The `launches` table, written by the TUI that owns each launch.

use rusqlite::{Connection, TransactionBehavior, params};

use super::{claims::delete_launch, now};
use crate::ownership::model::{BindingReceipt, LaunchRow, LaunchState, TuiId};
use crate::ownership::schema::{Record, RecordError};

impl Record {
    /// The published row and its original conversation must agree in one
    /// bounded read snapshot immediately before transport spawn.
    pub(in crate::ownership) fn recheck_spawning(
        &self,
        published: &LaunchRow,
        claimed: &LaunchRow,
    ) -> Result<bool, RecordError> {
        self.checked(|conn| {
            let transaction = conn.unchecked_transaction()?;
            let claims_match = super::claims::matches_launch(&transaction, claimed)?;
            let found = super::read::launch(&transaction, &claimed.launch_nonce)?;
            let unchanged = found.is_some_and(|owner| {
                owner.launch == *published
                    && owner.launch.state == LaunchState::Spawning
                    && owner.launch.agent.is_none()
                    && owner.launch.tui_id == claimed.tui_id
                    && owner.launch.workspace_id == claimed.workspace_id
                    && owner.launch.instance_id == claimed.instance_id
                    && owner.launch.role == claimed.role
                    && owner.launch.frontend == claimed.frontend
                    && owner.launch.native_id == claimed.native_id
            });
            transaction.commit()?;
            Ok(claims_match && unchanged)
        })
    }

    /// Move our own launch to `state`. `false` when it is no longer ours.
    ///
    /// Only the owner calls this, so it needs no revision. Everyone else passes
    /// the revision their decision was based on ([`Record::clear`]).
    pub fn advance(
        &self,
        tui: TuiId,
        nonce: &str,
        state: LaunchState,
    ) -> Result<bool, RecordError> {
        self.checked(|conn| Ok(advance(conn, tui, nonce, state)?))
    }

    /// Capture the full transition in its transaction and retain cleanup custody
    /// before post-commit file checks can refuse the launch.
    pub(in crate::ownership) fn publish_spawning(
        &mut self,
        tui: TuiId,
        nonce: &str,
        published: &mut Option<LaunchRow>,
    ) -> Result<(), RecordError> {
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let missing =
                || RecordError::Unavailable("this launch is no longer recorded".to_owned());
            if !advance(&transaction, tui, nonce, LaunchState::Spawning)? {
                return Err(missing());
            }
            let launch = super::read::launch(&transaction, nonce)?
                .ok_or_else(missing)?
                .launch;
            transaction.commit()?;
            *published = Some(launch);
            Ok(())
        })
    }

    /// The agent of our own launch exists.
    pub fn record_agent(&self, tui: TuiId, nonce: &str, pid: u32) -> Result<bool, RecordError> {
        self.checked(|conn| {
            Ok(conn.execute(
                "UPDATE launches SET state = 'running', agent_pid = ?3, revision = revision + 1,
                        updated_at = ?4
                 WHERE launch_nonce = ?1 AND tui_id = ?2 AND state = 'spawning'",
                params![nonce, tui.to_string(), pid, now()],
            )? == 1)
        })
    }

    /// Add the start time of that agent. Too late is fine: nothing changes. While
    /// the launch runs, its TUI has not collected the process, so the ID is not
    /// free for another one.
    pub fn record_start_time(
        &self,
        tui: TuiId,
        nonce: &str,
        pid: u32,
        started: &str,
    ) -> Result<(), RecordError> {
        self.checked(|conn| {
            conn.execute(
                "UPDATE launches SET agent_started = ?4, revision = revision + 1, updated_at = ?5
                 WHERE launch_nonce = ?1 AND tui_id = ?2 AND agent_pid = ?3 AND state = 'running'",
                params![nonce, tui.to_string(), pid, started, now()],
            )?;
            Ok(())
        })
    }

    /// Change the title of our own tab.
    pub fn rename(&self, tui: TuiId, instance: &str, title: &str) -> Result<(), RecordError> {
        self.checked(|conn| {
            conn.execute(
                "UPDATE launches SET tab_title = ?3, revision = revision + 1, updated_at = ?4
                 WHERE instance_id = ?1 AND tui_id = ?2",
                params![instance, tui.to_string(), title, now()],
            )?;
            Ok(())
        })
    }

    /// Delete our own launch and everything it claims.
    pub fn release(&mut self, tui: TuiId, nonce: &str) -> Result<bool, RecordError> {
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let revision = transaction.query_row(
                "SELECT revision FROM launches WHERE launch_nonce = ?1 AND tui_id = ?2",
                params![nonce, tui.to_string()],
                |row| row.get::<_, i64>(0),
            );
            let released = match revision {
                Ok(revision) => delete_launch(&transaction, nonce, revision)?,
                Err(rusqlite::Error::QueryReturnedNoRows) => false,
                Err(error) => return Err(error.into()),
            };
            transaction.commit()?;
            Ok(released)
        })
    }

    /// Release only the captured preparation, never a changed or started row.
    pub(crate) fn clear_prepared(&mut self, expected: &LaunchRow) -> Result<bool, RecordError> {
        if expected.agent.is_some()
            || !matches!(expected.state, LaunchState::Claimed | LaunchState::Spawning)
        {
            return Ok(false);
        }
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let matches = super::read::launch(&transaction, &expected.launch_nonce)?
                .is_some_and(|owner| owner.launch == *expected);
            let cleared =
                matches && delete_launch(&transaction, &expected.launch_nonce, expected.revision)?;
            transaction.commit()?;
            Ok(cleared)
        })
    }

    /// Finish a rotation only with its owning TUI's snapshot and a receipt
    /// naming that same binding revision. A delayed receipt never frees a claim.
    pub fn settle_rotation(
        &mut self,
        tui: TuiId,
        expected: &LaunchRow,
        receipt: &BindingReceipt,
    ) -> Result<bool, RecordError> {
        if expected.tui_id != tui
            || receipt.tui_id != tui
            || receipt.launch_nonce != expected.launch_nonce
            || receipt.revision != expected.revision
            || receipt.conversation.frontend != expected.frontend
        {
            return Ok(false);
        }
        let nonce = &expected.launch_nonce;
        let bound = &receipt.conversation;
        self.checked_mut(|conn| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let settled = transaction.execute(
                "DELETE FROM claims WHERE launch_nonce = ?1
                 AND frontend = ?3
                 AND native_id = (SELECT native_id FROM launches WHERE launch_nonce = ?1)
                 AND native_id != ?2
                 AND EXISTS (SELECT 1 FROM launches WHERE launch_nonce = ?1
                             AND tui_id = ?4 AND revision = ?5 AND frontend = ?3)
                 AND EXISTS (SELECT 1 FROM claims AS held WHERE held.launch_nonce = ?1
                             AND held.frontend = ?3 AND held.native_id = ?2)",
                params![
                    nonce,
                    bound.native_id,
                    bound.frontend.as_str(),
                    tui.to_string(),
                    expected.revision
                ],
            )? == 1;
            if settled {
                transaction.execute(
                    "UPDATE launches SET native_id = ?2, revision = revision + 1, updated_at = ?3
                     WHERE launch_nonce = ?1",
                    params![nonce, bound.native_id, now()],
                )?;
            }
            transaction.commit()?;
            Ok(settled)
        })
    }
}

fn advance(
    conn: &Connection,
    tui: TuiId,
    nonce: &str,
    state: LaunchState,
) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE launches SET state = ?3, revision = revision + 1, updated_at = ?4,
                agent_pid = CASE ?3 WHEN 'reserved' THEN NULL ELSE agent_pid END,
                agent_started = CASE ?3 WHEN 'reserved' THEN NULL ELSE agent_started END
         WHERE launch_nonce = ?1 AND tui_id = ?2",
        params![nonce, tui.to_string(), state.as_str(), now()],
    )? == 1)
}
