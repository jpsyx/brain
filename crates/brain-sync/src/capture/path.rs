//! What is at a workspace path, found without following a symbolic link and
//! without leaving the root (plan unit M2.1): each ancestor is `lstat`ed
//! before the path itself.

use std::fs::{self, Metadata};
use std::io;
use std::path::Path;

use crate::model::RelPath;

/// What one `lstat` walk down a path found.
#[derive(Debug)]
pub(crate) enum Observed {
    /// A regular file.
    File(Metadata),
    /// A directory.
    Dir,
    /// Nothing.
    Absent,
    /// A regular file where an ancestor directory should be: the path
    /// cannot exist.
    Blocked { at: RelPath },
    /// A symbolic link or a special file at the path or at an ancestor.
    Unsupported { at: RelPath, detail: String },
    /// `lstat` failed for another reason.
    Unreadable(String),
}

impl Observed {
    /// No file is at the path: nothing, a directory, or a file where a
    /// parent directory should be.
    pub(crate) const fn is_gone(&self) -> bool {
        matches!(self, Self::Absent | Self::Dir | Self::Blocked { .. })
    }
}

/// Observes `path` under `root`.
pub(crate) fn observe(root: &Path, path: &RelPath) -> Observed {
    let mut full = root.to_path_buf();
    let mut walked = String::new();
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        full.push(component);
        if !walked.is_empty() {
            walked.push('/');
        }
        walked.push_str(component);
        let last = components.peek().is_none();
        let at = || RelPath::new(&walked).unwrap_or_else(|_| path.clone());
        let meta = match fs::symlink_metadata(&full) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Observed::Absent,
            Err(error) => return Observed::Unreadable(format!("stat: {error}")),
        };
        let kind = meta.file_type();
        if kind.is_symlink() {
            return Observed::Unsupported {
                at: at(),
                detail: "a symbolic link".to_owned(),
            };
        }
        if last {
            return if kind.is_file() {
                Observed::File(meta)
            } else if kind.is_dir() {
                Observed::Dir
            } else {
                Observed::Unsupported {
                    at: at(),
                    detail: "a special file".to_owned(),
                }
            };
        }
        if kind.is_file() {
            return Observed::Blocked { at: at() };
        }
        if !kind.is_dir() {
            return Observed::Unsupported {
                at: at(),
                detail: "a special file".to_owned(),
            };
        }
    }
    Observed::Absent
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn rel(path: &str) -> RelPath {
        RelPath::new(path).unwrap()
    }

    #[test]
    fn observation_never_follows_a_link_or_passes_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("d")).unwrap();
        fs::write(root.join("d/f.md"), "f").unwrap();
        fs::write(outside.path().join("x.md"), "x").unwrap();
        symlink(outside.path(), root.join("link")).unwrap();

        assert!(matches!(observe(root, &rel("d/f.md")), Observed::File(_)));
        assert!(matches!(observe(root, &rel("d")), Observed::Dir));
        assert!(matches!(observe(root, &rel("d/none.md")), Observed::Absent));
        assert!(matches!(observe(root, &rel("none/x.md")), Observed::Absent));
        assert!(
            matches!(observe(root, &rel("d/f.md/x")), Observed::Blocked { at } if at.as_str() == "d/f.md")
        );
        for path in ["link", "link/x.md"] {
            assert!(
                matches!(observe(root, &rel(path)), Observed::Unsupported { at, .. } if at.as_str() == "link"),
                "{path}"
            );
        }
    }
}
