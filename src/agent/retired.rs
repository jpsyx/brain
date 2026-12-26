//! What Brain still knows about a frontend it no longer runs.
//!
//! OpenCode support ended in 0.124.0. Machines keep the names it left in flags,
//! env values, and state databases, so the places that meet one of those names
//! share this wording and this recognizer.

/// Why an OpenCode name is refused, ready to open a sentence.
pub const OPENCODE_REMOVED: &str = "Brain 0.124.0 removed OpenCode support";

/// The `agent_kind` OpenCode rows carry in a state database.
pub(crate) const OPENCODE_KIND: &str = "opencode";

/// The env variable that held OpenCode's launch command.
pub(crate) const OPENCODE_COMMAND_VAR: &str = "opencode_cmd";

/// Whether a typed or stored frontend name means OpenCode, in any spelling an
/// earlier Brain accepted.
#[must_use]
pub(crate) fn is_opencode_name(raw: &str) -> bool {
    raw.trim().to_ascii_lowercase().replace(['-', '_'], "") == OPENCODE_KIND
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_an_earlier_brain_accepted_is_recognized() {
        for name in ["opencode", "OpenCode", " open-code ", "open_code"] {
            assert!(is_opencode_name(name), "{name:?}");
        }
        for name in ["", "claude", "codex", "pi", "opencoder"] {
            assert!(!is_opencode_name(name), "{name:?}");
        }
    }
}
