//! The reconcile walk: every regular file under the root, by `read_dir` and
//! `DirEntry::file_type`. It never follows a symbolic link, never leaves the
//! root, and turns each bad entry into a problem instead of failing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, Metadata};
use std::path::Path;

use super::policy::{Policy, case_collisions};
use crate::ledger::{PendingKind, Problems};
use crate::model::RelPath;

/// What one walk found.
#[derive(Debug, Default)]
pub(crate) struct Walk {
    /// Regular files that are not skipped, with their `lstat`.
    pub files: BTreeMap<RelPath, Metadata>,
    pub problems: Problems,
    /// Paths reported as problems: nothing at or below them is captured or
    /// tombstoned by this pass.
    blocked: BTreeSet<String>,
}

impl Walk {
    /// True when `path` or one of its ancestors was reported as a problem.
    pub fn blocks(&self, path: &RelPath) -> bool {
        let text = path.as_str();
        self.blocked.contains(text)
            || text
                .match_indices('/')
                .any(|(index, _)| self.blocked.contains(&text[..index]))
    }

    fn problem(&mut self, path: String, kind: PendingKind, detail: String) {
        self.blocked.insert(path.clone());
        self.problems.insert((path, kind), detail);
    }
}

/// Walks `root`. A file `claims` accepts is a document: the policy's
/// excludes and size limit do not apply to it. A root that cannot be listed
/// is `Err` with the reason.
pub(crate) fn walk(
    root: &Path,
    policy: &Policy,
    claims: &dyn Fn(&RelPath) -> bool,
) -> Result<Walk, String> {
    walk_under(root, None, policy, claims)
}

/// Walks the directory `dir` under `root`, or the whole root when `None`
/// (M4.2: a hinted directory). A directory below the root that cannot be
/// listed is a problem, as it is in a full walk.
pub(crate) fn walk_under(
    root: &Path,
    dir: Option<&RelPath>,
    policy: &Policy,
    claims: &dyn Fn(&RelPath) -> bool,
) -> Result<Walk, String> {
    let mut out = Walk::default();
    let mut pending = vec![dir.map_or_else(String::new, |dir| format!("{dir}/"))];
    while let Some(prefix) = pending.pop() {
        let entries = match fs::read_dir(root.join(&prefix)) {
            Ok(entries) => entries,
            Err(error) if prefix.is_empty() => {
                return Err(format!("listing the workspace root: {error}"));
            }
            Err(error) => {
                out.problem(
                    dir_key(&prefix),
                    PendingKind::Unreadable,
                    format!("listing: {error}"),
                );
                continue;
            }
        };
        let mut listed = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => listed.push(entry),
                Err(error) => {
                    out.problem(
                        dir_key(&prefix),
                        PendingKind::Unreadable,
                        format!("listing: {error}"),
                    );
                    break;
                }
            }
        }
        let names: Vec<Option<String>> = listed
            .iter()
            .map(|entry| entry.file_name().to_str().map(str::to_owned))
            .collect();
        let colliding = case_collisions(names.iter().flatten().map(String::as_str));
        for (entry, name) in listed.into_iter().zip(names) {
            let Some(name) = name else {
                let lossy = format!("{prefix}{}", entry.file_name().to_string_lossy());
                out.problem(
                    lossy,
                    PendingKind::Unsupported,
                    "a name that is not UTF-8".to_owned(),
                );
                continue;
            };
            let text = format!("{prefix}{name}");
            let Ok(path) = RelPath::new(&text) else {
                out.problem(
                    text,
                    PendingKind::Unsupported,
                    "a name that is not a valid path".to_owned(),
                );
                continue;
            };
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) => {
                    out.problem(text, PendingKind::Unreadable, format!("stat: {error}"));
                    continue;
                }
            };
            let claimed = !kind.is_dir() && claims(&path);
            if !claimed && policy.skips(&path, kind.is_dir()) {
                continue;
            }
            if colliding.contains(&name) {
                out.problem(
                    text,
                    PendingKind::Unsupported,
                    "another name in its directory differs only by case".to_owned(),
                );
            } else if kind.is_dir() {
                pending.push(format!("{text}/"));
            } else if kind.is_file() {
                match entry.metadata() {
                    Ok(meta) if !claimed && policy.too_large(meta.len()) => {}
                    Ok(meta) => {
                        out.files.insert(path, meta);
                    }
                    Err(error) => {
                        out.problem(text, PendingKind::Unreadable, format!("stat: {error}"));
                    }
                }
            } else if kind.is_symlink() {
                out.problem(text, PendingKind::Unsupported, "a symbolic link".to_owned());
            } else {
                out.problem(text, PendingKind::Unsupported, "a special file".to_owned());
            }
        }
    }
    Ok(out)
}

/// The pending path of the directory whose entries start with `prefix`.
fn dir_key(prefix: &str) -> String {
    prefix
        .strip_suffix('/')
        .map_or_else(|| ".".to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::*;
    use crate::config::EngineConfig;
    use crate::model::WorkspaceId;

    fn policy(root: &Path) -> Policy {
        Policy::new(&EngineConfig {
            workspace: WorkspaceId(uuid::Uuid::from_u128(1)),
            root: root.to_path_buf(),
            state_dir: PathBuf::from("/state"),
            staging_dir: root.join("stage"),
            hardware: "hw".to_owned(),
            actor: "member".to_owned(),
            excludes: vec!["*.tmp".to_owned()],
            max_size: None,
            max_delete_percent: 50,
            large_threshold: 1024,
            legacy_reuse: false,
            join_base: None,
            log: crate::log::noop_sink(),
        })
    }

    #[test]
    fn the_walk_skips_staging_brain_names_and_unclaimed_excludes_and_reports_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in [
            "a.md",
            "deep/b.md",
            "deep/c.tmp",
            ".brain-sync-staging/x",
            "deep/.brain-tmp",
            "stage/blob",
        ] {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, "x").unwrap();
        }
        symlink(root.join("deep"), root.join("link")).unwrap();
        let walk = walk(root, &policy(root), &|path| path.as_str() == "deep/c.tmp").unwrap();
        let found: Vec<&str> = walk.files.keys().map(RelPath::as_str).collect();
        assert_eq!(
            found,
            vec!["a.md", "deep/b.md", "deep/c.tmp"],
            "a claimed path is walked"
        );
        let problems: Vec<&(String, PendingKind)> = walk.problems.keys().collect();
        assert_eq!(
            problems,
            vec![&("link".to_owned(), PendingKind::Unsupported)]
        );
        assert!(walk.blocks(&RelPath::new("link/b.md").unwrap()));
        assert!(!walk.blocks(&RelPath::new("linked.md").unwrap()));
    }
}
