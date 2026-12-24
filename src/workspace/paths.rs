//! Paths that belong to exactly one workspace's machine-local runtime state.

use std::path::{Path, PathBuf};

use super::WorkspaceId;

/// Workspace-scoped machine-local runtime paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePaths {
    home: PathBuf,
    cache_dir: PathBuf,
}

impl WorkspacePaths {
    /// Derive workspace-local runtime paths below the supplied home directory.
    #[must_use]
    pub fn new(home: &Path, id: WorkspaceId) -> Self {
        Self {
            home: home.to_path_buf(),
            cache_dir: home
                .join(".cache")
                .join("brain")
                .join("workspaces")
                .join(id.to_string()),
        }
    }

    /// The machine-local home directory that owns this workspace's runtime paths.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The workspace's machine-local runtime cache directory.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Private per-launch snapshot directories outside the synced workspace root.
    #[must_use]
    pub fn launches_dir(&self) -> PathBuf {
        self.cache_dir.join("launches")
    }

    /// The workspace-scoped persistent state database.
    #[must_use]
    pub fn state_db(&self) -> PathBuf {
        self.cache_dir.join("state.db")
    }

    /// The workspace-scoped TUI lock file.
    #[must_use]
    pub fn tui_lock(&self) -> PathBuf {
        self.cache_dir.join("tui.lock")
    }

    /// The workspace-scoped portable-user transaction lock.
    #[must_use]
    pub fn user_transaction_lock(&self) -> PathBuf {
        self.cache_dir.join("users.transaction.lock")
    }

    /// The workspace-scoped task-store transaction lock.
    #[must_use]
    pub fn task_store_lock(&self) -> PathBuf {
        self.cache_dir.join("tasks.transaction.lock")
    }

    /// Durable task-removal operations and immutable local commit receipts.
    #[must_use]
    pub fn task_removals_dir(&self) -> PathBuf {
        self.cache_dir.join("task-removals")
    }

    /// The workspace-scoped receiver inbox directory.
    #[must_use]
    pub fn inbox_dir(&self) -> PathBuf {
        self.cache_dir.join("inbox")
    }

    /// The workspace-scoped receiver responses directory.
    #[must_use]
    pub fn responses_dir(&self) -> PathBuf {
        self.cache_dir.join("responses")
    }

    /// Workspace-scoped content-free receiver lifecycle snapshots.
    #[must_use]
    pub fn receiver_observations_dir(&self) -> PathBuf {
        self.cache_dir.join("receiver-observations")
    }

    /// The workspace-scoped logs directory.
    #[must_use]
    pub fn logs_dir(&self) -> PathBuf {
        self.cache_dir.join("logs")
    }

    /// Workspace-scoped runtime capability artifacts.
    #[must_use]
    pub fn capabilities_dir(&self) -> PathBuf {
        self.cache_dir.join("capabilities")
    }

    /// Claude's selected-only runtime MCP configuration.
    #[must_use]
    pub fn capability_mcp_config(&self) -> PathBuf {
        self.capabilities_dir().join("claude-mcp.json")
    }

    /// Actor-specific selected skill render, isolated from global registries.
    #[must_use]
    pub fn capability_skills_dir(&self, actor: &crate::users::UserId) -> PathBuf {
        self.capabilities_dir()
            .join("actors")
            .join(actor.to_string())
            .join("skills")
    }

    /// Retained content-addressed selected skill generations for one actor.
    #[must_use]
    pub fn capability_skill_generations_dir(&self, actor: &crate::users::UserId) -> PathBuf {
        self.cache_dir
            .join("skill-generations/actors")
            .join(actor.to_string())
    }

    /// The workspace-scoped synchronization runtime directory.
    #[must_use]
    pub fn sync_dir(&self) -> PathBuf {
        self.cache_dir.join("sync")
    }

    /// The v2 sync engine's state directory: its ledger, runner lock and
    /// transfer files.
    #[must_use]
    pub fn sync_v2_dir(&self) -> PathBuf {
        self.cache_dir.join("sync-v2")
    }

    /// The machine identity Brain creates once where the platform has none:
    /// `~/.cache/brain/machine-id`, shared by every workspace.
    #[must_use]
    pub fn machine_id_file(&self) -> PathBuf {
        self.cache_dir
            .ancestors()
            .nth(2)
            .unwrap_or(&self.cache_dir)
            .join("machine-id")
    }

    /// The workspace-scoped sync lock.
    #[must_use]
    pub fn sync_lock(&self) -> PathBuf {
        self.sync_dir().join("sync.lock")
    }

    /// The workspace-scoped sync journal database.
    #[must_use]
    pub fn sync_journal(&self) -> PathBuf {
        self.sync_dir().join("journal.db")
    }

    /// The workspace-scoped in-flight sync state.
    #[must_use]
    pub fn sync_current_state(&self) -> PathBuf {
        self.sync_dir().join("current.json")
    }

    /// The workspace-scoped in-flight sync log.
    #[must_use]
    pub fn sync_current_log(&self) -> PathBuf {
        self.sync_dir().join("current.log")
    }

    /// The workspace-scoped semantic CSV baseline directory.
    #[must_use]
    pub fn sync_csv_baselines(&self) -> PathBuf {
        self.sync_dir().join("baselines")
    }

    /// Active journal for the legacy-to-multi-workspace rollout.
    #[must_use]
    pub fn migration_journal(&self) -> PathBuf {
        self.cache_dir
            .join("migrations")
            .join("multi-workspace-v1.json")
    }

    /// Retained machine-local backups created by workspace migration.
    #[must_use]
    pub fn migration_backups(&self) -> PathBuf {
        self.cache_dir.join("migration-backups")
    }
}
