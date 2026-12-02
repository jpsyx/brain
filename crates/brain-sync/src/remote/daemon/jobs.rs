//! Polling a job: its `job/status`, read as a stream, and its `core/stats`
//! while it runs, and what those replies mean as a `JobState`.

use serde_json::{Value, json};

use super::RcloneDaemon;
use super::http::{self, Failure};
use super::rc::{self, IMMUTABLE};
use super::status::{self, Status};
use crate::remote::{JobId, JobState, RemoteError};

impl RcloneDaemon {
    /// rclone's own view of a job.
    pub(super) fn rclone_job(&self, id: JobId) -> Result<JobState, RemoteError> {
        let status = match self.job_status(id, None) {
            Ok(status) => status,
            Err(failure) if unknown(&failure) => {
                return Ok(JobState::Failed("unknown job".to_owned()));
            }
            Err(failure) => return Err(rc::classify(failure)),
        };
        let progress = if status.finished {
            None
        } else {
            Some(self.rc_raw("core/stats", &json!({"group": format!("job/{}", id.0)}))?)
        };
        state(&status, progress.as_ref())
    }

    /// A job's `job/status`, read as a stream so a finished listing's output
    /// is never held. With `names`, the listed paths are handed to it.
    pub(super) fn job_status(
        &self,
        id: JobId,
        names: Option<&mut dyn FnMut(&str)>,
    ) -> Result<Status, Failure> {
        http::post_streamed(
            &self.socket,
            "job/status",
            &json!({"jobid": id.0}),
            |body| {
                status::read(body, names).map_err(|error| {
                    let text = format!("job/status: {error}");
                    if error.is_io() {
                        Failure::Unreachable(text)
                    } else {
                        Failure::Malformed(text)
                    }
                })
            },
        )
    }
}

/// Whether a `job/status` reply read whole says the job has ended.
pub fn finished(status: &Value) -> bool {
    status.get("finished").and_then(Value::as_bool) == Some(true)
}

/// The state of a job from its `job/status` reply and, while it runs, its
/// `core/stats` reply. An immutable violation is an error, on every poll.
pub fn state(status: &Status, progress: Option<&Value>) -> Result<JobState, RemoteError> {
    if !status.finished {
        let count = |name: &str| {
            progress
                .and_then(|progress| progress.get(name))
                .and_then(Value::as_u64)
        };
        return Ok(JobState::Running {
            bytes: count("bytes").unwrap_or(0),
            total: count("totalBytes").filter(|&total| total > 0),
        });
    }
    if status.success {
        return Ok(JobState::Done);
    }
    let error = if status.error.is_empty() {
        "the job failed".to_owned()
    } else {
        status.error.clone()
    };
    if error.contains(IMMUTABLE) {
        Err(RemoteError::Immutable(error))
    } else {
        Ok(JobState::Failed(error))
    }
}

/// Whether a failed rc call says the daemon does not know the job.
pub fn unknown(failure: &Failure) -> bool {
    matches!(failure, Failure::Status { error, .. } if error.contains("job not found"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ended(finished: bool, success: bool, error: &str) -> Status {
        Status {
            finished,
            success,
            error: error.to_owned(),
        }
    }

    #[test]
    fn a_running_job_reports_its_bytes() {
        let status = ended(false, false, "");
        let progress = json!({"bytes": 10, "totalBytes": 40});
        assert_eq!(
            state(&status, Some(&progress)),
            Ok(JobState::Running {
                bytes: 10,
                total: Some(40)
            })
        );
        assert_eq!(
            state(&status, Some(&json!({"bytes": 0, "totalBytes": 0}))),
            Ok(JobState::Running {
                bytes: 0,
                total: None
            })
        );
    }

    #[test]
    fn a_finished_job_is_done_failed_or_immutable() {
        assert_eq!(state(&ended(true, true, ""), None), Ok(JobState::Done));
        assert_eq!(
            state(&ended(true, false, "object not found"), None),
            Ok(JobState::Failed("object not found".to_owned()))
        );
        assert_eq!(
            state(&ended(true, false, ""), None),
            Ok(JobState::Failed("the job failed".to_owned()))
        );
        assert_eq!(
            state(&ended(true, false, "immutable file modified"), None),
            Err(RemoteError::Immutable("immutable file modified".to_owned()))
        );
    }

    #[test]
    fn job_not_found_is_an_unknown_job() {
        assert!(unknown(&Failure::Status {
            status: 500,
            error: "job not found".to_owned()
        }));
        assert!(!unknown(&Failure::Unreachable("x".to_owned())));
    }
}
