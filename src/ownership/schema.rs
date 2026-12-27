//! Where the ownership record lives, and how it is opened safely.

use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::os::unix::fs::{
    DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension as _};

use super::witness::{self, Witness};

pub const OWNERSHIP_SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const CREATE: &str = "
CREATE TABLE meta (
  record_id TEXT NOT NULL
);
CREATE TABLE tuis (
  tui_id          TEXT PRIMARY KEY,
  workspace_id    TEXT NOT NULL,
  workspace_name  TEXT NOT NULL,
  brain_version   TEXT NOT NULL,
  pid             INTEGER NOT NULL CHECK (pid > 1),
  process_started TEXT,
  live_lock       TEXT NOT NULL,
  started_at      INTEGER NOT NULL
);
CREATE TABLE launches (
  launch_nonce  TEXT PRIMARY KEY,
  tui_id        TEXT NOT NULL REFERENCES tuis(tui_id),
  workspace_id  TEXT NOT NULL,
  instance_id   TEXT,
  tab_title     TEXT NOT NULL,
  role          TEXT NOT NULL CHECK (role IN ('main','additional','skill','email','sms')),
  frontend      TEXT NOT NULL,
  native_id     TEXT,
  state         TEXT NOT NULL CHECK (state IN ('claimed','spawning','running','stopping','reserved')),
  agent_pid     INTEGER CHECK (agent_pid IS NULL OR agent_pid > 1),
  agent_started TEXT,
  revision      INTEGER NOT NULL DEFAULT 1,
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL
);
CREATE TABLE claims (
  frontend     TEXT NOT NULL,
  native_id    TEXT NOT NULL,
  launch_nonce TEXT NOT NULL REFERENCES launches(launch_nonce),
  claimed_at   INTEGER NOT NULL,
  PRIMARY KEY (frontend, native_id)
);
CREATE INDEX claims_by_launch ON claims (launch_nonce);
PRAGMA user_version = 1;
";

/// The ownership record could not be used.
#[derive(Debug)]
pub enum RecordError {
    /// Unsafe path, foreign owner, newer schema, or not a database.
    Damaged(String),
    /// This boot had a record, and the file at its path is not that one. What
    /// it protected is unknown, so nothing may be claimed until the next boot.
    Lost,
    /// Anything that may pass, such as a busy file.
    Unavailable(String),
}

pub(super) const DAMAGED: &str =
    "Brain's ownership record is damaged. Restart this computer to start a new one.";
pub(super) const LOST: &str = "Brain lost its record of running conversations. Agents that are \
     running continue, but no other one can start until you restart this computer.";
pub(super) const BUSY: &str = "Brain's ownership record is busy. Try again.";

impl std::fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Damaged(_) => formatter.write_str(DAMAGED),
            Self::Lost => formatter.write_str(LOST),
            Self::Unavailable(_) => formatter.write_str(BUSY),
        }
    }
}

impl std::error::Error for RecordError {}

impl From<rusqlite::Error> for RecordError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase, Unknown};
        // SQLite refuses to write through a connection whose file was deleted
        // or replaced. It does so only without a write-ahead log.
        if error
            .sqlite_error()
            .is_some_and(|found| found.extended_code == rusqlite::ffi::SQLITE_READONLY_DBMOVED)
        {
            return Self::Lost;
        }
        if matches!(
            error,
            rusqlite::Error::FromSqlConversionFailure(..)
                | rusqlite::Error::InvalidColumnType(..)
                | rusqlite::Error::IntegralValueOutOfRange(..)
                | rusqlite::Error::Utf8Error(..)
        ) {
            return Self::Damaged(error.to_string());
        }
        match error.sqlite_error_code() {
            Some(DatabaseCorrupt | NotADatabase | Unknown) => Self::Damaged(error.to_string()),
            _ => Self::Unavailable(error.to_string()),
        }
    }
}

impl From<std::io::Error> for RecordError {
    fn from(error: std::io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

#[must_use]
pub fn ownership_dir(home: &Path) -> PathBuf {
    home.join(".cache/brain/ownership")
}

#[must_use]
pub fn record_path(home: &Path, boot_id: &str) -> PathBuf {
    ownership_dir(home).join(format!("{boot_id}.db"))
}

/// Which file a record is.
#[derive(Debug, Clone)]
pub struct RecordFile {
    pub path: PathBuf,
    /// Names the record: its own random ID and its file number. A copy has
    /// another number, and a new file that reuses the number another ID.
    pub identity: String,
    device_and_number: (u64, u64),
}

impl RecordFile {
    fn new(path: &Path, identity: String, found: &fs::Metadata) -> Self {
        Self {
            path: path.to_path_buf(),
            identity,
            device_and_number: (found.dev(), found.ino()),
        }
    }

    /// Fails once the path no longer names this file. One look at the file
    /// system, so the UI thread may ask.
    pub fn require_current(&self) -> Result<(), RecordError> {
        match fs::symlink_metadata(&self.path) {
            Ok(found) if (found.dev(), found.ino()) == self.device_and_number => Ok(()),
            _ => Err(RecordError::Lost),
        }
    }
}

/// One open record and the file it was opened from.
pub struct Record {
    pub(super) conn: Connection,
    pub file: RecordFile,
}

impl Record {
    /// Open this boot's record for writing. Creates it only when this boot
    /// never had one.
    pub fn open(home: &Path, boot_id: &str) -> Result<Self, RecordError> {
        if let Witness::Names(identity) = witness::read(home, boot_id)? {
            return Self::open_known(home, boot_id, &identity);
        }
        let writer = witness::Writer::lock(home)?;
        // Another TUI may have finished in the meantime.
        match witness::read(home, boot_id)? {
            Witness::Names(identity) => Self::open_known(home, boot_id, &identity),
            Witness::Missing if record_exists(home, boot_id)? => Err(RecordError::Lost),
            Witness::Missing | Witness::Unfinished => Self::create(home, boot_id, &writer),
        }
    }

    fn open_known(home: &Path, boot_id: &str, identity: &str) -> Result<Self, RecordError> {
        let path = record_path(home, boot_id);
        let record = Self::open_with(&path, OpenFlags::SQLITE_OPEN_READ_WRITE, identity)?;
        record.prepare_to_write()?;
        Ok(record)
    }

    /// The note says "unfinished" until the record is complete, so whoever comes
    /// after an interruption starts over, and nobody uses half a record.
    fn create(home: &Path, boot_id: &str, writer: &witness::Writer) -> Result<Self, RecordError> {
        writer.write(boot_id, None)?;
        let directory = ownership_dir(home);
        create_private_dir(&directory, "unsafe ownership directory")?;
        verify_directory(&directory, false)?;
        fs::set_permissions(&directory, Permissions::from_mode(0o700))?;
        let path = record_path(home, boot_id);
        for unfinished in [path.clone(), path.with_extension("db-journal")] {
            match fs::remove_file(unfinished) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(classify_path_error(&error, "unsafe ownership file"));
                }
                _ => {}
            }
        }
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| classify_path_error(&error, "unsafe ownership file"))?;
        let record_id = uuid::Uuid::new_v4().to_string();
        let conn = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.execute_batch(&format!("BEGIN IMMEDIATE;{CREATE}COMMIT;"))?;
        conn.execute("INSERT INTO meta (record_id) VALUES (?1)", [&record_id])?;
        let found = created.metadata()?;
        let identity = format!("{record_id}:{}", found.ino());
        let file = RecordFile::new(&path, identity, &found);
        let record = Self { conn, file };
        record.prepare_to_write()?;
        record.file.require_current()?;
        writer.write(boot_id, Some(&record.file.identity))?;
        Ok(record)
    }

    fn prepare_to_write(&self) -> rusqlite::Result<()> {
        // Losing the last write to a power cut is harmless: that is a new boot.
        self.conn.pragma_update(None, "synchronous", "OFF")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")
    }

    /// Open for reading only. `None` when this boot has no record yet. Writes
    /// and creates nothing.
    pub fn open_read_only(home: &Path, boot_id: &str) -> Result<Option<Self>, RecordError> {
        let path = record_path(home, boot_id);
        let mut witness = witness::read(home, boot_id)?;
        if witness == Witness::Missing && record_exists(home, boot_id)? {
            // The note is written before the record, so it is there by now.
            witness = witness::read(home, boot_id)?;
            if witness == Witness::Missing {
                return Err(RecordError::Lost);
            }
        }
        let Witness::Names(identity) = witness else {
            return Ok(None);
        };
        Self::open_with(&path, OpenFlags::SQLITE_OPEN_READ_ONLY, &identity).map(Some)
    }

    /// Open the record that is known as `identity`, and nothing else.
    fn open_with(path: &Path, mode: OpenFlags, identity: &str) -> Result<Self, RecordError> {
        let (record_id, number) = identity.rsplit_once(':').ok_or(RecordError::Lost)?;
        let found = match fs::symlink_metadata(path) {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) || error.raw_os_error() == Some(nix::libc::ELOOP) =>
            {
                return Err(RecordError::Lost);
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                if let Some(parent) = path.parent() {
                    verify_directory(parent, true)?;
                }
                return Err(RecordError::Damaged("unsafe ownership file".to_owned()));
            }
            found => found?,
        };
        if found.ino().to_string() != number {
            return Err(RecordError::Lost);
        }
        if !found.is_file()
            || found.nlink() != 1
            || found.uid() != nix::unistd::geteuid().as_raw()
            || found.mode() & 0o777 != 0o600
        {
            return Err(RecordError::Damaged("unsafe ownership file".to_owned()));
        }
        if let Some(parent) = path.parent() {
            verify_directory(parent, true)?;
        }
        let file = RecordFile::new(path, identity.to_owned(), &found);
        let conn = match connect(path, mode) {
            Ok(conn) => conn,
            Err(error) => {
                file.require_current()?;
                return Err(error.into());
            }
        };
        let schema = schema_version(&conn)?;
        if schema != OWNERSHIP_SCHEMA_VERSION {
            return Err(RecordError::Damaged(format!("ownership schema {schema}")));
        }
        let own: Option<String> = conn
            .query_row("SELECT record_id FROM meta", [], |row| row.get(0))
            .optional()?;
        if own.as_deref() != Some(record_id) {
            return Err(RecordError::Lost);
        }
        // It may have been replaced between the look at the file and its opening.
        file.require_current()?;
        Ok(Self { conn, file })
    }

    pub(super) fn checked<T>(
        &self,
        run: impl FnOnce(&Connection) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.file.require_current()?;
        let value = run(&self.conn)?;
        self.file.require_current()?;
        Ok(value)
    }

    pub(super) fn checked_mut<T>(
        &mut self,
        run: impl FnOnce(&mut Connection) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.file.require_current()?;
        let value = run(&mut self.conn)?;
        self.file.require_current()?;
        Ok(value)
    }
}

fn connect(path: &Path, mode: OpenFlags) -> rusqlite::Result<Connection> {
    // Not SQLITE_OPEN_NOFOLLOW: it also refuses a home below a symlink.
    let conn = Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

pub(super) fn create_private_dir(directory: &Path, detail: &str) -> Result<(), RecordError> {
    if let Some(parent) = directory.parent() {
        fs::create_dir_all(parent).map_err(|error| classify_path_error(&error, detail))?;
    }
    match DirBuilder::new().mode(0o700).create(directory) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(classify_path_error(&error, detail)),
    }
}

pub(super) fn classify_path_error(error: &std::io::Error, detail: &str) -> RecordError {
    let is_unsafe = matches!(
        error.kind(),
        std::io::ErrorKind::AlreadyExists
            | std::io::ErrorKind::IsADirectory
            | std::io::ErrorKind::NotADirectory
            | std::io::ErrorKind::PermissionDenied
    ) || matches!(
        error.raw_os_error(),
        Some(nix::libc::ELOOP | nix::libc::ENXIO)
    );
    if is_unsafe {
        RecordError::Damaged(format!("{detail}: {error}"))
    } else {
        RecordError::Unavailable(error.to_string())
    }
}

/// Whether anything is at `path`, a dangling link included.
fn exists(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        found => found.map(|_| true),
    }
}

/// Whether a record entry exists at this boot's path, rejecting an unsafe
/// ownership directory as `Damaged` instead of `Unavailable`.
fn record_exists(home: &Path, boot_id: &str) -> Result<bool, RecordError> {
    let directory = ownership_dir(home);
    match fs::symlink_metadata(&directory) {
        Ok(found) if found.is_dir() && found.uid() == nix::unistd::geteuid().as_raw() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(_) => {
            return Err(RecordError::Damaged(
                "unsafe ownership directory".to_owned(),
            ));
        }
        Err(error) => {
            return Err(classify_path_error(&error, "unsafe ownership directory"));
        }
    }
    match fs::symlink_metadata(record_path(home, boot_id)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(classify_path_error(&error, "unsafe ownership directory")),
    }
}

fn schema_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn verify_directory(directory: &Path, require_private_mode: bool) -> Result<(), RecordError> {
    let found = fs::symlink_metadata(directory)
        .map_err(|error| classify_path_error(&error, "unsafe ownership directory"))?;
    let mode_ok = !require_private_mode || found.mode() & 0o777 == 0o700;
    if found.is_dir() && found.uid() == nix::unistd::geteuid().as_raw() && mode_ok {
        return Ok(());
    }
    Err(RecordError::Damaged(
        "unsafe ownership directory".to_owned(),
    ))
}

/// Delete what earlier boots left. Nothing they name can still run. Several
/// TUIs may do this at once.
pub fn remove_earlier_boots(home: &Path, boot_id: &str) -> std::io::Result<()> {
    let euid = nix::unistd::geteuid().as_raw();
    for directory in [ownership_dir(home), witness::witness_dir(home)] {
        let found = match fs::symlink_metadata(&directory) {
            Ok(found) => found,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !found.is_dir() || found.uid() != euid {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "unsafe ownership directory",
            ));
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.trim_start_matches('.').starts_with(boot_id) || witness::is_lock(&name) {
                continue;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let removed = if file_type.is_dir() {
                fs::remove_dir_all(entry.path())
            } else {
                fs::remove_file(entry.path())
            };
            match removed {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Whether this computer keeps anything about ownership, or did.
#[must_use]
pub fn is_present(home: &Path) -> bool {
    fs::symlink_metadata(ownership_dir(home)).is_ok()
        || fs::symlink_metadata(witness::witness_dir(home)).is_ok()
}

/// Delete everything, for a Brain that keeps no record. Interrupted, it leaves
/// a computer that never had one. Only without a running TUI.
pub fn remove_all(home: &Path, boot_id: &str) -> std::io::Result<()> {
    let witnesses = witness::witness_dir(home);
    if exists(&witnesses)? {
        witness::Writer::lock(home)
            .map_err(std::io::Error::other)?
            .write(boot_id, None)?;
    }
    for directory in [ownership_dir(home), witnesses] {
        match fs::remove_dir_all(directory) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}
