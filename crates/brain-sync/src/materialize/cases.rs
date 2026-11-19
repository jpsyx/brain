//! Before installing, the target's directory must not hold a different name
//! that equals the target's under `to_lowercase` (plan unit M2.1). Each
//! directory is listed once per pump call, and names installed during the
//! call are added to its listing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::RelPath;

/// The names of the directories looked at so far, with their lowercase form.
#[derive(Default)]
pub(super) struct Listings {
    dirs: BTreeMap<PathBuf, Vec<(String, String)>>,
}

impl Listings {
    /// Another name in the directory of `path` that differs from its name
    /// only by case. A directory that cannot be listed has none.
    pub fn alias(&mut self, root: &Path, path: &RelPath) -> Option<String> {
        let (dir, name) = split(root, path)?;
        let folded = name.to_lowercase();
        self.dirs
            .entry(dir)
            .or_insert_with_key(|dir| list(dir))
            .iter()
            .find(|(other, other_folded)| *other_folded == folded && *other != name)
            .map(|(other, _)| other.clone())
    }

    /// Records that `path` now exists.
    pub fn added(&mut self, root: &Path, path: &RelPath) {
        if let Some((dir, name)) = split(root, path) {
            if let Some(names) = self.dirs.get_mut(&dir) {
                if !names.iter().any(|(other, _)| *other == name) {
                    let folded = name.to_lowercase();
                    names.push((name, folded));
                }
            }
        }
    }
}

fn split(root: &Path, path: &RelPath) -> Option<(PathBuf, String)> {
    let full = path.under(root);
    let name = full.file_name()?.to_str()?.to_owned();
    Some((full.parent()?.to_path_buf(), name))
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
        assert_eq!(
            listings.alias(dir.path(), &rel("Notes.md")).as_deref(),
            Some("notes.md")
        );
        assert_eq!(listings.alias(dir.path(), &rel("notes.md")), None);
        assert_eq!(listings.alias(dir.path(), &rel("other.md")), None);
        assert_eq!(listings.alias(dir.path(), &rel("missing/a.md")), None);
        listings.added(dir.path(), &rel("Other.md"));
        assert_eq!(
            listings.alias(dir.path(), &rel("other.md")).as_deref(),
            Some("Other.md")
        );
    }
}
