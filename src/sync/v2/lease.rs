//! Editor protection for a workspace on protocol 2 (plan unit M5.8, design
//! 4.9): Brain's side of `brain_sync::lease`.
//!
//! A protected path is never replaced by an incoming change while its lease
//! lives; its own edits still publish. An editor tab protects its file with
//! a process lease (see `open_target::edit_shell_command`); a person
//! protects one by hand with `brain sync protect`.

use std::path::Path;

use anyhow::{Context, Result, bail};
use brain_sync::RelPath;
use brain_sync::client::{RequestArgs, RequestKind};
use brain_sync::lease::{self, LeaseOwner, ProcessProbe as _, SystemProbe};

use crate::sync::v2::client;
use crate::workspace::WorkspaceContext;

/// The workspace-relative path `arg` names. An absolute path must lie
/// under `root`; a relative one is relative to `root`.
///
/// # Errors
///
/// When the path lies outside the workspace or is not a valid sync path.
pub fn relative(root: &Path, arg: &str) -> Result<RelPath> {
    let given = Path::new(arg.trim());
    let inside = if given.is_absolute() {
        given
            .strip_prefix(root)
            .ok()
            .map(Path::to_path_buf)
            .or_else(|| {
                let root = root.canonicalize().ok()?;
                let parent = given.parent()?.canonicalize().ok()?;
                Some(parent.strip_prefix(root).ok()?.join(given.file_name()?))
            })
            .with_context(|| format!("{arg} is not inside the workspace {}", root.display()))?
    } else {
        given.to_path_buf()
    };
    let text = inside
        .to_str()
        .with_context(|| format!("{arg} is not a UTF-8 path"))?
        .trim_start_matches("./");
    RelPath::new(text).map_err(|error| anyhow::anyhow!("{arg} cannot be protected: {error}"))
}

/// Who holds a lease, in words.
#[must_use]
pub fn describe(owner: &LeaseOwner) -> String {
    match owner {
        LeaseOwner::Manual => "protected by hand".to_owned(),
        LeaseOwner::Process { pid, .. } => format!("open in an editor (pid {pid})"),
    }
}

/// Protects `path` of `workspace`: while process `owner_pid` runs, or by
/// hand until [`unprotect`].
///
/// # Errors
///
/// When `owner_pid` is not a running process, or the ledger cannot be
/// written.
pub fn protect(
    workspace: &WorkspaceContext,
    path: &RelPath,
    owner_pid: Option<u32>,
) -> Result<LeaseOwner> {
    let owner = match owner_pid {
        None => LeaseOwner::Manual,
        Some(pid) => match SystemProbe.started(pid) {
            Some(started) => LeaseOwner::Process { pid, started },
            None => bail!("process {pid} is not running"),
        },
    };
    lease::protect(&client::state_dir(workspace), path, &owner)?;
    crate::logging::log(format!("sync v2: protected {path} ({})", owner.to_text()));
    Ok(owner)
}

/// Ends the manual protection of `path` and returns how many manual leases
/// it had. When one ended, the runner is asked to capture the path and apply
/// the change it held back.
///
/// # Errors
///
/// When the ledger cannot be written. A failure to ask the runner is logged
/// only: the runner's own lease check finds the path within 5 s of its next
/// start.
pub fn unprotect(workspace: &WorkspaceContext, path: &RelPath) -> Result<usize> {
    let removed = lease::unprotect(&client::state_dir(workspace), path)?;
    crate::logging::log(format!("sync v2: unprotected {path} ({removed} leases)"));
    if removed > 0 {
        let args = RequestArgs {
            paths: vec![path.clone()],
            ..RequestArgs::default()
        };
        if let Err(error) = client::submit(workspace, RequestKind::Publish, &args) {
            crate::logging::log(format!("sync v2: unprotect hint failed: {error:#}"));
        }
    }
    Ok(removed)
}

/// The leases of `path`, read-only.
///
/// # Errors
///
/// When the ledger cannot be read.
pub fn owners(workspace: &WorkspaceContext, path: &RelPath) -> Result<Vec<LeaseOwner>> {
    Ok(client::status(workspace)?
        .leases
        .into_iter()
        .filter(|(leased, _)| leased == path)
        .map(|(_, owner)| owner)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(path: &str) -> RelPath {
        RelPath::new(path).expect("a valid path")
    }

    #[test]
    fn a_path_is_relative_to_the_workspace_root() {
        let root = Path::new("/Users/x/brain");
        assert_eq!(
            relative(root, "notes/a.md").expect("relative"),
            rel("notes/a.md")
        );
        assert_eq!(
            relative(root, "./notes/a.md").expect("dot"),
            rel("notes/a.md")
        );
        assert_eq!(
            relative(root, "/Users/x/brain/notes/it's.md").expect("absolute"),
            rel("notes/it's.md")
        );
    }

    #[test]
    fn a_path_outside_the_workspace_is_refused() {
        let root = Path::new("/Users/x/brain");
        assert!(relative(root, "/Users/x/other/a.md").is_err());
        assert!(relative(root, "../a.md").is_err());
        assert!(relative(root, "").is_err());
    }

    #[test]
    fn an_absolute_path_through_a_link_to_the_root_is_inside() {
        let dir = tempfile::tempdir().expect("a directory");
        let real = dir.path().join("real");
        std::fs::create_dir_all(real.join("notes")).expect("the root");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("a link");
        let file = link.join("notes/a.md");

        let found = relative(&real, file.to_str().expect("UTF-8")).expect("inside");

        assert_eq!(found, rel("notes/a.md"));
    }

    #[test]
    fn owners_read_in_words() {
        assert_eq!(describe(&LeaseOwner::Manual), "protected by hand");
        assert_eq!(
            describe(&LeaseOwner::Process {
                pid: 7,
                started: "x".to_owned()
            }),
            "open in an editor (pid 7)"
        );
    }
}
