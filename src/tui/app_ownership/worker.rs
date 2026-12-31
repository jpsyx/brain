//! The slow half of ownership: startup recovery and the 30 second maintenance.
//! The event loop only polls it.

#[cfg(test)]
mod abandoned_tests;
#[cfg(test)]
mod reap_privacy_tests;

use std::sync::{
    Arc,
    mpsc::{Receiver, TryRecvError, sync_channel},
};
use std::time::{Duration, Instant};

use crate::agent::WatchedLaunch;
use crate::ownership::handle::Ownership;
use crate::ownership::model::Owner;
use crate::ownership::recovery::{Reach, Settled};
use crate::ownership::schema::RecordError;
use crate::ownership::service::Scope;
use crate::workspace::WorkspaceContext;

const MAINTENANCE: Duration = Duration::from_secs(30);
const DEFERRED_RETRY: Duration = Duration::from_secs(1);

enum MaintenanceResult {
    Complete,
    RecordFailed(RecordError),
    WorkspaceFailed,
}

/// Nothing starts in this TUI until `recovery` is `None`.
pub(crate) struct OwnershipWork {
    ownership: Option<Ownership>,
    refusals: super::refusal::Refusals,
    clearing: super::clear::Clearing,
    status: super::status::Status,
    recovery: Option<Receiver<()>>,
    maintenance: Option<Receiver<MaintenanceResult>>,
    reaping: Option<Receiver<()>>,
    due: Option<Instant>,
    deferred_retry: Option<Instant>,
    /// The last maintenance could not use the record, and trying again is no help.
    broken: bool,
    /// The person was told that the record cannot be used.
    told: bool,
    #[cfg(test)]
    pub(crate) receiver_status_read: Option<super::status::Read>,
}

impl OwnershipWork {
    /// Start recovering at once. Without a record there is nothing to recover.
    pub(crate) fn start(ownership: Option<Ownership>) -> Self {
        let recovery = ownership.clone().map(|ownership| {
            in_background("brain-ownership-recovery", move || {
                report(ownership.recover(Reach::StopIdentified, Scope::Workspace));
                report(ownership.recover(Reach::ClearStopped, Scope::Machine));
            })
        });
        Self {
            ownership,
            refusals: super::refusal::Refusals::default(),
            clearing: super::clear::Clearing::default(),
            status: super::status::Status::default(),
            recovery,
            maintenance: None,
            reaping: None,
            due: None,
            deferred_retry: None,
            broken: false,
            told: false,
            #[cfg(test)]
            receiver_status_read: None,
        }
    }

    pub(crate) fn read_receiver_status(&mut self, context: crate::workspace::CommandContext) {
        #[cfg(test)]
        if let Some(read) = self.receiver_status_read.take() {
            self.status.start(read);
            return;
        }
        self.status.start(super::status::reader(context));
    }

    pub(super) fn poll_receiver_status(&mut self) -> Option<anyhow::Result<(bool, String)>> {
        self.status.poll()
    }

    pub(crate) fn cancel_receiver_status(&mut self) {
        self.status.cancel();
    }

    #[cfg(test)]
    pub(crate) const fn receiver_status_pending(&self) -> bool {
        self.status.pending()
    }

    pub(super) fn poll_refusals(
        &mut self,
        workspace: &Arc<WorkspaceContext>,
        launches: &[(crate::tui::model::SessionHandle, WatchedLaunch)],
    ) -> Vec<super::refusal::CheckedStop> {
        self.refusals
            .poll(self.ownership.as_ref(), workspace, launches)
    }

    pub(super) fn accept_refused_stop(&mut self, checked: &super::refusal::CheckedStop) {
        self.refusals.accepted(&checked.launch);
    }

    pub(crate) fn find_stuck(&mut self) {
        self.clearing.find(self.ownership.as_ref());
    }

    pub(crate) fn clear_stuck(
        &mut self,
        workspace: &Arc<WorkspaceContext>,
        session: crate::ownership::release::StuckSession,
    ) {
        self.clearing
            .clear(self.ownership.as_ref(), workspace, session);
    }

    pub(crate) const fn clearing(&mut self) -> &mut super::clear::Clearing {
        &mut self.clearing
    }

    pub(crate) fn poll_clearing(&mut self) -> Option<super::clear::ClearStep> {
        self.clearing.poll()
    }

    /// Whether this TUI can still claim. Filesystem checks see a lost record or
    /// authority note at once. Maintenance finds damaged database contents.
    pub(crate) fn record_is_usable(&self) -> bool {
        !self.broken
            && self
                .ownership
                .as_ref()
                .is_none_or(|ownership| ownership.record_file().require_current().is_ok())
    }

    pub(crate) const fn recovery_finished(&self) -> bool {
        self.recovery.is_none() && self.reaping.is_none()
    }

    /// True once, on the tick that sees recovery end. A worker that died counts
    /// as ended: every claim is still decided on its own evidence.
    pub(crate) fn poll_recovery(&mut self) -> bool {
        if let Some(worker) = &self.reaping {
            if matches!(worker.try_recv(), Err(TryRecvError::Empty)) {
                return false;
            }
            self.reaping = None;
        }
        let Some(worker) = &self.recovery else {
            return false;
        };
        match worker.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                crate::logging::log("ownership recovery ended without a result");
            }
            Ok(()) => {}
        }
        self.recovery = None;
        true
    }

    /// Free workspace locks on a worker before admitting any new agent.
    pub(crate) fn reap_before_starting(&mut self, workspace: Arc<WorkspaceContext>) {
        let ownership = self.ownership.clone();
        self.reaping = Some(in_background("brain-ownership-locks", move || {
            if let Err(error) = reap_workspace_locks(&workspace, ownership.as_ref()) {
                crate::logging::log(format!("locks were not freed after recovery: {error}"));
            }
        }));
    }

    /// Run maintenance on the next tick, after a server reconnect.
    pub(crate) const fn run_soon(&mut self) {
        self.due = None;
    }

    /// Finish rotations and clear what is proven stopped every 30 seconds.
    /// Queued ownership changes wake this worker early; unsuccessful drains back off.
    /// Returns workspace failures and the first notice of an unusable record.
    pub(crate) fn poll_maintenance(
        &mut self,
        workspace: &Arc<WorkspaceContext>,
        now: Instant,
        launches: impl FnOnce() -> Vec<WatchedLaunch>,
    ) -> Option<String> {
        if let Some(worker) = &self.maintenance {
            let result = match worker.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    crate::logging::log("ownership maintenance ended without a result");
                    self.maintenance = None;
                    self.deferred_retry = Some(now + DEFERRED_RETRY);
                    return None;
                }
                Ok(result) => result,
            };
            self.maintenance = None;
            self.deferred_retry = self
                .ownership
                .as_ref()
                .filter(|ownership| ownership.has_deferred_updates())
                .map(|_| now + DEFERRED_RETRY);
            return self.tell(result);
        }
        let ownership = self.ownership.as_ref()?;
        if !self.recovery_finished() {
            return None;
        }
        let cleanup_due =
            self.deferred_retry.is_none_or(|due| now >= due) && ownership.has_deferred_updates();
        if self.due.is_some_and(|due| now < due) && !cleanup_due {
            return None;
        }
        self.due = Some(now + MAINTENANCE);
        let (ownership, launches) = (ownership.clone(), launches());
        let workspace = Arc::clone(workspace);
        self.maintenance = Some(in_background("brain-ownership-maintenance", move || {
            if let Err(error) = ownership.maintain(|nonce| {
                launches
                    .iter()
                    .find(|launch| launch.nonce == nonce)?
                    .bound()
            }) {
                return MaintenanceResult::RecordFailed(error);
            }
            if let Err(error) = reap_workspace_locks(&workspace, Some(&ownership)) {
                crate::logging::log(format!("locks were not freed after maintenance: {error}"));
                return MaintenanceResult::WorkspaceFailed;
            }
            MaintenanceResult::Complete
        }));
        None
    }

    fn tell(&mut self, result: MaintenanceResult) -> Option<String> {
        match result {
            MaintenanceResult::Complete => {
                self.broken = false;
                None
            }
            MaintenanceResult::WorkspaceFailed => {
                self.broken = false;
                Some("Brain could not check the workspace session locks. It will try again.".into())
            }
            MaintenanceResult::RecordFailed(error) => {
                if matches!(error, RecordError::Lost | RecordError::Damaged(_)) {
                    self.broken = true;
                }
                crate::logging::log(format!("ownership maintenance failed: {error:?}"));
                (self.broken && !std::mem::replace(&mut self.told, true)).then(|| error.to_string())
            }
        }
    }
}

/// A failure stage that can be logged without disclosing workspace data.
#[derive(Debug)]
pub(in crate::tui) enum WorkspaceLockError {
    Open,
    Reap,
}

impl std::fmt::Display for WorkspaceLockError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Open => "could not open the workspace state database",
            Self::Reap => "could not reap the workspace session locks",
        })
    }
}

/// Reopen the selected workspace with its ownership guard. Call only on a worker.
pub(in crate::tui) fn reap_workspace_locks(
    workspace: &WorkspaceContext,
    ownership: Option<&Ownership>,
) -> Result<(), WorkspaceLockError> {
    crate::state::Db::open(workspace)
        .map_err(|_| WorkspaceLockError::Open)?
        .with_ownership(ownership.cloned())
        .reap_dead_locks()
        .map_err(|_| WorkspaceLockError::Reap)
}

/// Run `work` on its own thread. A thread that cannot start reads as one that
/// ended without a result.
pub(in crate::tui) fn in_background<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (done, result) = sync_channel(1);
    let started = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = done.send(work());
        });
    if let Err(error) = started {
        crate::logging::log(format!("{name} did not start: {error}"));
    }
    result
}

fn report(result: Result<Vec<(Owner, Settled)>, RecordError>) {
    match result {
        Ok(settled) => {
            for (owner, settled) in settled {
                crate::logging::log(format!(
                    "ownership recovery launch={} frontend={} result={settled:?}",
                    owner.launch.launch_nonce.get(..8).unwrap_or("?"),
                    owner.launch.frontend.as_str(),
                ));
            }
        }
        Err(error) => crate::logging::log(format!("ownership recovery failed: {error:?}")),
    }
}

#[cfg(test)]
impl OwnershipWork {
    pub(crate) const fn maintenance_pending_for_test(&self) -> bool {
        self.maintenance.is_some()
    }

    pub(crate) fn recovered_for_test(ownership: Option<Ownership>) -> Self {
        Self {
            ownership,
            refusals: super::refusal::Refusals::default(),
            clearing: super::clear::Clearing::default(),
            status: super::status::Status::default(),
            recovery: None,
            maintenance: None,
            reaping: None,
            due: None,
            deferred_retry: None,
            broken: false,
            told: false,
            receiver_status_read: None,
        }
    }

    /// Recovery ends when the sender sends or is dropped.
    pub(crate) fn waiting_for_test(
        ownership: Ownership,
    ) -> (Self, std::sync::mpsc::SyncSender<()>) {
        let (finish, recovery) = sync_channel(1);
        let work = Self {
            recovery: Some(recovery),
            ..Self::recovered_for_test(Some(ownership))
        };
        (work, finish)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::model::SessionRole;
    use crate::ownership::service::Held;
    use crate::ownership::test_support as owned;

    fn wait_for(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_busy_check_does_not_forget_known_record_damage() {
        let mut work = OwnershipWork::recovered_for_test(None);
        assert!(
            work.tell(MaintenanceResult::RecordFailed(RecordError::Damaged(
                "test".to_owned()
            )))
            .is_some()
        );
        assert!(!work.record_is_usable());
        assert_eq!(
            work.tell(MaintenanceResult::RecordFailed(RecordError::Unavailable(
                "busy".to_owned()
            ))),
            None
        );
        assert!(!work.record_is_usable());
        assert_eq!(work.tell(MaintenanceResult::Complete), None);
        assert!(work.record_is_usable());
    }

    #[test]
    fn without_a_record_nothing_waits() {
        let mut work = OwnershipWork::start(None);
        assert!(work.recovery_finished());
        assert!(!work.poll_recovery());
        assert!(work.record_is_usable());
        let home = tempfile::tempdir().unwrap();
        let workspace = super::super::test_support::workspace(home.path());
        let told =
            work.poll_maintenance(&workspace, Instant::now(), || panic!("nothing to maintain"));
        assert_eq!(told, None);
    }

    #[test]
    fn startup_stops_a_leftover_agent_of_this_workspace_only() {
        let home = tempfile::tempdir().unwrap();
        let agents = ["brain", "family"].map(|workspace| {
            let mut lease = owned::ended(home.path(), workspace)
                .claim(owned::identity(workspace, workspace, SessionRole::Main))
                .unwrap();
            owned::Guarded::start(home.path(), &mut lease, workspace)
        });
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut work = OwnershipWork::start(Some(mine.clone()));
        wait_for(|| work.poll_recovery());
        assert!(work.recovery_finished() && !work.poll_recovery());
        assert!(!agents[0].is_running());
        assert!(agents[1].is_running());
        let held = |id: &str| {
            let conversation = crate::ownership::model::NativeConversation {
                frontend: crate::agent::AgentKind::Codex,
                native_id: id.to_owned(),
            };
            mine.protects(Held::Session(&conversation))
        };
        assert!(!held("brain"));
        assert!(held("family"));
    }

    #[test]
    fn startup_clears_proven_stopped_claims_in_another_workspace() {
        let home = tempfile::tempdir().unwrap();
        let dead = owned::ended(home.path(), "family");
        let _lease = dead
            .claim(owned::identity(
                "unstarted",
                "free",
                SessionRole::Additional,
            ))
            .unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let conversation = crate::ownership::model::NativeConversation {
            frontend: crate::agent::AgentKind::Codex,
            native_id: "free".to_owned(),
        };
        assert!(mine.protects(Held::Session(&conversation)));
        let mut work = OwnershipWork::start(Some(mine.clone()));
        wait_for(|| work.poll_recovery());
        assert!(!mine.protects(Held::Session(&conversation)));
    }

    #[test]
    fn maintenance_runs_at_once_then_every_thirty_seconds() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut work = OwnershipWork::start(Some(mine));
        wait_for(|| work.poll_recovery());
        let start = Instant::now();
        let workspace = super::super::test_support::workspace(home.path());
        let asked = std::cell::Cell::new(0);
        let poll = |work: &mut OwnershipWork, now| {
            let told = work.poll_maintenance(&workspace, now, || {
                asked.set(asked.get() + 1);
                Vec::new()
            });
            assert_eq!(told, None);
        };
        poll(&mut work, start);
        assert_eq!(asked.get(), 1);
        wait_for(|| {
            poll(&mut work, start);
            work.maintenance.is_none()
        });
        poll(&mut work, start + MAINTENANCE / 2);
        assert_eq!(asked.get(), 1);
        poll(&mut work, start + MAINTENANCE);
        assert_eq!(asked.get(), 2);
        wait_for(|| {
            poll(&mut work, start + MAINTENANCE);
            work.maintenance.is_none()
        });
        work.run_soon();
        poll(&mut work, start + MAINTENANCE);
        assert_eq!(asked.get(), 3);
        wait_for(|| {
            poll(&mut work, start + MAINTENANCE);
            work.maintenance.is_none()
        });
    }

    /// Break the record, and return what two maintenances tell the person.
    fn told_after(
        home: &tempfile::TempDir,
        broken: impl FnOnce(&std::path::Path),
    ) -> (OwnershipWork, Vec<String>) {
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let path = mine.record_file().path.clone();
        let mut work = OwnershipWork::start(Some(mine));
        wait_for(|| work.poll_recovery());
        assert!(work.record_is_usable());
        broken(&path);
        let workspace = super::super::test_support::workspace(home.path());
        let mut told = Vec::new();
        for round in 0..2 {
            let now = Instant::now() + MAINTENANCE * round;
            told.extend(work.poll_maintenance(&workspace, now, Vec::new));
            wait_for(|| {
                told.extend(work.poll_maintenance(&workspace, now, Vec::new));
                work.maintenance.is_none()
            });
        }
        (work, told)
    }

    #[test]
    fn a_lost_record_is_told_once_and_stops_new_receiver_work_at_once() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let path = mine.record_file().path.clone();
        let work = OwnershipWork::start(Some(mine));
        std::fs::remove_file(path).unwrap();
        assert!(!work.record_is_usable(), "before any maintenance");

        let home = tempfile::tempdir().unwrap();
        let (work, told) = told_after(&home, |path| std::fs::remove_file(path).unwrap());
        assert!(!work.record_is_usable());
        assert_eq!(told, [RecordError::Lost.to_string()]);
    }

    #[test]
    fn a_damaged_record_is_told_once_and_stops_new_receiver_work() {
        // The same file with other content.
        let home = tempfile::tempdir().unwrap();
        let (work, told) = told_after(&home, |path| std::fs::write(path, "no database").unwrap());
        assert!(!work.record_is_usable());
        assert_eq!(told, [RecordError::Damaged(String::new()).to_string()]);
    }

    #[test]
    fn witness_loss_stops_receiver_admission_before_maintenance() {
        for loss in owned::WitnessLoss::ALL {
            let home = tempfile::tempdir().unwrap();
            let mine = owned::ownership(home.path(), "brain", true, std::process::id());
            let note = owned::original_witness(home.path());
            let mut work = OwnershipWork::start(None);
            work.ownership = Some(mine);
            assert!(work.record_is_usable());
            loss.apply(home.path());
            assert!(!work.record_is_usable(), "{loss:?} before maintenance");
            owned::restore_witness(home.path(), &note);
            assert!(work.record_is_usable());
        }
    }

    #[test]
    fn a_record_that_lost_its_identity_stops_receiver_admission_until_it_is_restored() {
        for loss in owned::IdentityLoss::ALL {
            let home = tempfile::tempdir().unwrap();
            let (mut work, told) = told_after(&home, |_| loss.apply(home.path()));
            assert!(!work.record_is_usable(), "{loss:?}");
            assert_eq!(told, [RecordError::Lost.to_string()], "{loss:?}");

            owned::restore_identity(home.path());
            let workspace = super::super::test_support::workspace(home.path());
            let now = Instant::now() + MAINTENANCE * 2;
            let mut told = work.poll_maintenance(&workspace, now, Vec::new);
            wait_for(|| {
                let notice = work.poll_maintenance(&workspace, now, Vec::new);
                if notice.is_some() {
                    told = notice;
                }
                work.maintenance.is_none()
            });
            assert!(work.record_is_usable(), "{loss:?}");
            assert_eq!(told, None, "{loss:?}");
        }
    }

    #[test]
    fn the_ui_check_never_waits_for_the_database() {
        let home = tempfile::tempdir().unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut work = OwnershipWork::start(None);
        work.ownership = Some(mine);
        owned::IdentityLoss::Changed.apply(home.path());
        let writer = rusqlite::Connection::open(crate::ownership::schema::record_path(
            home.path(),
            owned::BOOT,
        ))
        .unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        // Maintenance reads the database and finds out. This only reads files.
        assert!(work.record_is_usable());
    }

    #[test]
    fn damaged_claim_storage_stops_receiver_admission_after_maintenance() {
        for (name, sql) in crate::ownership::claim_storage_tests::damage() {
            let home = tempfile::tempdir().unwrap();
            let mine = owned::ownership(home.path(), "brain", true, std::process::id());
            let _lease = mine
                .claim(owned::identity(
                    "original",
                    "conversation",
                    crate::ownership::model::SessionRole::Main,
                ))
                .unwrap();
            let path = mine.record_file().path.clone();
            let mut work = OwnershipWork::start(Some(mine));
            wait_for(|| work.poll_recovery());
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(sql).unwrap();
            let before = std::fs::read(&path).unwrap();
            let now = Instant::now();
            let workspace = super::super::test_support::workspace(home.path());
            let mut told = Vec::new();
            told.extend(work.poll_maintenance(&workspace, now, Vec::new));
            wait_for(|| {
                told.extend(work.poll_maintenance(&workspace, now, Vec::new));
                work.maintenance.is_none()
            });
            assert!(!work.record_is_usable(), "{name}");
            assert_eq!(told, [RecordError::Damaged(String::new()).to_string()]);
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
    }
}
