//! The two files through which Brain and a guard know each other.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use fs2::FileExt;

use crate::ownership::schema::ownership_dir;

/// The guards of this boot's launches.
#[derive(Debug, Clone)]
pub struct Guards {
    directory: PathBuf,
}

impl Guards {
    #[must_use]
    pub fn new(home: &Path, boot_id: &str) -> Self {
        Self {
            directory: ownership_dir(home).join(format!("{boot_id}.guards")),
        }
    }

    #[must_use]
    pub fn lock(&self, nonce: &str) -> PathBuf {
        self.directory.join(format!("{nonce}.lock"))
    }

    /// Whoever writes this file asks the guard to stop its agent.
    #[must_use]
    pub fn stop(&self, nonce: &str) -> PathBuf {
        self.lock(nonce).with_extension("stop")
    }

    /// Create the lock a guard takes. Before the launch counts as started.
    pub fn create(&self, nonce: &str) -> io::Result<()> {
        check_nonce(nonce)?;
        verify_parent_directory(&self.directory)?;
        match DirBuilder::new().mode(0o700).create(&self.directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                verify_directory(&self.directory)?;
            }
            Err(error) => return Err(error),
        }
        private(&self.lock(nonce)).map(drop)
    }

    /// Whether the guard lives. `None` when that cannot be told.
    #[must_use]
    pub fn is_held(&self, nonce: &str) -> Option<bool> {
        check_nonce(nonce).ok()?;
        verify_parent_directory(&self.directory).ok()?;
        verify_directory(&self.directory).ok()?;
        let file = open(&self.lock(nonce)).ok()?;
        match FileExt::try_lock_shared(&file) {
            Ok(()) => Some(false),
            Err(error) if error.kind() == fs2::lock_contended_error().kind() => Some(true),
            Err(_) => None,
        }
    }

    fn checked_stop(&self, nonce: &str) -> io::Result<PathBuf> {
        check_nonce(nonce)?;
        verify_parent_directory(&self.directory)?;
        verify_directory(&self.directory)?;
        Ok(self.stop(nonce))
    }

    /// The path recovery would create, unless a valid request already exists.
    pub(crate) fn missing_request(&self, nonce: &str) -> io::Result<Option<PathBuf>> {
        let path = self.checked_stop(nonce)?;
        match verify_regular_file(&path) {
            Ok(()) => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Some(path)),
            Err(error) => Err(error),
        }
    }

    /// Ask the guard to stop its agent. It does so only once its TUI is gone.
    pub fn request_stop(&self, nonce: &str) -> io::Result<()> {
        let path = self.checked_stop(nonce)?;
        match private(&path) {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                verify_regular_file(&path)
            }
            Err(error) => Err(error),
        }
    }

    /// Forget a launch without an agent.
    pub fn remove(&self, nonce: &str) {
        if check_nonce(nonce).is_err()
            || verify_parent_directory(&self.directory).is_err()
            || verify_directory(&self.directory).is_err()
        {
            return;
        }
        let _ = fs::remove_file(self.stop(nonce));
        let _ = fs::remove_file(self.lock(nonce));
    }
}

fn check_nonce(nonce: &str) -> io::Result<()> {
    let valid = !nonce.is_empty()
        && nonce != "."
        && nonce != ".."
        && !nonce.contains('/')
        && !nonce.contains('\0');
    if valid {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid guard nonce",
        ))
    }
}

fn verify_parent_directory(directory: &Path) -> io::Result<()> {
    let parent = directory.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::PermissionDenied, "unsafe guards directory")
    })?;
    verify_directory(parent)
}

pub(super) fn verify_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() && metadata.uid() == nix::unistd::geteuid().as_raw() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe guards directory",
        ))
    }
}

fn verify_regular_file(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_file()
        && metadata.uid() == nix::unistd::geteuid().as_raw()
        && metadata.nlink() == 1
    {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe guard file",
        ))
    }
}

fn private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
}

/// Open a lock file that has to exist. Never through a link.
pub(super) fn open(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.uid() != nix::unistd::geteuid().as_raw()
        || metadata.nlink() != 1
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe lock file",
        ));
    }
    Ok(file)
}
