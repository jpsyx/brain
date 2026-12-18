//! Static configuration-layer inventory evaluated before any subprocess runs.

use std::{
    collections::BTreeSet,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::agent::{AgentKind, command_probe::CancelToken, direct_command::LiteralCommand};

mod claude;
mod frontends;
mod json;
mod rules;
mod scan;

use scan::Collector;

#[cfg(test)]
pub(super) use json::{
    has_unsafe_substitution, is_known_brain_hook_command, parse_json_no_duplicates,
};

/// Static admission decision for the effective configuration-layer set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::agent) enum Admission {
    Preserve,
    Isolate,
    Refuse,
}

/// Pure admission decision combining denial, active code grants, and isolation safety.
#[must_use]
pub(super) const fn admission(
    denied: bool,
    grants_code: bool,
    safely_excludable: bool,
) -> Admission {
    match (denied, grants_code, safely_excludable) {
        (true, _, _) | (false, true, false) => Admission::Refuse,
        (false, true, true) => Admission::Isolate,
        _ => Admission::Preserve,
    }
}

/// Configuration precedence scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum LayerScope {
    Managed,
    User,
    Profile,
    Ancestor,
    RepoWorktree,
    Project,
    Local,
    Env,
    Cli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LayerKind {
    File,
    Directory,
}

/// Snapshot of one inspected path (including paths observed to be absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LayerSnapshot {
    path: PathBuf,
    kind: LayerKind,
    allow_symlink: bool,
    present: bool,
    device: u64,
    inode: u64,
    len: u64,
    modified_secs: i64,
    modified_nanos: u32,
    entries: Vec<String>,
}

impl LayerSnapshot {
    pub(super) fn absent(path: &Path, kind: LayerKind, allow_symlink: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            kind,
            allow_symlink,
            present: false,
            device: 0,
            inode: 0,
            len: 0,
            modified_secs: 0,
            modified_nanos: 0,
            entries: Vec::new(),
        }
    }

    pub(super) fn present_file(path: &Path, meta: &std::fs::Metadata, allow_symlink: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            kind: LayerKind::File,
            allow_symlink,
            present: true,
            device: meta.dev(),
            inode: meta.ino(),
            len: meta.len(),
            modified_secs: meta.mtime(),
            modified_nanos: u32::try_from(meta.mtime_nsec()).unwrap_or(0),
            entries: Vec::new(),
        }
    }

    pub(super) fn present_dir(
        path: &Path,
        meta: &std::fs::Metadata,
        entries: Vec<String>,
        allow_symlink: bool,
    ) -> Self {
        Self {
            path: path.to_path_buf(),
            kind: LayerKind::Directory,
            allow_symlink,
            present: true,
            device: meta.dev(),
            inode: meta.ino(),
            len: meta.len(),
            modified_secs: meta.mtime(),
            modified_nanos: u32::try_from(meta.mtime_nsec()).unwrap_or(0),
            entries,
        }
    }

    #[cfg(test)]
    fn matches_disk(&self) -> bool {
        let lstat = match std::fs::symlink_metadata(&self.path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return !self.present,
            Err(_) => return false,
        };
        if !self.present || (!self.allow_symlink && lstat.file_type().is_symlink()) {
            return false;
        }
        let Ok(meta) = std::fs::metadata(&self.path) else {
            return false;
        };
        let nanos = u32::try_from(meta.mtime_nsec()).unwrap_or(0);
        if meta.dev() != self.device
            || meta.ino() != self.inode
            || meta.len() != self.len
            || meta.mtime() != self.modified_secs
            || nanos != self.modified_nanos
        {
            return false;
        }
        if self.kind == LayerKind::Directory {
            let Ok(iter) = std::fs::read_dir(&self.path) else {
                return false;
            };
            let mut entries = Vec::new();
            for item in iter {
                let Ok(entry) = item else {
                    return false;
                };
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    return false;
                };
                entries.push(name);
            }
            entries.sort();
            return entries == self.entries;
        }
        meta.is_file()
    }
}

/// One redacted finding discovered during static layer inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LayerFinding {
    pub(super) scope: LayerScope,
    pub(super) denied: bool,
    pub(super) grants_code: bool,
    pub(super) safely_excludable: bool,
    pub(super) reason: &'static str,
}

/// Planned or observed effective projection after optional scope isolation.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LayerProjection {
    pub(super) effective_admission: Admission,
    pub(super) excluded_scopes: BTreeSet<LayerScope>,
    pub(super) retained_restrictions: BTreeSet<String>,
}

/// Managed policy file locations (system defaults or isolated test paths).
#[derive(Clone, Default)]
pub(super) struct ManagedPaths {
    pub(super) claude: Vec<PathBuf>,
    pub(super) codex: Vec<PathBuf>,
    pub(super) opencode: Vec<PathBuf>,
    pub(super) pi: Vec<PathBuf>,
}

impl ManagedPaths {
    #[must_use]
    pub(super) fn system() -> Self {
        #[cfg(target_os = "macos")]
        let claude = vec![PathBuf::from(
            "/Library/Application Support/ClaudeCode/managed-settings.json",
        )];
        #[cfg(not(target_os = "macos"))]
        let claude = vec![PathBuf::from("/etc/claude-code/managed-settings.json")];
        Self {
            claude,
            codex: vec![
                PathBuf::from("/etc/codex/managed_config.toml"),
                PathBuf::from("/etc/codex/requirements.toml"),
            ],
            opencode: Vec::new(),
            pi: Vec::new(),
        }
    }
}

/// Complete static layer inventory for one preflight check.
#[derive(Clone)]
pub(super) struct LayerInventory {
    admission: Admission,
    snapshots: Vec<LayerSnapshot>,
    restrictions: BTreeSet<String>,
    excluded_scopes: BTreeSet<LayerScope>,
    findings: Vec<LayerFinding>,
}

impl std::fmt::Debug for LayerInventory {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayerInventory")
            .field("admission", &self.admission)
            .field("snapshots_n", &self.snapshots.len())
            .field("restrictions_n", &self.restrictions.len())
            .field("excluded_scopes", &self.excluded_scopes)
            .field("findings_n", &self.findings.len())
            .finish()
    }
}

impl LayerInventory {
    #[must_use]
    pub(super) const fn admission(&self) -> Admission {
        self.admission
    }

    #[must_use]
    pub(super) fn first_denial_reason(&self) -> &'static str {
        self.findings
            .iter()
            .find(|finding| finding.denied || (finding.grants_code && !finding.safely_excludable))
            .map_or("configuration layer failed static verification", |f| {
                f.reason
            })
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn findings(&self) -> &[LayerFinding] {
        &self.findings
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn projection(&self) -> LayerProjection {
        LayerProjection {
            effective_admission: self.admission,
            excluded_scopes: self.excluded_scopes.clone(),
            retained_restrictions: self.restrictions.clone(),
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn matches_projection(&self, planned: &LayerProjection) -> bool {
        let same_admission = self.admission == planned.effective_admission;
        let same_excluded = self.excluded_scopes == planned.excluded_scopes;
        let same_restrictions = self.restrictions == planned.retained_restrictions;
        same_admission && same_excluded && same_restrictions
    }

    /// Re-verify every recorded path (including formerly absent files and directories).
    #[cfg(test)]
    #[must_use]
    pub(super) fn recheck(&self, deadline: Instant, cancel: &CancelToken) -> bool {
        for snapshot in &self.snapshots {
            if cancel.is_cancelled() || Instant::now() >= deadline {
                return false;
            }
            if !snapshot.matches_disk() {
                return false;
            }
        }
        true
    }
}

/// Inputs to `inspect_layers`.
pub(super) struct InspectInput<'a> {
    pub(super) kind: AgentKind,
    pub(super) command: &'a LiteralCommand,
    pub(super) workspace_root: Option<&'a Path>,
    pub(super) home: Option<&'a Path>,
    pub(super) managed: &'a ManagedPaths,
    pub(super) env: &'a [(String, String)],
    pub(super) deadline: Instant,
    pub(super) cancel: &'a CancelToken,
}

/// Resolved scope paths shared by per-frontend layer scanners.
pub(super) struct LayerContext<'a> {
    pub(super) command: &'a LiteralCommand,
    pub(super) raw_root: Option<&'a Path>,
    pub(super) root: Option<&'a Path>,
    pub(super) home: Option<&'a Path>,
    pub(super) managed: &'a ManagedPaths,
    pub(super) env: &'a [(String, String)],
}

/// Inspect all static configuration layers applicable to `input.kind`.
pub(super) fn inspect_layers(input: &InspectInput<'_>) -> LayerInventory {
    let canon_root = input
        .workspace_root
        .and_then(|root| std::fs::canonicalize(root).ok());
    let canon_home = input.home.and_then(|dir| std::fs::canonicalize(dir).ok());
    let mut collector = Collector::new(
        input.deadline,
        input.cancel.clone(),
        canon_root
            .clone()
            .or_else(|| input.workspace_root.map(Path::to_path_buf)),
    );
    let ctx = LayerContext {
        command: input.command,
        raw_root: input.workspace_root,
        root: canon_root.as_deref().or(input.workspace_root),
        home: canon_home.as_deref().or(input.home),
        managed: input.managed,
        env: input.env,
    };

    match input.kind {
        AgentKind::Claude => claude::inspect_claude(&mut collector, &ctx),
        AgentKind::Codex => frontends::inspect_codex(&mut collector, &ctx),
        AgentKind::OpenCode => frontends::inspect_opencode(&mut collector, &ctx),
        AgentKind::Pi => frontends::inspect_pi(&mut collector, &ctx),
    }

    finalize_inventory(collector)
}

fn finalize_inventory(collector: Collector) -> LayerInventory {
    let mut denied = false;
    let mut grants_code = false;
    let mut all_excludable = true;
    let mut excluded_scopes = BTreeSet::new();

    for finding in &collector.findings {
        if finding.denied {
            denied = true;
        }
        if finding.grants_code {
            grants_code = true;
            if finding.safely_excludable && !collector.scope_has_restrictions(finding.scope) {
                excluded_scopes.insert(finding.scope);
            } else {
                all_excludable = false;
            }
        }
    }

    let decision = admission(denied, grants_code, all_excludable);
    if decision != Admission::Isolate {
        excluded_scopes.clear();
    }

    LayerInventory {
        admission: decision,
        snapshots: collector.snapshots,
        restrictions: collector.restrictions,
        excluded_scopes,
        findings: collector.findings,
    }
}

pub(super) fn env_value<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter()
        .rfind(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .filter(|value| !value.is_empty())
}

pub(super) fn option_values<'a>(args: &'a [String], canonical: &str) -> Vec<&'a str> {
    let mut values = Vec::new();
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == canonical
            && let Some(value) = args.get(index + 1)
        {
            values.push(value.as_str());
            index += 2;
            continue;
        }
        if let Some(attached) = arg
            .strip_prefix(canonical)
            .and_then(|rest| rest.strip_prefix('='))
        {
            values.push(attached);
            index += 1;
            continue;
        }
        index += 1;
    }
    values
}

pub(in crate::agent::preflight::layers) fn resolve_cli_path(
    collector: &mut Collector,
    raw: &str,
    root: Option<&Path>,
    missing_root_reason: &'static str,
) -> Option<PathBuf> {
    let path = Path::new(raw);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else if let Some(root_dir) = root {
        Some(root_dir.join(path))
    } else {
        collector.deny(LayerScope::Cli, missing_root_reason);
        None
    }
}

pub(super) fn collect_ancestors(root: &Path, home: Option<&Path>) -> Vec<(LayerScope, PathBuf)> {
    let mut ancestors = Vec::new();
    let mut current = root.parent();
    while let Some(ancestor) = current {
        if home.is_some_and(|h| h == ancestor) {
            break;
        }
        let scope = if ancestor.join(".git").exists() {
            LayerScope::RepoWorktree
        } else {
            LayerScope::Ancestor
        };
        ancestors.push((scope, ancestor.to_path_buf()));
        current = ancestor.parent();
    }
    ancestors
}
