//! The completion signal for a skill session.
//!
//! A skill session runs in a separate, untracked brain-panel tab. Once its run
//! is truly done, it POSTs to its ingress-scoped local brain route with the
//! one-time token brain handed it in [`super::prompt::TOKEN_ENV`].
//!
//! Each live run is backed by a TUI-registered exclusive slot file under the
//! workspace's private UUID cache directory (`slot.rs`). The server never
//! creates directories or slots on POST, validates workspace/capability/liveness
//! under the slot's exclusive `fs2` lock, publishes the first valid signal
//! atomically without replacement, and the TUI retires the slot under the same
//! lock before unlinking.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

mod slot;
#[cfg(test)]
mod slot_tests;

pub use slot::{PublishOutcome, publish_authorized as record_done_authorized, register_slot};

/// Signal paths already reported as malformed or unreadable. `read_signal`
/// runs on every event-loop tick, so a broken file is logged once, not once
/// per tick; the entry clears when the file parses or disappears.
static REPORTED_SIGNALS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn report_signal_problem_once(path: &std::path::Path, message: String) {
    let reported = REPORTED_SIGNALS.get_or_init(|| Mutex::new(HashSet::new()));
    let first = reported
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_path_buf());
    if first {
        crate::logging::log(message);
    }
}

fn forget_signal_problem(path: &std::path::Path) {
    if let Some(reported) = REPORTED_SIGNALS.get() {
        reported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(path);
    }
}

/// A parsed completion signal: the one-time token, plus the paths this run
/// declared must exist before its tab may close (empty when none were declared).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal {
    pub token: String,
    pub require: Vec<String>,
}

/// Where one workspace's skill-session signals land in its UUID-scoped cache.
#[must_use]
pub fn done_dir(workspace: &crate::workspace::WorkspaceContext) -> PathBuf {
    workspace.paths().cache_dir().join("skill-sessions")
}

/// Where one session's completion signal lands. `None` for a token that isn't a
/// safe file name.
#[must_use]
pub fn done_path(workspace: &crate::workspace::WorkspaceContext, token: &str) -> Option<PathBuf> {
    is_token_safe(token).then(|| done_dir(workspace).join(format!("{token}.json")))
}

/// Whether a token may be used as a file name.
#[must_use]
pub fn is_token_safe(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 128
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Parse a `{"token": "...", "require": [...]}` completion-signal document.
#[must_use]
pub fn parse_signal(raw: &str) -> Option<Signal> {
    let value: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let token = value.get("token")?.as_str()?.trim();
    if !is_token_safe(token) {
        return None;
    }
    let require = value
        .get("require")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(Signal {
        token: token.to_owned(),
        require,
    })
}

/// Extract just the `token` field. Thin wrapper over [`parse_signal`].
#[must_use]
pub fn parse_token(raw: &str) -> Option<String> {
    parse_signal(raw).map(|s| s.token)
}

/// Whether a token-matched completion signal may close the tab: every path the
/// run declared as a required output must exist.
#[must_use]
pub fn ready_to_close<F: Fn(&str) -> bool>(require: &[String], exists: F) -> bool {
    require.iter().all(|p| exists(p))
}

/// Record a completed skill-session run for an already-registered live slot.
///
/// # Errors
/// Propagates storage errors or rejects an unsafe token name.
pub fn record_done(
    workspace: &crate::workspace::WorkspaceContext,
    token: &str,
    require: &[String],
) -> std::io::Result<()> {
    slot::publish_authorized(workspace, token, None, require).map(|_| ())
}

/// Read one session's pending completion signal, if any.
#[must_use]
pub fn read_signal(workspace: &crate::workspace::WorkspaceContext, token: &str) -> Option<Signal> {
    let path = done_path(workspace, token)?;
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            forget_signal_problem(&path);
            return None;
        }
        Err(error) => {
            report_signal_problem_once(
                &path,
                format!("skill session signal unreadable error={error}"),
            );
            return None;
        }
    };
    match parse_signal(&raw) {
        Some(signal) if signal.token == token => {
            forget_signal_problem(&path);
            Some(signal)
        }
        Some(_) => {
            report_signal_problem_once(&path, "skill session signal token mismatch".to_owned());
            None
        }
        None => {
            report_signal_problem_once(
                &path,
                format!("skill session signal malformed bytes={}", raw.len()),
            );
            None
        }
    }
}

/// Retire one session's slot and remove its signal file under the exclusive
/// slot lock so a consumed or superseded signal cannot fire again.
pub fn clear(workspace: &crate::workspace::WorkspaceContext, token: &str) {
    if let Some(path) = done_path(workspace, token) {
        forget_signal_problem(&path);
    }
    slot::retire_slot(workspace, token);
}

/// Drop every pending signal and slot for this workspace on singleton-owned
/// startup.
pub fn clear_all(workspace: &crate::workspace::WorkspaceContext) {
    if let Err(error) = std::fs::remove_dir_all(done_dir(workspace))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::log(format!(
            "skill session signal clear_all failed error={error}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_token_reads_a_valid_body() {
        assert_eq!(
            parse_token(r#"{"token": "abc-123"}"#).as_deref(),
            Some("abc-123")
        );
    }

    #[test]
    fn parse_token_reads_the_on_disk_signal_shape() {
        assert_eq!(
            parse_token(r#"{"token":"tok","at":1730000000}"#).as_deref(),
            Some("tok")
        );
    }

    #[test]
    fn parse_token_rejects_invalid_json() {
        assert!(parse_token("not json").is_none());
    }

    #[test]
    fn parse_token_rejects_missing_or_empty_token() {
        assert!(parse_token("{}").is_none());
        assert!(parse_token(r#"{"token": "   "}"#).is_none());
        assert!(parse_token(r#"{"token": 7}"#).is_none());
    }

    #[test]
    fn a_token_that_could_escape_the_signal_directory_is_rejected() {
        assert!(!is_token_safe("../../etc/passwd"));
        assert!(!is_token_safe("a/b"));
        assert!(!is_token_safe(".."));
        assert!(!is_token_safe(""));
        assert!(parse_signal(r#"{"token":"../../evil"}"#).is_none());
        assert!(is_token_safe("2f6d0e64-3f24-4b0f-9a1e-2c9a1f1f0f11"));
    }

    #[test]
    fn done_path_lives_under_the_brain_cache_named_for_the_session() {
        let temporary = tempfile::tempdir().unwrap();
        let selected = workspace(
            temporary.path(),
            "personal",
            "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        );
        let path = done_path(&selected, "tok-1").expect("safe token");
        assert!(path.ends_with("tok-1.json"));
        assert!(
            path.to_string_lossy()
                .contains(selected.id().to_string().as_str())
        );
        assert!(done_path(&selected, "../evil").is_none());
    }

    #[test]
    fn parse_signal_reads_token_and_required_outputs() {
        let sig = parse_signal(r#"{"token":"t","require":["/a","/b"]}"#).unwrap();
        assert_eq!(sig.token, "t");
        assert_eq!(sig.require, vec!["/a".to_owned(), "/b".to_owned()]);
    }

    #[test]
    fn parse_signal_defaults_require_to_empty_when_absent() {
        let sig = parse_signal(r#"{"token":"t"}"#).unwrap();
        assert_eq!(sig.require.len(), 0);
    }

    #[test]
    fn parse_signal_drops_non_string_and_blank_require_entries() {
        let sig = parse_signal(r#"{"token":"t","require":["/a", 7, "   ", "/b"]}"#).unwrap();
        assert_eq!(sig.require, vec!["/a".to_owned(), "/b".to_owned()]);
    }

    #[test]
    fn parse_signal_rejects_missing_or_empty_token() {
        assert!(parse_signal(r#"{"require":["/a"]}"#).is_none());
        assert!(parse_signal("{}").is_none());
        assert!(parse_signal(r#"{"token":"  "}"#).is_none());
    }

    #[test]
    fn ready_to_close_when_no_outputs_declared() {
        assert!(ready_to_close(&[], |_| false));
    }

    #[test]
    fn ready_to_close_only_when_every_declared_output_exists() {
        let require = vec!["/a".to_owned(), "/b".to_owned()];
        assert!(ready_to_close(&require, |_| true));
        assert!(!ready_to_close(&require, |p| p == "/a"));
        assert!(!ready_to_close(&require, |_| false));
    }

    #[test]
    fn each_running_session_reads_only_its_own_signal() {
        let temporary = tempfile::tempdir().unwrap();
        let selected = workspace(
            temporary.path(),
            "personal",
            "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        );
        register_slot(&selected, "token-a", 1, "cap-1").unwrap();
        record_done(&selected, "token-a", &[]).unwrap();

        assert_eq!(read_signal(&selected, "token-a").unwrap().token, "token-a");
        assert!(read_signal(&selected, "token-b").is_none());

        clear(&selected, "token-a");
        assert!(read_signal(&selected, "token-a").is_none());
    }

    #[test]
    fn signal_storage_is_scoped_to_the_resolved_workspace() {
        let temporary = tempfile::tempdir().unwrap();
        let personal = workspace(
            temporary.path(),
            "personal",
            "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        );
        let family = workspace(
            temporary.path(),
            "family",
            "e806258e-491a-436d-9db4-a5ca9903e0d4",
        );
        register_slot(&family, "shared-token", 1, "cap-1").unwrap();
        record_done(&family, "shared-token", &[]).unwrap();

        assert_eq!(
            read_signal(&family, "shared-token").unwrap().token,
            "shared-token"
        );
        assert!(read_signal(&personal, "shared-token").is_none());
        assert_ne!(
            done_path(&personal, "shared-token"),
            done_path(&family, "shared-token")
        );
    }

    #[test]
    fn clear_all_drops_every_pending_signal() {
        let temporary = tempfile::tempdir().unwrap();
        let selected = workspace(
            temporary.path(),
            "personal",
            "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        );
        register_slot(&selected, "token-a", 1, "cap-1").unwrap();
        register_slot(&selected, "token-b", 2, "cap-1").unwrap();
        record_done(&selected, "token-a", &[]).unwrap();
        record_done(&selected, "token-b", &[]).unwrap();

        clear_all(&selected);

        assert!(read_signal(&selected, "token-a").is_none());
        assert!(read_signal(&selected, "token-b").is_none());
    }

    fn workspace(
        home: &std::path::Path,
        name: &str,
        id: &str,
    ) -> crate::workspace::WorkspaceContext {
        crate::workspace::WorkspaceContext::new(
            home,
            crate::workspace::WorkspaceId::parse(id).unwrap(),
            crate::workspace::WorkspaceName::parse(name).unwrap(),
            &home.join(name),
            "tester",
            home,
        )
        .unwrap()
    }
}
