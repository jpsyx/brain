//! Listing jobs (M7.5, plan contract 5.7): the names one level under a
//! prefix, listed by an async `operations/list` and read back from the
//! finished job's `job/status` as a stream, one name at a time. A stream's
//! whole log can outlast the 30 s read timeout of a direct call, and on a
//! long history its reply is large; the job never waits and the reply is
//! never held.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

use super::status::Status;
use super::{RcloneDaemon, rc};
use crate::remote::{JobId, JobState, RemoteError};

/// What rclone's listing of a prefix that does not exist fails with.
const MISSING: &str = "directory not found";

/// The listing jobs started and not read yet, so a poll can report a missing
/// prefix as an empty listing, `Done`, as the contract has it.
#[derive(Debug, Default)]
pub struct Listings(Mutex<HashSet<u64>>);

impl Listings {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<u64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// No hash, time or MIME type: a name is all a listing job returns, so no
/// backend does more than list for it.
fn opt() -> Value {
    json!({"filesOnly": true, "noModTime": true, "noMimeType": true})
}

impl RcloneDaemon {
    pub(super) fn names_list(&self, prefix: &str) -> Result<JobId, RemoteError> {
        self.count_call();
        let job = self.start_job(
            "operations/list",
            json!({"fs": self.fs, "remote": prefix.trim_end_matches('/'), "opt": opt()}),
        )?;
        self.listings.lock().insert(job.0);
        Ok(job)
    }

    pub(super) fn names_listed(
        &self,
        job: JobId,
        each: &mut dyn FnMut(&str),
    ) -> Result<(), RemoteError> {
        let status = self.job_status(job, Some(each)).map_err(rc::classify)?;
        let read = outcome(job, &status);
        if read.is_ok() {
            self.listings.lock().remove(&job.0);
        }
        read
    }

    /// `job()` of a listing job: a missing prefix is an empty listing. A
    /// listing that ends otherwise than `Done` is forgotten.
    pub(super) fn listing_state(
        &self,
        job: JobId,
        state: Result<JobState, RemoteError>,
    ) -> Result<JobState, RemoteError> {
        let mut listings = self.listings.lock();
        if !listings.contains(&job.0) {
            return state;
        }
        match state {
            Ok(JobState::Failed(error)) if error.contains(MISSING) => Ok(JobState::Done),
            Ok(JobState::Running { .. } | JobState::Done) => state,
            ended => {
                listings.remove(&job.0);
                ended
            }
        }
    }
}

/// Whether the names a listing job's status handed over are its listing: a
/// finished job that succeeded, or that failed on a missing prefix, which
/// names nothing.
fn outcome(job: JobId, status: &Status) -> Result<(), RemoteError> {
    if !status.finished {
        return Err(RemoteError::Other(format!(
            "the listing job {} has not finished",
            job.0
        )));
    }
    if status.success || status.error.contains(MISSING) {
        return Ok(());
    }
    Err(RemoteError::Other(format!("listing: {}", status.error)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(finished: bool, success: bool, error: &str) -> Status {
        Status {
            finished,
            success,
            error: error.to_owned(),
        }
    }

    #[test]
    fn a_listing_holds_its_names_once_it_ends_well_or_finds_no_prefix() {
        let job = JobId(7);
        assert_eq!(outcome(job, &status(true, true, "")), Ok(()));
        assert_eq!(
            outcome(
                job,
                &status(true, false, "error in ListJSON: directory not found")
            ),
            Ok(())
        );
        assert!(outcome(job, &status(true, false, "boom")).is_err());
        assert!(outcome(job, &status(false, false, "")).is_err());
    }
}
