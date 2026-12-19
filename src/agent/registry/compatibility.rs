//! Shared typed compatibility decision for `doctor` and `AgentController`.

use crate::agent::{AgentError, SessionPlan};

/// Whether a launch requires prompted-resume capabilities beyond interactive use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchMode {
    Interactive,
    PromptedResume,
}

impl LaunchMode {
    #[must_use]
    pub(crate) fn for_launch(plan: &SessionPlan, prompt: Option<&str>) -> Self {
        if matches!(plan, SessionPlan::Resume(_))
            && prompt.is_some_and(|text| !text.trim().is_empty())
        {
            Self::PromptedResume
        } else {
            Self::Interactive
        }
    }
}

/// Effective compatibility facts returned by a frontend's registered probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compatibility {
    version: Option<String>,
    prompted_resume: Result<(), AgentError>,
}

impl Compatibility {
    #[must_use]
    pub(crate) const fn ready(version: Option<String>) -> Self {
        Self {
            version,
            prompted_resume: Ok(()),
        }
    }

    #[must_use]
    pub(crate) const fn with_prompted_resume(
        version: Option<String>,
        prompted_resume: Result<(), AgentError>,
    ) -> Self {
        Self {
            version,
            prompted_resume,
        }
    }

    #[cfg(test)]
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// Whether prompted-resume launches are also supported by this build.
    pub const fn prompted_resume(&self) -> Result<(), &AgentError> {
        match &self.prompted_resume {
            Ok(()) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Enforce `mode` against these compatibility facts.
    pub(crate) fn enforce(self, mode: LaunchMode) -> Result<Self, AgentError> {
        if mode == LaunchMode::PromptedResume
            && let Err(error) = self.prompted_resume
        {
            return Err(error);
        }
        Ok(self)
    }

    /// Human-readable summary for `brain tasks doctor`.
    #[must_use]
    pub fn detail(&self) -> String {
        let base = self.version.as_deref().unwrap_or("compatible");
        match &self.prompted_resume {
            Ok(()) => base.to_owned(),
            Err(AgentError::Frontend(message)) => {
                format!("{base} (interactive ok; prompted resume unavailable: {message})")
            }
            Err(error) => format!("{base} (interactive ok; prompted resume unavailable: {error})"),
        }
    }
}
