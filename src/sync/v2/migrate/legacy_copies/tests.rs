use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::Path;

use super::*;
use crate::sync::args::CONFLICT_MARKER;

const NOTE: &[u8] = b"# Garden\n\nPlant the beans.\n";
const FRIENDLY: &str = "notes/garden (conflict mac-b 2026-10-01).md";

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
    fs::write(path, bytes).expect("a file");
}

fn marker(original: &str) -> String {
    format!("{original}.{CONFLICT_MARKER}1")
}

/// A workspace root and a state directory, `files` written in the root.
fn workspace(files: &[(&str, &[u8])]) -> (tempfile::TempDir, tempfile::TempDir) {
    let root = tempfile::tempdir().expect("a workspace root");
    let state = tempfile::tempdir().expect("a state directory");
    for (path, bytes) in files {
        write(root.path(), path, bytes);
    }
    (root, state)
}

fn tidied(state: &Path) -> Tidied {
    read(state).expect("the record").expect("the cleanup ran")
}

#[test]
fn an_identical_copy_is_removed_and_its_original_kept() {
    let marked = marker("notes/beans.md");
    let (root, state) = workspace(&[
        ("notes/garden.md", NOTE),
        (FRIENDLY, NOTE),
        ("notes/beans.md", b"Beans.\n"),
        (&marked, b"Beans.\n"),
    ]);

    tidy(root.path(), state.path()).expect("tidied");

    assert!(!root.path().join(FRIENDLY).exists(), "the friendly copy");
    assert!(!root.path().join(&marked).exists(), "the marker copy");
    assert_eq!(
        fs::read(root.path().join("notes/garden.md")).expect("kept"),
        NOTE
    );
    assert_eq!(
        fs::read(root.path().join("notes/beans.md")).expect("kept"),
        b"Beans.\n"
    );
    assert_eq!(
        tidied(state.path()),
        Tidied {
            removed: 2,
            kept: BTreeMap::new()
        }
    );
}

#[test]
fn a_differing_copy_is_kept_and_reported() {
    // Same length, one byte apart: only reading both tells them apart.
    let mut other = NOTE.to_vec();
    *other.last_mut().expect("a byte") = b'!';
    let marked = marker("notes/garden.md");
    let (root, state) = workspace(&[
        ("notes/garden.md", NOTE),
        (FRIENDLY, &other),
        (&marked, b"A longer, different garden note.\n"),
    ]);

    tidy(root.path(), state.path()).expect("tidied");

    assert_eq!(fs::read(root.path().join(FRIENDLY)).expect("kept"), other);
    assert!(root.path().join(&marked).is_file());
    assert_eq!(
        tidied(state.path()).kept,
        BTreeMap::from([
            (FRIENDLY.to_owned(), Kept::Differs),
            (marked, Kept::Differs)
        ])
    );
}

#[test]
fn a_copy_without_an_original_is_kept_and_reported() {
    let marked = marker("notes/gone.md");
    let (root, state) = workspace(&[(FRIENDLY, NOTE), (&marked, NOTE)]);

    tidy(root.path(), state.path()).expect("tidied");

    assert!(root.path().join(FRIENDLY).is_file());
    assert!(root.path().join(&marked).is_file());
    let record = tidied(state.path());
    assert_eq!(record.removed, 0);
    assert_eq!(
        record.kept,
        BTreeMap::from([
            (FRIENDLY.to_owned(), Kept::NoOriginal),
            (marked, Kept::NoOriginal)
        ])
    );
}

#[test]
fn the_cleanup_runs_once() {
    let (root, state) = workspace(&[("notes/garden.md", NOTE), (FRIENDLY, NOTE)]);
    tidy(root.path(), state.path()).expect("tidied");
    let first = tidied(state.path());
    let later = "notes/garden (conflict mac-c 2026-11-02).md";
    write(root.path(), later, NOTE);

    tidy(root.path(), state.path()).expect("a second start");

    assert!(
        root.path().join(later).is_file(),
        "a later copy is not touched"
    );
    assert_eq!(tidied(state.path()), first);
}

#[test]
fn symlinks_are_never_followed() {
    let outside = tempfile::tempdir().expect("a directory outside the root");
    write(outside.path(), "garden.md", NOTE);
    write(
        outside.path(),
        "garden (conflict mac-b 2026-10-01).md",
        NOTE,
    );
    let (root, state) = workspace(&[(FRIENDLY, NOTE)]);
    // The original is a link to identical bytes outside the root.
    symlink(
        outside.path().join("garden.md"),
        root.path().join("notes/garden.md"),
    )
    .expect("a linked original");
    // A copy that is itself a link, beside a real original.
    write(root.path(), "notes/beans.md", NOTE);
    let linked_copy = "notes/beans (conflict mac-b 2026-10-01).md";
    symlink(
        root.path().join("notes/beans.md"),
        root.path().join(linked_copy),
    )
    .expect("a linked copy");
    // A linked directory holding an identical pair.
    symlink(outside.path(), root.path().join("elsewhere")).expect("a linked directory");

    tidy(root.path(), state.path()).expect("tidied");

    assert!(
        root.path().join(FRIENDLY).is_file(),
        "a linked original is no original"
    );
    assert!(fs::symlink_metadata(root.path().join(linked_copy)).is_ok());
    assert!(
        outside
            .path()
            .join("garden (conflict mac-b 2026-10-01).md")
            .is_file()
    );
    assert_eq!(
        tidied(state.path()),
        Tidied {
            removed: 0,
            kept: BTreeMap::from([(FRIENDLY.to_owned(), Kept::NoOriginal)])
        }
    );
}

#[test]
fn an_unreadable_original_keeps_its_copy() {
    let (root, state) = workspace(&[("notes/garden.md", NOTE), (FRIENDLY, NOTE)]);
    let original = root.path().join("notes/garden.md");
    fs::set_permissions(&original, fs::Permissions::from_mode(0o000)).expect("unreadable");
    if fs::read(&original).is_ok() {
        eprintln!("skipping: this user reads any file");
        return;
    }

    tidy(root.path(), state.path()).expect("tidied");

    fs::set_permissions(&original, fs::Permissions::from_mode(0o644)).expect("readable");
    assert!(root.path().join(FRIENDLY).is_file());
    assert_eq!(tidied(state.path()).kept[FRIENDLY], Kept::Unreadable);
}

#[test]
fn streams_are_compared_to_their_last_byte() {
    let long: Vec<u8> = (0..=CHUNK)
        .map(|n| u8::try_from(n % 251).expect("a byte"))
        .collect();
    let mut late = long.clone();
    *late.last_mut().expect("a byte") ^= 1;
    assert!(same_stream(long.as_slice(), long.as_slice()).expect("read"));
    assert!(!same_stream(long.as_slice(), late.as_slice()).expect("read"));
    assert!(!same_stream(long.as_slice(), &long[..CHUNK]).expect("read"));
    assert!(same_stream(&b""[..], &b""[..]).expect("read"));
}

#[test]
fn the_record_lists_kept_copies_by_reason() {
    let record = Tidied {
        removed: 1,
        kept: BTreeMap::from([(FRIENDLY.to_owned(), Kept::NoOriginal)]),
    };
    let text = serde_json::to_string(&record).expect("JSON");
    assert_eq!(
        text,
        format!("{{\"removed\":1,\"kept\":{{\"{FRIENDLY}\":\"no_original\"}}}}")
    );
}
