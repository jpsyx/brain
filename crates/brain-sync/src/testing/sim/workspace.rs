//! What the simulated user does to a workspace: files written in place or
//! through a rename, files deleted, and the table edited by hand in the
//! `LineTable` format.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// The ordinary files the simulation edits.
pub(super) const FILES: [&str; 6] = [
    "a.md",
    "b.md",
    "notes/c.md",
    "notes/d.md",
    "big/e.bin",
    "big/f.bin",
];
/// The one table, claimed by a `LineTable`.
pub(super) const TABLE: &str = "data/table.txt";
pub(super) const ROWS: [&str; 4] = ["r1", "r2", "r3", "r4"];
pub(super) const FIELDS: [&str; 3] = ["f1", "f2", "f3"];
pub(super) const VALUES: [&str; 3] = ["v1", "v2", "v3"];
/// File content is one token repeated: few distinct contents, so equal
/// content happens, and the longest are over the large threshold.
pub(super) const TOKENS: [&str; 3] = ["alpha\n", "beta\n", "gamma\n"];
pub(super) const REPEATS: [usize; 3] = [1, 2, 16];

/// One table line: row, field (empty for the row's own line), value.
pub(super) type Line = (String, String, String);

/// A modification time of `ms` plus `nanos` below a millisecond. Installed
/// files have whole milliseconds, so a user's save never matches one by
/// accident.
fn when(ms: i64, nanos: u32) -> SystemTime {
    let ms = u64::try_from(ms).expect("a positive time");
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms) + Duration::from_nanos(u64::from(nanos))
}

fn stamp(path: &Path, ms: i64, nanos: u32) -> io::Result<()> {
    File::options()
        .write(true)
        .open(path)?
        .set_modified(when(ms, nanos))
}

/// Saves `content` at `rel`, in place or through a sibling and a rename.
pub(super) fn write(
    root: &Path,
    rel: &str,
    content: &[u8],
    ms: i64,
    nanos: u32,
    rename: bool,
) -> io::Result<()> {
    let full = root.join(rel);
    let parent = full.parent().expect("a parent");
    fs::create_dir_all(parent)?;
    if rename {
        let temp = parent.join(".sim-save.tmp");
        fs::write(&temp, content)?;
        stamp(&temp, ms, nanos)?;
        fs::rename(&temp, &full)
    } else {
        fs::write(&full, content)?;
        stamp(&full, ms, nanos)
    }
}

/// Removes `rel`. False when it was not there.
pub(super) fn remove(root: &Path, rel: &str) -> io::Result<bool> {
    match fs::remove_file(root.join(rel)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// The table's lines, empty when it is absent.
pub(super) fn read_table(root: &Path) -> io::Result<Vec<Line>> {
    let text = match fs::read_to_string(root.join(TABLE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    text.lines()
        .map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            [row, field, value] => Ok((row.to_owned(), field.to_owned(), value.to_owned())),
            _ => Err(io::Error::other(format!("not a table line: {line:?}"))),
        })
        .collect()
}

/// Saves the table in place, or removes it when it has no lines, as the
/// adapter itself does.
pub(super) fn write_table(root: &Path, lines: &[Line], ms: i64, nanos: u32) -> io::Result<()> {
    if lines.is_empty() {
        return remove(root, TABLE).map(|_| ());
    }
    let mut body = String::new();
    for (row, field, value) in lines {
        for part in [row.as_str(), "\t", field, "\t", value, "\n"] {
            body.push_str(part);
        }
    }
    write(root, TABLE, body.as_bytes(), ms, nanos, false)
}
