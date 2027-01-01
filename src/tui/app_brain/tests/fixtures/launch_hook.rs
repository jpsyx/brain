//! The real lifecycle hooks of one launch, running beside the app they report to.

use std::io::Write as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

pub(in crate::tui::app_brain::tests) struct LaunchHook {
    child: Child,
    lifecycle: PathBuf,
}

impl LaunchHook {
    pub(in crate::tui::app_brain::tests) fn start(
        spec: &LaunchSpec,
        kind: AgentKind,
        session: &str,
    ) -> Self {
        let event = serde_json::json!({"source": "resume"});
        Self::run("agent_session_start_hook.py", spec, kind, session, event)
    }

    /// End a turn of `session` that answered `answer`.
    pub(in crate::tui::app_brain::tests) fn stop(
        spec: &LaunchSpec,
        kind: AgentKind,
        session: &str,
        answer: &str,
    ) -> Self {
        let event = serde_json::json!({"last_assistant_message": answer, "turn_id": "turn"});
        Self::run("agent_session_stop_hook.py", spec, kind, session, event)
    }

    fn run(
        script: &str,
        spec: &LaunchSpec,
        kind: AgentKind,
        session: &str,
        mut event: serde_json::Value,
    ) -> Self {
        let id = if kind == AgentKind::Codex {
            "thread_id"
        } else {
            "session_id"
        };
        event[id] = session.into();
        let mut child = Command::new("python3")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("scripts")
                    .join(script),
            )
            .envs(
                spec.environment
                    .iter()
                    .chain(spec.hooks.values())
                    .map(|(key, value)| (key, value)),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        Self {
            child,
            lifecycle: environment_value(spec, "BRAIN_LIFECYCLE_DIR").into(),
        }
    }

    /// Wait until the hook is seen holding the workspace writer.
    pub(in crate::tui::app_brain::tests) fn wait_for_a_try(&mut self, state_db: &Path) {
        let probe = rusqlite::Connection::open(state_db).unwrap();
        probe.busy_timeout(Duration::ZERO).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while probe.execute_batch("BEGIN IMMEDIATE").is_ok() {
            probe.execute_batch("ROLLBACK").unwrap();
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "the hook ended before it waited"
            );
            assert!(Instant::now() < deadline, "the hook never took the writer");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Whether the hook runs and holds its launch's turn. It gives the turn up
    /// only once the machine record has answered it.
    pub(in crate::tui::app_brain::tests) fn has_its_turn(&mut self) -> bool {
        let turn = std::fs::File::open(&self.lifecycle).unwrap();
        self.child.try_wait().unwrap().is_none() && fs2::FileExt::try_lock_exclusive(&turn).is_err()
    }

    pub(in crate::tui::app_brain::tests) fn finish(self) {
        let output = self.child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
