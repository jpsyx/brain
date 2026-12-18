//! Bounded file/directory inspection and include traversal for static layers.

use std::{
    collections::BTreeSet,
    io::Read as _,
    os::unix::fs::MetadataExt as _,
    path::{Component, Path, PathBuf},
    time::Instant,
};

use serde_json::{Map, Value};

use crate::agent::command_probe::CancelToken;

use super::{
    LayerFinding, LayerKind, LayerScope, LayerSnapshot,
    json::{
        has_unsafe_substitution, is_known_brain_hook_command_for_event, parse_json_no_duplicates,
    },
    rules::{JsonLayerFlavor, inspect_json_object_rules},
};

pub(super) const MAX_LAYER_FILE_BYTES: u64 = 1_024 * 1_024;
pub(super) const MAX_USER_STATE_BYTES: u64 = 16 * 1_024 * 1_024;
const MAX_INCLUDE_DEPTH: usize = 8;
const INCLUDE_KEYS: [&str; 3] = ["include", "$include", "extends"];

/// Context carried while scanning a parsed JSON layer and its relative includes.
#[derive(Clone, Copy)]
pub(super) struct JsonScanCtx<'a> {
    pub(super) scope: LayerScope,
    pub(super) base_dir: Option<&'a Path>,
    pub(super) boundary: Option<&'a Path>,
    pub(super) depth: usize,
    pub(super) flavor: JsonLayerFlavor,
    pub(super) safely_excludable: bool,
}

/// Mutable collector accumulating snapshots, restrictions, and findings during one scan.
pub(super) struct Collector {
    deadline: Instant,
    cancel: CancelToken,
    root_anchor: Option<PathBuf>,
    pub(super) snapshots: Vec<LayerSnapshot>,
    pub(super) restrictions: BTreeSet<String>,
    scope_restrictions: BTreeSet<(LayerScope, String)>,
    pub(super) findings: Vec<LayerFinding>,
    includes_visited: BTreeSet<PathBuf>,
}

impl Collector {
    pub(super) const fn new(
        deadline: Instant,
        cancel: CancelToken,
        root_anchor: Option<PathBuf>,
    ) -> Self {
        Self {
            deadline,
            cancel,
            root_anchor,
            snapshots: Vec::new(),
            restrictions: BTreeSet::new(),
            scope_restrictions: BTreeSet::new(),
            findings: Vec::new(),
            includes_visited: BTreeSet::new(),
        }
    }

    pub(super) fn check_budget(&mut self, scope: LayerScope) -> bool {
        if self.cancel.is_cancelled() {
            self.deny(scope, "layer inspection cancelled");
            return false;
        }
        if Instant::now() >= self.deadline {
            self.deny(scope, "layer inspection timed out");
            return false;
        }
        true
    }

    pub(super) fn deny(&mut self, scope: LayerScope, reason: &'static str) {
        self.findings.push(LayerFinding {
            scope,
            denied: true,
            grants_code: false,
            safely_excludable: false,
            reason,
        });
    }

    pub(super) fn grant_code(
        &mut self,
        scope: LayerScope,
        safely_excludable: bool,
        reason: &'static str,
    ) {
        self.findings.push(LayerFinding {
            scope,
            denied: false,
            grants_code: true,
            safely_excludable,
            reason,
        });
    }

    pub(super) fn record_restriction(&mut self, scope: LayerScope, key: String) {
        self.restrictions.insert(key.clone());
        self.scope_restrictions.insert((scope, key));
    }

    pub(super) fn has_restriction(&self, key: &str) -> bool {
        self.restrictions.contains(key)
    }

    pub(super) fn scope_has_restrictions(&self, scope: LayerScope) -> bool {
        self.scope_restrictions.iter().any(|(s, _)| *s == scope)
    }

    /// Read a layer file if present, enforcing symlink/regular-file/size rules
    /// and recording a snapshot even when absent.
    pub(super) fn read_file(
        &mut self,
        scope: LayerScope,
        path: &Path,
        max_bytes: u64,
        required: bool,
    ) -> Option<Vec<u8>> {
        if !self.check_budget(scope) {
            return None;
        }
        let allow_symlink = matches!(scope, LayerScope::User | LayerScope::Managed);
        if !allow_symlink {
            match has_symlink_parent_under(path, self.root_anchor.as_deref()) {
                Ok(true) => {
                    self.deny(scope, "symlinked configuration directory is not allowed");
                    return None;
                }
                Err(()) => {
                    self.deny(scope, "configuration directory cannot be inspected");
                    return None;
                }
                Ok(false) => {}
            }
        }
        let lstat = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.snapshots
                    .push(LayerSnapshot::absent(path, LayerKind::File, allow_symlink));
                if required {
                    self.deny(scope, "referenced configuration file is missing");
                }
                return None;
            }
            Err(_) => {
                self.deny(scope, "configuration file cannot be inspected");
                return None;
            }
        };
        if lstat.file_type().is_symlink() && !allow_symlink {
            self.snapshots
                .push(LayerSnapshot::present_file(path, &lstat, allow_symlink));
            self.deny(scope, "symlinked configuration file is not allowed");
            return None;
        }
        let open_flags = if allow_symlink {
            nix::fcntl::OFlag::O_NONBLOCK.bits()
        } else {
            (nix::fcntl::OFlag::O_NONBLOCK | nix::fcntl::OFlag::O_NOFOLLOW).bits()
        };
        let mut file = match std::os::unix::fs::OpenOptionsExt::custom_flags(
            std::fs::OpenOptions::new().read(true),
            open_flags,
        )
        .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.snapshots
                    .push(LayerSnapshot::absent(path, LayerKind::File, allow_symlink));
                if required {
                    self.deny(scope, "referenced configuration file is missing");
                }
                return None;
            }
            Err(_) => {
                self.deny(scope, "configuration file cannot be opened");
                return None;
            }
        };
        let Ok(meta) = file.metadata() else {
            self.deny(scope, "configuration file metadata cannot be read");
            return None;
        };
        if !meta.is_file() {
            self.snapshots
                .push(LayerSnapshot::present_file(path, &meta, allow_symlink));
            self.deny(scope, "configuration path is not a regular file");
            return None;
        }
        if meta.len() > max_bytes {
            self.snapshots
                .push(LayerSnapshot::present_file(path, &meta, allow_symlink));
            self.deny(scope, "configuration file exceeds maximum inspected size");
            return None;
        }
        let mut bytes = Vec::new();
        if file
            .by_ref()
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .is_err()
        {
            self.deny(scope, "configuration file cannot be read");
            return None;
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            self.deny(scope, "configuration file exceeds maximum inspected size");
            return None;
        }
        let Ok(after) = file.metadata() else {
            self.deny(scope, "configuration file metadata changed");
            return None;
        };
        if !same_stat(&meta, &after) {
            self.deny(scope, "configuration file changed during inspection");
            return None;
        }
        self.snapshots
            .push(LayerSnapshot::present_file(path, &meta, allow_symlink));
        Some(bytes)
    }

    /// List direct entry names of a directory if present, rejecting symlinks in non-user scopes.
    pub(super) fn read_dir_entries(
        &mut self,
        scope: LayerScope,
        path: &Path,
    ) -> Option<Vec<String>> {
        if !self.check_budget(scope) {
            return None;
        }
        let allow_symlink = matches!(scope, LayerScope::User | LayerScope::Managed);
        if !allow_symlink {
            match has_symlink_parent_under(path, self.root_anchor.as_deref()) {
                Ok(true) => {
                    self.deny(scope, "symlinked configuration directory is not allowed");
                    return None;
                }
                Err(()) => {
                    self.deny(scope, "configuration directory cannot be inspected");
                    return None;
                }
                Ok(false) => {}
            }
        }
        let lstat = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.snapshots.push(LayerSnapshot::absent(
                    path,
                    LayerKind::Directory,
                    allow_symlink,
                ));
                return None;
            }
            Err(_) => {
                self.deny(scope, "configuration directory cannot be inspected");
                return None;
            }
        };
        if lstat.file_type().is_symlink() && !allow_symlink {
            self.snapshots.push(LayerSnapshot::present_dir(
                path,
                &lstat,
                Vec::new(),
                allow_symlink,
            ));
            self.deny(scope, "symlinked configuration directory is not allowed");
            return None;
        }
        let Ok(meta) = std::fs::metadata(path) else {
            self.deny(scope, "configuration directory metadata cannot be read");
            return None;
        };
        if !meta.is_dir() {
            self.snapshots.push(LayerSnapshot::present_dir(
                path,
                &meta,
                Vec::new(),
                allow_symlink,
            ));
            self.deny(scope, "configuration directory path is not a directory");
            return None;
        }
        let Ok(iter) = std::fs::read_dir(path) else {
            self.deny(scope, "configuration directory cannot be listed");
            return None;
        };
        let mut entries = Vec::new();
        for item in iter {
            let Ok(entry) = item else {
                self.deny(scope, "configuration directory entry cannot be read");
                return None;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                self.deny(scope, "configuration directory contains non-UTF-8 entry");
                return None;
            };
            entries.push(name);
        }
        entries.sort();
        self.snapshots.push(LayerSnapshot::present_dir(
            path,
            &meta,
            entries.clone(),
            allow_symlink,
        ));
        Some(entries)
    }

    pub(super) fn parse_utf8_json(
        &mut self,
        scope: LayerScope,
        bytes: &[u8],
    ) -> Option<Map<String, Value>> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.deny(scope, "configuration file is not valid UTF-8");
            return None;
        };
        match parse_json_no_duplicates(text) {
            Ok(Value::Object(map)) => Some(map),
            Ok(_) => {
                self.deny(scope, "configuration JSON must be an object");
                None
            }
            Err(reason) => {
                self.deny(scope, reason);
                None
            }
        }
    }

    pub(super) fn inspect_json_object(
        &mut self,
        ctx: JsonScanCtx<'_>,
        object: &Map<String, Value>,
    ) {
        self.scan_root_substitutions(ctx.scope, ctx.flavor, object);
        inspect_json_object_rules(self, ctx, object);
        self.scan_includes(ctx, object);
    }

    fn scan_root_substitutions(
        &mut self,
        scope: LayerScope,
        flavor: JsonLayerFlavor,
        object: &Map<String, Value>,
    ) {
        if matches!(scope, LayerScope::User | LayerScope::Managed) {
            return;
        }
        let allow_brain_hooks = matches!(flavor, JsonLayerFlavor::Claude | JsonLayerFlavor::CodexHooks);
        for (key, value) in object {
            if allow_brain_hooks
                && key == "hooks"
                && let Value::Object(events) = value
            {
                self.scan_hooks_substitutions(scope, events);
            } else {
                self.scan_substitutions(scope, value);
            }
        }
    }

    fn scan_hooks_substitutions(&mut self, scope: LayerScope, events: &Map<String, Value>) {
        for (event, groups) in events {
            let Value::Array(group_list) = groups else {
                self.scan_substitutions(scope, groups);
                continue;
            };
            for group in group_list {
                let Value::Object(group_map) = group else {
                    self.scan_substitutions(scope, group);
                    continue;
                };
                for (gkey, gval) in group_map {
                    if gkey == "hooks"
                        && let Value::Array(handlers) = gval
                    {
                        for handler in handlers {
                            let Value::Object(hmap) = handler else {
                                self.scan_substitutions(scope, handler);
                                continue;
                            };
                            for (hkey, hval) in hmap {
                                if hkey == "command"
                                    && let Value::String(cmd) = hval
                                    && is_known_brain_hook_command_for_event(event, cmd)
                                {
                                    continue;
                                }
                                self.scan_substitutions(scope, hval);
                            }
                        }
                    } else {
                        self.scan_substitutions(scope, gval);
                    }
                }
            }
        }
    }

    fn scan_substitutions(&mut self, scope: LayerScope, value: &Value) {
        if matches!(scope, LayerScope::User | LayerScope::Managed) {
            return;
        }
        match value {
            Value::String(text) if has_unsafe_substitution(text) => {
                self.deny(scope, "unsafe substitution syntax in configuration");
            }
            Value::Array(items) => {
                for item in items {
                    self.scan_substitutions(scope, item);
                }
            }
            Value::Object(map) => {
                for entry in map.values() {
                    self.scan_substitutions(scope, entry);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    fn scan_includes(&mut self, ctx: JsonScanCtx<'_>, object: &Map<String, Value>) {
        for key in INCLUDE_KEYS {
            let Some(value) = object.get(key) else {
                continue;
            };
            let targets = match value {
                Value::String(single) => vec![single.as_str()],
                Value::Array(items) => {
                    let mut list = Vec::with_capacity(items.len());
                    for item in items {
                        let Some(text) = item.as_str() else {
                            self.deny(ctx.scope, "unresolved include entry");
                            return;
                        };
                        list.push(text);
                    }
                    list
                }
                _ => {
                    self.deny(ctx.scope, "unresolved include directive");
                    return;
                }
            };
            for target in targets {
                self.follow_include(ctx, target);
            }
        }
    }

    fn follow_include(&mut self, ctx: JsonScanCtx<'_>, target: &str) {
        if ctx.depth >= MAX_INCLUDE_DEPTH {
            self.deny(ctx.scope, "configuration include depth exceeded");
            return;
        }
        let Some(base) = ctx.base_dir else {
            self.deny(ctx.scope, "unresolved include without base file");
            return;
        };
        let target_path = Path::new(target);
        if target.is_empty()
            || target_path
                .components()
                .any(|component| matches!(component, Component::ParentDir))
            || target_path.is_absolute()
        {
            self.deny(
                ctx.scope,
                "configuration include escapes declaring directory",
            );
            return;
        }
        let candidate = base.join(target_path);
        let Some(bytes) = self.read_file(ctx.scope, &candidate, MAX_LAYER_FILE_BYTES, true) else {
            return;
        };
        let visit_key = std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        if let Some(limit) = ctx.boundary {
            let canonical_limit = std::fs::canonicalize(limit).unwrap_or_else(|_| limit.to_path_buf());
            if !visit_key.starts_with(&canonical_limit) {
                self.deny(ctx.scope, "configuration include escapes scope boundary");
                return;
            }
        }
        if !self.includes_visited.insert(visit_key) {
            self.deny(ctx.scope, "cyclic configuration include");
            return;
        }
        let Some(object) = self.parse_utf8_json(ctx.scope, &bytes) else {
            return;
        };
        let next_ctx = JsonScanCtx {
            base_dir: candidate.parent(),
            depth: ctx.depth + 1,
            ..ctx
        };
        self.inspect_json_object(next_ctx, &object);
    }
}

fn has_symlink_parent_under(path: &Path, anchor: Option<&Path>) -> Result<bool, ()> {
    let bounded_to_anchor = anchor.is_some_and(|root| path.starts_with(root));
    let mut current = path.parent();
    while let Some(dir) = current {
        if bounded_to_anchor && anchor == Some(dir) {
            break;
        }
        let should_check = bounded_to_anchor
            || dir.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
                matches!(
                    name,
                    ".claude"
                        | ".codex"
                        | ".opencode"
                        | ".pi"
                        | ".brain"
                        | "plugins"
                        | "plugin"
                        | "tools"
                        | "command"
                        | "commands"
                        | "extensions"
                        | "packages"
                        | "hooks"
                )
            });
        if should_check {
            match std::fs::symlink_metadata(dir) {
                Ok(meta) if meta.file_type().is_symlink() => return Ok(true),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(()),
            }
        }
        current = dir.parent();
    }
    Ok(false)
}

fn same_stat(before: &std::fs::Metadata, after: &std::fs::Metadata) -> bool {
    before.dev() == after.dev()
        && before.ino() == after.ino()
        && before.len() == after.len()
        && before.mtime() == after.mtime()
        && before.mtime_nsec() == after.mtime_nsec()
}

/// Inspect a JSON file at `path` if present (or required) using `ctx`.
pub(super) fn inspect_json_file(
    collector: &mut Collector,
    ctx: JsonScanCtx<'_>,
    path: &Path,
    required: bool,
) {
    let Some(bytes) = collector.read_file(ctx.scope, path, MAX_LAYER_FILE_BYTES, required) else {
        return;
    };
    if let Ok(canon) = std::fs::canonicalize(path) {
        collector.includes_visited.insert(canon);
    }
    let Some(object) = collector.parse_utf8_json(ctx.scope, &bytes) else {
        return;
    };
    let file_ctx = JsonScanCtx {
        base_dir: path.parent(),
        ..ctx
    };
    collector.inspect_json_object(file_ctx, &object);
}
