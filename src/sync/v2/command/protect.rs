//! `brain sync protect` and `unprotect` under protocol 2 (plan unit M5.8,
//! design 4.10). Every value is a flag or argument; a missing path is asked
//! for on a terminal and named in the error without one.

use std::io::IsTerminal as _;

use anyhow::{Result, bail};
use brain_sync::lease::LeaseOwner;

use crate::sync::v2::lease::{self, describe, relative};
use crate::theme::Theme;
use crate::workspace::WorkspaceContext;

/// Protects one file from sync replacement.
///
/// # Errors
///
/// When no path is given or asked for, the path is outside the workspace,
/// `owner_pid` is not running, or the ledger cannot be written.
pub fn protect(
    workspace: &WorkspaceContext,
    path: Option<&str>,
    owner_pid: Option<u32>,
) -> Result<()> {
    let theme = Theme::active();
    let Some(arg) = path_or_ask(workspace, path, "protect", theme)? else {
        crate::logging::log("sync v2 protect: cancelled before a path was named");
        return Ok(());
    };
    let path = relative(workspace.root(), &arg)?;
    let owner = lease::protect(workspace, &path, owner_pid)?;
    let until = match owner {
        LeaseOwner::Manual => format!(
            "until `brain sync unprotect -w {} {path}`",
            workspace.name().as_str()
        ),
        LeaseOwner::Process { pid, .. } => format!("while process {pid} runs"),
    };
    eprintln!(
        "{} {}",
        theme.success(&format!("✓ Protected {path}")),
        theme.muted(&format!(
            "· incoming changes wait {until}; its own edits still sync"
        ))
    );
    Ok(())
}

/// Ends the manual protection of one file.
///
/// # Errors
///
/// When no path is given or asked for, the path is outside the workspace,
/// or the ledger cannot be written.
pub fn unprotect(workspace: &WorkspaceContext, path: Option<&str>) -> Result<()> {
    let theme = Theme::active();
    let Some(arg) = path_or_ask(workspace, path, "unprotect", theme)? else {
        crate::logging::log("sync v2 unprotect: cancelled before a path was named");
        return Ok(());
    };
    let path = relative(workspace.root(), &arg)?;
    let removed = lease::unprotect(workspace, &path)?;
    let left = lease::owners(workspace, &path)?;
    eprintln!(
        "{}",
        unprotect_line(&path.to_string(), removed, &left, theme)
    );
    Ok(())
}

/// What `unprotect` reports: the protection ended, or why it did not.
#[must_use]
pub fn unprotect_line(path: &str, removed: usize, left: &[LeaseOwner], theme: Theme) -> String {
    match (removed, left) {
        (_, [first, ..]) => format!(
            "{} {}",
            theme.warning(&format!("{path} stays protected:")),
            theme.muted(&format!(
                "{}; it ends when that editor exits",
                describe(first)
            ))
        ),
        (0, []) => format!(
            "{} {}",
            theme.value(&format!("{path} was not protected.")),
            theme.muted("Nothing changed.")
        ),
        (_, []) => format!(
            "{} {}",
            theme.success(&format!("✓ Stopped protecting {path}")),
            theme.muted("· a change waiting for it applies now")
        ),
    }
}

/// `path`, or one asked for on the terminal; `None` when the person
/// cancelled.
fn path_or_ask(
    workspace: &WorkspaceContext,
    path: Option<&str>,
    verb: &str,
    theme: Theme,
) -> Result<Option<String>> {
    if let Some(path) = path {
        return Ok(Some(path.to_owned()));
    }
    if !std::io::stdin().is_terminal() {
        bail!(
            "name the file to {verb}: `brain sync {verb} -w {} <path>`, with the path relative to the workspace root",
            workspace.name().as_str()
        );
    }
    let answer = crate::sync::setup::prompt(
        &theme.prompt(&format!(
            "File to {verb}, relative to the workspace root (empty to cancel)"
        )),
        "",
    )?;
    Ok((!answer.is_empty()).then_some(answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> LeaseOwner {
        LeaseOwner::Process {
            pid: 42,
            started: "x".to_owned(),
        }
    }

    #[test]
    fn unprotect_says_what_happened() {
        let theme = Theme::dark(false);
        assert_eq!(
            unprotect_line("a.md", 1, &[], theme),
            "✓ Stopped protecting a.md · a change waiting for it applies now"
        );
        assert_eq!(
            unprotect_line("a.md", 0, &[], theme),
            "a.md was not protected. Nothing changed."
        );
        assert_eq!(
            unprotect_line("a.md", 1, &[editor()], theme),
            "a.md stays protected: open in an editor (pid 42); it ends when that editor exits"
        );
    }
}
