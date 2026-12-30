//! The controller's side of the ownership record.

use super::{AgentController, bundle};

use std::io::{self, ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use crate::agent::{AgentError, AgentKind, AgentSession, LaunchRequest, SessionPlan, registration};
use crate::ownership::decision::Unproven;
use crate::ownership::handle::{ClaimRefusal, LaunchIdentity, Ownership};
use crate::ownership::lease::LaunchLease;
use crate::ownership::model::NativeConversation;
use crate::ownership::release::address;
use crate::ownership::schema::RecordError;

/// Hold a recorded start for a test only. A missing or broken gate never stops
/// an agent from starting, and one deadline bounds connection and reply waits.
pub(super) fn wait_at_test_spawn_gate(path: Option<std::ffi::OsString>) {
    let Some(path) = path else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let path = std::path::PathBuf::from(path);
    let waited = (|| -> anyhow::Result<()> {
        let mut gate = crate::server::control::connect::connect_until(&path, deadline)?;
        exchange_at_spawn_gate(&mut gate, deadline, Instant::now)?;
        Ok(())
    })();
    if let Err(error) = waited {
        crate::logging::log(format!("spawn test gate skipped: {error}"));
    }
}

pub(super) fn exchange_at_spawn_gate(
    gate: &mut (impl Read + Write),
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
) -> io::Result<()> {
    // connect_until leaves the socket nonblocking. Check the deadline even
    // between the retries that write_all and read_exact would hide.
    let mut ready = b"ready".as_slice();
    loop {
        if now() >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        let writing = !ready.is_empty();
        let result = if writing {
            gate.write(ready)
        } else {
            gate.read(&mut [0])
        };
        match result {
            Ok(0) if writing => return Err(ErrorKind::WriteZero.into()),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(sent) if writing => ready = &ready[sent..],
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                let left = deadline.saturating_duration_since(now());
                std::thread::park_timeout(left.min(Duration::from_millis(1)));
            }
            Err(error) => return Err(error),
        }
    }
}

impl From<RecordError> for AgentError {
    fn from(error: RecordError) -> Self {
        crate::logging::log(format!("ownership record failed: {error:?}"));
        Self::OwnershipUnavailable(error.to_string())
    }
}

impl From<ClaimRefusal> for AgentError {
    fn from(refusal: ClaimRefusal) -> Self {
        match refusal {
            ClaimRefusal::Open { workspace, title } => Self::ConversationOpen { workspace, title },
            ClaimRefusal::Protected { owner, why } => Self::ConversationProtected {
                address: address(&owner),
                restart: why == Unproven::NoProcessRecorded,
            },
            ClaimRefusal::Record(error) => error.into(),
        }
    }
}

/// The session ID the agent will really use, when that is known before it
/// starts. A fresh receiver run has only a placeholder.
pub(super) fn known_native_id(
    kind: AgentKind,
    plan: &SessionPlan,
    receiver: bool,
) -> Option<String> {
    match plan {
        SessionPlan::Resume(session) => Some(session.as_str().to_owned()),
        SessionPlan::Fresh(session) if registration(kind).accepts_session_id() && !receiver => {
            Some(session.as_str().to_owned())
        }
        SessionPlan::Fresh(_) => None,
    }
}

/// Claim before the agent exists. `None` when this controller has no record.
pub(super) fn claim_launch(
    ownership: Option<&Ownership>,
    kind: AgentKind,
    request: &LaunchRequest,
    instance_id: Option<&str>,
    nonce: &str,
) -> Result<Option<LaunchLease>, AgentError> {
    let Some(ownership) = ownership else {
        return Ok(None);
    };
    let Some((role, title)) = request.session_role() else {
        return Err(AgentError::OwnershipUnavailable(
            "Brain could not record what this session is for.".to_owned(),
        ));
    };
    let receiver = request.actor().channel().as_str() != "interactive";
    let lease = ownership.claim(LaunchIdentity {
        nonce: nonce.to_owned(),
        instance_id: instance_id.map(str::to_owned),
        tab_title: title.to_owned(),
        role,
        frontend: kind,
        native_id: known_native_id(kind, request.session_plan(), receiver),
    })?;
    Ok(Some(lease))
}

/// The agent never started or its whole group is confirmed stopped.
pub(super) fn give_back(lease: &mut Option<LaunchLease>) {
    if let Some(held) = lease.as_mut() {
        match held.spawn_failed() {
            Ok(()) | Err(RecordError::Damaged(_) | RecordError::Lost) => *lease = None,
            Err(error) => {
                crate::logging::log(format!("ownership claim was not given back: {error:?}"));
            }
        }
    }
}

/// The agent exists, or may exist. From here only proof frees the conversation.
pub(super) fn keep_running(lease: Option<&LaunchLease>, child_pid: Option<u32>) {
    if let (Some(lease), Some(pid)) = (lease, child_pid)
        && let Err(error) = lease.mark_running(pid)
    {
        crate::logging::log(format!(
            "ownership record missed a started agent: {error:?}"
        ));
    }
}

impl AgentController {
    pub(crate) fn check_fresh_fallback(&self, saved: &AgentSession) -> Result<(), AgentError> {
        if let Some(ownership) = &self.ownership {
            ownership.check_fresh_fallback(&NativeConversation {
                frontend: self.kind(),
                native_id: saved.as_str().to_owned(),
            })?;
        }
        Ok(())
    }

    /// The lease can outlive the bundle when confirming exit must wait.
    pub(crate) fn lease_nonce(&self) -> Option<&str> {
        self.active_lease.as_ref().map(LaunchLease::nonce)
    }

    /// Snapshot the identity and private receipt location without reading it.
    pub(crate) fn watched_launch(&self) -> Option<super::watch::WatchedLaunch> {
        let bundle = self.active_bundle.as_ref()?;
        Some(super::watch::WatchedLaunch {
            tui_id: self.ownership.as_ref()?.tui_id(),
            nonce: bundle.launch_nonce().to_owned(),
            frontend: self.frontend.kind(),
            lifecycle_dir: bundle.lifecycle_dir().to_path_buf(),
        })
    }

    /// Whether this controller still holds an unstopped post-spawn failed-shutdown
    /// bundle that blocks duplicate launches and DB release until `shutdown()` succeeds.
    #[must_use]
    pub(crate) fn has_pending_cleanup(&self) -> bool {
        self.active_bundle
            .as_ref()
            .is_some_and(bundle::LaunchBundle::is_cleanup_pending)
            || (self.active_lease.is_some() && self.active_bundle.is_none())
    }

    /// Shut down the active child through its transport.
    pub fn shutdown(&mut self) -> Result<(), AgentError> {
        self.shutdown_with(false).map(|_| ())
    }

    /// Try an interactive stop. `false` retains custody for an automatic retry.
    pub(crate) fn shutdown_interactive(&mut self) -> Result<bool, AgentError> {
        self.shutdown_with(true)
    }

    fn shutdown_with(&mut self, immediate: bool) -> Result<bool, AgentError> {
        if self.shutdown {
            if !immediate && let Some(ownership) = &self.ownership {
                ownership.retry_abandoned()?;
            }
            return Ok(true);
        }
        let revoke_err = self
            .active_bundle
            .as_ref()
            .and_then(|bundle| bundle.revoke_grant().err());
        let frontend = self.frontend.kind().as_str();
        let started = std::time::Instant::now();
        if let Some(lease) = self.active_lease.as_ref() {
            let stopping = if immediate {
                lease.try_mark_stopping()
            } else {
                lease.mark_stopping()
            };
            if let Err(error) = stopping {
                if immediate && matches!(error, RecordError::Busy) {
                    if let Some(bundle) = self.active_bundle.as_mut() {
                        bundle.mark_cleanup_pending();
                    }
                    return revoke_err.map_or(Ok(false), Err);
                }
                crate::logging::log(format!("ownership record missed a stop: {error:?}"));
            }
        }
        let transport_result = self.transport.shutdown();
        let elapsed_ms = started.elapsed().as_millis();
        match &transport_result {
            Ok(()) => crate::logging::log(format!(
                "agent shutdown ok frontend={frontend} elapsed_ms={elapsed_ms}"
            )),
            Err(error) => crate::logging::log(format!(
                "agent shutdown failed frontend={frontend} elapsed_ms={elapsed_ms} error={error}"
            )),
        }
        if let Err(error) = transport_result {
            if let Some(bundle) = self.active_bundle.as_mut() {
                bundle.mark_cleanup_pending();
            }
            return Err(error);
        }
        if let Some(error) = revoke_err {
            if let Some(bundle) = self.active_bundle.as_mut() {
                bundle.mark_cleanup_pending();
            }
            return Err(error);
        }
        if let Some(bundle) = self.active_bundle.take()
            && let Err(boxed) = bundle.confirm_exit_and_cleanup()
        {
            let (mut retained, error) = *boxed;
            retained.mark_cleanup_pending();
            self.active_bundle = Some(retained);
            return Err(error);
        }
        if let Some(lease) = self.active_lease.as_mut() {
            let confirmed = if immediate {
                lease.try_confirm_exit()
            } else {
                lease.confirm_exit()
            };
            match confirmed {
                Err(RecordError::Busy) if immediate => return Ok(false),
                Ok(())
                | Err(
                    crate::ownership::schema::RecordError::Damaged(_)
                    | crate::ownership::schema::RecordError::Lost,
                ) => self.active_lease = None,
                Err(error) => return Err(error.into()),
            }
        }
        if !immediate && let Some(ownership) = &self.ownership {
            ownership.retry_abandoned()?;
        }
        self.shutdown = true;
        Ok(true)
    }
}
