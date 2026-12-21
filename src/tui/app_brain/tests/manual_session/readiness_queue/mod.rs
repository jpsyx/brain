use std::os::unix::fs::PermissionsExt as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use super::*;
use crate::agent::{AgentError, AgentTransport, ChildExitObservation, InputSequence, LaunchSpec};

mod failures;
mod frontends;

pub(super) fn publish_ready_marker(dir: &std::path::Path, kind: AgentKind) {
    let ready_path = dir.join("ready");
    std::fs::write(&ready_path, format!("{}\n", kind.as_str())).unwrap();
    std::fs::set_permissions(&ready_path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

pub(super) fn flash_text(app: &App) -> Option<&str> {
    match app.status.flash()? {
        crate::tui::modal_state::FlashKind::Info(text)
        | crate::tui::modal_state::FlashKind::Error(text) => Some(text.as_str()),
    }
}

pub(super) fn sent_strings(recording: &TransportRecording) -> Vec<String> {
    recording
        .inputs()
        .into_iter()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect()
}

pub(super) struct CountingFailingSendTransport {
    pub(super) send_calls: Arc<AtomicUsize>,
}

impl AgentTransport for CountingFailingSendTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        self.send_calls.fetch_add(1, Ordering::SeqCst);
        Err(AgentError::Transport(
            "broken pipe during ready drain".to_owned(),
        ))
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}

pub(super) struct ControlledExitTransport {
    pub(super) alive: Arc<AtomicBool>,
    pub(super) exit_obs: Arc<std::sync::Mutex<ChildExitObservation>>,
    pub(super) sends: Arc<std::sync::Mutex<Vec<String>>>,
}

impl AgentTransport for ControlledExitTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }

    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.sends
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(&input.flattened()).into_owned());
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn exit_observation(&self) -> ChildExitObservation {
        *self.exit_obs.lock().unwrap()
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }
}
