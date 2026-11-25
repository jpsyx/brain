//! Staging a file's content as a blob: clone it into the staging directory,
//! hash the clone while streaming, check the file did not change meanwhile,
//! move the clone to `objects/<aa>/<hex>`. During genesis the same pass also
//! takes the SHA-1 the legacy listing is matched by (M6.2).

use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::Context;
use sha1::Sha1;
use sha2::{Digest as _, Sha256};

use crate::config::Paths;
use crate::ledger::Entry;
use crate::model::Digest;

/// The stat fields the index compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stat {
    pub size: u64,
    pub mtime_ns: i64,
    pub inode: u64,
}

impl Stat {
    pub fn of(meta: &Metadata) -> Self {
        Self {
            size: meta.len(),
            mtime_ns: nanos(meta.mtime(), meta.mtime_nsec()),
            inode: meta.ino(),
        }
    }

    pub const fn mtime_ms(&self) -> i64 {
        self.mtime_ns.div_euclid(1_000_000)
    }

    pub fn matches(&self, entry: &Entry) -> bool {
        self.size == entry.size && self.mtime_ns == entry.mtime_ns && self.inode == entry.inode
    }

    pub const fn entry(&self, sha256: Digest) -> Entry {
        Entry {
            size: self.size,
            mtime_ns: self.mtime_ns,
            inode: self.inode,
            sha256,
        }
    }
}

/// `lstat`, with a missing path as `None`.
pub(crate) fn lstat(path: &Path) -> anyhow::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("stat {}", path.display())),
    }
}

/// The SHA-256 and length of a file, read in chunks.
pub(crate) fn hash_file(path: &Path) -> io::Result<(Digest, u64)> {
    hash_with(path, false).map(|(digest, len, _)| (digest, len))
}

/// The SHA-256 and length of a file, and its SHA-1 when `sha1` is set, all
/// in one streaming read.
fn hash_with(path: &Path, sha1: bool) -> io::Result<(Digest, u64, Option<[u8; 20]>)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut legacy = sha1.then(Sha1::new);
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut len = 0_u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        if let Some(legacy) = legacy.as_mut() {
            legacy.update(&buffer[..read]);
        }
        len += read as u64;
    }
    let sha1 = legacy.map(|legacy| legacy.finalize().into());
    Ok((Digest(hasher.finalize().into()), len, sha1))
}

/// Moves `file`, whose digest is `digest`, to its staged place. When a copy
/// is already staged, `file` is removed instead.
pub(crate) fn place(paths: &Paths, file: &Path, digest: &Digest) -> anyhow::Result<()> {
    let dest = paths.staged(digest);
    if dest.is_file() {
        fs::remove_file(file)?;
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(file, &dest).with_context(|| format!("staging {}", dest.display()))
}

/// What staging one workspace file came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Staged {
    Done(Digest, u64),
    /// The file was gone before it could be cloned.
    Vanished,
    /// The file changed between the `lstat` before the clone and the one
    /// after the hash. The clone was discarded.
    Changing,
    /// Opening or reading the file failed.
    Unreadable(String),
}

/// The fields a stable read compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub dev: u64,
    pub inode: u64,
    pub size: u64,
    pub mtime_ns: i64,
    pub ctime_ns: i64,
}

impl Fingerprint {
    pub fn of(meta: &Metadata) -> Self {
        Self {
            dev: meta.dev(),
            inode: meta.ino(),
            size: meta.len(),
            mtime_ns: nanos(meta.mtime(), meta.mtime_nsec()),
            ctime_ns: nanos(meta.ctime(), meta.ctime_nsec()),
        }
    }
}

const fn nanos(seconds: i64, nanos: i64) -> i64 {
    seconds.saturating_mul(1_000_000_000).saturating_add(nanos)
}

/// True when a file read between `before` and `after` was read whole and
/// unchanged: device, inode, size, modification and change times agree, and
/// the bytes read are the size.
pub(crate) fn stable(before: &Fingerprint, after: &Fingerprint, read: u64) -> bool {
    before == after && read == before.size
}

/// A callback run on the source after it was cloned (`testing::Hooks`).
pub(crate) type AfterClone<'a> = Option<&'a mut (dyn FnMut(&Path) + Send + 'static)>;

/// Stages the content of `src`, whose `lstat` before reading is `before`.
/// Only a failure in the staging directory itself is an error.
pub(crate) fn stage(
    paths: &Paths,
    src: &Path,
    before: &Metadata,
    after_clone: AfterClone<'_>,
) -> anyhow::Result<Staged> {
    stage_with(paths, src, before, after_clone, false).map(|(staged, _)| staged)
}

/// [`stage`], also returning the content's SHA-1 when `sha1` is set and the
/// file was staged (genesis, M6.2).
pub(crate) fn stage_with(
    paths: &Paths,
    src: &Path,
    before: &Metadata,
    after_clone: AfterClone<'_>,
    sha1: bool,
) -> anyhow::Result<(Staged, Option<[u8; 20]>)> {
    let clone = paths.scratch_file("capture");
    match fs::copy(src, &clone) {
        Ok(_) => {}
        Err(error) => {
            let _ = fs::remove_file(&clone);
            let staged = if error.kind() == io::ErrorKind::NotFound {
                Staged::Vanished
            } else {
                Staged::Unreadable(format!("reading: {error}"))
            };
            return Ok((staged, None));
        }
    }
    if let Some(hook) = after_clone {
        hook(src);
    }
    let hashed = hash_with(&clone, sha1).with_context(|| format!("hashing {}", clone.display()));
    let (digest, len, sha1) = match hashed {
        Ok(hashed) => hashed,
        Err(error) => {
            let _ = fs::remove_file(&clone);
            return Err(error);
        }
    };
    let unchanged = fs::symlink_metadata(src)
        .is_ok_and(|after| stable(&Fingerprint::of(before), &Fingerprint::of(&after), len));
    if !unchanged {
        fs::remove_file(&clone)?;
        return Ok((Staged::Changing, None));
    }
    if let Err(error) = place(paths, &clone, &digest) {
        let _ = fs::remove_file(&clone);
        return Err(error);
    }
    Ok((Staged::Done(digest, len), sha1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_read_gives_both_digests() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let file = dir.path().join("f");
        fs::write(&file, b"hello\n").expect("write");
        let (sha256, len, sha1) = hash_with(&file, true).expect("hash");
        assert_eq!(
            sha256.to_string(),
            "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"
        );
        assert_eq!(len, 6);
        assert_eq!(
            crate::genesis::hex(&sha1.expect("a SHA-1")),
            "f572d396fae9206628714fb2ce00f72e94f2258f"
        );
        assert_eq!(hash_with(&file, false).expect("hash").2, None);
    }

    fn print() -> Fingerprint {
        Fingerprint {
            dev: 1,
            inode: 2,
            size: 3,
            mtime_ns: 4,
            ctime_ns: 5,
        }
    }

    #[test]
    fn a_stable_read_needs_every_field_and_the_whole_size() {
        let before = print();
        assert!(stable(&before, &print(), 3));
        assert!(!stable(&before, &print(), 2));
        for changed in [
            Fingerprint { dev: 9, ..print() },
            Fingerprint {
                inode: 9,
                ..print()
            },
            Fingerprint { size: 9, ..print() },
            Fingerprint {
                mtime_ns: 9,
                ..print()
            },
            Fingerprint {
                ctime_ns: 9,
                ..print()
            },
        ] {
            assert!(!stable(&before, &changed, 3), "{changed:?}");
        }
    }
}
