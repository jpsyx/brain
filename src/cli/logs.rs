use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};

use crate::logging::ProcessRole;

/// Which process role a log command asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum LogRoleArg {
    /// The persistent shell.
    Tui,
    /// The shared HTTP server.
    Server,
    /// The sync background runner.
    Runner,
    /// A short-lived CLI command.
    Cli,
    /// Installer migrations and workspace skill refreshes.
    Migration,
    /// The daily hook log.
    Hook,
    /// The installer script.
    Install,
}

impl LogRoleArg {
    const fn process_role(self) -> ProcessRole {
        match self {
            Self::Tui => ProcessRole::Tui,
            Self::Server => ProcessRole::Server,
            Self::Runner => ProcessRole::Runner,
            Self::Cli => ProcessRole::Cli,
            Self::Migration => ProcessRole::Migration,
            Self::Hook => ProcessRole::Hook,
            Self::Install => ProcessRole::Install,
        }
    }
}

/// Find, list, search, open, or copy Brain run logs.
///
/// Run logs live in ~/.cache/brain/logs/ and are named by start time,
/// process role, workspace, and pid. Use `brain logs path` to print the
/// exact file a live session is writing (or the latest finished log),
/// `brain logs list` and `brain logs search` to browse history, and
/// `brain logs <FILE>` (or `brain logs open <FILE>`) to open one log in a
/// text editor or copy its recent lines with --copy. Bare `brain logs` in
/// a terminal opens the interactive log browser. The global -w/--workspace
/// flag selects the workspace where a workspace applies, and every form
/// works without a ready workspace so a broken setup can still hand over
/// its logs.
#[derive(Args, Debug)]
#[command(
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    after_help = "Examples:\n  brain logs path\n  brain logs path --role server --copy\n  brain logs list server family\n  brain logs search today tui --json\n  brain logs /tmp/run.log\n  brain logs /tmp/run.log --copy\n  brain logs open ~/.cache/brain/logs/2026-12-06T09-00-00__tui__brain__p111.log --copy"
)]
pub struct LogsArgs {
    /// Log file to open, or to copy recent lines from with --copy. Cannot
    /// be combined with a subcommand.
    pub file: Option<PathBuf>,
    /// Copy the latest 2,000 lines (at most 256 KiB) of FILE instead of
    /// opening it in a text editor.
    #[arg(long)]
    pub copy: bool,
    #[command(subcommand)]
    pub action: Option<LogsAction>,
}

#[derive(Subcommand, Debug)]
pub enum LogsAction {
    /// Print the exact log path of a live session, or the latest log.
    ///
    /// With no --role this resolves the selected (or default) workspace's
    /// live shell session. --role server resolves the shared server and
    /// --role runner resolves that workspace's sync runner. When nothing
    /// is live, the newest finished log for the role is printed and a
    /// short note on stderr says so. Stdout carries only the path (one
    /// per line with --all) or the --json document, so scripts can
    /// capture it directly.
    Path(LogsPathArgs),
    /// List run logs, newest first, optionally filtered.
    ///
    /// QUERY words each must match a log's date (2026-12-06, today, or
    /// yesterday), time range, role, workspace, filename, or pid. With no
    /// query or filter flags in a terminal, an interactive browser opens
    /// instead; piped output always prints the aligned table. Exits 1
    /// when nothing matches.
    #[command(alias = "ls")]
    List(LogsListArgs),
    /// Search run logs with the same filters as list.
    ///
    /// This shares the exact engine, filters, table, --json output, and
    /// exit codes as `brain logs list`. The one difference: bare `brain
    /// logs search` in a terminal opens the interactive browser with its
    /// live filter input already focused, ready to type.
    Search(LogsSearchArgs),
    /// Open one log file, or copy its recent lines with --copy.
    ///
    /// This is the explicit form of `brain logs <FILE> [--copy]`, useful
    /// when a filename would otherwise read as a subcommand.
    Open(LogsOpenArgs),
}

/// Arguments for `brain logs path`.
#[derive(Args, Debug)]
#[command(
    after_help = "Examples:\n  brain logs path\n  brain logs path --all\n  brain logs path --role server --copy\n  brain logs path -w family --role runner --json\n\nDefaults: role defaults to the live shell (tui) for the selected or\ndefault workspace (-w/--workspace); --all defaults to off, so only the\ncurrent file prints; --copy copies that current path."
)]
pub struct LogsPathArgs {
    /// Only resolve this process role: tui, server, runner, cli,
    /// migration, hook, or install. Default: tui.
    #[arg(long, value_enum, value_name = "ROLE")]
    pub role: Option<LogRoleArg>,
    /// Print every file in the live session (rotated segments and related
    /// server or runner logs), one per line. Default: only the current file.
    #[arg(long)]
    pub all: bool,
    /// Also copy the current log path to the clipboard (native locally,
    /// OSC 52 over SSH or tmux). The path still prints on stdout.
    #[arg(long)]
    pub copy: bool,
    /// Print JSON instead of bare paths: one object, or an array with --all.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `brain logs list`.
#[derive(Args, Debug)]
#[command(
    after_help = "Examples:\n  brain logs list\n  brain logs list server family\n  brain logs list today --role tui --limit 5\n  brain logs list --days 7 --json\n  brain logs ls -w family runner\n\nDefaults: every workspace and role, all retained days, no row limit;\n-w/--workspace narrows to one workspace."
)]
pub struct LogsListArgs {
    /// Words that must all match (date, today, yesterday, time range,
    /// role, workspace, filename, or pid).
    #[arg(value_name = "QUERY")]
    pub query: Vec<String>,
    /// Only show this process role: tui, server, runner, cli, migration,
    /// hook, or install.
    #[arg(long, value_enum, value_name = "ROLE")]
    pub role: Option<LogRoleArg>,
    /// Only show logs from the last N days, counting today. Minimum 1.
    #[arg(long, value_name = "DAYS", value_parser = clap::value_parser!(u32).range(1..))]
    pub days: Option<u32>,
    /// Show at most N logs, newest first. Minimum 1.
    #[arg(long, value_name = "LIMIT", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
    /// Print a JSON array of the matching logs instead of the table.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `brain logs search`.
#[derive(Args, Debug)]
#[command(
    after_help = "Examples:\n  brain logs search\n  brain logs search today server\n  brain logs search 2026-12-06 family --json\n  brain logs search --role hook --days 3 --limit 10\n\nDefaults: every workspace and role, all retained days, no row limit;\n-w/--workspace narrows to one workspace."
)]
pub struct LogsSearchArgs {
    /// Words that must all match (date, today, yesterday, time range,
    /// role, workspace, filename, or pid).
    #[arg(value_name = "QUERY")]
    pub query: Vec<String>,
    /// Only show this process role: tui, server, runner, cli, migration,
    /// hook, or install.
    #[arg(long, value_enum, value_name = "ROLE")]
    pub role: Option<LogRoleArg>,
    /// Only show logs from the last N days, counting today. Minimum 1.
    #[arg(long, value_name = "DAYS", value_parser = clap::value_parser!(u32).range(1..))]
    pub days: Option<u32>,
    /// Show at most N logs, newest first. Minimum 1.
    #[arg(long, value_name = "LIMIT", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
    /// Print a JSON array of the matching logs instead of the table.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `brain logs open`.
#[derive(Args, Debug)]
#[command(
    after_help = "Examples:\n  brain logs open ~/.cache/brain/logs/2026-12-06T09-00-00__tui__brain__p111.log\n  brain logs open /tmp/run.log --copy\n\nDefaults: opens FILE in the system text editor; --copy instead copies\nthe latest 2,000 lines (at most 256 KiB) to the clipboard."
)]
pub struct LogsOpenArgs {
    /// The log file to open (or copy recent lines from with --copy).
    pub file: PathBuf,
    /// Copy the latest 2,000 lines (at most 256 KiB) instead of opening
    /// the file in a text editor.
    #[arg(long)]
    pub copy: bool,
}

impl LogsArgs {
    /// The subcommand name (`path`, `list`, `search`, or `open`), if any.
    #[must_use]
    pub const fn action_name(&self) -> Option<&'static str> {
        match &self.action {
            Some(LogsAction::Path(_)) => Some("path"),
            Some(LogsAction::List(_)) => Some("list"),
            Some(LogsAction::Search(_)) => Some("search"),
            Some(LogsAction::Open(_)) => Some("open"),
            None => None,
        }
    }

    /// True when stdout carries data (paths, a table, or JSON), so verbose
    /// diagnostic mirroring must stay off stdout.
    #[must_use]
    pub const fn is_data_stdout_action(&self) -> bool {
        matches!(
            self.action,
            Some(LogsAction::Path(_) | LogsAction::List(_) | LogsAction::Search(_))
        )
    }

    /// The `--role` requested by `brain logs path`, if any.
    #[must_use]
    pub const fn path_role(&self) -> Option<ProcessRole> {
        match &self.action {
            Some(LogsAction::Path(args)) => match args.role {
                Some(role) => Some(role.process_role()),
                None => None,
            },
            _ => None,
        }
    }

    /// Whether `brain logs path --all` was passed.
    #[must_use]
    pub const fn path_all(&self) -> bool {
        matches!(&self.action, Some(LogsAction::Path(args)) if args.all)
    }

    /// Whether `brain logs path --copy` was passed.
    #[must_use]
    pub const fn path_copy(&self) -> bool {
        matches!(&self.action, Some(LogsAction::Path(args)) if args.copy)
    }

    /// Whether `brain logs path --json` was passed.
    #[must_use]
    pub const fn path_json(&self) -> bool {
        matches!(&self.action, Some(LogsAction::Path(args)) if args.json)
    }

    /// The query words passed to `brain logs list` or `brain logs search`.
    #[must_use]
    pub fn filter_query(&self) -> Vec<String> {
        match &self.action {
            Some(LogsAction::List(args)) => args.query.clone(),
            Some(LogsAction::Search(args)) => args.query.clone(),
            _ => Vec::new(),
        }
    }

    /// The `--role` filter passed to list or search, if any.
    #[must_use]
    pub const fn filter_role(&self) -> Option<ProcessRole> {
        let role = match &self.action {
            Some(LogsAction::List(args)) => args.role,
            Some(LogsAction::Search(args)) => args.role,
            _ => None,
        };
        match role {
            Some(role) => Some(role.process_role()),
            None => None,
        }
    }

    /// The `--days` filter passed to list or search, if any.
    #[must_use]
    pub const fn filter_days(&self) -> Option<u32> {
        match &self.action {
            Some(LogsAction::List(args)) => args.days,
            Some(LogsAction::Search(args)) => args.days,
            _ => None,
        }
    }

    /// The `--limit` passed to list or search, if any.
    #[must_use]
    pub const fn filter_limit(&self) -> Option<usize> {
        let limit = match &self.action {
            Some(LogsAction::List(args)) => args.limit,
            Some(LogsAction::Search(args)) => args.limit,
            _ => None,
        };
        match limit {
            Some(limit) => Some(limit as usize),
            None => None,
        }
    }

    /// Whether list or search asked for `--json` output.
    #[must_use]
    pub const fn filter_json(&self) -> bool {
        match &self.action {
            Some(LogsAction::List(args)) => args.json,
            Some(LogsAction::Search(args)) => args.json,
            _ => false,
        }
    }

    /// True for `brain logs search` (interactive filter starts focused).
    #[must_use]
    pub const fn is_search_action(&self) -> bool {
        matches!(self.action, Some(LogsAction::Search(_)))
    }

    /// True when list or search carries any query word or filter flag, so
    /// it prints and exits instead of opening the interactive browser.
    #[must_use]
    pub fn has_filter(&self) -> bool {
        !self.filter_query().is_empty()
            || self.filter_role().is_some()
            || self.filter_days().is_some()
            || self.filter_limit().is_some()
    }

    /// The file named by `brain logs open <FILE>`, if that form was used.
    #[must_use]
    pub const fn open_file(&self) -> Option<&PathBuf> {
        match &self.action {
            Some(LogsAction::Open(args)) => Some(&args.file),
            _ => None,
        }
    }

    /// Whether `brain logs open <FILE> --copy` was passed.
    #[must_use]
    pub const fn open_copy(&self) -> bool {
        matches!(&self.action, Some(LogsAction::Open(args)) if args.copy)
    }
}
