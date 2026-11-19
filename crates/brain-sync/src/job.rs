//! Polling one transfer job without waiting for it.

use anyhow::{Context, bail};

use crate::remote::{JobId, JobState, Remote};

/// True when the job is done, false while it runs. A failed job, or a poll
/// the remote could not answer, is an error naming `what`. The caller forgets
/// the job either way and starts the work again later.
pub(crate) fn finished(remote: &dyn Remote, id: JobId, what: &str) -> anyhow::Result<bool> {
    match remote.job(id).with_context(|| format!("polling {what}"))? {
        JobState::Running { .. } => Ok(false),
        JobState::Done => Ok(true),
        JobState::Failed(text) => bail!("{what} failed: {text}"),
    }
}
