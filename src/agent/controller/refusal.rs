//! Private hook refusals, compared by publication identity when forgotten.

use super::watch::{WatchedLaunch, read_private};
use crate::ownership::model::NativeConversation;
use serde::Deserialize;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

const REFUSED: &str = "binding-refused.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) conversation: NativeConversation,
    pub(crate) unavailable: bool,
    publication: (u64, u64, i64, i64, i64, i64, u64),
}

#[derive(Deserialize)]
struct Report {
    launch_nonce: String,
    session_id: String,
    reason: String,
}

impl WatchedLaunch {
    pub(crate) fn was_refused(&self) -> bool {
        self.lifecycle_dir.join(REFUSED).symlink_metadata().is_ok()
    }

    pub(crate) fn refusal(&self) -> Option<Refusal> {
        let identity = || {
            let m = self.lifecycle_dir.join(REFUSED).symlink_metadata().ok()?;
            Some((
                m.dev(),
                m.ino(),
                m.ctime(),
                m.ctime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
                m.len(),
            ))
        };
        let publication = identity()?;
        let bytes = read_private(&self.lifecycle_dir, REFUSED)?;
        if identity()? != publication {
            return None;
        }
        let report: Report = serde_json::from_slice(&bytes).ok()?;
        if report.launch_nonce != self.nonce
            || report.session_id.is_empty()
            || !matches!(report.reason.as_str(), "conflict" | "unavailable")
        {
            return None;
        }
        Some(Refusal {
            conversation: NativeConversation {
                frontend: self.frontend,
                native_id: report.session_id,
            },
            unavailable: report.reason == "unavailable",
            publication,
        })
    }

    pub(crate) fn still_refused(&self, refusal: &Refusal) -> bool {
        self.lifecycle_dir
            .join(REFUSED)
            .symlink_metadata()
            .is_ok_and(|m| {
                (
                    m.dev(),
                    m.ino(),
                    m.ctime(),
                    m.ctime_nsec(),
                    m.mtime(),
                    m.mtime_nsec(),
                    m.len(),
                ) == refusal.publication
            })
    }

    /// Shares the hook's publication lock. This runs only on a worker.
    pub(crate) fn forget(&self, refusal: &Refusal) {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_CLOEXEC)
            .open(self.lifecycle_dir.join("binding-refused.lock"));
        let Ok(lock) = opened else {
            return;
        };
        let Ok(m) = lock.metadata() else {
            return;
        };
        if !m.is_file()
            || m.mode() & 0o077 != 0
            || m.nlink() != 1
            || m.uid() != nix::unistd::geteuid().as_raw()
            || fs2::FileExt::lock_exclusive(&lock).is_err()
        {
            return;
        }
        if self.refusal().as_ref() == Some(refusal) {
            let _ = std::fs::remove_file(self.lifecycle_dir.join(REFUSED));
        }
    }
}
