//! Prefix assignment validation, executable screening, and shell-forwarder expansion.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use crate::agent::{AgentError, AgentKind};

mod forwarder;
pub(in crate::agent) use forwarder::{ResolveError, resolve_executable};

use super::{Word, options::invalid_command};

const COMMON_ALLOWED_ASSIGNMENTS: &[&str] = &[
    "NO_COLOR",
    "FORCE_COLOR",
    "CLICOLOR",
    "CLICOLOR_FORCE",
    "COLORTERM",
    "TERM",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_COLLATE",
    "LC_TIME",
    "TZ",
    "DO_NOT_TRACK",
    "DISABLE_TELEMETRY",
    "DISABLE_ERROR_REPORTING",
    "DISABLE_NON_ESSENTIAL_MODEL_CALLS",
    "DISABLE_AUTOUPDATER",
    "DISABLE_BUG_COMMAND",
];

const SHELL_NAMES: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ash", "ksh", "mksh", "csh", "tcsh", "fish", "nu", "pwsh",
    "elvish", "ion", "oil", "osh", "ysh", "rbash", "rksh", "rzsh",
];

const FORBIDDEN_EXECUTABLES: &[&str] = &[
    "exec",
    "eval",
    "command",
    "builtin",
    "source",
    ".",
    "!",
    "env",
    "nohup",
    "time",
    "timeout",
    "sudo",
    "doas",
    "su",
    "xargs",
    "nice",
    "renice",
    "ionice",
    "chrt",
    "taskset",
    "setsid",
    "stdbuf",
    "script",
    "caffeinate",
    "watch",
    "open",
    "osascript",
    "arch",
    "rosetta",
    "sandbox-exec",
    "bwrap",
    "firejail",
    "chroot",
    "strace",
    "ltrace",
    "dtrace",
    "dtruss",
    "lldb",
    "gdb",
    "valgrind",
    "docker",
    "podman",
    "nerdctl",
    "kubectl",
    "ssh",
    "scp",
    "rsync",
    "tmux",
    "screen",
    "zellij",
    "launchctl",
    "at",
    "batch",
    "cron",
    "expect",
    "direnv",
    "mise",
    "asdf",
    "rtx",
    "nix",
    "nix-shell",
    "nix-run",
    "flox",
    "devbox",
    "npx",
    "bunx",
    "pnpx",
    "npm",
    "yarn",
    "pnpm",
    "corepack",
    "uv",
    "uvx",
    "pipx",
    "poetry",
    "pipenv",
    "node",
    "nodejs",
    "bun",
    "deno",
    "python",
    "python2",
    "python3",
    "pypy",
    "pypy3",
    "perl",
    "perl5",
    "ruby",
    "irb",
    "bundle",
    "bundler",
    "php",
    "lua",
    "luajit",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "sed",
    "gsed",
    "tclsh",
    "wish",
    "guile",
    "racket",
    "rscript",
    "julia",
    "swift",
    "java",
    "groovy",
    "scala",
    "kotlin",
    "dotnet",
    "mono",
    "go",
    "cargo",
    "rustc",
    "cc",
    "gcc",
    "clang",
];

pub(super) struct ExtractedPrefix {
    pub(super) assignments: Vec<(String, String)>,
    pub(super) executable: PathBuf,
    pub(super) executable_name: String,
    pub(super) args: Vec<String>,
}

pub(super) fn is_valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub(in crate::agent) fn is_env_assignment(word: &str) -> bool {
    word.split_once('=')
        .is_some_and(|(name, _)| is_valid_env_name(name))
}

fn is_env_command(word: &Word) -> bool {
    matches!(word.value.as_str(), "env" | "/usr/bin/env" | "/bin/env")
}

pub(crate) fn is_loader_or_interpreter_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || upper.starts_with("RLD_")
        || upper.starts_with("LDR_")
        || upper.starts_with("MALLOC_")
        || upper.starts_with("ASAN_")
        || upper.starts_with("LSAN_")
        || upper.starts_with("MSAN_")
        || upper.starts_with("TSAN_")
        || upper.starts_with("UBSAN_")
        || upper.starts_with("OBJC_")
        || upper.starts_with("PYTHON")
        || upper.starts_with("PERL")
        || upper.starts_with("RUBY")
        || upper.starts_with("GEM_")
        || upper.starts_with("LUA_")
        || upper.starts_with("PHP_")
        || upper.starts_with("NODE_")
        || upper.starts_with("BUN_")
        || upper.starts_with("DENO_")
        || upper.starts_with("NPM_CONFIG_")
        || upper.starts_with("YARN_")
        || upper.starts_with("PNPM_")
        || matches!(
            upper.as_str(),
            "SHLIB_PATH"
                | "LIBPATH"
                | "GLIBC_TUNABLES"
                | "GCONV_PATH"
                | "GETCONF_DIR"
                | "LOCPATH"
                | "NLSPATH"
                | "JAVA_TOOL_OPTIONS"
                | "_JAVA_OPTIONS"
                | "JDK_JAVA_OPTIONS"
                | "CLASSPATH"
                | "ENV"
                | "BASH_ENV"
                | "ZDOTDIR"
                | "FPATH"
                | "IFS"
                | "CDPATH"
                | "GLOBIGNORE"
                | "SHELLOPTS"
                | "BASHOPTS"
                | "PROMPT_COMMAND"
                | "PS4"
        )
}

fn is_path_or_home_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("XDG_")
        || matches!(
            upper.as_str(),
            "PATH"
                | "HOME"
                | "USER"
                | "LOGNAME"
                | "SHELL"
                | "TMPDIR"
                | "TEMP"
                | "TMP"
                | "PWD"
                | "OLDPWD"
        )
}

pub(super) fn is_allowed_prefix_assignment(kind: AgentKind, name: &str) -> bool {
    if COMMON_ALLOWED_ASSIGNMENTS.contains(&name) {
        return true;
    }
    match kind {
        AgentKind::Claude => matches!(
            name,
            "CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY"
                | "CLAUDE_CODE_DISABLE_TERMINAL_TITLE"
                | "CLAUDE_CODE_HIDE_ACCOUNT_INFO"
        ),
        AgentKind::Codex => false,
        AgentKind::OpenCode => matches!(
            name,
            "OPENCODE_DISABLE_AUTOUPDATE"
                | "OPENCODE_DISABLE_MODELS_FETCH"
                | "OPENCODE_DISABLE_LSP_DOWNLOAD"
        ),
        AgentKind::Pi => matches!(
            name,
            "PI_OFFLINE" | "PI_SKIP_VERSION_CHECK" | "PI_TELEMETRY"
        ),
    }
}

fn validate_assignment(kind: AgentKind, name: &str) -> Result<(), AgentError> {
    if name.starts_with("BRAIN_") {
        return Err(invalid_command(
            kind,
            "reserved Brain environment variables cannot be set in the command",
        ));
    }
    if name == "OPENCODE_CONFIG_CONTENT" {
        return Err(invalid_command(
            kind,
            "OPENCODE_CONFIG_CONTENT cannot be set in the command; move that configuration to a native OpenCode config file or the inherited environment",
        ));
    }
    if is_loader_or_interpreter_var(name) {
        return Err(invalid_command(
            kind,
            "loader or interpreter environment overrides are not allowed",
        ));
    }
    if is_path_or_home_var(name) {
        return Err(invalid_command(
            kind,
            "PATH, HOME, and runtime directory overrides are not allowed",
        ));
    }
    if !is_allowed_prefix_assignment(kind, name) {
        return Err(invalid_command(
            kind,
            "unsupported or authority-bearing prefix environment assignment",
        ));
    }
    Ok(())
}

fn record_assignment(
    kind: AgentKind,
    name: &str,
    value: &str,
    assignments: &mut Vec<(String, String)>,
    seen: &mut BTreeMap<String, usize>,
) -> Result<(), AgentError> {
    validate_assignment(kind, name)?;
    if let Some(&existing_index) = seen.get(name) {
        if assignments[existing_index].1 != value {
            return Err(invalid_command(
                kind,
                "conflicting duplicate prefix environment assignment",
            ));
        }
        return Ok(());
    }
    seen.insert(name.to_owned(), assignments.len());
    assignments.push((name.to_owned(), value.to_owned()));
    Ok(())
}

pub(in crate::agent) fn is_shell_name(name: &str) -> bool {
    SHELL_NAMES
        .iter()
        .any(|shell| name.eq_ignore_ascii_case(shell))
}

fn is_versioned_interpreter(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    for prefix in [
        "python2.", "python3.", "ruby2.", "ruby3.", "perl5.", "php7.", "php8.",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && !rest.is_empty()
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        {
            return true;
        }
    }
    false
}

pub(super) fn is_forbidden_executable(name: &str) -> bool {
    is_shell_name(name)
        || is_versioned_interpreter(name)
        || FORBIDDEN_EXECUTABLES
            .iter()
            .any(|forbidden| name.eq_ignore_ascii_case(forbidden))
}

pub(super) fn extract_prefix(
    kind: AgentKind,
    words: &[Word],
) -> Result<ExtractedPrefix, AgentError> {
    let mut assignments = Vec::new();
    let mut seen = BTreeMap::new();
    let mut index = 0;

    while let Some(word) = words.get(index) {
        if !word.quoted_before_equals && is_env_assignment(&word.value) {
            if let Some((name, value)) = word.value.split_once('=') {
                record_assignment(kind, name, value, &mut assignments, &mut seen)?;
            }
            index += 1;
        } else {
            break;
        }
    }

    while let Some(word) = words.get(index) {
        if !is_env_command(word) {
            break;
        }
        index += 1;
        while let Some(next) = words.get(index) {
            if next.value.starts_with('-') {
                return Err(invalid_command(
                    kind,
                    "flags passed to `env` are not allowed",
                ));
            }
            if !next.value.contains('=') {
                break;
            }
            let Some((name, value)) = next.value.split_once('=') else {
                return Err(invalid_command(
                    kind,
                    "malformed environment assignment passed to `env`",
                ));
            };
            if !is_valid_env_name(name) {
                return Err(invalid_command(
                    kind,
                    "malformed environment assignment passed to `env`",
                ));
            }
            record_assignment(kind, name, value, &mut assignments, &mut seen)?;
            index += 1;
        }
    }

    let executable_word = words
        .get(index)
        .ok_or_else(|| invalid_command(kind, "command is missing an executable"))?;
    let executable = &executable_word.value;
    if executable.is_empty()
        || executable.starts_with('-')
        || executable.ends_with('/')
        || executable.contains('=')
    {
        return Err(invalid_command(
            kind,
            "executable must be a literal program name or path",
        ));
    }
    if executable.contains('/') && !Path::new(executable).is_absolute() {
        return Err(invalid_command(
            kind,
            "relative executable paths are not allowed",
        ));
    }
    let Some(executable_name) = Path::new(executable).file_name().and_then(OsStr::to_str) else {
        return Err(invalid_command(kind, "executable path must be valid UTF-8"));
    };
    if is_forbidden_executable(executable_name) {
        return Err(invalid_command(
            kind,
            "shell, interpreter, and launcher wrappers are not allowed",
        ));
    }

    let args = words[index + 1..]
        .iter()
        .map(|word| word.value.clone())
        .collect();
    Ok(ExtractedPrefix {
        assignments,
        executable: PathBuf::from(executable),
        executable_name: executable_name.to_owned(),
        args,
    })
}
