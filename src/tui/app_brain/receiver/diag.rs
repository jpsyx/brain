//! Compact edge-triggered diagnostics for the TUI receiver runtime.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Pure edge tracker: one record per entry or change, never per tick.
#[derive(Debug, Default)]
pub(super) struct EdgeTracker {
    seen: HashMap<String, String>,
}

impl EdgeTracker {
    pub(super) fn should_log(&mut self, key: &str, state: &str) -> bool {
        if self.seen.get(key).map(String::as_str) == Some(state) {
            return false;
        }
        self.seen.insert(key.to_owned(), state.to_owned());
        true
    }

    pub(super) fn clear(&mut self, key: &str) -> bool {
        self.seen.remove(key).is_some()
    }
}

fn tracker() -> &'static Mutex<EdgeTracker> {
    static TRACKER: OnceLock<Mutex<EdgeTracker>> = OnceLock::new();
    TRACKER.get_or_init(|| Mutex::new(EdgeTracker::default()))
}

/// True once when `key` enters `state` or moves to a different state.
pub(super) fn edge(key: &str, state: &str) -> bool {
    tracker()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .should_log(key, state)
}

/// Forget `key` so its next entry logs again.
pub(super) fn clear(key: &str) {
    tracker()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear(key);
}

/// One-line runtime diagnostic with only finite labels and counts.
pub(super) fn note(site: &str, reason: &str) {
    crate::logging::log(format!("receiver runtime site={site} reason={reason}"));
}

/// Edge-triggered variant of [`note`] for polled conditions.
pub(super) fn note_edge(key: &str, site: &str, reason: &str) {
    if edge(key, reason) {
        note(site, reason);
    }
}

/// One-line runtime error with its full cause chain.
pub(super) fn failed(site: &str, error: &(dyn std::error::Error + 'static)) {
    crate::logging::log(format!(
        "receiver runtime failed site={site} detail={}",
        crate::logging::format_error_chain(error)
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_tracker_fires_once_per_entry_and_change() {
        let mut tracker = EdgeTracker::default();
        assert!(tracker.should_log("job-1", "pending"));
        for _ in 0..20 {
            assert!(!tracker.should_log("job-1", "pending"));
        }
        assert!(tracker.should_log("job-1", "progressing"));
        assert!(tracker.should_log("job-2", "pending"));
        assert!(tracker.clear("job-1"));
        assert!(tracker.should_log("job-1", "progressing"));
    }
}
