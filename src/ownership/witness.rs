//! A note, away from the record, of which record this boot uses.
//!
//! Brain's cache can be deleted at any time. Without this note, a computer that
//! lost its record would look like one that never had any, and a new record
//! would hand out conversations that a running agent still writes.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fs2::FileExt as _;
use serde::{Deserialize, Serialize};

use super::schema::RecordError;

const LOCK_LIMIT: Duration = Duration::from_secs(5);
const LOCK: &str = "lock";

/// What the note of one boot says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Witness {
    /// This boot has not used a record yet.
    Missing,
    /// Its first record was being created. Nobody could use it yet.
    Unfinished,
    /// This record, and no other until the next boot.
    Names(String),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    schema_version: u32,
    record: Option<String>,
}

/// Not in the cache, and not moved by `XDG_CONFIG_HOME`, which two shells may
/// set differently.
#[must_use]
pub fn witness_dir(home: &Path) -> PathBuf {
    home.join(".config/brain/ownership")
}

pub(super) fn witness_path(home: &Path, boot_id: &str) -> PathBuf {
    witness_dir(home).join(format!("{boot_id}.json"))
}

/// A note that cannot be understood proves nothing, so the record counts as lost.
pub(super) fn read(home: &Path, boot_id: &str) -> Result<Witness, RecordError> {
    let euid = nix::unistd::geteuid().as_raw();
    match fs::symlink_metadata(witness_dir(home)) {
        Ok(found) if found.is_dir() && found.uid() == euid => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Witness::Missing),
        Ok(_) | Err(_) => return Err(RecordError::Lost),
    }

    let path = witness_path(home, boot_id);
    let found = match fs::symlink_metadata(&path) {
        Ok(found) => found,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Witness::Missing),
        Err(_) => return Err(RecordError::Lost),
    };
    if !found.is_file() || found.nlink() != 1 || found.uid() != euid {
        return Err(RecordError::Lost);
    }

    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|_| RecordError::Lost)?;
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Err(RecordError::Lost);
    }
    match serde_json::from_slice(&bytes) {
        Ok(Note {
            schema_version: 1,
            record,
        }) => Ok(record.map_or(Witness::Unfinished, Witness::Names)),
        _ => Err(RecordError::Lost),
    }
}

/// The only writer of the note, for as long as it exists.
pub(super) struct Writer {
    directory: PathBuf,
    _lock: File,
}

impl Writer {
    pub(super) fn lock(home: &Path) -> io::Result<Self> {
        let euid = nix::unistd::geteuid().as_raw();
        let directory = witness_dir(home);
        fs::create_dir_all(&directory)?;
        let dir_meta = fs::symlink_metadata(&directory)?;
        if !dir_meta.is_dir() || dir_meta.uid() != euid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unsafe ownership witness directory",
            ));
        }
        fs::set_permissions(&directory, Permissions::from_mode(0o700))?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW)
            .open(directory.join(LOCK))?;
        let lock_meta = lock.metadata()?;
        if !lock_meta.is_file() || lock_meta.nlink() != 1 || lock_meta.uid() != euid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unsafe ownership witness lock",
            ));
        }
        let deadline = Instant::now() + LOCK_LIMIT;
        while let Err(error) = lock.try_lock_exclusive() {
            if error.kind() != fs2::lock_contended_error().kind() || Instant::now() > deadline {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(Self {
            directory,
            _lock: lock,
        })
    }

    /// Replaces the note in one step. A power cut may lose it, and is a new boot.
    pub(super) fn write(&self, boot_id: &str, record: Option<&str>) -> io::Result<()> {
        let note = Note {
            schema_version: 1,
            record: record.map(str::to_owned),
        };
        let temporary = self
            .directory
            .join(format!(".{boot_id}.{}", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        if let Err(error) = serde_json::to_writer(&mut file, &note) {
            drop(file);
            let _ = fs::remove_file(&temporary);
            return Err(error.into());
        }
        drop(file);
        let destination = self.directory.join(format!("{boot_id}.json"));
        if let Err(error) = fs::rename(&temporary, destination) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        Ok(())
    }
}

/// Whether `name` is the lock, which every boot uses.
pub(super) fn is_lock(name: &str) -> bool {
    name == LOCK
}
