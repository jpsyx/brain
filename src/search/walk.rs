//! Which files `brain search` reads: the buckets and the root `scratch.md`,
//! skipping dotted names (the rule `entry::hidden_below` keeps for the
//! picker) and anything that is not a small text file.

use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::bucket::Bucket;
use super::matcher::{Hit, Query, file_hits};

/// Files larger than this are skipped rather than read.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

const TEXT_EXTENSIONS: [&str; 3] = ["md", "txt", "csv"];

/// Whether `path` names a text file a search reads.
#[must_use]
pub fn is_text_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            TEXT_EXTENSIONS
                .iter()
                .any(|text| extension.eq_ignore_ascii_case(text))
        })
}

/// Every hit in `buckets` under `root`. An unreadable entry, a file larger
/// than `MAX_FILE_BYTES`, and a file that is not UTF-8 are skipped, so one bad
/// file never fails a search.
#[must_use]
pub fn collect_hits(root: &Path, buckets: &[Bucket], query: &Query) -> Vec<Hit> {
    let mut hits = Vec::new();
    for &bucket in buckets {
        for path in bucket_files(root, bucket) {
            if let Some(contents) = read_small_text(&path) {
                hits.extend(file_hits(query, bucket, &relative(root, &path), &contents));
            }
        }
    }
    hits
}

fn bucket_files(root: &Path, bucket: Bucket) -> Vec<PathBuf> {
    let place = root.join(bucket.relative_path());
    if bucket == Bucket::Scratch {
        return if place.is_file() {
            vec![place]
        } else {
            Vec::new()
        };
    }
    WalkDir::new(&place)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !crate::entry::hidden_below(&place, entry.path()))
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && is_text_file(entry.path()))
        .map(walkdir::DirEntry::into_path)
        .collect()
}

fn read_small_text(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Workspace-relative, `/`-separated.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{MAX_FILE_BYTES, collect_hits, is_text_file};
    use crate::search::{Bucket, Query};

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    fn oil_change() -> Query {
        Query::parse(&["oil".to_owned(), "change".to_owned()]).expect("two words")
    }

    fn notes() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        write(
            root,
            "areas/home/car-maintenance.md",
            "# Car maintenance\n\n| 2026-09-14 | Oil change |\n",
        );
        write(
            root,
            "resources/cars/oil-change-intervals/notes.md",
            "Every 10,000 km.\n",
        );
        write(
            root,
            "archive/2025/old-car.md",
            "Oil change at the old garage\n",
        );
        write(root, "scratch.md", "Oil change reminder\n");
        write(root, "areas/.drafts/oil-change.md", "oil change\n");
        write(root, "areas/home/.oil-change.md", "oil change\n");
        write(root, "areas/home/oil-change.pdf", "oil change\n");
        let large = format!(
            "{}\noil change\n",
            "x".repeat(usize::try_from(MAX_FILE_BYTES).expect("fits"))
        );
        write(root, "capture/large.txt", &large);
        temp
    }

    fn paths(root: &Path, buckets: &[Bucket]) -> Vec<String> {
        let mut found: Vec<String> = collect_hits(root, buckets, &oil_change())
            .into_iter()
            .map(|hit| hit.path)
            .collect();
        found.sort();
        found
    }

    #[test]
    fn every_bucket_is_read_and_dotted_binary_and_large_files_are_skipped() {
        let temp = notes();
        assert_eq!(
            paths(temp.path(), &Bucket::ALL),
            [
                "archive/2025/old-car.md",
                "areas/home/car-maintenance.md",
                "resources/cars/oil-change-intervals/notes.md",
                "scratch.md",
            ]
        );
    }

    #[test]
    fn named_buckets_limit_the_walk() {
        let temp = notes();
        assert_eq!(
            paths(temp.path(), &[Bucket::Archive]),
            ["archive/2025/old-car.md"]
        );
        assert_eq!(paths(temp.path(), &[Bucket::Scratch]), ["scratch.md"]);
    }

    #[test]
    fn a_workspace_without_the_buckets_finds_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            collect_hits(temp.path(), &Bucket::ALL, &oil_change()),
            vec![]
        );
    }

    #[test]
    fn text_files_are_markdown_text_and_csv_in_any_case() {
        for name in ["a.md", "b.TXT", "c.csv"] {
            assert!(is_text_file(Path::new(name)), "{name}");
        }
        for name in ["d.pdf", "README", ".METADATA.json"] {
            assert!(!is_text_file(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_file_that_is_not_utf8_is_skipped_not_an_error() {
        let temp = notes();
        let bad = temp.path().join("areas/home/latin1.md");
        std::fs::write(bad, b"oil change \xff\xfe\n").expect("file");
        assert_eq!(
            paths(temp.path(), &[Bucket::Areas]),
            ["areas/home/car-maintenance.md"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_skipped_not_an_error() {
        use std::os::unix::fs::PermissionsExt;

        let temp = notes();
        let locked = temp.path().join("areas/home/locked.md");
        std::fs::write(&locked, "oil change\n").expect("file");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        if std::fs::read_to_string(&locked).is_ok() {
            return;
        }
        assert_eq!(
            paths(temp.path(), &[Bucket::Areas]),
            ["areas/home/car-maintenance.md"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_file_inside_a_bucket_is_not_followed() {
        let temp = notes();
        let target = temp.path().join("scratch.md");
        let link = temp.path().join("areas/home/linked.md");
        std::os::unix::fs::symlink(target, link).expect("symlink");
        assert_eq!(
            paths(temp.path(), &[Bucket::Areas]),
            ["areas/home/car-maintenance.md"]
        );
    }
}
