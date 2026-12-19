//! Trusted executable resolution and static single-`exec` shell-forwarder expansion.

mod platform;

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::CancelToken,
    preflight::{FileIdentity, IdentityError, hash_open_file_identity},
};

use super::super::{
    LiteralCommand,
    options::{self, invalid_command},
    parse_words,
};
use super::{extract_prefix, is_env_assignment, is_forbidden_executable, is_shell_name, record_assignment};

const MAX_FORWARDER_BYTES: usize = 16 * 1024;
const MAX_FORWARDER_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::agent) enum ResolveError {
    NotFound,
    Rejected(AgentError),
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::agent) struct ResolvedCommand {
    pub(in crate::agent) command: LiteralCommand,
    pub(in crate::agent) resolved_executable: PathBuf,
    pub(in crate::agent) executable_identity: FileIdentity,
    pub(in crate::agent) forwarder_chain: Vec<(PathBuf, FileIdentity)>,
}

pub(in crate::agent) fn resolve_executable(
    kind: AgentKind,
    command: &LiteralCommand,
    path_env: Option<&OsStr>,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<ResolvedCommand, ResolveError> {
    use std::collections::BTreeSet;
    use std::io::Read as _;

    let initial = locate_executable(kind, &command.executable, path_env)?;
    let mut current = initial;
    let mut forwarder_chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut merged_assignments: Vec<(String, String)> = Vec::new();
    let mut merged_args: Vec<String> = Vec::new();
    let mut expanded_wrapper = command.is_wrapper();
    let mut saw_shell_forwarder = false;

    let (final_shebang, executable_identity) = loop {
        if !visited.insert(current.clone()) {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "shell wrapper forwarder contains a cycle",
            )));
        }
        let mut file = open_nonblocking_regular(kind, &current)?;
        let mut head = Vec::new();
        file.by_ref()
            .take(MAX_FORWARDER_BYTES as u64 + 1)
            .read_to_end(&mut head)
            .map_err(|_| {
                ResolveError::Rejected(invalid_command(kind, "executable cannot be read"))
            })?;
        let shebang = classify_shebang(kind, &head, &current, deadline, cancel)
            .map_err(|reason| ResolveError::Rejected(invalid_command(kind, reason)))?;
        if shebang == ShebangKind::ShellForwarder && head.len() > MAX_FORWARDER_BYTES {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "shell wrapper exceeds the maximum inspected size",
            )));
        }
        let identity = hash_open_file_identity(&mut file, &current, deadline, cancel)
            .map_err(|error| map_resolve_identity_error(kind, error))?;
        if shebang != ShebangKind::ShellForwarder {
            break (shebang, identity);
        }
        if forwarder_chain.len() >= MAX_FORWARDER_DEPTH {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "shell wrapper forwarder chain is too deep",
            )));
        }
        let (fixed_assignments, target, fixed_args) =
            parse_shell_forwarder(kind, &head).map_err(ResolveError::Rejected)?;
        merged_assignments = merge_assignments(kind, &merged_assignments, &fixed_assignments)
            .map_err(ResolveError::Rejected)?;
        merged_args.extend(fixed_args);
        forwarder_chain.push((current, identity));
        expanded_wrapper = true;
        saw_shell_forwarder = true;
        current = locate_executable(kind, &target, None)?;
    };

    let grammar = crate::agent::registration(kind).command_grammar();
    let final_is_native_name = current
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name == grammar.executable);

    if saw_shell_forwarder && (final_shebang != ShebangKind::Native || !final_is_native_name) {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "shell wrapper forwarder must target the pinned native frontend executable",
        )));
    }

    if let ShebangKind::NodeEntrypoint {
        node_runtime,
        package_json,
    } = final_shebang
    {
        let package_json_path = package_json.0.clone();
        forwarder_chain.push(package_json);
        let (node_path, node_identity) =
            resolve_node_runtime(kind, &node_runtime, path_env, deadline, cancel)?;
        forwarder_chain.push((node_path, node_identity));
        let vendor_chain = platform::resolve_codex_node_vendor_chain(
            kind,
            &package_json_path,
            deadline,
            cancel,
        )?;
        forwarder_chain.extend(vendor_chain);
    }

    let final_assignments = merge_assignments(kind, &merged_assignments, &command.assignments)
        .map_err(ResolveError::Rejected)?;
    merged_args.extend(command.args.iter().cloned());
    let parsed_options =
        options::parse_options(kind, &merged_args).map_err(ResolveError::Rejected)?;

    Ok(ResolvedCommand {
        command: LiteralCommand::from_parts(
            final_assignments,
            current.clone(),
            options::flatten_options(&parsed_options, false),
            expanded_wrapper || !final_is_native_name,
        ),
        resolved_executable: current,
        executable_identity,
        forwarder_chain,
    })
}

fn map_resolve_identity_error(kind: AgentKind, error: IdentityError) -> ResolveError {
    match error {
        IdentityError::NotFound => ResolveError::NotFound,
        IdentityError::NotRegularFile => ResolveError::Rejected(invalid_command(
            kind,
            "configured executable is not a regular file",
        )),
        IdentityError::TooLarge => ResolveError::Rejected(invalid_command(
            kind,
            "executable exceeds the maximum inspected size",
        )),
        IdentityError::Changed => ResolveError::Rejected(invalid_command(
            kind,
            "executable changed during preflight hashing",
        )),
        IdentityError::Cancelled => {
            ResolveError::Rejected(invalid_command(kind, "preflight was cancelled"))
        }
        IdentityError::TimedOut => {
            ResolveError::Rejected(invalid_command(kind, "preflight budget expired"))
        }
        IdentityError::Io => ResolveError::Rejected(invalid_command(
            kind,
            "executable could not be read for verification",
        )),
    }
}

fn open_nonblocking_regular(kind: AgentKind, path: &Path) -> Result<std::fs::File, ResolveError> {
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags((nix::fcntl::OFlag::O_NONBLOCK | nix::fcntl::OFlag::O_NOFOLLOW).bits())
        .open(path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ResolveError::NotFound
            } else {
                ResolveError::Rejected(invalid_command(kind, "executable cannot be opened"))
            }
        })?;
    let metadata = file.metadata().map_err(|_| {
        ResolveError::Rejected(invalid_command(kind, "executable cannot be inspected"))
    })?;
    if !metadata.is_file() {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "configured executable is not a regular file",
        )));
    }
    if metadata.permissions().mode() & 0o111 == 0 {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "configured executable is not executable",
        )));
    }
    Ok(file)
}

fn locate_executable(
    kind: AgentKind,
    executable: &Path,
    path_env: Option<&OsStr>,
) -> Result<PathBuf, ResolveError> {
    let has_separator = executable.components().count() > 1 || executable.is_absolute();
    if has_separator {
        if !executable.is_absolute() {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "relative executable paths are not allowed",
            )));
        }
        return verify_executable_path(kind, executable, false)?.ok_or(ResolveError::NotFound);
    }

    let Some(path_env) = path_env else {
        return Err(ResolveError::NotFound);
    };
    for directory in std::env::split_paths(path_env) {
        if directory.as_os_str().is_empty() || !directory.is_absolute() {
            continue;
        }
        let candidate = directory.join(executable);
        if let Some(resolved) = verify_executable_path(kind, &candidate, true)? {
            return Ok(resolved);
        }
    }
    Err(ResolveError::NotFound)
}

fn verify_executable_path(
    kind: AgentKind,
    path: &Path,
    skip_non_executable: bool,
) -> Result<Option<PathBuf>, ResolveError> {
    use std::os::unix::fs::PermissionsExt as _;

    match std::fs::metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                if skip_non_executable {
                    return Ok(None);
                }
                return Err(ResolveError::Rejected(invalid_command(
                    kind,
                    "configured executable is not a regular file",
                )));
            }
            if metadata.permissions().mode() & 0o111 == 0 {
                if skip_non_executable {
                    return Ok(None);
                }
                return Err(ResolveError::Rejected(invalid_command(
                    kind,
                    "configured executable is not executable",
                )));
            }
            let canonical = std::fs::canonicalize(path).map_err(|_| {
                ResolveError::Rejected(invalid_command(
                    kind,
                    "configured executable path cannot be canonicalized",
                ))
            })?;
            let Some(canonical_name) = canonical.file_name().and_then(OsStr::to_str) else {
                return Err(ResolveError::Rejected(invalid_command(
                    kind,
                    "configured executable path must be valid UTF-8",
                )));
            };
            if is_forbidden_executable(canonical_name) {
                return Err(ResolveError::Rejected(invalid_command(
                    kind,
                    "shell, interpreter, and launcher wrappers are not allowed",
                )));
            }
            Ok(Some(canonical))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) if skip_non_executable => Ok(None),
        Err(_) => Err(ResolveError::Rejected(invalid_command(
            kind,
            "configured executable cannot be inspected",
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ShebangKind {
    Native,
    ShellForwarder,
    NodeEntrypoint {
        node_runtime: PathBuf,
        package_json: (PathBuf, FileIdentity),
    },
}

const MAX_PACKAGE_JSON_BYTES: u64 = 256 * 1_024;

#[cfg(target_os = "macos")]
fn has_native_executable_magic(head: &[u8]) -> bool {
    if head.len() < 28 {
        return false;
    }
    let magic = [head[0], head[1], head[2], head[3]];
    match magic {
        // Mach-O 64-bit big-endian (MH_EXECUTE == 2)
        [0xFE, 0xED, 0xFA, 0xCF] => {
            head.len() >= 32 && u32::from_be_bytes([head[12], head[13], head[14], head[15]]) == 2
        }
        // Mach-O 64-bit little-endian (MH_EXECUTE == 2)
        [0xCF, 0xFA, 0xED, 0xFE] => {
            head.len() >= 32 && u32::from_le_bytes([head[12], head[13], head[14], head[15]]) == 2
        }
        // Mach-O 32-bit big-endian (MH_EXECUTE == 2)
        [0xFE, 0xED, 0xFA, 0xCE] => {
            u32::from_be_bytes([head[12], head[13], head[14], head[15]]) == 2
        }
        // Mach-O 32-bit little-endian (MH_EXECUTE == 2)
        [0xCE, 0xFA, 0xED, 0xFE] => {
            u32::from_le_bytes([head[12], head[13], head[14], head[15]]) == 2
        }
        // Mach-O Universal / Fat (32-bit & 64-bit, big-endian nfat_arch)
        [0xCA, 0xFE, 0xBA, 0xBE | 0xBF] => {
            let nfat = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
            (1..=16).contains(&nfat)
        }
        [0xBE | 0xBF, 0xBA, 0xFE, 0xCA] => {
            let nfat = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
            (1..=16).contains(&nfat)
        }
        _ => false,
    }
}

#[cfg(not(target_os = "macos"))]
fn has_native_executable_magic(head: &[u8]) -> bool {
    if head.len() < 52 || &head[..4] != b"\x7FELF" {
        return false;
    }
    let class = head[4];
    let data = head[5];
    if !matches!(class, 1 | 2) || !matches!(data, 1 | 2) {
        return false;
    }
    let e_type = if data == 1 {
        u16::from_le_bytes([head[16], head[17]])
    } else {
        u16::from_be_bytes([head[16], head[17]])
    };
    matches!(e_type, 2 | 3)
}

fn allowed_node_packages(kind: AgentKind) -> &'static [&'static str] {
    match kind {
        AgentKind::Codex => &["@openai/codex"],
        AgentKind::Pi => &[
            "@earendil-works/pi-coding-agent",
            "@mariozechner/pi-coding-agent",
        ],
        AgentKind::Claude => &["@anthropic-ai/claude-code"],
        AgentKind::OpenCode => &[],
    }
}

fn verify_node_package_entrypoint(
    kind: AgentKind,
    canonical_path: &Path,
    deadline: Instant,
    cancel: &CancelToken,
) -> Option<(PathBuf, FileIdentity)> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let packages = allowed_node_packages(kind);
    if packages.is_empty() {
        return None;
    }
    let grammar_exec = crate::agent::registration(kind).command_grammar().executable;
    let mut dir = canonical_path.parent();
    for _ in 0..4 {
        if cancel.is_cancelled() || Instant::now() >= deadline {
            return None;
        }
        let Some(pkg_dir) = dir else {
            break;
        };
        let pkg_json = pkg_dir.join("package.json");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags((nix::fcntl::OFlag::O_NONBLOCK | nix::fcntl::OFlag::O_NOFOLLOW).bits())
            .open(&pkg_json)
            && let Ok(meta) = file.metadata()
            && meta.is_file()
            && meta.len() <= MAX_PACKAGE_JSON_BYTES
        {
            let mut bytes = Vec::new();
            if file
                .by_ref()
                .take(MAX_PACKAGE_JSON_BYTES + 1)
                .read_to_end(&mut bytes)
                .is_ok()
                && u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= MAX_PACKAGE_JSON_BYTES
                && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
                && let Some(name) = value.get("name").and_then(serde_json::Value::as_str)
                && packages.contains(&name)
                && package_bin_matches(&value, pkg_dir, canonical_path, grammar_exec)
                && let Ok(identity) = hash_open_file_identity(&mut file, &pkg_json, deadline, cancel)
            {
                return Some((pkg_json, identity));
            }
        }
        dir = pkg_dir.parent();
    }
    None
}

fn package_bin_matches(
    pkg: &serde_json::Value,
    pkg_dir: &Path,
    canonical_entrypoint: &Path,
    expected_bin_key: &str,
) -> bool {
    let Some(bin) = pkg.get("bin") else {
        return false;
    };
    let check_rel = |rel: &str| {
        let rel_path = Path::new(rel);
        if rel.is_empty()
            || rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return false;
        }
        std::fs::canonicalize(pkg_dir.join(rel_path))
            .ok()
            .is_some_and(|resolved| resolved == canonical_entrypoint)
    };
    match bin {
        serde_json::Value::String(rel) => check_rel(rel),
        serde_json::Value::Object(map) => map
            .get(expected_bin_key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(check_rel),
        _ => false,
    }
}

fn resolve_node_runtime(
    kind: AgentKind,
    node_cmd: &Path,
    path_env: Option<&OsStr>,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<(PathBuf, FileIdentity), ResolveError> {
    use std::io::Read as _;

    let resolved = locate_runtime_binary(kind, node_cmd, path_env)?;
    let mut file = open_nonblocking_regular(kind, &resolved)?;
    let mut header = [0_u8; 64];
    let mut filled = 0;
    while filled < header.len() {
        match file.read(&mut header[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => {
                return Err(ResolveError::Rejected(invalid_command(
                    kind,
                    "node runtime cannot be read",
                )));
            }
        }
    }
    if !has_native_executable_magic(&header[..filled]) {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "node runtime is not a native binary",
        )));
    }
    let identity = hash_open_file_identity(&mut file, &resolved, deadline, cancel)
        .map_err(|error| map_resolve_identity_error(kind, error))?;
    Ok((resolved, identity))
}

fn locate_runtime_binary(
    kind: AgentKind,
    binary: &Path,
    path_env: Option<&OsStr>,
) -> Result<PathBuf, ResolveError> {
    use std::os::unix::fs::PermissionsExt as _;

    let check = |candidate: &Path| -> Option<PathBuf> {
        let meta = std::fs::metadata(candidate).ok()?;
        if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
            return None;
        }
        let canonical = std::fs::canonicalize(candidate).ok()?;
        let name = canonical.file_name()?.to_str()?;
        if name != "node" {
            return None;
        }
        Some(canonical)
    };
    if binary.is_absolute() {
        return check(binary).ok_or_else(|| {
            ResolveError::Rejected(invalid_command(kind, "node runtime is unavailable"))
        });
    }
    let Some(path_env) = path_env else {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "node runtime cannot be resolved without PATH",
        )));
    };
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() || !dir.is_absolute() {
            continue;
        }
        if let Some(found) = check(&dir.join(binary)) {
            return Ok(found);
        }
    }
    Err(ResolveError::Rejected(invalid_command(
        kind,
        "node runtime is not found on PATH",
    )))
}

fn is_standard_shell_shebang(path: &str) -> bool {
    matches!(
        path,
        "/bin/sh"
            | "/usr/bin/sh"
            | "/bin/bash"
            | "/usr/bin/bash"
            | "/bin/dash"
            | "/usr/bin/dash"
            | "/bin/zsh"
            | "/usr/bin/zsh"
    )
}

fn classify_shebang(
    kind: AgentKind,
    head: &[u8],
    path: &Path,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<ShebangKind, &'static str> {
    let first_line = head.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let Some(rest) = first_line.strip_prefix(b"#!") else {
        if has_native_executable_magic(head) {
            return Ok(ShebangKind::Native);
        }
        return Err("executable is neither a native binary nor a supported launcher");
    };
    let rest = std::str::from_utf8(rest).map_err(|_| "shell wrapper has invalid shebang")?;
    let tokens = rest
        .trim_matches([' ', '\t', '\r'])
        .split_ascii_whitespace()
        .collect::<Vec<_>>();
    let Some(&first) = tokens.first() else {
        return Err("executable has an empty shebang");
    };
    if is_standard_shell_shebang(first) {
        if tokens.len() > 1 {
            return Err("shell wrapper shebang must not pass flags");
        }
        return Ok(ShebangKind::ShellForwarder);
    }
    if matches!(first, "/usr/bin/env" | "/bin/env") {
        if tokens.len() != 2 {
            return Err("shebang must not pass env flags, assignments, or extra arguments");
        }
        let target = tokens[1];
        if target.starts_with('-') || target.contains('=') || target.contains('/') {
            return Err("shebang must not pass env flags, assignments, or unpinned paths");
        }
        if is_shell_name(target) {
            return Ok(ShebangKind::ShellForwarder);
        }
        if target == "node"
            && let Some(package_json) =
                verify_node_package_entrypoint(kind, path, deadline, cancel)
        {
            return Ok(ShebangKind::NodeEntrypoint {
                node_runtime: PathBuf::from(target),
                package_json,
            });
        }
        return Err("arbitrary interpreter scripts are not allowed");
    }
    let is_direct_node = Path::new(first).is_absolute()
        && Path::new(first)
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name == "node");
    if is_direct_node
        && tokens.len() == 1
        && let Some(package_json) = verify_node_package_entrypoint(kind, path, deadline, cancel)
    {
        return Ok(ShebangKind::NodeEntrypoint {
            node_runtime: PathBuf::from(first),
            package_json,
        });
    }
    Err("arbitrary interpreter scripts are not allowed")
}

type ParsedForwarder = (Vec<(String, String)>, PathBuf, Vec<String>);

fn parse_shell_forwarder(kind: AgentKind, contents: &[u8]) -> Result<ParsedForwarder, AgentError> {
    let text = std::str::from_utf8(contents)
        .map_err(|_| invalid_command(kind, "shell wrapper must be valid UTF-8"))?;
    if text
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err(invalid_command(
            kind,
            "shell wrapper contains unsupported control characters",
        ));
    }
    let mut lines = text.lines();
    let _shebang = lines.next();
    let mut body = lines
        .map(|line| line.trim_matches([' ', '\t', '\r']))
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let Some(statement) = body.next() else {
        return Err(invalid_command(
            kind,
            "shell wrapper must contain a single `exec` forwarder",
        ));
    };
    if body.next().is_some() {
        return Err(invalid_command(
            kind,
            "shell wrapper must contain only a single `exec` forwarder",
        ));
    }
    if statement.ends_with('\\') {
        return Err(invalid_command(
            kind,
            "shell wrapper cannot use line continuations",
        ));
    }
    let Some(before_args) = statement.strip_suffix("\"$@\"") else {
        return Err(invalid_command(
            kind,
            "shell wrapper must end with terminal `\"$@\"`",
        ));
    };
    if !before_args.ends_with([' ', '\t']) {
        return Err(invalid_command(
            kind,
            "shell wrapper must separate `\"$@\"` with whitespace",
        ));
    }
    let words = parse_words(before_args.trim_end_matches([' ', '\t'])).ok_or_else(|| {
        invalid_command(
            kind,
            "shell wrapper contains dynamic syntax or unsupported tokens",
        )
    })?;
    let mut pre_exec_assignments = Vec::new();
    let mut pre_exec_seen = BTreeMap::new();
    let mut idx = 0;
    while let Some(word) = words.get(idx) {
        if !word.quoted_before_equals && is_env_assignment(&word.value) {
            if let Some((name, value)) = word.value.split_once('=') {
                record_assignment(
                    kind,
                    name,
                    value,
                    &mut pre_exec_assignments,
                    &mut pre_exec_seen,
                )?;
            }
            idx += 1;
        } else {
            break;
        }
    }
    let Some(first) = words.get(idx) else {
        return Err(invalid_command(
            kind,
            "shell wrapper must begin with `exec`",
        ));
    };
    if first.quoted || first.value != "exec" {
        return Err(invalid_command(
            kind,
            "shell wrapper must contain only a single `exec` forwarder",
        ));
    }
    let mut rest = &words[idx + 1..];
    if let Some(next) = rest.first() {
        if !next.quoted && next.value == "--" {
            rest = &rest[1..];
        } else if next.value.starts_with('-') {
            return Err(invalid_command(
                kind,
                "shell wrapper `exec` options are not allowed",
            ));
        }
    }
    if let Some(next) = rest.first()
        && !next.quoted_before_equals
        && is_env_assignment(&next.value)
    {
        return Err(invalid_command(
            kind,
            "POSIX `exec` does not accept bare environment assignments after `exec`; place them before `exec` or use `exec env`",
        ));
    }
    let extracted = extract_prefix(kind, rest)?;
    if !extracted.executable.is_absolute() {
        return Err(invalid_command(
            kind,
            "shell wrapper must target a pinned absolute executable",
        ));
    }
    let merged_assignments =
        merge_assignments(kind, &pre_exec_assignments, &extracted.assignments)?;
    let fixed_options = options::parse_options(kind, &extracted.args)?;
    Ok((
        merged_assignments,
        extracted.executable,
        options::flatten_options(&fixed_options, false),
    ))
}

fn merge_assignments(
    kind: AgentKind,
    first: &[(String, String)],
    second: &[(String, String)],
) -> Result<Vec<(String, String)>, AgentError> {
    let mut merged = Vec::new();
    let mut seen = BTreeMap::new();
    for (name, value) in first.iter().chain(second.iter()) {
        record_assignment(kind, name, value, &mut merged, &mut seen)?;
    }
    Ok(merged)
}
