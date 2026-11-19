//! The reconcile walk: every regular file under the root, by `lstat`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::Context;

use crate::model::RelPath;

/// Names starting with this are Brain's own and never captured.
const OWN_PREFIX: &str = ".brain-";

/// Every regular file under `root`. Skips `staging` and any file or
/// directory whose name starts with `.brain-`. Symbolic links are not
/// followed, and paths that are not valid UTF-8 are skipped.
pub(crate) fn scan(root: &Path, staging: &Path) -> anyhow::Result<BTreeSet<RelPath>> {
    let mut out = BTreeSet::new();
    walk(root, root, staging, &mut out)?;
    Ok(out)
}

fn walk(
    root: &Path,
    dir: &Path,
    staging: &Path,
    out: &mut BTreeSet<RelPath>,
) -> anyhow::Result<()> {
    let entries = fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("listing {}", dir.display()))?;
        if entry
            .file_name()
            .to_str()
            .is_none_or(|name| name.starts_with(OWN_PREFIX))
        {
            continue;
        }
        let path = entry.path();
        if path == staging {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(root, &path, staging, out)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(root)?.to_str().map(RelPath::new);
            if let Some(Ok(relative)) = relative {
                out.insert(relative);
            }
        }
    }
    Ok(())
}

/// True when capture never looks at `path`.
pub(crate) fn ignored(path: &RelPath, root: &Path, staging: &Path) -> bool {
    path.as_str()
        .split('/')
        .any(|component| component.starts_with(OWN_PREFIX))
        || path.under(root).starts_with(staging)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walk_skips_staging_and_brain_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in [
            "a.md",
            "deep/b.md",
            ".brain-sync-staging/x",
            "deep/.brain-tmp",
            "stage/blob",
        ] {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, "x").unwrap();
        }
        let found: Vec<String> = scan(root, &root.join("stage"))
            .unwrap()
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(found, vec!["a.md", "deep/b.md"]);
        let staging = root.join("stage");
        assert!(ignored(
            &RelPath::new("stage/blob").unwrap(),
            root,
            &staging
        ));
        assert!(ignored(
            &RelPath::new("deep/.brain-tmp").unwrap(),
            root,
            &staging
        ));
        assert!(!ignored(
            &RelPath::new("deep/b.md").unwrap(),
            root,
            &staging
        ));
    }
}
