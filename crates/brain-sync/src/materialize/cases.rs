//! Before installing, no directory on the target's way may hold a different
//! name that equals the next component's under `to_lowercase` (plan unit
//! M2.1; every ancestor since final review I6, not only the last name). On
//! a case-insensitive volume `Projects/a.md` would otherwise land in, or
//! read, a local `projects/`. Each directory is listed once per pump call,
//! and names installed during the call are added to its listing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::RelPath;

/// The names of the directories looked at so far, with their lowercase form.
#[derive(Default)]
pub(super) struct Listings {
    dirs: BTreeMap<PathBuf, Vec<(String, String)>>,
}

/// A component of a path and the name beside it that differs only by case,
/// each as a workspace-relative prefix.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Alias {
    /// The path's own prefix, ending at the component.
    pub ours: String,
    /// The same prefix ending at the other name.
    pub theirs: String,
}

impl Alias {
    /// The `unsupported` row's detail.
    pub fn detail(&self) -> String {
        format!("{} differs from {} only by case", self.theirs, self.ours)
    }
}

impl Listings {
    /// The first component of `path`, from the root down, whose directory
    /// holds another name that differs from it only by case. A directory
    /// that cannot be listed has none.
    pub fn alias(&mut self, root: &Path, path: &RelPath) -> Option<Alias> {
        let mut dir = root.to_path_buf();
        let mut prefix = String::new();
        for name in path.as_str().split('/') {
            let folded = name.to_lowercase();
            let other = self
                .dirs
                .entry(dir.clone())
                .or_insert_with_key(|dir| list(dir))
                .iter()
                .find(|(other, other_folded)| *other_folded == folded && other != name)
                .map(|(other, _)| other.clone());
            if let Some(other) = other {
                return Some(Alias {
                    ours: format!("{prefix}{name}"),
                    theirs: format!("{prefix}{other}"),
                });
            }
            prefix.push_str(name);
            prefix.push('/');
            dir.push(name);
        }
        None
    }

    /// Records that `path` and every directory on its way now exist.
    pub fn added(&mut self, root: &Path, path: &RelPath) {
        let mut dir = root.to_path_buf();
        for name in path.as_str().split('/') {
            if let Some(names) = self.dirs.get_mut(&dir) {
                if !names.iter().any(|(other, _)| other == name) {
                    names.push((name.to_owned(), name.to_lowercase()));
                }
            }
            dir.push(name);
        }
    }
}

fn list(dir: &Path) -> Vec<(String, String)> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .map(|name| {
                    let folded = name.to_lowercase();
                    (name, folded)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_differing_only_by_case_is_an_alias() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("notes.md"), "x").unwrap();
        let mut listings = Listings::default();
        let rel = |path: &str| RelPath::new(path).unwrap();
        // On a case-insensitive volume `Notes.md` and `notes.md` are one
        // file, which is exactly what the check is for; the listing holds
        // the stored name either way.
        let alias = |ours: &str, theirs: &str| {
            Some(Alias {
                ours: ours.to_owned(),
                theirs: theirs.to_owned(),
            })
        };
        assert_eq!(
            listings.alias(dir.path(), &rel("Notes.md")),
            alias("Notes.md", "notes.md")
        );
        assert_eq!(listings.alias(dir.path(), &rel("notes.md")), None);
        assert_eq!(listings.alias(dir.path(), &rel("other.md")), None);
        assert_eq!(listings.alias(dir.path(), &rel("missing/a.md")), None);
        listings.added(dir.path(), &rel("Other.md"));
        assert_eq!(
            listings.alias(dir.path(), &rel("other.md")),
            alias("other.md", "Other.md")
        );
    }

    #[test]
    fn a_folder_on_the_way_differing_only_by_case_is_an_alias() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("projects/sub")).unwrap();
        let mut listings = Listings::default();
        let rel = |path: &str| RelPath::new(path).unwrap();
        let found = listings.alias(dir.path(), &rel("Projects/a.md")).unwrap();
        assert_eq!(
            (found.ours.as_str(), found.theirs.as_str()),
            ("Projects", "projects")
        );
        let deeper = listings
            .alias(dir.path(), &rel("projects/Sub/a.md"))
            .unwrap();
        assert_eq!(deeper.theirs, "projects/sub");
        assert_eq!(listings.alias(dir.path(), &rel("projects/sub/a.md")), None);
        listings.added(dir.path(), &rel("New/a.md"));
        let made = listings.alias(dir.path(), &rel("new/b.md")).unwrap();
        assert_eq!(made.theirs, "New", "a folder made this call counts");
    }
}
