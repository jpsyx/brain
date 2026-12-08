//! Bounded file counts for `brain stats`: notes per bucket and the in-basket.
//!
//! Each walk skips dotted names with the rule the picker uses
//! (`entry::hidden_below`) and visits at most `WALK_LIMIT` entries, so a huge
//! tree costs a bounded amount of time; a count past the limit is a floor.

use std::io::Read as _;
use std::path::Path;

use serde::Serialize;
use walkdir::WalkDir;

/// The most entries one walk visits.
pub const WALK_LIMIT: usize = 50_000;
/// The most bytes of `scratch.md` read for its line count.
const SCRATCH_READ_LIMIT: u64 = 1024 * 1024;

/// Markdown and text files per bucket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct NoteCounts {
    pub projects: usize,
    pub areas: usize,
    pub resources: usize,
    pub archive: usize,
    pub capture: usize,
}

/// What is waiting to be filed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct InboxCounts {
    /// Entries directly in `capture/`.
    pub capture_items: usize,
    /// Non-blank lines in the root `scratch.md`.
    pub scratch_lines: usize,
}

/// A note is a Markdown or plain-text file.
#[must_use]
pub fn is_note_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("txt")
        })
}

#[must_use]
pub fn scratch_lines(text: &str) -> usize {
    text.lines().filter(|line| !line.trim().is_empty()).count()
}

#[must_use]
pub fn note_counts(root: &Path) -> NoteCounts {
    let count = |bucket: &str| count_notes_under(&root.join(bucket), WALK_LIMIT);
    NoteCounts {
        projects: count("projects"),
        areas: count("areas"),
        resources: count("resources"),
        archive: count("archive"),
        capture: count("capture"),
    }
}

#[must_use]
pub fn inbox_counts(root: &Path) -> InboxCounts {
    let capture_items = std::fs::read_dir(root.join("capture")).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .take(WALK_LIMIT)
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .count()
    });
    InboxCounts {
        capture_items,
        scratch_lines: scratch_lines(&read_scratch(&root.join("scratch.md"))),
    }
}

fn count_notes_under(directory: &Path, limit: usize) -> usize {
    WalkDir::new(directory)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !crate::entry::hidden_below(directory, entry.path()))
        .take(limit)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && is_note_file(entry.path()))
        .count()
}

fn read_scratch(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(SCRATCH_READ_LIMIT).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        InboxCounts, NoteCounts, count_notes_under, inbox_counts, is_note_file, note_counts,
        scratch_lines,
    };

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    #[test]
    fn notes_are_markdown_and_text_files_outside_dotted_names() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        for relative in [
            "projects/home__launch-newsletter/README.md",
            "projects/home__launch-newsletter/.METADATA.json",
            "projects/projects-lookup.csv",
            "areas/home/car-maintenance.md",
            "areas/home/receipts.TXT",
            "areas/home/photo.jpg",
            "areas/.obsidian/workspace.md",
            "resources/cars/notes.md",
            "capture/idea.md",
        ] {
            write(root, relative, "x\n");
        }

        assert_eq!(
            note_counts(root),
            NoteCounts {
                projects: 1,
                areas: 2,
                resources: 1,
                archive: 0,
                capture: 1,
            }
        );
    }

    #[test]
    fn a_walk_stops_at_its_limit() {
        let temp = tempfile::tempdir().expect("tempdir");
        for index in 0..5 {
            write(temp.path(), &format!("areas/note-{index}.md"), "x\n");
        }
        let areas = temp.path().join("areas");

        assert_eq!(count_notes_under(&areas, 100), 5);
        // The walk visits `areas/` itself first, so a limit of 3 reaches two files.
        assert_eq!(count_notes_under(&areas, 3), 2);
    }

    #[test]
    fn the_in_basket_counts_capture_entries_and_scratch_lines() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        write(root, "capture/idea.md", "x\n");
        write(root, "capture/photos/garage.jpg", "x\n");
        write(root, "capture/.DS_Store", "x\n");
        write(root, "scratch.md", "# Scratch\n\nCall the garage\n   \n");

        assert_eq!(
            inbox_counts(root),
            InboxCounts {
                capture_items: 2,
                scratch_lines: 2,
            }
        );
    }

    #[test]
    fn a_workspace_without_those_places_counts_zero() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(note_counts(temp.path()), NoteCounts::default());
        assert_eq!(inbox_counts(temp.path()), InboxCounts::default());
    }

    #[test]
    fn md_and_txt_in_any_case_are_note_files_and_other_files_are_not() {
        assert!(is_note_file(Path::new("a.md")) && is_note_file(Path::new("b.TXT")));
        assert!(!is_note_file(Path::new("c.csv")) && !is_note_file(Path::new("README")));
    }

    #[test]
    fn scratch_lines_ignores_blank_lines() {
        assert_eq!(scratch_lines("one\n\n  \ntwo"), 2);
    }
}
