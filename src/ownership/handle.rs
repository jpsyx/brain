//! This TUI's place in the ownership record.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::decision::{
    AgentLife, ClaimDecision, TuiLife, Unproven, claim_decision, claimable, other_launch_decision,
};
use super::guard::Guards;
use super::lease::LaunchLease;
use super::model::{LaunchRow, LaunchState, NativeConversation, Owner, SessionRole, TuiId, TuiRow};
use super::process::{ProcessProbe, SystemProbe, boot_id};
use super::recovery::{Judge, Reach, Settled};
use super::schema::{Record, RecordError, RecordFile};
use super::store::{ClaimOutcome, Expected};
use crate::agent::AgentKind;

/// Decisions restart when the record moved on. This many times is a defect.
const MAX_DECISIONS: usize = 8;

/// Why a launch may not have a conversation.
#[derive(Debug)]
pub enum ClaimRefusal {
    Open { workspace: String, title: String },
    Protected { owner: Box<Owner>, why: Unproven },
    Record(RecordError),
}

impl From<RecordError> for ClaimRefusal {
    fn from(error: RecordError) -> Self {
        Self::Record(error)
    }
}

/// What the controller knows about a launch before it starts.
#[derive(Debug, Clone)]
pub struct LaunchIdentity {
    pub nonce: String,
    pub instance_id: Option<String>,
    pub tab_title: String,
    pub role: SessionRole,
    pub frontend: AgentKind,
    /// `None` when the frontend picks the session ID itself.
    pub native_id: Option<String>,
}

/// Where this boot's record is, and how to look at processes and live locks.
#[derive(Clone)]
pub struct Home {
    pub path: PathBuf,
    pub boot_id: String,
    pub probe: Arc<dyn ProcessProbe>,
    pub lock_held: fn(&Path, &str) -> Option<bool>,
    /// The Brain that runs as an agent's guard. `None` only in tests.
    pub guard_program: Option<PathBuf>,
}

impl Home {
    /// This computer, since its last start.
    pub fn new(path: PathBuf, lock_held: fn(&Path, &str) -> Option<bool>) -> std::io::Result<Self> {
        Ok(Self {
            path,
            boot_id: boot_id()?,
            probe: Arc::new(SystemProbe),
            lock_held,
            guard_program: Some(std::env::current_exe()?),
        })
    }

    #[must_use]
    pub fn guards(&self) -> Guards {
        Guards::new(&self.path, &self.boot_id)
    }

    pub(crate) fn judge(&self) -> Judge<'_> {
        Judge {
            home: &self.path,
            probe: &*self.probe,
            guards: self.guards(),
            lock_held: &self.lock_held,
        }
    }
}

pub(super) struct Inner {
    pub(super) home: Home,
    pub(super) tui: TuiRow,
    file: RecordFile,
    pub(super) record: Mutex<Record>,
    pub(super) abandoned: Mutex<Vec<LaunchRow>>,
    pub(super) updates: super::updates::Updates,
}

/// Cheap to clone. Every controller of this TUI shares it.
#[derive(Clone)]
pub struct Ownership(pub(super) Arc<Inner>);

impl Ownership {
    /// Add this TUI to this boot's record.
    pub fn register(home: Home, tui: TuiRow) -> Result<Self, RecordError> {
        let record = Record::open(&home.path, &home.boot_id)?;
        record.insert_tui(&tui)?;
        Ok(Self(Arc::new(Inner {
            home,
            tui,
            file: record.file.clone(),
            record: Mutex::new(record),
            abandoned: Mutex::default(),
            updates: super::updates::Updates::default(),
        })))
    }

    #[must_use]
    pub fn tui_id(&self) -> TuiId {
        self.0.tui.tui_id
    }

    /// The record this TUI is in. `require_current` fails once it is lost.
    #[must_use]
    pub fn record_file(&self) -> &RecordFile {
        &self.0.file
    }

    /// Run one short transaction on this boot's record. Its result counts only
    /// if the record was still this boot's one afterwards.
    pub(super) fn with_record<T>(
        &self,
        run: impl FnOnce(&mut Record) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        let mut record = self.0.record.lock().unwrap_or_else(PoisonError::into_inner);
        self.0.file.require_current()?;
        let value = run(&mut record)?;
        drop(record);
        self.0.file.require_current()?;
        Ok(value)
    }

    #[cfg(test)]
    pub(crate) fn record_locked_for_test(&self) -> bool {
        matches!(
            self.0.record.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    }

    #[must_use]
    pub fn home(&self) -> &Home {
        &self.0.home
    }

    pub(super) fn judge(&self) -> Judge<'_> {
        self.0.home.judge()
    }

    /// A frontend can reject a saved session precisely because another TUI has
    /// it open. Check the saved ID before a fresh plan would discard it.
    pub(crate) fn check_fresh_fallback(
        &self,
        conversation: &NativeConversation,
    ) -> Result<(), ClaimRefusal> {
        let read_owner = || self.with_record(|record| record.owner_of(conversation));
        let mut current = read_owner()?;
        for _ in 0..MAX_DECISIONS {
            let Some(owner) = current else {
                return Ok(());
            };
            let (tui, agent) = self.owner_lives(&owner);
            current = read_owner()?;
            if current.as_ref() != Some(&owner) {
                continue;
            }
            return match other_launch_decision(self.tui_id(), &owner, tui, agent) {
                ClaimDecision::Grant | ClaimDecision::Transfer | ClaimDecision::ClearThenGrant => {
                    Ok(())
                }
                // Checking a fallback grants no authority to stop or clear an agent.
                ClaimDecision::StopThenDecideAgain => Err(protected(&owner, Unproven::Unreadable)),
                ClaimDecision::RefuseOpen => Err(open(&owner)),
                ClaimDecision::RefuseProtected(why) => Err(protected(&owner, why)),
            };
        }
        Err(RecordError::Unavailable("the claim kept changing".to_owned()).into())
    }

    /// Claim before the agent exists. Slow: it may stop a leftover agent. Never
    /// on the UI thread.
    pub fn claim(&self, launch: LaunchIdentity) -> Result<LaunchLease, ClaimRefusal> {
        self.retry_abandoned()?;
        let frontend = launch.frontend;
        let conversation = launch
            .native_id
            .map(|native_id| NativeConversation {
                frontend,
                native_id,
            })
            .and_then(claimable);
        let row = LaunchRow {
            launch_nonce: launch.nonce,
            tui_id: self.tui_id(),
            workspace_id: self.0.tui.workspace_id.clone(),
            instance_id: launch.instance_id,
            tab_title: launch.tab_title,
            role: launch.role,
            frontend,
            native_id: conversation.as_ref().map(|found| found.native_id.clone()),
            state: LaunchState::Claimed,
            agent: None,
            revision: 1,
        };
        for _ in 0..MAX_DECISIONS {
            let owner = match &conversation {
                Some(conversation) => self.with_record(|record| record.owner_of(conversation))?,
                None => None,
            };
            let Some(expected) = self.decide(&row.launch_nonce, owner.as_ref())? else {
                continue;
            };
            let outcome =
                self.with_record(|record| record.claim(&row, conversation.as_ref(), expected))?;
            if outcome == ClaimOutcome::Granted {
                if let Expected::Replace(ended) = expected {
                    self.0.home.guards().remove(&ended.launch.launch_nonce);
                }
                return Ok(LaunchLease::new(self.clone(), row));
            }
        }
        Err(RecordError::Unavailable("the claim kept changing".to_owned()).into())
    }

    fn owner_lives(&self, owner: &Owner) -> (TuiLife, AgentLife) {
        let judge = self.judge();
        let tui = judge.tui(&owner.tui);
        // The agent of a live TUI is that TUI's business.
        let agent = if tui == TuiLife::Gone {
            judge.agent(owner)
        } else {
            AgentLife::Running
        };
        (tui, agent)
    }

    /// `None` means decide again.
    fn decide<'a>(
        &self,
        nonce: &str,
        owner: Option<&'a Owner>,
    ) -> Result<Option<Expected<'a>>, ClaimRefusal> {
        let Some(found) = owner else {
            return Ok(Some(Expected::Free));
        };
        let (tui, agent) = self.owner_lives(found);
        match claim_decision(nonce, self.tui_id(), Some((found, tui, agent))) {
            ClaimDecision::Grant => Ok(Some(Expected::Free)),
            ClaimDecision::Transfer | ClaimDecision::ClearThenGrant => {
                Ok(Some(Expected::Replace(found)))
            }
            ClaimDecision::StopThenDecideAgain => {
                self.0.file.require_current()?;
                let settled =
                    self.judge()
                        .settle(found, Reach::StopIdentified, &mut self.clone())?;
                match settled {
                    Settled::Protected(why) => Err(protected(found, why)),
                    Settled::StillRunning => Err(protected(found, Unproven::Unreadable)),
                    Settled::Cleared | Settled::Changed | Settled::InUse => Ok(None),
                }
            }
            ClaimDecision::RefuseOpen => Err(open(found)),
            ClaimDecision::RefuseProtected(why) => Err(protected(found, why)),
        }
    }
}

fn open(owner: &Owner) -> ClaimRefusal {
    ClaimRefusal::Open {
        workspace: owner.tui.workspace_name.clone(),
        title: owner.launch.tab_title.clone(),
    }
}

fn protected(owner: &Owner, why: Unproven) -> ClaimRefusal {
    ClaimRefusal::Protected {
        owner: Box::new(owner.clone()),
        why,
    }
}
