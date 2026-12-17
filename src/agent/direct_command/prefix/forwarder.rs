//! Trusted executable resolution and static single-`exec` shell-forwarder expansion.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use crate::agent::{AgentError, AgentKind};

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
    pub(in crate::agent) forwarder_chain: Vec<PathBuf>,
}

pub(in crate::agent) fn resolve_executable(
    kind: AgentKind,
    command: &LiteralCommand,
    cwd: Option<&Path>,
    path_env: Option<&OsStr>,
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
    let _ = cwd;

    loop {
        if !visited.insert(current.clone()) {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "shell wrapper forwarder contains a cycle",
            )));
        }
        let file = open_nonblocking_regular(kind, &current)?;
        let mut head = Vec::new();
        file.take(MAX_FORWARDER_BYTES as u64 + 1)
            .read_to_end(&mut head)
            .map_err(|_| {
                ResolveError::Rejected(invalid_command(kind, "executable cannot be read"))
            })?;
        let first_line = head.split(|byte| *byte == b'\n').next().unwrap_or_default();
        let shebang = classify_shebang(kind, first_line, &current)
            .map_err(|reason| ResolveError::Rejected(invalid_command(kind, reason)))?;
        if shebang != ShebangKind::ShellForwarder {
            break;
        }
        if head.len() > MAX_FORWARDER_BYTES {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "shell wrapper exceeds the maximum inspected size",
            )));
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
        forwarder_chain.push(current);
        expanded_wrapper = true;
        current = locate_executable(kind, &target, None)?;
    }

    let final_assignments = merge_assignments(kind, &merged_assignments, &command.assignments)
        .map_err(ResolveError::Rejected)?;
    merged_args.extend(command.args.iter().cloned());
    let parsed_options =
        options::parse_options(kind, &merged_args).map_err(ResolveError::Rejected)?;
    let grammar = crate::agent::registration(kind).command_grammar();
    let final_is_native_name = current
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name == grammar.executable);

    Ok(ResolvedCommand {
        command: LiteralCommand::from_parts(
            final_assignments,
            current.clone(),
            options::flatten_options(&parsed_options, false),
            expanded_wrapper || !final_is_native_name,
        ),
        resolved_executable: current,
        forwarder_chain,
    })
}

fn open_nonblocking_regular(kind: AgentKind, path: &Path) -> Result<std::fs::File, ResolveError> {
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShebangKind {
    Native,
    ShellForwarder,
    NodeEntrypoint,
}

fn is_allowed_node_entrypoint(kind: AgentKind, path: &Path) -> bool {
    let grammar = crate::agent::registration(kind).command_grammar();
    let is_js = path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| matches!(ext, "js" | "mjs" | "cjs"));
    let is_native_name = path
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name == grammar.executable);
    is_js || is_native_name
}

fn classify_shebang(
    kind: AgentKind,
    first_line: &[u8],
    path: &Path,
) -> Result<ShebangKind, &'static str> {
    let Some(rest) = first_line.strip_prefix(b"#!") else {
        return Ok(ShebangKind::Native);
    };
    let rest = std::str::from_utf8(rest).map_err(|_| "shell wrapper has invalid shebang")?;
    let tokens = rest
        .trim_matches([' ', '\t', '\r'])
        .split_ascii_whitespace()
        .collect::<Vec<_>>();
    let Some(first) = tokens.first() else {
        return Err("executable has an empty shebang");
    };
    let Some(name) = Path::new(first).file_name().and_then(OsStr::to_str) else {
        return Err("executable has an invalid shebang interpreter");
    };
    if is_shell_name(name) {
        if tokens.len() > 1 {
            return Err("shell wrapper shebang must not pass flags");
        }
        return Ok(ShebangKind::ShellForwarder);
    }
    if name.eq_ignore_ascii_case("env") {
        if tokens.len() != 2 {
            return Err("shebang must not pass env flags, assignments, or extra arguments");
        }
        let target = tokens[1];
        if target.starts_with('-') || target.contains('=') {
            return Err("shebang must not pass env flags or assignments");
        }
        let Some(target_name) = Path::new(target).file_name().and_then(OsStr::to_str) else {
            return Err("executable has an invalid env shebang target");
        };
        if is_shell_name(target_name) {
            return Ok(ShebangKind::ShellForwarder);
        }
        if target_name == "node" && is_allowed_node_entrypoint(kind, path) {
            return Ok(ShebangKind::NodeEntrypoint);
        }
        return Err("arbitrary interpreter scripts are not allowed");
    }
    if name == "node" && tokens.len() == 1 && is_allowed_node_entrypoint(kind, path) {
        return Ok(ShebangKind::NodeEntrypoint);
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
