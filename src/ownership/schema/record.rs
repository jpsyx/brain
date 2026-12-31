//! SQLite schema and open/create lifecycle for the per-boot ownership record.

use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, DatabaseName, OpenFlags, TransactionBehavior};

use super::error::RecordError;
use super::fs::{
    classify_path_error, create_private_dir, ownership_dir, record_exists, record_path,
    verify_directory,
};
use crate::ownership::witness::{self, Witness};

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

/// Which file a record is.
#[derive(Debug, Clone)]
pub struct RecordFile {
    pub path: PathBuf,
    /// Names the record: its own random ID and its file number. A copy has
    /// another number, and a new file that reuses the number another ID.
    pub identity: String,
    device_and_number: (u64, u64),
    home: PathBuf,
    boot_id: String,
}

impl RecordFile {
    fn new(home: &Path, boot_id: &str, identity: String, found: &fs::Metadata) -> Self {
        Self {
            path: record_path(home, boot_id),
            identity,
            device_and_number: (found.dev(), found.ino()),
            home: home.to_path_buf(),
            boot_id: boot_id.to_owned(),
        }
    }

    /// Require the original file and its boot's safe, matching authority note.
    /// Uses only filesystem reads, with no lock wait, database query or process probe.
    /// So it does not see an identity lost inside the file: every transaction
    /// checks that itself.
    pub fn require_current(&self) -> Result<(), RecordError> {
        self.require_file()?;
        match witness::read(&self.home, &self.boot_id)? {
            Witness::Names(identity) if identity == self.identity => Ok(()),
            _ => Err(RecordError::Lost),
        }
    }

    /// The database must hold the ID that its note names, once, and no other.
    /// Only the transaction that asks may rely on the answer.
    pub(in crate::ownership) fn require_identity(
        &self,
        conn: &Connection,
    ) -> Result<(), RecordError> {
        let (record_id, _) = self.identity.rsplit_once(':').ok_or(RecordError::Lost)?;
        let named: bool = conn.query_row(
            "SELECT COUNT(*) = 1 AND MAX(record_id) IS ?1 FROM meta",
            [record_id],
            |row| row.get(0),
        )?;
        if named {
            Ok(())
        } else {
            Err(RecordError::Lost)
        }
    }

    fn require_file(&self) -> Result<(), RecordError> {
        match fs::symlink_metadata(&self.path) {
            Ok(found) if (found.dev(), found.ino()) == self.device_and_number => Ok(()),
            _ => Err(RecordError::Lost),
        }
    }
}

/// One open record and the file it was opened from.
pub struct Record {
    pub(in crate::ownership) conn: Connection,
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

    /// Ordinary migrations may finish a failed first open, never clear a
    /// database or journal with data. A zero length alone proves nothing.
    pub(crate) fn interrupted_creation(home: &Path, boot_id: &str) -> Result<bool, RecordError> {
        if witness::read(home, boot_id)? != Witness::Unfinished {
            return Ok(false);
        }
        let directory = ownership_dir(home);
        if !super::fs::exists(&directory)? {
            return Ok(true);
        }
        verify_directory(&directory, true, "unsafe ownership directory")?;
        let path = record_path(home, boot_id);
        if super::fs::exists(&path.with_extension("db-journal"))? {
            return Ok(false);
        }
        match fs::symlink_metadata(path) {
            Ok(found) => Ok(found.is_file()
                && found.len() == 0
                && found.nlink() == 1
                && found.uid() == nix::unistd::geteuid().as_raw()
                && found.mode() & 0o777 == 0o600),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn resume_creation(home: &Path, boot_id: &str) -> Result<(), RecordError> {
        let writer = witness::Writer::lock(home)?;
        // The previous check was before permission checks and the lock wait.
        if Self::interrupted_creation(home, boot_id)? {
            Self::create(home, boot_id, &writer)?;
        }
        Ok(())
    }

    fn open_known(home: &Path, boot_id: &str, identity: &str) -> Result<Self, RecordError> {
        let record = Self::open_with(home, boot_id, OpenFlags::SQLITE_OPEN_READ_WRITE, identity)?;
        record.prepare_to_write()?;
        Ok(record)
    }

    /// A downgrade may only recover the record it inspected. Return `None`
    /// if SQLite silently fell back to read-only despite SQLITE_OPEN_READ_WRITE.
    pub(crate) fn reopen_for_recovery(
        &self,
        home: &Path,
        boot_id: &str,
    ) -> Result<Option<Self>, RecordError> {
        self.file.require_current()?;
        let Witness::Names(identity) = witness::read(home, boot_id)? else {
            return Err(RecordError::Lost);
        };
        if identity != self.file.identity {
            return Err(RecordError::Lost);
        }
        let mut writable = Self::open_known(home, boot_id, &identity)?;
        if writable.conn.is_readonly(DatabaseName::Main)? {
            return Ok(None);
        }
        // An immediate transaction can start alongside a reader that would
        // prevent commit. Release the exclusive lock before any guard waits.
        writable.checked_mut(|conn, _| {
            conn.transaction_with_behavior(TransactionBehavior::Exclusive)?
                .rollback()?;
            if !conn.is_autocommit() {
                return Err(RecordError::Unavailable(
                    "ownership recovery transaction still open".to_owned(),
                ));
            }
            Ok(())
        })?;
        // A competing writer may have finished while SQLite waited for the lock.
        writable.file.require_identity(&writable.conn)?;
        if witness::read(home, boot_id)? != Witness::Names(identity) {
            return Err(RecordError::Lost);
        }
        self.file.require_current()?;
        Ok(Some(writable))
    }

    /// The note says "unfinished" until the record is complete, so whoever comes
    /// after an interruption starts over, and nobody uses half a record.
    fn create(home: &Path, boot_id: &str, writer: &witness::Writer) -> Result<Self, RecordError> {
        writer.write(boot_id, None)?;
        let directory = ownership_dir(home);
        create_private_dir(&directory, "unsafe ownership directory")?;
        verify_directory(&directory, false, "unsafe ownership directory")?;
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
        let file = RecordFile::new(home, boot_id, identity, &found);
        let record = Self { conn, file };
        record.prepare_to_write()?;
        record.file.require_file()?;
        writer.write(boot_id, Some(&record.file.identity))?;
        record.file.require_current()?;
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
        Self::open_with(home, boot_id, OpenFlags::SQLITE_OPEN_READ_ONLY, &identity).map(Some)
    }

    /// Open the record that is known as `identity`, and nothing else.
    fn open_with(
        home: &Path,
        boot_id: &str,
        mode: OpenFlags,
        identity: &str,
    ) -> Result<Self, RecordError> {
        let path = record_path(home, boot_id);
        let (_, number) = identity.rsplit_once(':').ok_or(RecordError::Lost)?;
        let found = match fs::symlink_metadata(&path) {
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
                    verify_directory(parent, true, "unsafe ownership directory")?;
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
            verify_directory(parent, true, "unsafe ownership directory")?;
        }
        let file = RecordFile::new(home, boot_id, identity.to_owned(), &found);
        let conn = match connect(&path, mode) {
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
        file.require_identity(&conn)?;
        // It may have been replaced between the look at the file and its opening.
        file.require_current()?;
        Ok(Self { conn, file })
    }

    pub(in crate::ownership) fn checked<T>(
        &self,
        run: impl FnOnce(&Connection) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.file.require_current()?;
        let value = run(&self.conn)?;
        #[cfg(test)]
        crate::ownership::spawning_tests::after_record_operation();
        self.file.require_current()?;
        Ok(value)
    }

    pub(in crate::ownership) fn checked_mut<T>(
        &mut self,
        run: impl FnOnce(&mut Connection, &RecordFile) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.file.require_current()?;
        let value = run(&mut self.conn, &self.file)?;
        #[cfg(test)]
        crate::ownership::spawning_tests::after_record_operation();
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

fn schema_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}
