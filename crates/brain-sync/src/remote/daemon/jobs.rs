//! What `job/status` and `core/stats` replies mean as a `JobState`.

use serde_json::Value;

use super::http::Failure;
use super::rc::IMMUTABLE;
use crate::remote::{JobState, RemoteError};

/// Whether `job/status` says the job has ended.
pub fn finished(status: &Value) -> bool {
    status.get("finished").and_then(Value::as_bool) == Some(true)
}

/// The state of a job from its `job/status` reply and, while it runs, its
/// `core/stats` reply. An immutable violation is an error, on every poll.
pub fn state(status: &Value, progress: Option<&Value>) -> Result<JobState, RemoteError> {
    if !finished(status) {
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
    if status.get("success").and_then(Value::as_bool) == Some(true) {
        return Ok(JobState::Done);
    }
    let error = status
        .get("error")
        .and_then(Value::as_str)
        .filter(|error| !error.is_empty())
        .unwrap_or("the job failed")
        .to_owned();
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

    #[test]
    fn a_running_job_reports_its_bytes() {
        let status = json!({"finished": false, "success": false, "error": ""});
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
        let ended =
            |success, error: &str| json!({"finished": true, "success": success, "error": error});
        assert_eq!(state(&ended(true, ""), None), Ok(JobState::Done));
        assert_eq!(
            state(&ended(false, "object not found"), None),
            Ok(JobState::Failed("object not found".to_owned()))
        );
        assert_eq!(
            state(&ended(false, "immutable file modified"), None),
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
