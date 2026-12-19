//! Read-only OpenCode session discovery scoped to one selected workspace.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::Deserialize;

use crate::agent::{AgentError, AgentSession};

/// Serialize in-process `opencode session list` discovery probes so concurrent
/// manual-tab restores (Main + Additional) do not collide on OpenCode's local
/// SQLite database.
static IN_PROCESS_SESSION_DISCOVERY: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::agent) struct SessionSnapshot {
    ids: HashSet<String>,
}

impl SessionSnapshot {
    pub(super) fn contains(&self, session: &AgentSession) -> bool {
        self.ids.contains(session.as_str())
    }
}

#[derive(Debug, Deserialize)]
struct ListedSession {
    id: String,
    directory: PathBuf,
    #[serde(default, rename = "parentID", alias = "parentId", alias = "parent_id")]
    parent_id: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    deleted: bool,
}

pub(in crate::agent) fn discover(
    command: &str,
    workspace_root: &Path,
) -> Result<SessionSnapshot, AgentError> {
    discover_with(
        command,
        workspace_root,
        crate::agent::command_probe::Budget::default_now(),
        &crate::agent::command_probe::CancelToken::new(),
    )
}

pub(in crate::agent) fn discover_with(
    command: &str,
    workspace_root: &Path,
    budget: crate::agent::command_probe::Budget,
    cancel: &crate::agent::command_probe::CancelToken,
) -> Result<SessionSnapshot, AgentError> {
    discover_with_runner(workspace_root, budget, cancel, || {
        super::probe::read_only_output_with(
            command,
            &["session", "list", "--format", "json", "--pure"],
            workspace_root,
            "session discovery",
            budget,
            cancel,
        )
    })
}

fn discover_with_runner(
    workspace_root: &Path,
    budget: crate::agent::command_probe::Budget,
    cancel: &crate::agent::command_probe::CancelToken,
    run: impl FnOnce() -> Result<String, AgentError>,
) -> Result<SessionSnapshot, AgentError> {
    let check_gate = || -> Result<(), AgentError> {
        if cancel.is_cancelled() {
            return Err(AgentError::Frontend(
                "OpenCode session discovery cancelled".to_owned(),
            ));
        }
        if budget.effective_end() <= std::time::Instant::now() {
            return Err(AgentError::Frontend(
                "OpenCode session discovery timed out".to_owned(),
            ));
        }
        Ok(())
    };
    check_gate()?;
    let _guard = IN_PROCESS_SESSION_DISCOVERY
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    check_gate()?;
    let output = run()?;
    parse(&output, workspace_root)
}

fn parse(output: &str, workspace_root: &Path) -> Result<SessionSnapshot, AgentError> {
    if output.trim().is_empty() {
        return Ok(SessionSnapshot::default());
    }
    // Discovery output (session ids, directories) never reaches the log.
    let sessions: Vec<ListedSession> = serde_json::from_str(output).map_err(|error| {
        crate::logging::log(format!(
            "opencode session discovery malformed JSON bytes={} error={error}",
            output.len()
        ));
        AgentError::Frontend(
            "OpenCode session discovery returned malformed JSON; run `opencode session list --format json` in the selected workspace".to_owned(),
        )
    })?;
    if sessions.iter().any(|session| session.id.trim().is_empty()) {
        crate::logging::log("opencode session discovery rejected reason=blank_session_id");
        return Err(AgentError::Frontend(
            "OpenCode session discovery returned a blank session ID".to_owned(),
        ));
    }
    let workspace_root = normalize(workspace_root);
    let mut seen: std::collections::HashMap<String, (PathBuf, Option<String>, bool, bool)> =
        std::collections::HashMap::new();
    let mut ids = HashSet::new();
    for session in sessions {
        let dir = normalize(&session.directory);
        let entry = (dir.clone(), session.parent_id.clone(), session.archived, session.deleted);
        if let Some(prev) = seen.get(&session.id) {
            if prev != &entry {
                return Err(AgentError::Frontend(
                    "OpenCode session discovery returned conflicting duplicate session IDs"
                        .to_owned(),
                ));
            }
        } else {
            seen.insert(session.id.clone(), entry);
        }
        if session.parent_id.is_none()
            && !session.archived
            && !session.deleted
            && dir == workspace_root
        {
            ids.insert(session.id);
        }
    }
    Ok(SessionSnapshot { ids })
}

fn normalize(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_unique_live_root_sessions_for_the_exact_workspace() {
        let temporary = tempfile::tempdir().unwrap();
        let workspace = temporary.path().join("workspace");
        let other = temporary.path().join("other");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let output = serde_json::json!([
            {"id":"root","directory":workspace,"unknown":"accepted"},
            {"id":"root","directory":workspace},
            {"id":"child","directory":workspace,"parentID":"root"},
            {"id":"wrong","directory":other},
            {"id":"archived","directory":workspace,"archived":true},
            {"id":"deleted","directory":workspace,"deleted":true}
        ])
        .to_string();

        let snapshot = parse(&output, &workspace).unwrap();

        assert!(snapshot.contains(&AgentSession::new("root").unwrap()));
        for missing in ["child", "wrong", "archived", "deleted"] {
            assert!(!snapshot.contains(&AgentSession::new(missing).unwrap()));
        }
        assert_eq!(snapshot.ids.len(), 1);
    }

    #[test]
    fn accepts_blank_cli_output_and_an_explicit_empty_array() {
        let workspace = Path::new("/workspace");
        assert_eq!(parse("", workspace).unwrap(), SessionSnapshot::default());
        assert_eq!(parse("[]", workspace).unwrap(), SessionSnapshot::default());
    }

    #[test]
    fn malformed_json_and_missing_required_fields_are_actionable_errors() {
        for output in [
            "not json",
            r#"[{"directory":"/workspace"}]"#,
            r#"[{"id":"session"}]"#,
        ] {
            let error = parse(output, Path::new("/workspace")).unwrap_err();
            assert!(error.to_string().contains("malformed JSON"), "{error}");
        }
    }

    #[test]
    fn concurrent_discover_with_serializes_opencode_session_list_invocations() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let temporary = tempfile::tempdir().unwrap();
        let workspace = std::sync::Arc::new(temporary.path().join("workspace"));
        std::fs::create_dir_all(workspace.as_ref()).unwrap();
        let in_flight = std::sync::Arc::new(AtomicBool::new(false));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));

        let mut handles = Vec::new();
        for _ in 0..2 {
            let ws = std::sync::Arc::clone(&workspace);
            let active = std::sync::Arc::clone(&in_flight);
            let bar = std::sync::Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar.wait();
                discover_with_runner(
                    &ws,
                    crate::agent::command_probe::Budget::default_now(),
                    &crate::agent::command_probe::CancelToken::new(),
                    || {
                        if active.swap(true, Ordering::SeqCst) {
                            return Err(AgentError::Frontend(
                                "concurrent OpenCode session discovery overlapped".to_owned(),
                            ));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(120));
                        active.store(false, Ordering::SeqCst);
                        Ok(serde_json::json!([{"id": "ses-1", "directory": ws.as_ref()}])
                            .to_string())
                    },
                )
            }));
        }

        for handle in handles {
            let snapshot = handle
                .join()
                .expect("worker panicked")
                .expect("concurrent OpenCode session discovery must serialize cleanly");
            assert!(snapshot.contains(&AgentSession::new("ses-1").unwrap()));
        }
    }
}
