//! Staging a file's content as a blob: clone it into the staging directory,
//! hash the clone while streaming, move it to `objects/<aa>/<hex>`.

use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::Context;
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
            mtime_ns: meta
                .mtime()
                .saturating_mul(1_000_000_000)
                .saturating_add(meta.mtime_nsec()),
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
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut len = 0_u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        len += read as u64;
    }
    Ok((Digest(hasher.finalize().into()), len))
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

/// Stages the content of `src`. `None` when the file vanished first.
pub(crate) fn stage(paths: &Paths, src: &Path) -> anyhow::Result<Option<(Digest, u64)>> {
    let clone = paths.scratch_file("capture");
    match fs::copy(src, &clone) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("copying {}", src.display())),
    }
    let staged = hash_file(&clone)
        .with_context(|| format!("hashing {}", clone.display()))
        .and_then(|(digest, len)| place(paths, &clone, &digest).map(|()| (digest, len)));
    if staged.is_err() {
        let _ = fs::remove_file(&clone);
    }
    staged.map(Some)
}
