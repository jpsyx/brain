//! The real `SessionStart` hook, running beside the app it reports to.

use std::io::Write as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

pub(in crate::tui::app_brain::tests) struct StartHook(Child);

impl StartHook {
    pub(in crate::tui::app_brain::tests) fn start(
        spec: &LaunchSpec,
        kind: AgentKind,
        session: &str,
    ) -> Self {
        let payload = if kind == AgentKind::Codex {
            serde_json::json!({"thread_id":session,"source":"resume"})
        } else {
            serde_json::json!({"session_id":session,"source":"resume"})
        };
        let mut child = Command::new("python3")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/agent_session_start_hook.py"))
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
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        Self(child)
    }

    /// Wait until the hook is seen holding the workspace writer.
    pub(in crate::tui::app_brain::tests) fn wait_for_a_try(&mut self, state_db: &Path) {
        let probe = rusqlite::Connection::open(state_db).unwrap();
        probe.busy_timeout(Duration::ZERO).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while probe.execute_batch("BEGIN IMMEDIATE").is_ok() {
            probe.execute_batch("ROLLBACK").unwrap();
            assert!(
                self.0.try_wait().unwrap().is_none(),
                "the hook ended before it waited"
            );
            assert!(Instant::now() < deadline, "the hook never took the writer");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(in crate::tui::app_brain::tests) fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }

    pub(in crate::tui::app_brain::tests) fn finish(self) {
        let output = self.0.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
