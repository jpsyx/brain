//! Coordinate ordinary process lifetimes with installer finalization.
mod quiescence;
use anyhow::{Context as _, Result, ensure};
use fs2::FileExt as _;
use std::{
    fs::{self, File},
    io::Read as _,
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Filename for the short-lived startup coordination lock under `~/.cache/brain/`.
pub(crate) const STARTUP_LOCK_NAME: &str = "startup.lock";
/// Filename for the legacy invocation lock still acquired exclusively during downgrades.
pub(crate) const LEGACY_INVOCATIONS_LOCK_NAME: &str = "invocations.lock";
/// Default wait budget for an installer or settler acquiring `startup.lock` exclusively.
pub(crate) const DEFAULT_EXCLUSIVE_WAIT: Duration = Duration::from_secs(5);

/// Shared ownership held across startup migrations, bootstrap, and short CLI
/// commands; long-lived TUIs and shared servers hand off to [`super::live::LiveGuard`].
pub struct Guard {
    file: File,
    exclusive: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}
pub(super) struct ExclusiveGuard {
    startup: Guard,
    _legacy: Option<Guard>,
}

impl ExclusiveGuard {
    pub(super) fn into_startup_guard(self) -> Guard {
        self.startup
    }
}

impl Guard {
    /// Refuse installation contention and stale executables before ordinary work.
    pub fn ordinary() -> Result<Self> {
        Self::ordinary_at(&super::home_dir()?, &std::env::current_exe()?)
    }

    fn ordinary_at(home: &Path, executable: &Path) -> Result<Self> {
        let guard = Self::acquire(home, false)?;
        verify_executable(executable, env!("CARGO_PKG_VERSION"))
            .context("Brain executable changed; restart the command and retry")?;
        Ok(guard)
    }

    pub(super) fn exclusive_startup(wait: Duration) -> Result<ExclusiveGuard> {
        Self::exclusive_startup_at(&super::home_dir()?, wait)
    }

    pub(super) fn exclusive_startup_at(home: &Path, wait: Duration) -> Result<ExclusiveGuard> {
        let started = Instant::now();
        let deadline = started + wait;
        let mut narrated = false;
        loop {
            match Self::acquire_named(home, STARTUP_LOCK_NAME, true) {
                Ok(startup) => {
                    return Ok(ExclusiveGuard {
                        startup,
                        _legacy: None,
                    });
                }
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(_) => {
                    if !narrated && started.elapsed() >= Duration::from_millis(250) {
                        narrated = true;
                        eprintln!(
                            "{}",
                            crate::theme::Theme::active()
                                .info("Waiting for active Brain commands to finish…")
                        );
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    pub(super) fn exclusive_downgrade() -> Result<ExclusiveGuard> {
        Self::exclusive_downgrade_at(&super::home_dir()?)
    }

    fn exclusive_downgrade_at(home: &Path) -> Result<ExclusiveGuard> {
        let startup = Self::acquire_named(home, STARTUP_LOCK_NAME, true)?;
        let legacy = Self::acquire_named(home, LEGACY_INVOCATIONS_LOCK_NAME, true)?;
        quiescence::check(home).context(
            "Close Brain TUIs and wait for active commands to finish, then retry installation",
        )?;
        Ok(ExclusiveGuard {
            startup,
            _legacy: Some(legacy),
        })
    }

    /// Release an exclusive startup lock held across an ordinary breaking
    /// migration and re-acquire shared `startup.lock` for normal dispatch,
    /// re-verifying the running executable after reacquisition.
    pub fn downgrade_to_shared(self) -> Result<Self> {
        if !self.exclusive {
            return Ok(self);
        }
        drop(self);
        Self::ordinary()
    }

    pub(super) fn acquire_shared_at(home: &Path) -> Result<Self> {
        Self::acquire_named(home, STARTUP_LOCK_NAME, false)
    }

    #[cfg(test)]
    pub(super) fn shared_for_test(home: &Path) -> Result<Self> {
        Self::acquire_shared_at(home)
    }

    #[cfg(test)]
    pub(super) fn exclusive_for_test(home: &Path) -> Result<ExclusiveGuard> {
        Ok(ExclusiveGuard {
            startup: Self::acquire(home, true)?,
            _legacy: None,
        })
    }

    fn acquire(home: &Path, exclusive: bool) -> Result<Self> {
        Self::acquire_named(home, STARTUP_LOCK_NAME, exclusive)
    }

    fn acquire_named(home: &Path, name: &str, exclusive: bool) -> Result<Self> {
        let directory = home.join(".cache/brain");
        crate::skills::install_transaction::prepare_cache_directory(&directory)?;
        let path = directory.join(name);
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(&path)?;
        let held = file.metadata()?;
        ensure!(
            held.is_file() && held.uid() == fs::metadata(home)?.uid(),
            "unsafe Brain invocation lock"
        );
        if exclusive { file.try_lock_exclusive() } else { fs2::FileExt::try_lock_shared(&file) }
            .context("Brain is active or installation is in progress; close Brain TUIs, wait for commands to finish, then retry")?;
        let entry = fs::symlink_metadata(path)?;
        ensure!(
            entry.is_file() && entry.dev() == held.dev() && entry.ino() == held.ino(),
            "Brain invocation lock changed; retry"
        );
        Ok(Self { file, exclusive })
    }
}

pub(super) fn verify_executable(path: &Path, version: &str) -> Result<()> {
    let before = fs::symlink_metadata(path)?;
    ensure!(before.is_file(), "Brain executable is not a regular file");
    let mut child = Command::new(path)
        .arg("--version")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            crate::logging::log(format!(
                "startup migration: the version probe of {} timed out after 2 s; killing it",
                path.display()
            ));
            if let Err(error) = child.kill() {
                crate::logging::log(format!(
                    "startup migration: killing the timed-out version probe failed: {error}"
                ));
            }
            match child.wait() {
                Ok(status) => crate::logging::log(format!(
                    "startup migration: the killed version probe exited status={status}"
                )),
                Err(error) => crate::logging::log(format!(
                    "startup migration: waiting for the killed version probe failed: {error}"
                )),
            }
            anyhow::bail!("Brain executable version probe timed out");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut output = String::new();
    child
        .stdout
        .take()
        .context("missing version output")?
        .take(128)
        .read_to_string(&mut output)?;
    let after = fs::symlink_metadata(path)?;
    ensure!(
        status.success()
            && output.trim() == format!("brain {version}")
            && before.dev() == after.dev()
            && before.ino() == after.ino(),
        "Brain executable changed; restart the command and retry"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn process_loaded_before_replacement_refuses_the_new_disk_version() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("brain");
        std::fs::write(&executable, "#!/bin/sh\necho 'brain 0.101.0'\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ownership = Guard::exclusive_for_test(root.path()).unwrap();
        let busy = Guard::ordinary_at(root.path(), &executable).err().unwrap();
        assert!(busy.to_string().contains("Brain is active"));
        drop(ownership);
        let stale = Guard::ordinary_at(root.path(), &executable).err().unwrap();
        assert!(stale.to_string().contains("executable changed"));
    }

    #[test]
    fn unlinked_running_executable_refuses_ordinary_work() {
        let root = tempfile::tempdir().unwrap();
        assert!(verify_executable(&root.path().join("gone"), env!("CARGO_PKG_VERSION")).is_err());
    }

    #[test]
    fn exclusive_startup_waits_for_brief_shared_holder_and_succeeds() {
        let root = tempfile::tempdir().unwrap();
        let held = Guard::acquire_named(root.path(), STARTUP_LOCK_NAME, false).unwrap();
        let dropper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            drop(held);
        });
        let exclusive = Guard::exclusive_startup_at(root.path(), Duration::from_secs(2)).unwrap();
        drop(exclusive);
        dropper.join().unwrap();
    }

    #[test]
    fn exclusive_downgrade_requires_both_startup_and_legacy_invocation_locks() {
        let root = tempfile::tempdir().unwrap();
        let legacy =
            Guard::acquire_named(root.path(), LEGACY_INVOCATIONS_LOCK_NAME, false).unwrap();
        let blocked = Guard::exclusive_downgrade_at(root.path());
        assert!(blocked.is_err());
        drop(legacy);

        let acquired = Guard::exclusive_downgrade_at(root.path()).unwrap();
        drop(acquired);
    }
}
