//! Listing jobs on the in-memory store (M7.5): one level of names under a
//! prefix, taken when the job finishes. A listing job holds the key
//! `list:<prefix>/`, so a test can hold or fail every listing with `list:`
//! without holding the downloads under the same prefix.

use super::MemoryRemote;
use super::store::Work;
use crate::remote::{JobId, RemoteError};

impl MemoryRemote {
    /// The next `n` reads of a finished listing's names (`listed_names`)
    /// return `Unavailable` and hand over nothing; the names stay readable.
    /// `0` ends an earlier injection.
    pub fn fail_name_reads(&self, n: u32) {
        self.lock().failing_name_reads = n;
    }

    pub(super) fn start_listing(&self, prefix: &str) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.lists += 1;
        store.remote_counts.calls += 1;
        let listed = prefix.trim_end_matches('/');
        if store.list_fails(listed) {
            return Err(RemoteError::Unavailable("injected list failure".to_owned()));
        }
        let held = format!("list:{listed}/");
        Ok(store.start(vec![held], Work::ListNames(listed.to_owned())))
    }

    /// Hands over the names a finished listing found, outside the lock, so
    /// `each` may call the remote.
    pub(super) fn visit_listing(
        &self,
        job: JobId,
        each: &mut dyn FnMut(&str),
    ) -> Result<(), RemoteError> {
        let names = {
            let mut store = self.call()?;
            if store.failing_name_reads > 0 {
                store.failing_name_reads -= 1;
                return Err(RemoteError::Unavailable(
                    "injected failure reading a listing".to_owned(),
                ));
            }
            store
                .names
                .remove(&job.0)
                .ok_or_else(|| RemoteError::NotFound(format!("listing {}", job.0)))?
        };
        for name in &names {
            each(name);
        }
        self.lock().names.insert(job.0, names);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::remote::{JobId, JobState, PutMode, Remote, RemoteError};
    use crate::testing::MemoryRemote;

    fn put(remote: &MemoryRemote, key: &str) {
        let scratch = tempfile::tempdir().expect("scratch");
        let src = scratch.path().join("src");
        fs::write(&src, key).expect("write a source file");
        let job = remote
            .start_put(&src, key, PutMode::Overwrite)
            .expect("put");
        assert_eq!(remote.job(job), Ok(JobState::Done));
    }

    fn names(remote: &MemoryRemote, job: JobId) -> Result<Vec<String>, RemoteError> {
        let mut out = Vec::new();
        remote.listed_names(job, &mut |name| out.push(name.to_owned()))?;
        out.sort();
        Ok(out)
    }

    #[test]
    fn a_listing_job_names_one_level_as_the_store_is_when_it_finishes() {
        let remote = MemoryRemote::new();
        for key in ["logs/s/a", "logs/s/deep/b", "logs/st/c", "logs/t/d"] {
            put(&remote, key);
        }
        let job = remote.start_list_names("logs/s/").expect("start");
        put(&remote, "logs/s/late");
        assert_eq!(remote.job(job), Ok(JobState::Done));
        put(&remote, "logs/s/later");
        assert_eq!(
            names(&remote, job),
            Ok(vec!["logs/s/a".to_owned(), "logs/s/late".to_owned()])
        );
        let missing = remote.start_list_names("none").expect("start");
        assert_eq!(remote.job(missing), Ok(JobState::Done));
        assert_eq!(names(&remote, missing), Ok(Vec::new()));
        assert_eq!(remote.counts().lists, 2);
    }

    #[test]
    fn a_held_listing_runs_until_released_and_holds_no_download() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        put(&remote, "logs/s/a");
        remote.hold("list:");
        let job = remote.start_list_names("logs/s").expect("start");
        for _ in 0..3 {
            assert!(matches!(remote.job(job), Ok(JobState::Running { .. })));
        }
        assert!(matches!(names(&remote, job), Err(RemoteError::NotFound(_))));
        let get = remote
            .start_get("logs/s/a", &scratch.path().join("a"))
            .expect("get");
        assert_eq!(remote.job(get), Ok(JobState::Done), "a get is not held");
        remote.release("list:");
        assert_eq!(remote.job(job), Ok(JobState::Done));
        assert_eq!(names(&remote, job), Ok(vec!["logs/s/a".to_owned()]));
    }

    #[test]
    fn a_listing_fails_to_start_or_to_finish_when_a_test_says_so() {
        let remote = MemoryRemote::new();
        put(&remote, "logs/s/a");
        remote.fail_lists("logs/s/", 1);
        assert!(matches!(
            remote.start_list_names("logs/s"),
            Err(RemoteError::Unavailable(_))
        ));
        remote.fail_jobs("list:logs/s/", 1);
        let failing = remote.start_list_names("logs/s").expect("start");
        assert!(matches!(remote.job(failing), Ok(JobState::Failed(_))));
        let job = remote.start_list_names("logs/s").expect("start");
        assert_eq!(remote.job(job), Ok(JobState::Done));
        assert_eq!(names(&remote, job), Ok(vec!["logs/s/a".to_owned()]));
    }

    #[test]
    fn reading_a_listing_fails_when_a_test_says_so() {
        let remote = MemoryRemote::new();
        put(&remote, "logs/s/a");
        let job = remote.start_list_names("logs/s").expect("start");
        assert_eq!(remote.job(job), Ok(JobState::Done));
        remote.fail_name_reads(1);
        assert!(matches!(
            names(&remote, job),
            Err(RemoteError::Unavailable(_))
        ));
        assert_eq!(names(&remote, job), Ok(vec!["logs/s/a".to_owned()]));
    }
}
