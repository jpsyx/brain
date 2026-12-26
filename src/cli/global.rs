//! Global flags and parser normalization.

use clap::Parser;

use super::Cmd;

pub(super) fn normalize_global_args<I, S>(args: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args = args.into_iter().map(Into::into).collect();
    extract_workspace_selectors(extract_agent_selectors(args))
}

fn extract_agent_selectors(args: Vec<String>) -> Vec<String> {
    let Some((program, tail)) = args.split_first() else {
        return args;
    };
    let mut selectors = Vec::new();
    let mut delegated = Vec::new();
    let mut terminated = false;
    for argument in tail {
        if terminated {
            delegated.push(argument.clone());
            continue;
        }
        match argument.as_str() {
            "--" => {
                terminated = true;
                delegated.push(argument.clone());
            }
            "--claude" | "-cl" => push_unique(&mut selectors, "--claude"),
            "--codex" | "-cx" => push_unique(&mut selectors, "--codex"),
            "--open-code" | "-oc" => push_unique(&mut selectors, "--open-code"),
            "--pi" | "-pi" => push_unique(&mut selectors, "--pi"),
            "--with-receiver" => push_unique(&mut selectors, "--with-receiver"),
            "--no-manual-sessions" => push_unique(&mut selectors, "--no-manual-sessions"),
            _ => delegated.push(argument.clone()),
        }
    }

    let mut normalized = Vec::with_capacity(args.len());
    normalized.push(program.clone());
    normalized.extend(selectors);
    normalized.extend(delegated);
    normalized
}

fn push_unique(selectors: &mut Vec<String>, selector: &str) {
    if !selectors.iter().any(|existing| existing == selector) {
        selectors.push(selector.to_owned());
    }
}

fn extract_workspace_selectors(args: Vec<String>) -> Vec<String> {
    let Some((program, tail)) = args.split_first() else {
        return args;
    };
    let mut selectors = Vec::new();
    let mut delegated = Vec::new();
    let mut index = 0;
    while index < tail.len() {
        let argument = &tail[index];
        if argument == "--" {
            delegated.extend_from_slice(&tail[index..]);
            break;
        }
        if argument == "--workspace"
            || argument == "-w"
            || argument == "--brain"
            || argument == "-b"
        {
            selectors.push(if argument == "--brain" || argument == "-b" {
                "--workspace".to_owned()
            } else {
                argument.clone()
            });
            let Some(value) = tail.get(index + 1) else {
                return vec![program.clone(), argument.clone()];
            };
            if value == "--" || value.starts_with('-') {
                return vec![program.clone(), argument.clone()];
            }
            selectors.push(value.clone());
            index += 2;
            continue;
        }
        if argument.starts_with("--workspace=") || argument.starts_with("--brain=") {
            selectors.push(argument.replacen("--brain=", "--workspace=", 1));
        } else {
            delegated.push(argument.clone());
        }
        index += 1;
    }

    let mut normalized = Vec::with_capacity(args.len());
    normalized.push(program.clone());
    normalized.extend(selectors);
    normalized.extend(delegated);
    normalized
}

#[derive(Parser, Debug)]
#[command(
    name = "brain",
    version = env!("CARGO_PKG_VERSION"),
    disable_version_flag = true,
    about = "Brain CLI: central terminal dispatch for registered workspaces and tasks.",
    long_about = "Brain CLI: the central terminal dispatch for the user's second\n\
                  brain and task system. Bare `brain` opens a persistent shell\n\
                  with three main views (tasks: management, agenda, triage, the\n\
                  startup default; search: fuzzy search over the selected workspace;\n\
                  and logs: scrollable diagnostics), plus an optional\n\
                  app-level brain panel for interactive agent, skill, and\n\
                  receiver sessions (restoring saved manual sessions on\n\
                  startup unless `--no-manual-sessions` is passed, and\n\
                  collapsing to full width when zero sessions are open).\n\
                  \n\
                  Subcommands:\n\
                  \n\
                    tasks     Open the tasks view, or run a tasks utility\n\
                              (`brain tasks today --no-tui`,\n\
                              `brain tasks complete t123`,\n\
                              `brain tasks doctor`,\n\
                              `brain tasks search lamaze`).\n\
                  \n\
                    config    Read or change persistent config\n\
                              (`brain config`, `brain config get <name>`,\n\
                              `brain config set <name>=<value>`).\n\
                  \n\
                  Inside the shell: Ctrl-L/Ctrl-H cycle views, Ctrl-T/Ctrl-B\n\
                  jump to the tasks / brain-search view, Ctrl-P opens the\n\
                  command palette, and Alt-S shows help."
)]
pub struct Cli {
    /// Print the brain version.
    #[arg(short = 'v', long = "version", action = clap::ArgAction::SetTrue)]
    pub print_version: bool,

    /// Mirror the run log to stdout (the log file is always collected).
    #[arg(long, global = true)]
    pub verbose: bool,

    /// Use Claude for the brain panel. Alias: -cl. Overrides the workspace's
    /// `default_agent_frontend` env value for this run.
    #[arg(long, global = true)]
    pub claude: bool,

    /// Use Codex for the brain panel. Alias: -cx. Overrides the workspace's
    /// `default_agent_frontend` env value for this run.
    #[arg(long, global = true)]
    pub codex: bool,

    /// Removed in 0.124.0. Still parsed so a saved command or alias gets the
    /// reason instead of an "unexpected argument" error.
    #[arg(long = "open-code", global = true, hide = true)]
    pub open_code: bool,

    /// Use pi for the brain panel. Alias: -pi. Overrides the workspace's
    /// `default_agent_frontend` env value for this run.
    #[arg(long = "pi", global = true)]
    pub pi: bool,

    /// Persistently enable receiver ingress before the selected TUI registers.
    #[arg(long, global = true)]
    pub with_receiver: bool,

    /// Start this TUI without opening saved manual sessions. Reopen Main or
    /// restore sessions from the command palette.
    #[arg(long, global = true)]
    pub no_manual_sessions: bool,

    /// Select a workspace by canonical name or alias.
    #[arg(
        short = 'w',
        long = "workspace",
        global = true,
        value_name = "WORKSPACE"
    )]
    pub workspace_selector: Option<String>,

    #[command(subcommand)]
    pub command: Option<Cmd>,
}

impl Cli {
    /// Explicitly selected brain-panel agent frontend, if any.
    ///
    /// `None` means no selector flag was passed, so the workspace's
    /// `default_agent_frontend` env value decides once bootstrap has resolved a
    /// workspace (see [`crate::agent::default_frontend::resolve`]).
    ///
    /// # Errors
    ///
    /// Returns [`AgentSelectionError::ConflictingFrontends`] when more than one
    /// frontend flag is present, or [`AgentSelectionError::OpenCodeRemoved`]
    /// for the selector of the frontend Brain no longer runs.
    pub const fn selected_agent(
        &self,
    ) -> Result<Option<crate::session::AgentKind>, AgentSelectionError> {
        if self.open_code {
            return Err(AgentSelectionError::OpenCodeRemoved);
        }
        match (self.claude, self.codex, self.pi) {
            (true, false, false) => Ok(Some(crate::session::AgentKind::Claude)),
            (false, true, false) => Ok(Some(crate::session::AgentKind::Codex)),
            (false, false, true) => Ok(Some(crate::session::AgentKind::Pi)),
            (false, false, false) => Ok(None),
            _ => Err(AgentSelectionError::ConflictingFrontends),
        }
    }

    /// Validate that `--no-manual-sessions` is used only on interactive TUI
    /// invocations (`brain`, `brain tasks [VIEW]`, or `brain tasks search`),
    /// rejecting `--no-tui`, task mutations, doctor, and non-TUI subcommands
    /// before any dispatch side effects.
    ///
    /// # Errors
    ///
    /// Returns user-facing usage guidance when `--no-manual-sessions` is
    /// combined with a non-TUI invocation.
    pub fn validate_no_manual_sessions(&self) -> Result<(), String> {
        if !self.no_manual_sessions {
            return Ok(());
        }
        let usage = "--no-manual-sessions is only valid for interactive TUI invocations (`brain`, `brain tasks [VIEW]`, or `brain tasks search`).";
        match &self.command {
            None => Ok(()),
            Some(Cmd::Tasks(args)) => {
                let rewritten = crate::command::tasks::rewrite_mark_grammar(
                    std::iter::once("brain tasks".to_owned())
                        .chain(args.rest.iter().cloned())
                        .collect(),
                );
                let parsed =
                    crate::tasks::cli::Cli::try_parse_from(rewritten).map_err(|e| e.to_string())?;
                if parsed.display.no_tui {
                    return Err(usage.to_owned());
                }
                match parsed.command {
                    None | Some(crate::tasks::cli::Command::Search(_)) => Ok(()),
                    Some(_) => Err(usage.to_owned()),
                }
            }
            Some(_) => Err(usage.to_owned()),
        }
    }
}

/// Invalid brain-panel frontend selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSelectionError {
    /// More than one mutually exclusive non-default frontend was selected.
    ConflictingFrontends,
    /// `--open-code` or `-oc`, which selected a frontend Brain no longer runs.
    OpenCodeRemoved,
}

impl std::fmt::Display for AgentSelectionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ConflictingFrontends => {
                formatter.write_str("Choose one agent frontend: --claude, --codex, or --pi.")
            }
            Self::OpenCodeRemoved => write!(
                formatter,
                "{}, so --open-code and -oc no longer work. Choose --claude, --codex, or --pi.",
                crate::agent::retired::OPENCODE_REMOVED
            ),
        }
    }
}

impl std::error::Error for AgentSelectionError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::try_parse_from;
    use crate::session::AgentKind;
    use clap::CommandFactory;

    #[test]
    fn help_describes_the_selected_workspace_instead_of_one_fixed_root() {
        let help = Cli::command().render_long_help().to_string();

        assert!(help.contains("selected workspace"), "{help}");
        assert!(!help.contains("over ~/brain"), "{help}");
    }

    #[test]
    fn help_marks_the_workspace_root_as_registry_owned_and_read_only() {
        let help = Cli::command().render_long_help().to_string();

        assert!(help.contains("registry-owned, read-only `root`"), "{help}");
    }

    #[test]
    fn codex_flag_selects_codex_frontend() {
        let cli = Cli::try_parse_from(["brain", "--codex"]).expect("parse");
        assert!(cli.codex);
        assert_eq!(cli.selected_agent(), Ok(Some(AgentKind::Codex)));
    }

    #[test]
    fn cx_alias_selects_codex_frontend() {
        let cli = try_parse_from(["brain", "-cx"]).expect("parse");
        assert!(cli.codex);
        assert_eq!(cli.selected_agent(), Ok(Some(AgentKind::Codex)));
    }

    #[test]
    fn claude_flag_and_its_alias_select_claude_explicitly() {
        for arguments in [vec!["brain", "--claude"], vec!["brain", "-cl"]] {
            let cli = try_parse_from(arguments.clone()).expect("parse");
            assert!(cli.claude, "{arguments:?}");
            assert_eq!(cli.selected_agent(), Ok(Some(AgentKind::Claude)));
        }
    }

    #[test]
    fn no_frontend_flag_defers_to_the_configured_default() {
        // With no selector the CLI expresses "unset", not Claude: the workspace
        // env's `default_agent_frontend` decides after bootstrap.
        let cli = Cli::try_parse_from(["brain"]).expect("parse");
        assert_eq!(cli.selected_agent(), Ok(None));
    }

    #[test]
    fn with_receiver_is_opt_in() {
        assert!(!Cli::try_parse_from(["brain"]).expect("parse").with_receiver);
        assert!(
            Cli::try_parse_from(["brain", "--with-receiver"])
                .expect("parse")
                .with_receiver
        );
    }

    #[test]
    fn the_daily_triage_check_is_no_longer_a_cli_flag() {
        // It lives in portable config (`enable_daily_triage_check`) so every
        // machine on the workspace agrees on the startup nudge.
        assert!(Cli::try_parse_from(["brain", "--no-daily-triage-check"]).is_err());
    }

    #[test]
    fn frontend_selectors_are_recognized_in_every_supported_task_position() {
        for (arguments, expected) in [
            (vec!["brain", "--codex"], AgentKind::Codex),
            (vec!["brain", "-cx"], AgentKind::Codex),
            (vec!["brain", "--pi"], AgentKind::Pi),
            (vec!["brain", "-pi"], AgentKind::Pi),
            (vec!["brain", "--claude"], AgentKind::Claude),
            (vec!["brain", "-cl"], AgentKind::Claude),
            (vec!["brain", "tasks", "--pi"], AgentKind::Pi),
            (vec!["brain", "tasks", "--pi", "today"], AgentKind::Pi),
            (vec!["brain", "tasks", "today", "--pi"], AgentKind::Pi),
            (
                vec!["brain", "tasks", "today", "-pi", "--no-tui"],
                AgentKind::Pi,
            ),
            (
                vec!["brain", "tasks", "today", "-cl", "--no-tui"],
                AgentKind::Claude,
            ),
        ] {
            let cli = try_parse_from(arguments.clone()).expect("selector parse");
            assert_eq!(cli.selected_agent(), Ok(Some(expected)), "{arguments:?}");
            if let Some(crate::cli::Cmd::Tasks(tasks)) = cli.command {
                assert!(
                    tasks.rest.iter().all(|argument| !matches!(
                        argument.as_str(),
                        "--codex" | "-cx" | "--claude" | "-cl" | "--pi" | "-pi"
                    )),
                    "selector leaked into delegated tasks arguments: {arguments:?}"
                );
            }
        }
    }

    #[test]
    fn every_cross_frontend_selector_combination_is_a_typed_conflict() {
        for arguments in [
            vec!["brain", "--codex", "--pi"],
            vec!["brain", "-cx", "-pi"],
            vec!["brain", "--claude", "--codex"],
            vec!["brain", "-cl", "-pi"],
            vec!["brain", "--claude", "--codex", "--pi"],
            vec!["brain", "--codex", "tasks", "today", "-pi"],
            vec!["brain", "tasks", "--pi", "today", "--codex"],
            vec!["brain", "tasks", "today", "-cx", "--pi"],
            vec!["brain", "tasks", "today", "-cl", "--codex"],
            vec!["brain", "--codex", "-cx", "tasks", "today", "-pi"],
        ] {
            let cli = try_parse_from(arguments.clone()).expect("selectors parse before validation");
            assert_eq!(
                cli.selected_agent(),
                Err(AgentSelectionError::ConflictingFrontends),
                "{arguments:?}"
            );
        }
    }

    #[test]
    fn duplicate_same_frontend_selectors_are_idempotent() {
        for (arguments, expected) in [
            (vec!["brain", "--codex", "-cx"], AgentKind::Codex),
            (vec!["brain", "--claude", "-cl"], AgentKind::Claude),
            (
                vec!["brain", "tasks", "--pi", "today", "-pi"],
                AgentKind::Pi,
            ),
        ] {
            let cli = try_parse_from(arguments.clone()).expect("duplicate selector");
            assert_eq!(cli.selected_agent(), Ok(Some(expected)), "{arguments:?}");
        }
    }

    #[test]
    fn the_removed_opencode_selector_is_refused_even_beside_another_frontend() {
        for arguments in [
            vec!["brain", "--open-code"],
            vec!["brain", "-oc"],
            vec!["brain", "tasks", "today", "-oc", "--codex"],
        ] {
            let cli = try_parse_from(arguments.clone()).expect("removed selector still parses");
            assert_eq!(
                cli.selected_agent(),
                Err(AgentSelectionError::OpenCodeRemoved),
                "{arguments:?}"
            );
        }
    }

    #[test]
    fn option_terminator_preserves_selector_looking_task_values() {
        let cli = try_parse_from([
            "brain",
            "tasks",
            "search",
            "--",
            "--open-code",
            "-cx",
            "-cl",
        ])
        .expect("terminated task values");

        assert_eq!(cli.selected_agent(), Ok(None));
        let Some(crate::cli::Cmd::Tasks(tasks)) = cli.command else {
            panic!("tasks command");
        };
        assert_eq!(tasks.rest, ["search", "--", "--open-code", "-cx", "-cl"]);
    }
}
