//! Legacy conflict copies (plan unit M6.4, design 5).
//!
//! Before a genesis or a join captures anything, the copies the legacy
//! engine left beside their originals are tidied, once per ledger. Both
//! naming forms count: the friendly `name (conflict <host> <date>).ext` and
//! rclone's raw `<name>.__brainconflict__<n>` (`crate::sync::conflicts`).
//! A copy is removed only when its original is a regular file beside it
//! whose bytes equal the copy's, read through to the last byte. Every other
//! copy, differing, without an original or unreadable, stays as an ordinary
//! file, which v2 syncs like any other (C8), and is listed in the migration
//! report.
//!
//! The walk follows no symlink: a linked copy is not a copy, and a linked
//! original is no original. `<state_dir>/legacy-copies.json` records that
//! the cleanup ran and what it did, so a later start, after a crash or not,
//! leaves a copy made since alone. A crash part way only repeats the walk,
//! which removes nothing but identical copies. Nothing in the remote is
//! touched.

use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use super::manifest::write_private;
use crate::logging::log;
use crate::sync::conflicts::{marker_original, parse_conflict_name};

/// The record in the state directory that the cleanup ran, and what it did.
pub const RECORD: &str = "legacy-copies.json";

/// How many bytes of each file one comparison read takes.
const CHUNK: usize = 64 * 1024;

/// Why a copy was kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kept {
    /// Its bytes differ from its original's.
    Differs,
    /// No regular file is at its original's path.
    NoOriginal,
    /// It or its original could not be read, or it could not be removed.
    Unreadable,
}

/// What the cleanup did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tidied {
    /// Copies removed: each was byte-identical to its original.
    pub removed: u64,
    /// Copies kept as ordinary files, by path relative to the root.
    pub kept: BTreeMap<String, Kept>,
}

/// Tidies the legacy conflict copies under `root` once per ledger in
/// `state_dir`, before the first capture. Changes nothing in the remote.
///
/// # Errors
///
/// When the record cannot be read or written.
pub fn tidy(root: &Path, state_dir: &Path) -> Result<()> {
    if read(state_dir)?.is_some() {
        return Ok(());
    }
    let tidied = sweep(root);
    fs::create_dir_all(state_dir).with_context(|| format!("creating {}", state_dir.display()))?;
    let mut bytes = serde_json::to_vec_pretty(&tidied)?;
    bytes.push(b'\n');
    write_private(&state_dir.join(RECORD), &bytes)?;
    log(format!(
        "sync runner: legacy conflict copies: {} removed as identical, {} kept",
        tidied.removed,
        tidied.kept.len()
    ));
    Ok(())
}

/// What the cleanup of the ledger in `state_dir` did, `None` before it ran.
///
/// # Errors
///
/// When the record exists and cannot be read.
pub fn read(state_dir: &Path) -> Result<Option<Tidied>> {
    let path = state_dir.join(RECORD);
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .with_context(|| format!("reading {}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Settles every copy under `root`, in path order.
fn sweep(root: &Path) -> Tidied {
    let mut tidied = Tidied::default();
    for (copy, original) in copies(root) {
        match settle(root, &copy, &original) {
            None => tidied.removed += 1,
            Some(kept) => {
                tidied
                    .kept
                    .insert(copy.to_string_lossy().into_owned(), kept);
            }
        }
    }
    tidied
}

/// Each regular file under `root` named as a conflict copy, with its
/// original, both relative to `root`. Symlinks are listed as themselves and
/// never descended; an unreadable directory is passed over.
fn copies(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    walkdir::WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry),
            Err(error) => {
                log(format!(
                    "sync runner: skipping an unreadable entry while tidying legacy conflict copies: {error}"
                ));
                None
            }
        })
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| {
            let copy = entry.path().strip_prefix(root).ok()?.to_path_buf();
            let original = original_of(&copy)?;
            Some((copy, original))
        })
        .collect()
}

/// The original a copy's name points at, in either naming form.
fn original_of(copy: &Path) -> Option<PathBuf> {
    marker_original(copy).or_else(|| parse_conflict_name(copy).map(|parsed| parsed.original))
}

/// Removes `copy` when it equals `original`; otherwise says why it stays.
fn settle(root: &Path, copy: &Path, original: &Path) -> Option<Kept> {
    let (copy_path, original_path) = (root.join(copy), root.join(original));
    let copy_meta = match fs::symlink_metadata(&copy_path) {
        Ok(meta) => meta,
        Err(error) => {
            log(format!(
                "sync runner: keeping {}: its metadata could not be read: {error}",
                copy.display()
            ));
            return Some(Kept::Unreadable);
        }
    };
    let original_meta = match fs::symlink_metadata(&original_path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Some(Kept::NoOriginal),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(Kept::NoOriginal),
        Err(error) => {
            log(format!(
                "sync runner: keeping {}: the metadata of {} could not be read: {error}",
                copy.display(),
                original.display()
            ));
            return Some(Kept::Unreadable);
        }
    };
    match same_files((&copy_path, &copy_meta), (&original_path, &original_meta)) {
        Ok(true) => match fs::remove_file(&copy_path) {
            Ok(()) => {
                log(format!(
                    "sync runner: removed {} as identical to {}",
                    copy.display(),
                    original.display()
                ));
                None
            }
            Err(error) => {
                log(format!(
                    "sync runner: keeping {}: it could not be removed: {error}",
                    copy.display()
                ));
                Some(Kept::Unreadable)
            }
        },
        Ok(false) => Some(Kept::Differs),
        Err(error) => {
            log(format!(
                "sync runner: keeping {}: comparing it failed: {error}",
                copy.display()
            ));
            Some(Kept::Unreadable)
        }
    }
}

/// True when two regular files hold the same bytes. Each is opened and
/// checked to be the file its `lstat` saw, so a link swapped in meanwhile
/// is never read through.
fn same_files(left: (&Path, &Metadata), right: (&Path, &Metadata)) -> io::Result<bool> {
    if left.1.len() != right.1.len() {
        return Ok(false);
    }
    same_stream(open_seen(left.0, left.1)?, open_seen(right.0, right.1)?)
}

fn open_seen(path: &Path, seen: &Metadata) -> io::Result<File> {
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if opened.is_file() && opened.dev() == seen.dev() && opened.ino() == seen.ino() {
        Ok(file)
    } else {
        Err(io::Error::other("the file changed while it was compared"))
    }
}

/// True when both readers yield the same bytes to their end.
fn same_stream(mut left: impl Read, mut right: impl Read) -> io::Result<bool> {
    let (mut a, mut b) = (vec![0; CHUNK], vec![0; CHUNK]);
    loop {
        let n = fill(&mut left, &mut a)?;
        let m = fill(&mut right, &mut b)?;
        if a[..n] != b[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

/// Reads until `buf` is full or the reader ends; the bytes read.
fn fill(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests;
