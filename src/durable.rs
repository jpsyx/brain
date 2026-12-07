//! Durable writes. On macOS `File::sync_all` is `F_FULLFSYNC`, which waits
//! for the drive to empty its whole write cache; test suites that create
//! hundreds of workspaces queue behind those flushes. `BRAIN_TEST_PLAIN_FSYNC=1`
//! (set only by `.cargo/config.toml` for cargo-run tests) swaps it for a plain
//! `fsync`. Production never sets it.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;
use std::sync::OnceLock;

/// The variable that asks for a plain `fsync`; see the module docs.
pub(crate) const PLAIN_FSYNC_VAR: &str = "BRAIN_TEST_PLAIN_FSYNC";

/// `sync_all`, or a plain `fsync` when the test variable asks for it.
pub(crate) trait SyncDurably {
    fn sync_durably(&self) -> io::Result<()>;
}

impl SyncDurably for File {
    fn sync_durably(&self) -> io::Result<()> {
        if plain_fsync() {
            nix::unistd::fsync(self.as_raw_fd()).map_err(io::Error::from)
        } else {
            self.sync_all()
        }
    }
}

fn plain_fsync() -> bool {
    static PLAIN: OnceLock<bool> = OnceLock::new();
    *PLAIN.get_or_init(|| plain_fsync_requested(std::env::var_os(PLAIN_FSYNC_VAR).as_deref()))
}

fn plain_fsync_requested(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_value_one_asks_for_a_plain_fsync() {
        assert!(plain_fsync_requested(Some(OsStr::new("1"))));
        for value in ["", "0", "true", "yes", " 1"] {
            assert!(!plain_fsync_requested(Some(OsStr::new(value))), "{value:?}");
        }
        assert!(!plain_fsync_requested(None));
    }

    #[test]
    fn a_synced_file_keeps_its_bytes() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().expect("scratch");
        let path = dir.path().join("note.md");
        let mut file = std::fs::File::create(&path).expect("create");
        file.write_all(b"kept").expect("write");
        file.sync_durably().expect("sync a file");
        std::fs::File::open(dir.path())
            .expect("open the directory")
            .sync_durably()
            .expect("sync a directory");
        assert_eq!(std::fs::read(&path).expect("read"), b"kept");
    }
}
