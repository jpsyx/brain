use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ControllerEvent {
    SubmitNow,
    QueueAfterActiveTurn,
    QueueDelivered,
    StartNewSession,
    ScrollUp(usize),
    ScrollDown(usize),
    Shutdown,
}

#[derive(Clone, Default)]
pub(crate) struct ControllerRecording(Arc<Mutex<Vec<ControllerEvent>>>);

impl ControllerRecording {
    fn record(&self, event: ControllerEvent) {
        self.0.lock().expect("controller recording").push(event);
    }

    pub(crate) fn events(&self) -> Vec<ControllerEvent> {
        self.0.lock().expect("controller recording").clone()
    }
}

struct RecordingFrontend {
    kind: AgentKind,
    recording: ControllerRecording,
    available: bool,
}

impl AgentFrontend for RecordingFrontend {
    fn kind(&self) -> AgentKind {
        self.kind
    }

    fn configured_command(&self) -> Option<&str> {
        None
    }

    fn ensure_available(&self) -> Result<(), AgentError> {
        if self.available {
            Ok(())
        } else {
            Err(AgentError::Frontend("injected shutdown failure".to_owned()))
        }
    }

    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, AgentError> {
        Ok(LaunchSpec::new(
            "recording-agent",
            request.workspace().root().to_path_buf(),
            Vec::new(),
            HookMetadata::none(),
        ))
    }

    fn input_for(
        &self,
        action: crate::agent::AgentAction<'_>,
    ) -> Result<InputSequence, AgentError> {
        Ok(match action {
            crate::agent::AgentAction::TypeText(text) => InputSequence::text(text),
            crate::agent::AgentAction::SubmitNow => {
                self.recording.record(ControllerEvent::SubmitNow);
                InputSequence::bytes(b"\r")
            }
            crate::agent::AgentAction::FollowUpAfterActiveTurn(text) => {
                self.recording.record(ControllerEvent::QueueAfterActiveTurn);
                InputSequence::text_then_key(text, b"\x1dqueue")
            }
            crate::agent::AgentAction::StartNewSession => {
                self.recording.record(ControllerEvent::StartNewSession);
                InputSequence::bytes(b"/new\r")
            }
        })
    }

    fn completion_strategy(&self) -> Result<CompletionStrategy, AgentError> {
        Ok(CompletionStrategy::Hook)
    }

    fn resume_candidate_exists(&self, _session: &AgentSession) -> Result<bool, AgentError> {
        Ok(true)
    }

    fn response_id(&self, session: &AgentSession) -> Result<String, AgentError> {
        Ok(session.as_str().to_owned())
    }

    fn can_resume_response_session(&self, _session: &AgentSession) -> Result<bool, AgentError> {
        Ok(true)
    }
}

struct RecordingTransport {
    recording: ControllerRecording,
    alive: bool,
    snapshot: String,
}

impl AgentTransport for RecordingTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        self.alive = true;
        Ok(())
    }

    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        if input.flattened().ends_with(b"\x1dqueue") {
            self.recording.record(ControllerEvent::QueueDelivered);
        }
        Ok(())
    }

    fn snapshot(&self) -> String {
        self.snapshot.clone()
    }

    fn is_alive(&self) -> bool {
        self.alive
    }

    fn exit_observation(&self) -> crate::agent::ChildExitObservation {
        if self.alive {
            crate::agent::ChildExitObservation::Running
        } else {
            crate::agent::ChildExitObservation::Exited { success: false }
        }
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.recording.record(ControllerEvent::Shutdown);
        self.alive = false;
        Ok(())
    }

    fn scroll_up(&mut self, rows: usize) {
        self.recording.record(ControllerEvent::ScrollUp(rows));
    }

    fn scroll_down(&mut self, rows: usize) {
        self.recording.record(ControllerEvent::ScrollDown(rows));
    }

    fn terminal_rows(&self) -> u16 {
        40
    }
}

#[derive(Clone, Default)]
pub(crate) struct LaunchRecording(pub(crate) Arc<Mutex<Vec<LaunchSpec>>>);

pub(crate) struct LaunchRecordingTransport {
    pub(crate) recording: LaunchRecording,
    pub(crate) alive: bool,
}

#[derive(Clone, Default)]
pub(crate) struct TransportRecording(Arc<Mutex<TransportState>>);

#[derive(Default)]
struct TransportState {
    launch_specs: Vec<LaunchSpec>,
    inputs: Vec<Vec<u8>>,
    shutdowns: usize,
    alive: bool,
    spawn_errors: std::collections::VecDeque<String>,
    shutdown_errors: std::collections::VecDeque<String>,
}

impl TransportRecording {
    pub(crate) fn transport(&self) -> Box<dyn AgentTransport> {
        Box::new(ObservedTransport {
            recording: self.clone(),
        })
    }

    pub(crate) fn fail_next_spawn(&self, message: impl Into<String>) {
        self.0
            .lock()
            .expect("transport recording")
            .spawn_errors
            .push_back(message.into());
    }

    pub(crate) fn fail_next_shutdown(&self, message: impl Into<String>) {
        self.0
            .lock()
            .expect("transport recording")
            .shutdown_errors
            .push_back(message.into());
    }

    pub(crate) fn launch_specs(&self) -> Vec<LaunchSpec> {
        self.0
            .lock()
            .expect("transport recording")
            .launch_specs
            .clone()
    }

    pub(crate) fn inputs(&self) -> Vec<Vec<u8>> {
        self.0.lock().expect("transport recording").inputs.clone()
    }

    pub(crate) fn shutdowns(&self) -> usize {
        self.0.lock().expect("transport recording").shutdowns
    }

    pub(crate) fn set_alive(&self, alive: bool) {
        self.0.lock().expect("transport recording").alive = alive;
    }
}

struct ObservedTransport {
    recording: TransportRecording,
}

impl AgentTransport for ObservedTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        let mut state = self.recording.0.lock().expect("transport recording");
        state.launch_specs.push(spec.clone());
        if let Some(message) = state.spawn_errors.pop_front() {
            state.alive = true;
            drop(state);
            return Err(AgentError::Transport(message));
        }
        state.alive = true;
        drop(state);
        Ok(())
    }

    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.recording
            .0
            .lock()
            .expect("transport recording")
            .inputs
            .push(input.flattened());
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.recording.0.lock().expect("transport recording").alive
    }

    fn exit_observation(&self) -> crate::agent::ChildExitObservation {
        if self.is_alive() {
            crate::agent::ChildExitObservation::Running
        } else {
            crate::agent::ChildExitObservation::Exited { success: false }
        }
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        let mut state = self.recording.0.lock().expect("transport recording");
        state.shutdowns += 1;
        if let Some(message) = state.shutdown_errors.pop_front() {
            return Err(AgentError::Transport(message));
        }
        state.alive = false;
        drop(state);
        Ok(())
    }
}

impl AgentTransport for LaunchRecordingTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.recording
            .0
            .lock()
            .expect("launch recording")
            .push(spec.clone());
        self.alive = true;
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.alive
    }

    fn exit_observation(&self) -> crate::agent::ChildExitObservation {
        if self.alive {
            crate::agent::ChildExitObservation::Running
        } else {
            crate::agent::ChildExitObservation::Exited { success: false }
        }
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.alive = false;
        Ok(())
    }
}

pub(crate) fn recording_controller(
    app: &App,
    alive: bool,
    snapshot: &str,
) -> (AgentController, ControllerRecording) {
    recording_controller_for_actor(app, app.brain.interactive_actor().clone(), alive, snapshot)
}

pub(crate) fn recording_controller_for_actor(
    app: &App,
    actor: crate::actor::ActorContext,
    alive: bool,
    snapshot: &str,
) -> (AgentController, ControllerRecording) {
    let recording = ControllerRecording::default();
    let controller = AgentController::new(
        Arc::clone(&app.context.command().workspace),
        actor,
        Box::new(RecordingFrontend {
            kind: app.context.agent_kind(),
            recording: recording.clone(),
            available: true,
        }),
        Box::new(RecordingTransport {
            recording: recording.clone(),
            alive,
            snapshot: snapshot.to_owned(),
        }),
    );
    (controller, recording)
}


/// A transport whose spawn always fails, for the launch-failure paths.
pub(crate) struct FailingSpawnTransport;

impl AgentTransport for FailingSpawnTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Err(AgentError::Transport("injected spawn failure".to_owned()))
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        false
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}
