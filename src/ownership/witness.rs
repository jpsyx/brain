//! A note, away from the record, of which record this boot uses.
//!
//! Brain's cache can be deleted at any time. Without this note, a computer that
//! lost its record would look like one that never had any, and a new record
//! would hand out conversations that a running agent still writes.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fs2::FileExt as _;
use serde::{Deserialize, Serialize};

use super::schema::error::RecordError;
use super::schema::fs::{classify_path_error, create_private_dir, verify_directory};

const LOCK_LIMIT: Duration = Duration::from_secs(5);
const LOCK: &str = "lock";
const MAX_NOTE_BYTES: u64 = 8192;
pub(super) const READ_RETRY_LIMIT: usize = 64;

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
    // Only an explicit null means creation was interrupted. A missing key is damage.
    #[serde(deserialize_with = "Option::deserialize")]
    record: Option<String>,
}

/// Not in the cache, and not moved by `XDG_CONFIG_HOME`, which two shells may
/// set differently.
#[must_use]
pub fn witness_dir(home: &Path) -> PathBuf {
    home.join(".config/brain/ownership")
}

pub(crate) fn witness_lock_path(home: &Path) -> PathBuf {
    witness_dir(home).join(LOCK)
}

pub(crate) fn witness_path(home: &Path, boot_id: &str) -> PathBuf {
    witness_dir(home).join(format!("{boot_id}.json"))
}

/// A note that cannot be understood proves nothing, so the record counts as lost.
pub(super) fn read(home: &Path, boot_id: &str) -> Result<Witness, RecordError> {
    read_with_after_open(home, boot_id, || {})
}

#[cfg(test)]
pub(super) fn read_after_open(
    home: &Path,
    boot_id: &str,
    after_open: impl FnMut(),
) -> Result<Witness, RecordError> {
    read_with_after_open(home, boot_id, after_open)
}

fn read_with_after_open(
    home: &Path,
    boot_id: &str,
    mut after_open: impl FnMut(),
) -> Result<Witness, RecordError> {
    let euid = nix::unistd::geteuid().as_raw();
    let directory = witness_dir(home);
    let path = witness_path(home, boot_id);

    for _ in 0..READ_RETRY_LIMIT {
        match fs::symlink_metadata(&directory) {
            Ok(found) if found.is_dir() && found.uid() == euid && found.mode() & 0o777 == 0o700 => {
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Witness::Missing),
            Ok(_) | Err(_) => return Err(RecordError::Lost),
        }

        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Witness::Missing),
            Err(_) => return Err(RecordError::Lost),
        };
        after_open();
        let found = file.metadata().map_err(|_| RecordError::Lost)?;
        if !found.is_file()
            || found.nlink() > 1
            || found.uid() != euid
            || found.mode() & 0o777 != 0o600
        {
            return Err(RecordError::Lost);
        }
        // `Writer::write` replaces the note atomically via `fs::rename`, leaving the
        // previously opened inode with `nlink == 0`. Retry opening the replacement.
        if found.nlink() == 0 {
            continue;
        }
        if found.len() > MAX_NOTE_BYTES {
            return Err(RecordError::Lost);
        }

        let mut bytes = Vec::new();
        // One extra byte detects growth after the metadata check.
        let mut limited = file.take(MAX_NOTE_BYTES + 1);
        if limited.read_to_end(&mut bytes).is_err() || limited.limit() == 0 {
            return Err(RecordError::Lost);
        }
        // Serde also accepts positional structs. Only an object can name
        // "record", and decoding the original bytes rejects duplicate keys.
        if !bytes.trim_ascii_start().starts_with(b"{") {
            return Err(RecordError::Lost);
        }
        return match serde_json::from_slice(&bytes) {
            Ok(Note {
                schema_version: 1,
                record,
            }) => Ok(record.map_or(Witness::Unfinished, Witness::Names)),
            _ => Err(RecordError::Lost),
        };
    }

    Err(RecordError::Lost)
}

/// The only writer of the note, for as long as it exists.
pub(super) struct Writer {
    directory: PathBuf,
    _lock: File,
}

impl Writer {
    pub(super) fn lock(home: &Path) -> Result<Self, RecordError> {
        create_private_dir(&witness_dir(home), "unsafe ownership witness directory")?;
        Self::open_lock(home, true)?.ok_or(RecordError::Lost)
    }

    pub(super) fn lock_existing(home: &Path) -> Result<Option<Self>, RecordError> {
        Self::open_lock(home, false)
    }

    fn open_lock(home: &Path, create: bool) -> Result<Option<Self>, RecordError> {
        let euid = nix::unistd::geteuid().as_raw();
        let directory = witness_dir(home);
        verify_directory(&directory, true, "unsafe ownership witness directory")?;
        let lock = match OpenOptions::new()
            .write(true)
            .create(create)
            .truncate(false)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(witness_lock_path(home))
        {
            Ok(lock) => lock,
            Err(error) if !create && error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(classify_path_error(&error, "unsafe ownership witness lock")),
        };
        let lock_meta = lock
            .metadata()
            .map_err(|error| classify_path_error(&error, "unsafe ownership witness lock"))?;
        if !lock_meta.is_file()
            || lock_meta.nlink() != 1
            || lock_meta.uid() != euid
            || lock_meta.mode() & 0o777 != 0o600
        {
            return Err(RecordError::Damaged(
                "unsafe ownership witness lock".to_owned(),
            ));
        }
        let deadline = Instant::now() + LOCK_LIMIT;
        while let Err(error) = lock.try_lock_exclusive() {
            if error.kind() != fs2::lock_contended_error().kind() || Instant::now() > deadline {
                return Err(RecordError::Unavailable(error.to_string()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(Some(Self {
            directory,
            _lock: lock,
        }))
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
