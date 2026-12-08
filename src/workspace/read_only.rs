//! Selected-workspace bootstrap for literal read-only status probes.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;

use super::{
    BootstrapContext, CommandContext, InteractionMode, ReadinessAction, RegistryStore,
    WorkspaceContext, WorkspaceManifest, readiness_action_with_users,
};

pub(super) fn bootstrap(
    cli: &crate::cli::Cli,
    store: &RegistryStore,
    home: &Path,
    current_dir: &Path,
) -> Result<BootstrapContext> {
    // Read-only probes tolerate an older schema in memory: they must not write
    // the upgrade, and refusing to report status until some other command runs
    // would be a worse answer than reporting it.
    let registry = RegistryStore::load_readable(store.path())?;
    let selected = registry.select(cli.workspace_selector.as_deref())?;
    super::selector::remember_selected(selected.canonical_name());
    super::bootstrap::validate_expected_workspace_id(
        std::env::var_os("BRAIN_WORKSPACE_ID").as_deref(),
        selected.record().workspace_id,
    )?;
    if !selected.record().root.is_dir() {
        anyhow::bail!(
            "workspace root {} is unavailable",
            selected.record().root.display()
        );
    }
    let workspace = WorkspaceContext::new(
        home,
        selected.record().workspace_id,
        selected.canonical_name().clone(),
        &selected.record().root,
        selected.record().local_user_id.clone(),
        current_dir,
    )?;
    let readiness = readiness_action_with_users(
        selected.canonical_name(),
        selected.record(),
        WorkspaceManifest::load(&selected.record().root, env!("CARGO_PKG_VERSION")),
        crate::users::UsersStore::load_from(&crate::users::UsersStore::path(&workspace)),
        InteractionMode::NonInteractive,
    )?;
    if !matches!(readiness, ReadinessAction::Ready(_)) {
        crate::logging::log(format!(
            "workspace: read-only probe of {} refused: readiness is {readiness:?}",
            selected.canonical_name()
        ));
        anyhow::bail!(
            "workspace {} needs readiness repair before status can be read",
            selected.canonical_name()
        );
    }
    Ok(BootstrapContext::Ready(CommandContext::new_read_only(
        Arc::new(workspace),
        store.clone(),
    )?))
}

/// A read-only context for a registered workspace this command did not select.
///
/// Machine-wide inventories report on every registered workspace, not just the
/// selected one, so they need a context per record. `None` means that record is
/// unreadable on this machine; a half-configured peer must not take the whole
/// inventory down with it.
#[must_use]
pub(crate) fn peer_context(
    name: &super::WorkspaceName,
    record: &super::WorkspaceRecord,
) -> Option<CommandContext> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        crate::logging::log(format!(
            "workspace: peer {} is unreadable: HOME is not set",
            name.as_str()
        ));
        return None;
    };
    let current_dir = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(error) => {
            crate::logging::log(format!(
                "workspace: peer {} is unreadable: reading the current directory failed: {error}",
                name.as_str()
            ));
            return None;
        }
    };
    let workspace = match WorkspaceContext::new(
        &home,
        record.workspace_id,
        name.clone(),
        &record.root,
        record.local_user_id.clone(),
        &current_dir,
    ) {
        Ok(workspace) => workspace,
        Err(error) => {
            crate::logging::log(format!(
                "workspace: peer {} is unreadable: {error:#}",
                name.as_str()
            ));
            return None;
        }
    };
    match CommandContext::new_read_only(Arc::new(workspace), RegistryStore::real()) {
        Ok(context) => Some(context),
        Err(error) => {
            crate::logging::log(format!(
                "workspace: peer {} has no read-only actor: {error:#}",
                name.as_str()
            ));
            None
        }
    }
}
