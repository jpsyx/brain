//! What a TUI does with the record besides claiming. Slow parts belong on a
//! worker.

use super::decision::TuiLife;
use super::handle::Ownership;
use super::model::{BindingReceipt, LaunchState, NativeConversation, Owner};
use super::recovery::{Reach, Settled, sweep};
use super::schema::{Record, RecordError};

/// Which launches of dead TUIs a sweep looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    Machine,
}

/// What a row in the workspace database still names.
#[derive(Debug, Clone, Copy)]
pub enum Held<'a> {
    Session(&'a NativeConversation),
    Instance(&'a str),
}

/// What the TUI finds when a hook refused a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalVerdict {
    /// The refusal is out of date: this launch holds the conversation.
    Ours,
    OpenElsewhere {
        workspace: String,
        title: String,
    },
    /// A dead TUI's agent had it. It is stopped and cleared now.
    LeftBehind,
    /// Its owner ended in the meantime.
    FreeNow,
    Protected,
}

impl Ownership {
    /// Before binding, require the exact claim revision. Once bound, metadata
    /// updates can advance that revision without changing the conversation.
    pub(crate) fn binding_is_current(&self, receipt: &BindingReceipt) -> Result<bool, RecordError> {
        self.with_record(|record| {
            Ok(record
                .owner_of(&receipt.conversation)?
                .is_some_and(|owner| {
                    let launch = owner.launch;
                    launch.tui_id == self.tui_id()
                        && launch.tui_id == receipt.tui_id
                        && launch.launch_nonce == receipt.launch_nonce
                        && matches!(launch.state, LaunchState::Spawning | LaunchState::Running)
                        && (launch.revision == receipt.revision
                            || (launch.revision > receipt.revision
                                && launch.native_id.as_deref()
                                    == Some(&receipt.conversation.native_id)))
                }))
        })
    }

    /// Settle launches of dead TUIs. Uses its own connection, because stopping
    /// an agent can take seconds.
    pub fn recover(
        &self,
        reach: Reach,
        scope: Scope,
    ) -> Result<Vec<(Owner, Settled)>, RecordError> {
        let mut record = self.open_again()?;
        let workspace = &self.0.tui.workspace_id;
        sweep(&mut record, &self.judge(), reach, |owner| {
            scope == Scope::Machine || &owner.launch.workspace_id == workspace
        })
    }

    /// Periodically and after queued updates or a reconnect. Read each own launch's
    /// receipt after taking its snapshot, with no transaction or mutex held.
    /// Missing, unreadable, or unversioned receipts must return `None`.
    pub fn maintain(
        &self,
        mut read_bound: impl FnMut(&str) -> Option<BindingReceipt>,
    ) -> Result<(), RecordError> {
        self.retry_abandoned()?;
        self.retry_updates()?;
        let owners = self.with_record(|record| record.contents())?.owners;
        let tui = self.tui_id();
        for owner in owners.iter().filter(|owner| owner.launch.tui_id == tui) {
            let launch = &owner.launch;
            if let Some(bound) = read_bound(&launch.launch_nonce) {
                self.with_record(|record| record.settle_rotation(tui, launch, &bound))?;
            }
        }
        self.recover(Reach::ClearStopped, Scope::Machine)?;
        Ok(())
    }

    /// Whether another TUI's launch still holds this. An unreadable record
    /// protects everything.
    #[must_use]
    pub fn protects(&self, held: Held<'_>) -> bool {
        let owners = self.with_record(|record| match held {
            Held::Session(conversation) => Ok(record.owner_of(conversation)?.into_iter().collect()),
            Held::Instance(instance) => record.instance_owners(instance),
        });
        owners.map_or(true, |owners: Vec<Owner>| {
            owners
                .iter()
                .any(|owner| owner.launch.tui_id != self.tui_id())
        })
    }

    /// Check a refusal file against the record. The file alone proves nothing.
    pub fn judge_refusal(
        &self,
        nonce: &str,
        conversation: &NativeConversation,
    ) -> Result<RefusalVerdict, RecordError> {
        let Some(owner) = self.with_record(|record| record.owner_of(conversation))? else {
            return Ok(RefusalVerdict::FreeNow);
        };
        if owner.launch.launch_nonce == nonce {
            return Ok(RefusalVerdict::Ours);
        }
        let judge = self.judge();
        if judge.tui(&owner.tui) != TuiLife::Gone {
            return Ok(RefusalVerdict::OpenElsewhere {
                workspace: owner.tui.workspace_name,
                title: owner.launch.tab_title,
            });
        }
        self.record_file().require_current()?;
        let settled = judge.settle(&owner, Reach::StopIdentified, &mut self.clone())?;
        Ok(match settled {
            Settled::Cleared => RefusalVerdict::LeftBehind,
            Settled::Changed => match self.with_record(|record| record.owner_of(conversation))? {
                None => RefusalVerdict::FreeNow,
                Some(now) if now.launch.launch_nonce == nonce => RefusalVerdict::Ours,
                Some(now) if judge.tui(&now.tui) != TuiLife::Gone => {
                    RefusalVerdict::OpenElsewhere {
                        workspace: now.tui.workspace_name,
                        title: now.launch.tab_title,
                    }
                }
                Some(_) => RefusalVerdict::Protected,
            },
            Settled::InUse => RefusalVerdict::OpenElsewhere {
                workspace: owner.tui.workspace_name,
                title: owner.launch.tab_title,
            },
            Settled::StillRunning | Settled::Protected(_) => RefusalVerdict::Protected,
        })
    }

    /// Show `title` for the tab `instance` from now on.
    pub fn rename(&self, instance: &str, title: &str) -> Result<(), RecordError> {
        let tui = self.tui_id();
        self.with_record(|record| record.rename(tui, instance, title))
    }

    /// Let go of the closed Main's conversation: this TUI quits, or Main starts
    /// over with another one.
    pub fn release_reserved_main(&self) -> Result<(), RecordError> {
        let tui = self.tui_id();
        self.with_record(|record| {
            for Owner { launch, .. } in record.contents()?.owners {
                if launch.tui_id == tui && launch.state == LaunchState::Reserved {
                    record.release(tui, &launch.launch_nonce)?;
                }
            }
            Ok(())
        })
    }

    /// The last step of a quit. Returns the launches whose agents would not stop.
    pub fn leave(&self) -> Result<Vec<Owner>, RecordError> {
        self.retry_abandoned()?;
        self.retry_updates()?;
        self.release_reserved_main()?;
        let tui = self.tui_id();
        self.with_record(|record| {
            record.remove_idle_tui(tui)?;
            let owners = record.contents()?.owners;
            Ok(owners
                .into_iter()
                .filter(|owner| owner.launch.tui_id == tui)
                .collect())
        })
    }

    fn open_again(&self) -> Result<Record, RecordError> {
        self.record_file().require_current()?;
        let record = Record::open(&self.0.home.path, &self.0.home.boot_id)?;
        if record.file.identity != self.record_file().identity {
            return Err(RecordError::Lost);
        }
        Ok(record)
    }
}
