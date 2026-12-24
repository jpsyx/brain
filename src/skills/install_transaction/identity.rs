//! Validated workspace identity and a persistent advisory-lock inode.
use super::{LockedInstall, snapshot};
use crate::workspace::{WorkspaceContext, WorkspaceId, WorkspaceManifest, WorkspacePaths};
use anyhow::{Result, ensure};
use fs2::FileExt;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub(crate) struct InstallIdentity {
    pub(super) root: PathBuf,
    pub(super) cache: PathBuf,
    pub(super) workspace_id: String,
    portable: bool,
    /// The workspace's sync needs a quiet workspace (`sync::v2::quiet`):
    /// only then do the sync questions below read the legacy lock and journal.
    quiet: bool,
    /// An empty root joining the new engine is owed its seed
    /// (`workspace::initialize::engine_seed`): the remote's `AGENTS.md` may
    /// still be on its way, so the package is not published yet (C16).
    awaiting_contact: bool,
}

/// What [`InstallIdentity::acquire_sync`] holds.
pub(crate) enum SyncHold {
    /// The legacy workspace sync lock.
    Legacy(#[allow(dead_code, reason = "held for its drop")] crate::sync::lock::Guard),
    /// Nothing: the workspace's sync never needs it quiet.
    Empty,
}

impl InstallIdentity {
    /// Whether a legacy sync owns the workspace; never for a v2 workspace.
    pub(crate) fn sync_active(&self) -> Result<bool> {
        if !self.quiet {
            return Ok(false);
        }
        Ok(crate::sync::lock::is_active(&self.sync_lock())?)
    }
    /// Whether the workspace's sync needs a quiet workspace.
    pub(crate) const fn needs_quiet(&self) -> bool {
        self.quiet
    }
    #[must_use]
    pub(crate) const fn with_quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }
    /// Whether the managed package, whose `AGENTS.md` is portable, waits
    /// for an empty root's remote files (C16).
    pub(crate) const fn awaits_contact(&self) -> bool {
        self.awaiting_contact
    }
    #[must_use]
    const fn with_awaiting_contact(mut self, awaiting: bool) -> Self {
        self.awaiting_contact = awaiting;
        self
    }
    fn sync_lock(&self) -> PathBuf {
        self.cache
            .parent()
            .expect("skills cache parent")
            .join("sync/sync.lock")
    }
    pub(crate) fn receive_phase(&self) -> Result<Option<crate::sync::journal::ReceivePhase>> {
        if !self.quiet {
            return Ok(None);
        }
        crate::sync::journal::Journal::receive_phase(&self.receive_journal(), &self.workspace_id)
    }
    pub(crate) fn clear_receive(&self) -> Result<()> {
        if !self.quiet {
            return Ok(());
        }
        crate::sync::journal::Journal::open(&self.receive_journal())?
            .clear_receive(&self.workspace_id)
    }
    fn receive_journal(&self) -> PathBuf {
        self.cache
            .parent()
            .expect("skills cache parent")
            .join("sync/journal.db")
    }
    /// The legacy workspace sync lock, or an empty hold for a workspace
    /// whose sync never needs it quiet.
    pub(crate) fn acquire_sync(&self) -> Result<SyncHold> {
        if !self.quiet {
            return Ok(SyncHold::Empty);
        }
        self.acquire_sync_observed(|| {}).map(SyncHold::Legacy)
    }
    fn acquire_sync_observed(&self, observed: impl FnOnce()) -> Result<crate::sync::lock::Guard> {
        self.validate()?;
        self.prepare_cache()?;
        let path = self.sync_lock();
        snapshot::ensure_absolute_directory(path.parent().expect("sync lock parent"))?;
        // The live owner can unlink this path; its contents are not an install artifact.
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        ensure!(
            metadata.is_none_or(|metadata| metadata.is_file()),
            "unsafe workspace sync lock file"
        );
        observed();
        crate::sync::lock::try_acquire(&path).ok_or_else(|| SyncBusy.into())
    }
    pub(crate) fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            fs::canonicalize(&self.root)? == self.root,
            "skills root identity changed"
        );
        ensure!(self.root.is_dir(), "skills root is not a directory");
        snapshot::check_parent(&self.root, ".config/workspace.json")?;
        if self.portable {
            ensure!(
                matches!(
                    snapshot::read(&WorkspaceManifest::path(&self.root))?,
                    snapshot::Snapshot::File { .. }
                ),
                "invalid portable skills identity"
            );
            let manifest = WorkspaceManifest::load(&self.root, super::super::current_version())?;
            ensure!(
                manifest.workspace_id().to_string() == self.workspace_id,
                "skills workspace identity changed"
            );
        } else {
            ensure!(
                snapshot::read(&WorkspaceManifest::path(&self.root))? == snapshot::Snapshot::Absent,
                "sandbox gained a portable identity; resolve it again"
            );
        }
        Ok(())
    }
    /// Validate/create the same cache ancestry before local migration recovery.
    pub(crate) fn prepare_cache(&self) -> Result<()> {
        snapshot::ensure_absolute_directory(&self.cache)
    }

    pub(crate) fn registered(root: &Path, id: WorkspaceId, cache: &Path) -> Result<Self> {
        let identity = Self::sandbox_with_cache(root, cache)?;
        let manifest = WorkspaceManifest::load(&identity.root, super::super::current_version())?;
        ensure!(
            manifest.workspace_id() == id,
            "skills workspace identity mismatch"
        );
        Ok(identity)
    }
    pub(crate) fn workspace(workspace: &WorkspaceContext) -> Result<Self> {
        Ok(Self::registered(
            workspace.root(),
            workspace.id(),
            workspace.paths().cache_dir(),
        )?
        .with_quiet(crate::sync::v2::quiet::needs_quiet(workspace))
        .with_awaiting_contact(crate::sync::v2::contact::package_waits(
            workspace.root(),
            &workspace.paths().sync_v2_dir(),
            crate::sync::v2::contact::awaiting(workspace),
        )))
    }
    /// [`Self::registered`] for a registry record, whose `sync` block says
    /// whether the workspace needs quiet.
    pub(crate) fn registered_record(
        record: &crate::workspace::WorkspaceRecord,
        cache: &Path,
    ) -> Result<Self> {
        Ok(Self::registered(&record.root, record.workspace_id, cache)?
            .with_quiet(crate::sync::v2::quiet::needs_quiet_record(record))
            .with_awaiting_contact(package_waits_record(record, &cache.join("sync-v2"))))
    }
    pub(crate) fn sandbox_with_cache(root: &Path, cache: &Path) -> Result<Self> {
        let root = fs::canonicalize(root)?;
        ensure!(root.is_dir(), "skills root is not a directory");
        snapshot::check_parent(&root, ".config/workspace.json")?;
        let portable = snapshot::read(&WorkspaceManifest::path(&root))?;
        let workspace_id = if portable == snapshot::Snapshot::Absent {
            uuid::Uuid::new_v5(
                &uuid::Uuid::NAMESPACE_URL,
                root.as_os_str().as_encoded_bytes(),
            )
            .to_string()
        } else {
            ensure!(
                matches!(portable, snapshot::Snapshot::File { .. }),
                "invalid portable workspace identity file"
            );
            WorkspaceManifest::load(&root, super::super::current_version())?
                .workspace_id()
                .to_string()
        };
        Ok(Self {
            root,
            cache: cache.join("skills-install"),
            workspace_id,
            portable: portable != snapshot::Snapshot::Absent,
            quiet: true,
            awaiting_contact: false,
        })
    }
    pub(crate) fn sandbox(root: &Path) -> Result<Self> {
        let canonical = fs::canonicalize(root)?;
        let portable = snapshot::read(&WorkspaceManifest::path(&canonical))?;
        if portable == snapshot::Snapshot::Absent {
            return Self::sandbox_with_cache(&canonical, &canonical.join(".cache/brain"));
        }
        let manifest = WorkspaceManifest::load(&canonical, super::super::current_version())?;
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
        let paths = WorkspacePaths::new(&home, manifest.workspace_id());
        let store = crate::workspace::RegistryStore::real();
        let registry = crate::workspace::RegistryStore::load_readable(store.path())?;
        let mut quiet = true;
        let mut awaiting = false;
        for record in registry.workspaces.values() {
            let same_root = record.root.canonicalize().ok().as_ref() == Some(&canonical);
            if same_root || record.workspace_id == manifest.workspace_id() {
                ensure!(
                    same_root && record.workspace_id == manifest.workspace_id(),
                    "sandbox workspace identity differs from registry"
                );
                quiet = crate::sync::v2::quiet::needs_quiet_record(record);
                awaiting = package_waits_record(record, &paths.sync_v2_dir());
            }
        }
        Ok(
            Self::registered(&canonical, manifest.workspace_id(), paths.cache_dir())?
                .with_quiet(quiet)
                .with_awaiting_contact(awaiting),
        )
    }
}

#[derive(Debug)]
pub(crate) struct SyncBusy;
impl std::fmt::Display for SyncBusy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "workspace sync is in progress; retry package reconciliation after it completes",
        )
    }
}
impl std::error::Error for SyncBusy {}

impl LockedInstall {
    pub(crate) const fn identity(&self) -> &InstallIdentity {
        &self.identity
    }
    pub(crate) fn acquire(identity: &InstallIdentity) -> Result<Self> {
        Self::acquire_observed(identity, |_| {})
    }
    fn acquire_observed(
        identity: &InstallIdentity,
        observed: impl FnOnce(&fs::File),
    ) -> Result<Self> {
        identity.validate()?;
        identity.prepare_cache()?;
        let lock_path = identity.cache.join("install.lock");
        ensure!(
            matches!(
                snapshot::read(&lock_path)?,
                snapshot::Snapshot::Absent | snapshot::Snapshot::File { .. }
            ),
            "unsafe skills lock file"
        );
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.try_lock_exclusive()
            .map_err(|error| -> anyhow::Error {
                if error.kind() == std::io::ErrorKind::WouldBlock {
                    super::InstallBusy {
                        workspace_id: identity.workspace_id.clone(),
                    }
                    .into()
                } else {
                    error.into()
                }
            })?;
        observed(&lock);
        // Own the lock before the second validation so its Drop unlocks it
        // explicitly on that early return too.
        let locked = Self {
            identity: identity.clone(),
            lock,
        };
        identity.validate()?;
        Ok(locked)
    }
}

#[cfg(test)]
mod tests;

/// [`crate::sync::v2::contact::package_waits`] for a registry record.
fn package_waits_record(record: &crate::workspace::WorkspaceRecord, state_dir: &Path) -> bool {
    crate::sync::v2::contact::package_waits(
        &record.root,
        state_dir,
        crate::sync::v2::contact::awaiting_record(record, state_dir),
    )
}
