//! Shared typed compatibility decision for `doctor` and `AgentController`.

/// Effective compatibility facts returned by a frontend's registered probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compatibility {
    version: Option<String>,
}

impl Compatibility {
    #[must_use]
    pub(crate) const fn ready(version: Option<String>) -> Self {
        Self { version }
    }

    #[cfg(test)]
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// Human-readable summary for `brain tasks doctor`.
    #[must_use]
    pub fn detail(&self) -> String {
        self.version.as_deref().unwrap_or("compatible").to_owned()
    }
}
