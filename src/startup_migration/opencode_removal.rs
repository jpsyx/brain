//! Clean up what OpenCode support left on a machine, and put it back on a
//! downgrade.
//!
//! `up` removes the managed plugin and skill links from every ready workspace,
//! sets saved OpenCode sessions aside inside each state database, and clears the
//! env values that named OpenCode. Anything Brain did not write stays, and
//! nothing found here ever blocks startup.
//!
//! `down` returns every workspace to the exact 0.123.1 artifacts, because that
//! release refuses managed files it does not recognize. It checks all
//! workspaces first and changes nothing when one cannot be restored.

mod files;
mod settings;

use std::path::Path;

use anyhow::{Context as _, Result};

use crate::theme::Theme;

pub(super) fn up(home: &Path) -> Result<()> {
    let notices = files::remove(home);
    retire_sessions(home)?;
    let cleared = settings::clear(home)?;

    let theme = Theme::active();
    for notice in &notices {
        crate::logging::log(format!("startup migration: {notice}"));
    }
    // Every later start reconciles again, and a file the user keeps on purpose
    // is not news twice.
    if first_run_on_this_release(home) {
        for notice in &notices {
            eprintln!("{}", theme.warning(notice));
        }
    }
    for workspace in &cleared {
        eprintln!("{}", workspace.notice(theme));
    }
    Ok(())
}

/// Opening a state database is what sets its OpenCode sessions aside, so only
/// one that may still hold some is opened.
fn retire_sessions(home: &Path) -> Result<()> {
    for state in super::receiver_model::workspace_states(home) {
        if !crate::state::holds_retired_frontend(&state.path) {
            continue;
        }
        crate::state::Db::open_path_with_legacy_identity(
            &state.path,
            &state.workspace_id,
            &state.local_user_id,
        )
        .with_context(|| format!("set OpenCode sessions aside in {}", state.path.display()))?;
    }
    Ok(())
}

pub(super) fn preflight_down(home: &Path) -> Result<()> {
    files::verify_restorable(home).map(drop)
}

pub(super) fn down(home: &Path) -> Result<()> {
    let roots = files::verify_restorable(home)?;
    for state in super::receiver_model::workspace_states(home) {
        crate::state::restore_retired_frontend(&state.path)
            .with_context(|| format!("restore OpenCode sessions in {}", state.path.display()))?;
    }
    for root in &roots {
        files::restore(root)
            .with_context(|| format!("restore OpenCode files in {}", root.display()))?;
    }
    settings::restore(home)
}

fn first_run_on_this_release(home: &Path) -> bool {
    super::runner::read_state(&super::runner::state_path_for(home))
        .ok()
        .flatten()
        .is_none_or(|recorded| recorded < super::OPENCODE_REMOVAL_VERSION)
}
